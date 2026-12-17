//! Unified in-process `libmpv` FFI wrapper, frame decoder, and playback engine.
//!
//! `libmpv` is dynamically loaded at most once per process via `OnceLock`, while
//! each `MpvFrameDecoder` (no-audio comparison/frame-grabbing) and
//! `MpvPlaybackEngine` (inline playback with audio) owns its own independent
//! `mpv` handle and `Mutex` so playback and comparison never contend.
use image::RgbaImage;
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MPV_FORMAT_STRING: c_int = 1;
const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_DOUBLE: c_int = 5;

const MPV_RENDER_PARAM_INVALID: c_int = 0;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;

const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

#[repr(C)]
struct RenderParam {
    param_type: c_int,
    data: *mut c_void,
}

type FnCreate = unsafe extern "C" fn() -> *mut c_void;
type FnInitialize = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnTerminate = unsafe extern "C" fn(*mut c_void);
type FnSetOption = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnSetProperty = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnGetProperty = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type FnFree = unsafe extern "C" fn(*mut c_void);
type FnCommand = unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int;
type FnRenderCreate = unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut RenderParam) -> c_int;
type FnRender = unsafe extern "C" fn(*mut c_void, *mut RenderParam) -> c_int;
type FnRenderUpdate = unsafe extern "C" fn(*mut c_void) -> u64;
type FnRenderFree = unsafe extern "C" fn(*mut c_void);

struct MpvApi {
    _lib: Library,
    library_path: String,
    create: FnCreate,
    initialize: FnInitialize,
    terminate: FnTerminate,
    set_option: FnSetOption,
    set_property: FnSetProperty,
    get_property: FnGetProperty,
    free: FnFree,
    command: FnCommand,
    render_create: FnRenderCreate,
    render_frame: FnRender,
    render_update: FnRenderUpdate,
    render_free: FnRenderFree,
}

// SAFETY: libmpv function pointers and the loaded dynamic library handle remain
// valid for the lifetime of the process and are safe to share across threads.
unsafe impl Send for MpvApi {}
unsafe impl Sync for MpvApi {}

static MPV_API: OnceLock<Result<MpvApi, (Option<String>, String)>> = OnceLock::new();

/// Candidate filesystem and dynamic-linker search paths for `libmpv`.
pub fn candidate_libmpv_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Ok(env_path) = std::env::var("LIBMPV_PATH") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            paths.push(PathBuf::from(trimmed));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            #[cfg(target_os = "macos")]
            paths.extend([
                dir.join("../Frameworks/libmpv.2.dylib"),
                dir.join("../Frameworks/libmpv.dylib"),
                dir.join("../Resources/binaries/libmpv/libmpv.2.dylib"),
                dir.join("../Resources/binaries/libmpv/libmpv.dylib"),
                dir.join("../Resources/libmpv.2.dylib"),
                dir.join("../Resources/libmpv.dylib"),
                dir.join("libmpv.2.dylib"),
            ]);
            #[cfg(target_os = "windows")]
            paths.extend([
                dir.join("libmpv-2.dll"),
                dir.join("mpv-2.dll"),
                // NSIS preserves the Tauri resource path relative to the EXE.
                dir.join("binaries/libmpv/libmpv-2.dll"),
                dir.join("binaries/libmpv/mpv-2.dll"),
                dir.join("resources/binaries/libmpv/libmpv-2.dll"),
                dir.join("resources/binaries/libmpv/mpv-2.dll"),
                dir.join("resources/libmpv-2.dll"),
                dir.join("resources/mpv-2.dll"),
            ]);
            #[cfg(all(unix, not(target_os = "macos")))]
            paths.extend([dir.join("libmpv.so.2"), dir.join("../lib/libmpv.so.2")]);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let gpui_vendor =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../media-shack-gpui/vendor/libmpv");
        paths.extend([
            gpui_vendor.join("libmpv.2.dylib"),
            gpui_vendor.join("libmpv.dylib"),
            PathBuf::from("/opt/homebrew/lib/libmpv.2.dylib"),
            PathBuf::from("/opt/homebrew/lib/libmpv.dylib"),
            PathBuf::from("/usr/local/lib/libmpv.2.dylib"),
            PathBuf::from("/usr/local/lib/libmpv.dylib"),
            PathBuf::from("/Applications/IINA.app/Contents/Frameworks/libmpv.2.dylib"),
            PathBuf::from("/Applications/IINA.app/Contents/Frameworks/libmpv.dylib"),
            PathBuf::from("/Applications/mpv.app/Contents/MacOS/lib/libmpv.2.dylib"),
            PathBuf::from("libmpv.2.dylib"),
            PathBuf::from("libmpv.dylib"),
        ]);
    }
    #[cfg(target_os = "windows")]
    paths.extend([
        PathBuf::from("libmpv-2.dll"),
        PathBuf::from("mpv-2.dll"),
        PathBuf::from("mpv-1.dll"),
    ]);
    #[cfg(all(unix, not(target_os = "macos")))]
    paths.extend([PathBuf::from("libmpv.so.2"), PathBuf::from("libmpv.so")]);
    paths
}

fn load_mpv_api() -> Result<&'static MpvApi, (Option<String>, String)> {
    let res = MPV_API.get_or_init(|| {
        let mut last_err = String::from("libmpv was not found");
        let mut loaded: Option<(Library, String)> = None;
        for path in candidate_libmpv_paths() {
            if path.is_absolute() && !path.exists() {
                continue;
            }
            match unsafe { Library::new(&path) } {
                Ok(lib) => {
                    loaded = Some((lib, path.to_string_lossy().into_owned()));
                    break;
                }
                Err(e) => {
                    last_err = format!("{}: {e}", path.display());
                }
            }
        }
        let (lib, library_path) = loaded.ok_or((None, last_err))?;
        let found_path = Some(library_path.clone());
        unsafe {
            let create: FnCreate = *lib
                .get(b"mpv_create\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_create: {e}")))?;
            let initialize: FnInitialize = *lib.get(b"mpv_initialize\0").map_err(|e| {
                (
                    found_path.clone(),
                    format!("libmpv missing mpv_initialize: {e}"),
                )
            })?;
            let terminate: FnTerminate = *lib.get(b"mpv_terminate_destroy\0").map_err(|e| {
                (
                    found_path.clone(),
                    format!("libmpv missing mpv_terminate_destroy: {e}"),
                )
            })?;
            let set_option: FnSetOption = *lib.get(b"mpv_set_option_string\0").map_err(|e| {
                (
                    found_path.clone(),
                    format!("libmpv missing mpv_set_option_string: {e}"),
                )
            })?;
            let set_property: FnSetProperty =
                *lib.get(b"mpv_set_property_string\0").map_err(|e| {
                    (
                        found_path.clone(),
                        format!("libmpv missing mpv_set_property_string: {e}"),
                    )
                })?;
            let get_property: FnGetProperty = *lib.get(b"mpv_get_property\0").map_err(|e| {
                (
                    found_path.clone(),
                    format!("libmpv missing mpv_get_property: {e}"),
                )
            })?;
            let free: FnFree = *lib
                .get(b"mpv_free\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_free: {e}")))?;
            let command: FnCommand = *lib
                .get(b"mpv_command\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_command: {e}")))?;
            let render_create: FnRenderCreate =
                *lib.get(b"mpv_render_context_create\0").map_err(|e| {
                    (
                        found_path.clone(),
                        format!("libmpv missing mpv_render_context_create: {e}"),
                    )
                })?;
            let render_frame: FnRender = *lib.get(b"mpv_render_context_render\0").map_err(|e| {
                (
                    found_path.clone(),
                    format!("libmpv missing mpv_render_context_render: {e}"),
                )
            })?;
            let render_update: FnRenderUpdate =
                *lib.get(b"mpv_render_context_update\0").map_err(|e| {
                    (
                        found_path.clone(),
                        format!("libmpv missing mpv_render_context_update: {e}"),
                    )
                })?;
            let render_free: FnRenderFree =
                *lib.get(b"mpv_render_context_free\0").map_err(|e| {
                    (
                        found_path.clone(),
                        format!("libmpv missing mpv_render_context_free: {e}"),
                    )
                })?;
            Ok(MpvApi {
                _lib: lib,
                library_path,
                create,
                initialize,
                terminate,
                set_option,
                set_property,
                get_property,
                free,
                command,
                render_create,
                render_frame,
                render_update,
                render_free,
            })
        }
    });
    match res {
        Ok(api) => Ok(api),
        Err(err) => Err(err.clone()),
    }
}

/// Low-level owned `mpv` handle + software render context backed by the shared `OnceLock` API.
struct MpvInstance {
    api: &'static MpvApi,
    handle: *mut c_void,
    render: *mut c_void,
}

unsafe impl Send for MpvInstance {}

impl Drop for MpvInstance {
    fn drop(&mut self) {
        unsafe {
            if !self.render.is_null() {
                (self.api.render_free)(self.render);
                self.render = std::ptr::null_mut();
            }
            if !self.handle.is_null() {
                (self.api.terminate)(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

impl MpvInstance {
    fn open(no_audio: bool, disable_cache: bool) -> Result<(Self, String), (Option<String>, String)> {
        Self::open_with_options(no_audio, disable_cache, 0)
    }

    fn open_with_options(
        no_audio: bool,
        disable_cache: bool,
        lavc_threads: u32,
    ) -> Result<(Self, String), (Option<String>, String)> {
        let api = load_mpv_api()?;
        let found_path = Some(api.library_path.clone());
        unsafe {
            let handle = (api.create)();
            if handle.is_null() {
                return Err((found_path, "mpv_create returned null".to_string()));
            }
            let set_opt = |key: &str, val: &str| {
                if let (Ok(k), Ok(v)) = (CString::new(key), CString::new(val)) {
                    (api.set_option)(handle, k.as_ptr(), v.as_ptr());
                }
            };
            for (key, val) in [
                ("vo", "libmpv"),
                ("hwdec", "auto-copy"),
                ("keep-open", "yes"),
                ("osc", "no"),
                ("osd-level", "0"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("audio-display", "no"),
                ("pause", "yes"),
            ] {
                set_opt(key, val);
            }
            if no_audio {
                for (key, val) in [
                    ("ao", "null"),
                    ("mute", "yes"),
                    ("aid", "no"),
                    ("sid", "no"),
                ] {
                    set_opt(key, val);
                }
            }
            if disable_cache {
                for (key, val) in [
                    ("cache", "no"),
                    ("demuxer-readahead-secs", "0"),
                    ("hr-seek", "yes"),
                ] {
                    set_opt(key, val);
                }
            } else if no_audio {
                for (key, val) in [
                    ("cache", "yes"),
                    ("demuxer-max-bytes", "64MiB"),
                    ("demuxer-max-back-bytes", "32MiB"),
                    ("hr-seek", "yes"),
                ] {
                    set_opt(key, val);
                }
            }
            if lavc_threads > 0 {
                let t = lavc_threads.to_string();
                set_opt("vd-lavc-threads", &t);
            }

            let rc = (api.initialize)(handle);
            if rc < 0 {
                (api.terminate)(handle);
                return Err((found_path, format!("mpv_initialize failed ({rc})")));
            }

            let api_type = CString::new("sw").unwrap();
            let mut params = [
                RenderParam {
                    param_type: MPV_RENDER_PARAM_API_TYPE,
                    data: api_type.as_ptr() as *mut c_void,
                },
                RenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            let mut render = std::ptr::null_mut();
            let rrc = (api.render_create)(&mut render, handle, params.as_mut_ptr());
            if rrc < 0 || render.is_null() {
                (api.terminate)(handle);
                return Err((
                    found_path,
                    format!("mpv software render init failed ({rrc})"),
                ));
            }

            Ok((
                Self {
                    api,
                    handle,
                    render,
                },
                api.library_path.clone(),
            ))
        }
    }

    fn property_string(&self, key: &str) -> Option<String> {
        let name = CString::new(key).ok()?;
        let mut ptr: *mut c_char = std::ptr::null_mut();
        let rc = unsafe {
            (self.api.get_property)(
                self.handle,
                name.as_ptr(),
                MPV_FORMAT_STRING,
                (&mut ptr as *mut *mut c_char).cast(),
            )
        };
        if rc < 0 || ptr.is_null() {
            return None;
        }
        let value = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        unsafe { (self.api.free)(ptr.cast()) };
        Some(value)
    }

    fn property_double(&self, key: &str) -> Option<f64> {
        let name = CString::new(key).ok()?;
        let mut value = 0.0f64;
        let rc = unsafe {
            (self.api.get_property)(
                self.handle,
                name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut value as *mut f64).cast(),
            )
        };
        (rc >= 0).then_some(value)
    }

    fn property_flag(&self, key: &str) -> bool {
        let Ok(name) = CString::new(key) else {
            return false;
        };
        let mut value = 0 as c_int;
        unsafe {
            (self.api.get_property)(
                self.handle,
                name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut value as *mut c_int).cast(),
            ) >= 0
                && value != 0
        }
    }

    fn set_string(&self, key: &str, value: &str) {
        if let (Ok(k), Ok(v)) = (CString::new(key), CString::new(value)) {
            unsafe {
                (self.api.set_property)(self.handle, k.as_ptr(), v.as_ptr());
            }
        }
    }

    fn command(&self, args: &[&str]) {
        let strings: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
        let mut ptrs: Vec<*const c_char> = strings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe {
            (self.api.command)(self.handle, ptrs.as_ptr());
        }
    }

    fn render_update(&self) -> u64 {
        unsafe { (self.api.render_update)(self.render) }
    }

    fn render_sw_bgra(&self, w: u32, h: u32, buf: &mut Vec<u8>) -> Result<(), c_int> {
        let stride = w as usize * 4;
        let needed = stride * h as usize;
        if buf.len() != needed {
            buf.resize(needed, 0);
        }
        // Always zero before rendering so stale pixels from any previous frame
        // can never leak into the output buffer.
        buf.fill(0);
        let mut size = [w as c_int, h as c_int];
        let fmt = CString::new("bgra").unwrap();
        let mut row = stride;
        let mut params = [
            RenderParam {
                param_type: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr().cast(),
            },
            RenderParam {
                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                data: fmt.as_ptr() as *mut c_void,
            },
            RenderParam {
                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut row as *mut usize).cast(),
            },
            RenderParam {
                param_type: MPV_RENDER_PARAM_SW_POINTER,
                data: buf.as_mut_ptr().cast(),
            },
            RenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let rc = unsafe { (self.api.render_frame)(self.render, params.as_mut_ptr()) };
        if rc < 0 || buf.iter().all(|&b| b == 0) {
            return Err(rc);
        }
        Ok(())
    }
}

struct DecoderCore {
    mpv: MpvInstance,
    pixels: Vec<u8>,
    loaded_path: Option<String>,
    last_rendered_ts: Option<f64>,
}

impl DecoderCore {
    fn open_with_options(disable_cache: bool, lavc_threads: u32) -> Result<Self, String> {
        let (mpv, _) =
            MpvInstance::open_with_options(true, disable_cache, lavc_threads).map_err(|(_, e)| e)?;
        Ok(Self {
            mpv,
            pixels: Vec::new(),
            loaded_path: None,
            last_rendered_ts: None,
        })
    }

    fn stop_and_wait_idle(&mut self) {
        self.mpv.command(&["stop"]);
        self.loaded_path = None;
        self.last_rendered_ts = None;
        let deadline = Instant::now() + Duration::from_millis(200);
        while Instant::now() < deadline {
            let _ = self.mpv.render_update();
            if self.mpv.property_flag("idle-active") || self.mpv.property_string("path").is_none()
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn render_current_frame(&mut self, max_width: u32, as_bgra: bool) -> Result<RgbaImage, String> {
        let src_w = self
            .mpv
            .property_double("video-params/w")
            .unwrap_or(640.0)
            .max(2.0);
        let src_h = self
            .mpv
            .property_double("video-params/h")
            .unwrap_or(360.0)
            .max(2.0);
        let scale = (max_width.max(160) as f64 / src_w).min(1.0);
        let mut w = ((src_w * scale).round() as u32).max(2) & !1;
        let mut h = ((src_h * scale).round() as u32).max(2) & !1;
        w = w.max(2);
        h = h.max(2);
        self.mpv
            .render_sw_bgra(w, h, &mut self.pixels)
            .map_err(|rc| format!("libmpv returned no frame pixels ({rc})"))?;
        let mut out = self.pixels.clone();
        if !as_bgra {
            for px in out.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
        }
        RgbaImage::from_raw(w, h, out).ok_or_else(|| "Invalid decoded frame dimensions".into())
    }

    fn decode_internal(
        &mut self,
        path: &Path,
        seek_secs: f64,
        max_width: u32,
        keep_open: bool,
        as_bgra: bool,
    ) -> Result<(RgbaImage, f64), String> {
        if !path.is_file() {
            return Err(format!("Media file not found: {}", path.display()));
        }
        let path_str = path.to_string_lossy().into_owned();
        let target_ts = seek_secs.max(0.0);
        let already_loaded = keep_open
            && self.loaded_path.as_deref() == Some(path_str.as_str())
            && self.mpv.property_string("path").as_deref() == Some(path_str.as_str())
            && !self.mpv.property_flag("idle-active")
            && self.mpv.property_flag("vo-configured");

        if already_loaded {
            self.mpv.set_string("pause", "yes");
            let same_ts = self
                .last_rendered_ts
                .is_some_and(|prev| (prev - target_ts).abs() < 0.015);
            if !same_ts {
                let _ = self.mpv.render_update();
                let s = format!("{:.3}", target_ts);
                self.mpv.command(&["seek", &s, "absolute", "exact"]);
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut settled_at: Option<Instant> = None;
                while Instant::now() < deadline {
                    let flags = self.mpv.render_update();
                    let seeking = self.mpv.property_flag("seeking");
                    if !seeking {
                        if (flags & MPV_RENDER_UPDATE_FRAME) != 0 {
                            break;
                        }
                        let cur_ts = self.mpv.property_double("time-pos").unwrap_or(-1.0);
                        if (cur_ts - target_ts).abs() < 0.08 {
                            let since = *settled_at.get_or_insert_with(Instant::now);
                            if since.elapsed() >= Duration::from_millis(40) {
                                break;
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        } else {
            // Stop any prior file cleanly so a stale VO frame from a different
            // file can never be returned before the new file renders its first frame.
            if self.loaded_path.is_some() || !self.mpv.property_flag("idle-active") {
                self.stop_and_wait_idle();
            }
            let start_value = if target_ts > 0.05 {
                format!("+{:.3}", target_ts)
            } else {
                "none".to_string()
            };
            let _ = self.mpv.render_update();
            self.mpv.set_string("start", &start_value);
            self.mpv.set_string("pause", "yes");
            self.mpv.command(&["loadfile", &path_str, "replace"]);
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut got_frame = false;
            while Instant::now() < deadline {
                let flags = self.mpv.render_update();
                let matches =
                    self.mpv.property_string("path").as_deref() == Some(path_str.as_str());
                if matches
                    && !self.mpv.property_flag("idle-active")
                    && self.mpv.property_flag("vo-configured")
                    && !self.mpv.property_flag("seeking")
                    && self.mpv.property_double("time-pos").is_some()
                    && (flags & MPV_RENDER_UPDATE_FRAME) != 0
                {
                    got_frame = true;
                    break;
                }
                if matches
                    && self.mpv.property_flag("eof-reached")
                    && !self.mpv.property_flag("vo-configured")
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            if !got_frame {
                self.stop_and_wait_idle();
                return Err("libmpv did not render a decodable video frame".into());
            }
        }

        let matched = self
            .mpv
            .property_double("time-pos")
            .unwrap_or(target_ts)
            .max(0.0);
        let image = match self.render_current_frame(max_width, as_bgra) {
            Ok(img) => img,
            Err(e) => {
                if !keep_open {
                    self.stop_and_wait_idle();
                }
                return Err(e);
            }
        };

        if keep_open {
            self.loaded_path = Some(path_str);
            self.last_rendered_ts = Some(matched);
        } else {
            self.stop_and_wait_idle();
        }
        Ok((image, matched))
    }

    fn set_paused(&self, paused: bool) {
        self.mpv.set_string("pause", if paused { "yes" } else { "no" });
    }

    fn seek_exact(&mut self, seek_secs: f64) {
        let s = format!("{:.3}", seek_secs.max(0.0));
        self.mpv.command(&["seek", &s, "absolute", "exact"]);
        self.last_rendered_ts = None;
    }

    fn poll_playback_frame_bgra(
        &mut self,
        max_width: u32,
        force_render: bool,
    ) -> Result<MpvPlaybackPoll, String> {
        let idle = self.mpv.property_flag("idle-active");
        let vo_ok = self.mpv.property_flag("vo-configured");
        let time_pos = self.mpv.property_double("time-pos");
        if idle || !vo_ok || time_pos.is_none() {
            return Ok(MpvPlaybackPoll {
                frame_bgra: None,
                time_pos: 0.0,
                duration: self.mpv.property_double("duration").unwrap_or(0.0).max(0.0),
                eof: self.mpv.property_flag("eof-reached"),
                ready: false,
            });
        }
        let flags = self.mpv.render_update();
        let cur_ts = time_pos.unwrap_or(0.0).max(0.0);
        let frame_bgra = if force_render || (flags & MPV_RENDER_UPDATE_FRAME) != 0 {
            let img = self.render_current_frame(max_width, true).ok();
            if img.is_some() {
                self.last_rendered_ts = Some(cur_ts);
            }
            img
        } else {
            None
        };
        Ok(MpvPlaybackPoll {
            frame_bgra,
            time_pos: cur_ts,
            duration: self.mpv.property_double("duration").unwrap_or(0.0).max(0.0),
            eof: self.mpv.property_flag("eof-reached"),
            ready: true,
        })
    }
}

#[derive(Debug, Clone)]
pub struct MpvPlaybackPoll {
    pub frame_bgra: Option<RgbaImage>,
    pub time_pos: f64,
    pub duration: f64,
    pub eof: bool,
    pub ready: bool,
}

/// Frame update returned by `MpvPlaybackEngine::poll_frame_bgra` in raw BGRA pixel order
/// (ready for zero-copy/zero-swap wrapping into GPUI `RenderImage`).
#[derive(Debug, Clone)]
pub struct MpvPlaybackFrameUpdate {
    pub frame_bgra: Option<RgbaImage>,
    pub time_pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub muted: bool,
    pub eof: bool,
    pub path_ready: bool,
}

struct PlaybackCore {
    mpv: MpvInstance,
    pixel_buf: Vec<u8>,
    expected_path: Option<String>,
    file_ready: bool,
}

impl PlaybackCore {
    fn poll_frame_bgra(
        &mut self,
        width: u32,
        height: u32,
        force_render: bool,
    ) -> MpvPlaybackFrameUpdate {
        let w = width.clamp(160, 1280);
        let h = height.clamp(90, 720);
        let flags = self.mpv.render_update();

        // Verify libmpv has actually finished switching to `expected_path` and configured its VO
        // so we never render a buffered frame from the previous video during a rapid track switch.
        let current_path = self.mpv.property_string("path");
        let idle_active = self.mpv.property_flag("idle-active");
        let vo_configured = self.mpv.property_flag("vo-configured");
        let time_pos_opt = self.mpv.property_double("time-pos");
        let path_matches = match self.expected_path.as_deref() {
            Some(expected) => current_path.as_deref() == Some(expected),
            None => current_path.is_some(),
        };
        let path_ready = path_matches && !idle_active && vo_configured && time_pos_opt.is_some();
        if !path_ready {
            return MpvPlaybackFrameUpdate {
                frame_bgra: None,
                time_pos: 0.0,
                duration: 0.0,
                paused: self.mpv.property_flag("pause"),
                muted: self.mpv.property_flag("mute"),
                eof: false,
                path_ready: false,
            };
        }

        let just_became_ready = !self.file_ready;
        self.file_ready = true;
        let should_render =
            force_render || just_became_ready || (flags & MPV_RENDER_UPDATE_FRAME) != 0;

        let frame_bgra = if should_render {
            self.mpv
                .render_sw_bgra(w, h, &mut self.pixel_buf)
                .ok()
                .and_then(|()| RgbaImage::from_raw(w, h, self.pixel_buf.clone()))
        } else {
            None
        };

        MpvPlaybackFrameUpdate {
            frame_bgra,
            time_pos: time_pos_opt.unwrap_or(0.0).max(0.0),
            duration: self.mpv.property_double("duration").unwrap_or(0.0).max(0.0),
            paused: self.mpv.property_flag("pause"),
            muted: self.mpv.property_flag("mute"),
            eof: self.mpv.property_flag("eof-reached"),
            path_ready: true,
        }
    }
}

/// Independent audio-enabled `libmpv` playback engine for inline preview playback.
/// Owns its own `mpv` handle and `Mutex`, completely separate from `MpvFrameDecoder`
/// and `MpvFramePairDecoder`.
#[derive(Clone)]
pub struct MpvPlaybackEngine {
    core: Arc<Mutex<PlaybackCore>>,
}

impl MpvPlaybackEngine {
    /// Opens an audio-enabled `libmpv` playback instance, returning `(engine, library_path)`
    /// or `(optional_found_path, error_message)` on failure.
    pub fn open() -> Result<(Self, String), (Option<String>, String)> {
        let (mpv, library_path) = MpvInstance::open(false, false)?;
        let core = PlaybackCore {
            mpv,
            pixel_buf: Vec::new(),
            expected_path: None,
            file_ready: false,
        };
        Ok((
            Self {
                core: Arc::new(Mutex::new(core)),
            },
            library_path,
        ))
    }

    pub fn load_file(&self, path: &str, autoplay: bool) {
        if let Ok(mut core) = self.core.lock() {
            core.pixel_buf.fill(0);
            core.expected_path = Some(path.to_string());
            core.file_ready = false;
            core.mpv
                .set_string("pause", if autoplay { "no" } else { "yes" });
            core.mpv.command(&["loadfile", path, "replace"]);
            // Flush any pending render-update flag left over from the previous file.
            let _ = core.mpv.render_update();
        }
    }

    pub fn is_loaded_path(&self, path: &str) -> bool {
        let Ok(core) = self.core.lock() else {
            return false;
        };
        core.expected_path.as_deref() == Some(path)
            && core.mpv.property_string("path").as_deref() == Some(path)
            && !core.mpv.property_flag("idle-active")
    }

    pub fn set_paused(&self, paused: bool) {
        if let Ok(core) = self.core.lock() {
            core.mpv
                .set_string("pause", if paused { "yes" } else { "no" });
        }
    }

    pub fn set_muted(&self, muted: bool) {
        if let Ok(core) = self.core.lock() {
            core.mpv
                .set_string("mute", if muted { "yes" } else { "no" });
        }
    }

    pub fn seek_absolute(&self, secs: f64) {
        if let Ok(core) = self.core.lock() {
            let s = format!("{:.3}", secs.max(0.0));
            core.mpv.command(&["seek", &s, "absolute", "exact"]);
        }
    }

    pub fn seek_relative(&self, delta_secs: f64) {
        if let Ok(core) = self.core.lock() {
            let s = format!("{:.3}", delta_secs);
            core.mpv.command(&["seek", &s, "relative", "exact"]);
        }
    }

    pub fn stop(&self) {
        if let Ok(mut core) = self.core.lock() {
            core.pixel_buf.fill(0);
            core.expected_path = None;
            core.file_ready = false;
            core.mpv.set_string("pause", "yes");
            core.mpv.command(&["stop"]);
            let _ = core.mpv.render_update();
        }
    }

    pub fn stop_and_release(&self, timeout: Duration) {
        self.stop();
        let deadline = Instant::now() + timeout;
        loop {
            let released = self
                .core
                .lock()
                .map(|core| {
                    core.mpv.property_flag("idle-active")
                        || core.mpv.property_string("path").is_none()
                })
                .unwrap_or(true);
            if released || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn poll_frame_bgra(
        &self,
        width: u32,
        height: u32,
        force_render: bool,
    ) -> Option<MpvPlaybackFrameUpdate> {
        let mut core = self.core.lock().ok()?;
        Some(core.poll_frame_bgra(width, height, force_render))
    }
}

/// Lazy, reusable in-process decoder. Its libmpv instance is created on demand
/// and destroyed immediately when `release()` is called.
pub struct MpvFrameDecoder {
    core: Mutex<Option<DecoderCore>>,
    disable_cache: bool,
    lavc_threads: u32,
}
impl Default for MpvFrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Paired decoder contexts keep the source and output loaded in their own
/// libmpv instances. Repeated delta samples never alternate files in one player.
pub struct MpvFramePairDecoder {
    source: MpvFrameDecoder,
    output: MpvFrameDecoder,
}

impl Default for MpvFramePairDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl MpvFramePairDecoder {
    pub fn new() -> Self {
        Self {
            source: MpvFrameDecoder::new(),
            output: MpvFrameDecoder::new(),
        }
    }

    pub fn available(&self) -> Result<(), String> {
        self.source.available()?;
        self.output.available()
    }

    pub fn decode_pair_at(
        &self,
        source_path: &Path,
        output_path: &Path,
        source_secs: f64,
        output_secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64, RgbaImage, f64), String> {
        self.decode_pair_mode(
            source_path,
            output_path,
            source_secs,
            output_secs,
            max_width,
            false,
        )
    }

    pub fn decode_pair_keep_open(
        &self,
        source_path: &Path,
        output_path: &Path,
        source_secs: f64,
        output_secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64, RgbaImage, f64), String> {
        self.decode_pair_mode(
            source_path,
            output_path,
            source_secs,
            output_secs,
            max_width,
            true,
        )
    }

    fn decode_pair_mode(
        &self,
        source_path: &Path,
        output_path: &Path,
        source_secs: f64,
        output_secs: f64,
        max_width: u32,
        keep_open: bool,
    ) -> Result<(RgbaImage, f64, RgbaImage, f64), String> {
        std::thread::scope(|scope| {
            let source = scope.spawn(|| {
                if keep_open {
                    self.source
                        .decode_frame_at_keep_open(source_path, source_secs, max_width)
                } else {
                    self.source
                        .decode_frame_at(source_path, source_secs, max_width)
                }
            });
            let output = if keep_open {
                self.output
                    .decode_frame_at_keep_open(output_path, output_secs, max_width)
            } else {
                self.output
                    .decode_frame_at(output_path, output_secs, max_width)
            };
            let source = source
                .join()
                .map_err(|_| "source libmpv decoder panicked".to_string())??;
            let output = output?;
            Ok((source.0, source.1, output.0, output.1))
        })
    }

    pub fn release(&self) {
        self.source.release();
        self.output.release();
    }
}

impl MpvFrameDecoder {
    pub fn new() -> Self {
        Self {
            core: Mutex::new(None),
            disable_cache: true,
            lavc_threads: 0,
        }
    }

    /// Pooled decoder configured for completed short Playground clips:
    /// enables libmpv's in-memory demuxer cache and bounds per-instance lavc threads
    /// so multiple decoder workers can run concurrently without thread oversubscription.
    pub fn new_playground_pooled(lavc_threads: u32) -> Self {
        Self {
            core: Mutex::new(None),
            disable_cache: false,
            lavc_threads,
        }
    }

    /// Decodes a single RGBA frame and stops playback immediately (used by one-shot callers).
    pub fn decode_frame_at(
        &self,
        path: &Path,
        secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        let mut guard = self.core.lock().map_err(|_| "mpv decoder lock poisoned")?;
        if guard.is_none() {
            *guard = Some(DecoderCore::open_with_options(
                self.disable_cache,
                self.lavc_threads,
            )?);
        }
        guard
            .as_mut()
            .ok_or("libmpv decoder unavailable")?
            .decode_internal(path, secs, max_width, false, false)
    }
    pub fn decode_frame_at_keep_open(
        &self,
        path: &Path,
        secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        let mut guard = self.core.lock().map_err(|_| "mpv decoder lock poisoned")?;
        if guard.is_none() {
            *guard = Some(DecoderCore::open_with_options(
                self.disable_cache,
                self.lavc_threads,
            )?);
        }
        guard
            .as_mut()
            .ok_or("libmpv decoder unavailable")?
            .decode_internal(path, secs, max_width, true, false)
    }
    /// Decodes a single BGRA frame (native GPUI `RenderImage` pixel order) while keeping the
    /// file loaded for fast subsequent seeks until `release()` is called.
    pub fn decode_frame_bgra_keep_open(
        &self,
        path: &Path,
        secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        let mut guard = self.core.lock().map_err(|_| "mpv decoder lock poisoned")?;
        if guard.is_none() {
            *guard = Some(DecoderCore::open_with_options(
                self.disable_cache,
                self.lavc_threads,
            )?);
        }
        guard
            .as_mut()
            .ok_or("libmpv decoder unavailable")?
            .decode_internal(path, secs, max_width, true, true)
    }
    /// Decodes a single BGRA frame and stops immediately (used for actively-growing live staging files).
    pub fn decode_frame_bgra_oneshot(
        &self,
        path: &Path,
        secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        let mut guard = self.core.lock().map_err(|_| "mpv decoder lock poisoned")?;
        if guard.is_none() {
            *guard = Some(DecoderCore::open_with_options(
                self.disable_cache,
                self.lavc_threads,
            )?);
        }
        guard
            .as_mut()
            .ok_or("libmpv decoder unavailable")?
            .decode_internal(path, secs, max_width, false, true)
    }
    pub fn set_paused(&self, paused: bool) {
        if let Ok(guard) = self.core.lock() {
            if let Some(core) = guard.as_ref() {
                core.set_paused(paused);
            }
        }
    }
    pub fn seek_exact(&self, secs: f64) {
        if let Ok(mut guard) = self.core.lock() {
            if let Some(core) = guard.as_mut() {
                core.seek_exact(secs);
            }
        }
    }
    pub fn poll_playback_frame_bgra(
        &self,
        max_width: u32,
        force_render: bool,
    ) -> Result<MpvPlaybackPoll, String> {
        let mut guard = self.core.lock().map_err(|_| "mpv decoder lock poisoned")?;
        let core = guard.as_mut().ok_or("libmpv decoder is not open")?;
        core.poll_playback_frame_bgra(max_width, force_render)
    }
    pub fn available(&self) -> Result<(), String> {
        let mut guard = self.core.lock().map_err(|_| "mpv decoder lock poisoned")?;
        if guard.is_none() {
            *guard = Some(DecoderCore::open_with_options(
                self.disable_cache,
                self.lavc_threads,
            )?);
        }
        Ok(())
    }
    pub fn release(&self) {
        if let Ok(mut guard) = self.core.lock() {
            *guard = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_and_playback_engine_use_independent_handles_when_libmpv_available() {
        let decoder = MpvFrameDecoder::new();
        if decoder.available().is_err() {
            return;
        }
        let (engine, lib_path) = MpvPlaybackEngine::open().expect("open playback engine");
        assert!(!lib_path.is_empty());
        assert!(!engine.is_loaded_path("/nonexistent/test.mp4"));
        let poll = engine
            .poll_frame_bgra(320, 180, false)
            .expect("poll idle playback engine");
        assert!(!poll.path_ready);
        assert!(poll.frame_bgra.is_none());
        engine.stop();
        decoder.release();
    }
}
