use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// libmpv C API constants (ABI v2, mpv/client.h & mpv/render.h)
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
struct MpvRenderParam {
    param_type: c_int,
    data: *mut c_void,
}

#[derive(Debug, Clone)]
pub struct MpvStatus {
    pub available: bool,
    pub library_path: Option<String>,
    pub install_hint: String,
}

#[derive(Debug, Clone)]
pub struct MpvFrameUpdate {
    pub frame: Option<Arc<RenderImage>>,
    pub time_pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub muted: bool,
    pub eof: bool,
    /// True only once libmpv has finished switching to the requested `load_file` path
    /// and configured its video output, preventing stale frames from a previous video.
    pub path_ready: bool,
}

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
            {
                paths.push(dir.join("../Frameworks/libmpv.2.dylib"));
                paths.push(dir.join("../Frameworks/libmpv.dylib"));
                paths.push(dir.join("libmpv.2.dylib"));
            }
            #[cfg(target_os = "windows")]
            {
                paths.push(dir.join("libmpv-2.dll"));
                paths.push(dir.join("mpv-2.dll"));
            }
            #[cfg(all(unix, not(target_os = "macos")))]
            {
                paths.push(dir.join("libmpv.so.2"));
                paths.push(dir.join("../lib/libmpv.so.2"));
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let manifest_vendor = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/libmpv");
        paths.push(manifest_vendor.join("libmpv.2.dylib"));
        paths.push(manifest_vendor.join("libmpv.dylib"));
        paths.push(PathBuf::from("/opt/homebrew/lib/libmpv.2.dylib"));
        paths.push(PathBuf::from("/opt/homebrew/lib/libmpv.dylib"));
        paths.push(PathBuf::from("/usr/local/lib/libmpv.2.dylib"));
        paths.push(PathBuf::from("/usr/local/lib/libmpv.dylib"));
        paths.push(PathBuf::from(
            "/Applications/IINA.app/Contents/Frameworks/libmpv.2.dylib",
        ));
        paths.push(PathBuf::from(
            "/Applications/IINA.app/Contents/Frameworks/libmpv.dylib",
        ));
        paths.push(PathBuf::from(
            "/Applications/mpv.app/Contents/MacOS/lib/libmpv.2.dylib",
        ));
        paths.push(PathBuf::from("libmpv.2.dylib"));
        paths.push(PathBuf::from("libmpv.dylib"));
    }
    #[cfg(target_os = "windows")]
    {
        paths.push(PathBuf::from("libmpv-2.dll"));
        paths.push(PathBuf::from("mpv-2.dll"));
        paths.push(PathBuf::from("mpv-1.dll"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        paths.push(PathBuf::from("libmpv.so.2"));
        paths.push(PathBuf::from("libmpv.so"));
    }
    paths
}

fn libmpv_install_hint() -> String {
    if cfg!(target_os = "macos") {
        "Install with: brew install mpv".to_string()
    } else if cfg!(target_os = "windows") {
        "Place libmpv-2.dll next to media-shack-gpui.exe or set LIBMPV_PATH".to_string()
    } else {
        "Install libmpv (e.g. apt install libmpv2)".to_string()
    }
}

type FnMpvCreate = unsafe extern "C" fn() -> *mut c_void;
type FnMpvInitialize = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnMpvTerminateDestroy = unsafe extern "C" fn(*mut c_void);
type FnMpvSetOptionString =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnMpvSetPropertyString =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnMpvGetProperty =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type FnMpvFree = unsafe extern "C" fn(*mut c_void);
type FnMpvCommand = unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int;
type FnMpvRenderContextCreate =
    unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut MpvRenderParam) -> c_int;
type FnMpvRenderContextRender = unsafe extern "C" fn(*mut c_void, *mut MpvRenderParam) -> c_int;
type FnMpvRenderContextUpdate = unsafe extern "C" fn(*mut c_void) -> u64;
type FnMpvRenderContextFree = unsafe extern "C" fn(*mut c_void);

struct MpvCore {
    _lib: Library,
    handle: *mut c_void,
    render_ctx: *mut c_void,
    fn_terminate: FnMpvTerminateDestroy,
    fn_set_prop_str: FnMpvSetPropertyString,
    fn_get_prop: FnMpvGetProperty,
    fn_free: FnMpvFree,
    fn_command: FnMpvCommand,
    fn_render_render: FnMpvRenderContextRender,
    fn_render_update: FnMpvRenderContextUpdate,
    fn_render_free: FnMpvRenderContextFree,
    pixel_buf: Vec<u8>,
    last_w: u32,
    last_h: u32,
    expected_path: Option<String>,
    file_ready: bool,
}

unsafe impl Send for MpvCore {}

impl Drop for MpvCore {
    fn drop(&mut self) {
        unsafe {
            if !self.render_ctx.is_null() {
                (self.fn_render_free)(self.render_ctx);
                self.render_ctx = std::ptr::null_mut();
            }
            if !self.handle.is_null() {
                (self.fn_terminate)(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

impl MpvCore {
    fn open_with_path() -> Result<(Self, String), (Option<String>, String)> {
        Self::open_with_options(false, false)
    }

    fn open_with_options(
        no_audio: bool,
        disable_cache: bool,
    ) -> Result<(Self, String), (Option<String>, String)> {
        let mut last_err = String::from("libmpv not found");
        let mut loaded: Option<(Library, String)> = None;
        for path in candidate_libmpv_paths() {
            if path.is_absolute() && !path.exists() {
                continue;
            }
            match unsafe { Library::new(&path) } {
                Ok(lib) => {
                    loaded = Some((lib, path.to_string_lossy().to_string()));
                    break;
                }
                Err(e) => {
                    last_err = format!("{}: {e}", path.display());
                }
            }
        }
        let (lib, lib_path) = loaded.ok_or((None, last_err))?;
        let found_path = Some(lib_path.clone());

        unsafe {
            let fn_create: FnMpvCreate = *lib
                .get::<FnMpvCreate>(b"mpv_create\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_create: {e}")))?;
            let fn_init: FnMpvInitialize = *lib
                .get::<FnMpvInitialize>(b"mpv_initialize\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_initialize: {e}")))?;
            let fn_terminate: FnMpvTerminateDestroy = *lib
                .get::<FnMpvTerminateDestroy>(b"mpv_terminate_destroy\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_terminate_destroy: {e}")))?;
            let fn_set_opt: FnMpvSetOptionString = *lib
                .get::<FnMpvSetOptionString>(b"mpv_set_option_string\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_set_option_string: {e}")))?;
            let fn_set_prop_str: FnMpvSetPropertyString = *lib
                .get::<FnMpvSetPropertyString>(b"mpv_set_property_string\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_set_property_string: {e}")))?;
            let fn_get_prop: FnMpvGetProperty = *lib
                .get::<FnMpvGetProperty>(b"mpv_get_property\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_get_property: {e}")))?;
            let fn_free: FnMpvFree = *lib
                .get::<FnMpvFree>(b"mpv_free\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_free: {e}")))?;
            let fn_command: FnMpvCommand = *lib
                .get::<FnMpvCommand>(b"mpv_command\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_command: {e}")))?;
            let fn_render_create: FnMpvRenderContextCreate = *lib
                .get::<FnMpvRenderContextCreate>(b"mpv_render_context_create\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_render_context_create: {e}")))?;
            let fn_render_render: FnMpvRenderContextRender = *lib
                .get::<FnMpvRenderContextRender>(b"mpv_render_context_render\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_render_context_render: {e}")))?;
            let fn_render_update: FnMpvRenderContextUpdate = *lib
                .get::<FnMpvRenderContextUpdate>(b"mpv_render_context_update\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_render_context_update: {e}")))?;
            let fn_render_free: FnMpvRenderContextFree = *lib
                .get::<FnMpvRenderContextFree>(b"mpv_render_context_free\0")
                .map_err(|e| (found_path.clone(), format!("libmpv missing mpv_render_context_free: {e}")))?;

            let handle = fn_create();
            if handle.is_null() {
                return Err((found_path, "mpv_create() returned null".to_string()));
            }

            let set_opt = |k: &str, v: &str| {
                if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
                    fn_set_opt(handle, ck.as_ptr(), cv.as_ptr());
                }
            };
            set_opt("vo", "libmpv");
            set_opt("hwdec", "auto-copy");
            set_opt("keep-open", "yes");
            set_opt("osc", "no");
            set_opt("osd-level", "0");
            set_opt("input-default-bindings", "no");
            set_opt("input-vo-keyboard", "no");
            set_opt("audio-display", "no");
            set_opt("pause", "yes");
            if no_audio {
                set_opt("ao", "null");
                set_opt("mute", "yes");
                set_opt("aid", "no");
                set_opt("sid", "no");
            }
            if disable_cache {
                set_opt("cache", "no");
                set_opt("demuxer-readahead-secs", "0");
                set_opt("hr-seek", "yes");
            }

            let rc = fn_init(handle);
            if rc < 0 {
                fn_terminate(handle);
                return Err((found_path, format!("mpv_initialize failed (code {rc})")));
            }

            let api_type = CString::new("sw").unwrap();
            let mut params = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_API_TYPE,
                    data: api_type.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            let mut render_ctx: *mut c_void = std::ptr::null_mut();
            let rrc = fn_render_create(&mut render_ctx, handle, params.as_mut_ptr());
            if rrc < 0 || render_ctx.is_null() {
                fn_terminate(handle);
                return Err((
                    found_path,
                    format!("mpv_render_context_create(sw) failed (code {rrc})"),
                ));
            }

            Ok((
                Self {
                    _lib: lib,
                    handle,
                    render_ctx,
                    fn_terminate,
                    fn_set_prop_str,
                    fn_get_prop,
                    fn_free,
                    fn_command,
                    fn_render_render,
                    fn_render_update,
                    fn_render_free,
                    pixel_buf: Vec::new(),
                    last_w: 0,
                    last_h: 0,
                    expected_path: None,
                    file_ready: false,
                },
                lib_path,
            ))
        }
    }

    fn set_prop_str(&self, name: &str, value: &str) {
        if let (Ok(cn), Ok(cv)) = (CString::new(name), CString::new(value)) {
            unsafe {
                (self.fn_set_prop_str)(self.handle, cn.as_ptr(), cv.as_ptr());
            }
        }
    }

    fn get_double(&self, name: &str) -> Option<f64> {
        let cn = CString::new(name).ok()?;
        let mut val: f64 = 0.0;
        let rc = unsafe {
            (self.fn_get_prop)(
                self.handle,
                cn.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut val as *mut f64).cast::<c_void>(),
            )
        };
        if rc >= 0 {
            Some(val)
        } else {
            None
        }
    }

    fn get_flag(&self, name: &str) -> bool {
        let Ok(cn) = CString::new(name) else {
            return false;
        };
        let mut val: c_int = 0;
        let rc = unsafe {
            (self.fn_get_prop)(
                self.handle,
                cn.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut val as *mut c_int).cast::<c_void>(),
            )
        };
        rc >= 0 && val != 0
    }

    fn get_string(&self, name: &str) -> Option<String> {
        let cn = CString::new(name).ok()?;
        let mut ptr: *mut c_char = std::ptr::null_mut();
        let rc = unsafe {
            (self.fn_get_prop)(
                self.handle,
                cn.as_ptr(),
                MPV_FORMAT_STRING,
                (&mut ptr as *mut *mut c_char).cast::<c_void>(),
            )
        };
        if rc < 0 || ptr.is_null() {
            return None;
        }
        let s = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        unsafe { (self.fn_free)(ptr.cast::<c_void>()) };
        Some(s)
    }

    fn run_command(&self, args: &[&str]) {
        let c_args: Vec<CString> = args
            .iter()
            .filter_map(|s| CString::new(*s).ok())
            .collect();
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe {
            (self.fn_command)(self.handle, ptrs.as_ptr());
        }
    }

    fn poll_frame(&mut self, width: u32, height: u32, force_render: bool) -> MpvFrameUpdate {
        let w = width.clamp(160, 1280);
        let h = height.clamp(90, 720);
        let flags = unsafe { (self.fn_render_update)(self.render_ctx) };

        // Verify libmpv has actually finished switching to `expected_path` and configured its VO
        // so we never render a buffered frame from the previous video during a rapid track switch.
        let current_path = self.get_string("path");
        let idle_active = self.get_flag("idle-active");
        let vo_configured = self.get_flag("vo-configured");
        let time_pos_opt = self.get_double("time-pos");
        let path_matches = match self.expected_path.as_deref() {
            Some(expected) => current_path.as_deref() == Some(expected),
            None => current_path.is_some(),
        };
        let path_ready = path_matches && !idle_active && vo_configured && time_pos_opt.is_some();
        if !path_ready {
            return MpvFrameUpdate {
                frame: None,
                time_pos: 0.0,
                duration: 0.0,
                paused: self.get_flag("pause"),
                muted: self.get_flag("mute"),
                eof: false,
                path_ready: false,
            };
        }

        let just_became_ready = !self.file_ready;
        self.file_ready = true;
        let should_render = force_render || just_became_ready || (flags & MPV_RENDER_UPDATE_FRAME) != 0;

        let frame = if should_render {
            let stride = (w as usize) * 4;
            let needed = stride * (h as usize);
            if self.pixel_buf.len() != needed || self.last_w != w || self.last_h != h {
                self.pixel_buf.resize(needed, 0);
                self.last_w = w;
                self.last_h = h;
            } else {
                self.pixel_buf.fill(0);
            }
            let mut size = [w as c_int, h as c_int];
            let format = CString::new("bgra").unwrap();
            let mut stride_val = stride;
            let mut params = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_SIZE,
                    data: size.as_mut_ptr().cast::<c_void>(),
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_FORMAT,
                    data: format.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_STRIDE,
                    data: (&mut stride_val as *mut usize).cast::<c_void>(),
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_POINTER,
                    data: self.pixel_buf.as_mut_ptr().cast::<c_void>(),
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            let rc = unsafe { (self.fn_render_render)(self.render_ctx, params.as_mut_ptr()) };
            if rc >= 0 && self.pixel_buf.iter().any(|&b| b != 0) {
                RgbaImage::from_raw(w, h, self.pixel_buf.clone()).map(|img_buf| {
                    Arc::new(RenderImage::new(vec![Frame::new(img_buf)]))
                })
            } else {
                None
            }
        } else {
            None
        };

        MpvFrameUpdate {
            frame,
            time_pos: time_pos_opt.unwrap_or(0.0).max(0.0),
            duration: self.get_double("duration").unwrap_or(0.0).max(0.0),
            paused: self.get_flag("pause"),
            muted: self.get_flag("mute"),
            eof: self.get_flag("eof-reached"),
            path_ready: true,
        }
    }

    fn decode_frame_at_time(
        &mut self,
        path: &Path,
        seek_secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        if !path.is_file() {
            return Err(format!("Media file not found: {}", path.display()));
        }
        let path_str = path.to_string_lossy().to_string();
        let seek_clamped = seek_secs.max(0.0);
        if seek_clamped > 0.05 {
            self.set_prop_str("start", &format!("+{seek_clamped:.3}"));
        } else {
            self.set_prop_str("start", "none");
        }
        self.set_prop_str("pause", "yes");
        self.expected_path = Some(path_str.clone());
        self.file_ready = false;
        self.run_command(&["loadfile", &path_str, "replace"]);
        let _ = unsafe { (self.fn_render_update)(self.render_ctx) };

        let deadline = Instant::now() + Duration::from_millis(2000);
        let mut ready_to_render = false;
        while Instant::now() < deadline {
            let flags = unsafe { (self.fn_render_update)(self.render_ctx) };
            let current_path = self.get_string("path");
            let idle_active = self.get_flag("idle-active");
            let vo_configured = self.get_flag("vo-configured");
            let time_pos_opt = self.get_double("time-pos");
            let eof = self.get_flag("eof-reached");

            let path_matches = current_path.as_deref() == Some(path_str.as_str());
            if path_matches && !idle_active && vo_configured && time_pos_opt.is_some() {
                if (flags & MPV_RENDER_UPDATE_FRAME) != 0 || ready_to_render {
                    ready_to_render = true;
                    break;
                }
                // Give mpv one brief beat after VO configuration to decode the initial frame.
                ready_to_render = true;
            } else if path_matches && eof && !vo_configured {
                break;
            }
            std::thread::sleep(Duration::from_millis(8));
        }

        let res = if !ready_to_render {
            Err("Waiting for first decodable frame in libmpv".to_string())
        } else {
            let matched_ts = self.get_double("time-pos").unwrap_or(seek_clamped).max(0.0);
            let src_w = self
                .get_double("video-params/w")
                .or_else(|| self.get_double("dwidth"))
                .unwrap_or(640.0)
                .max(2.0);
            let src_h = self
                .get_double("video-params/h")
                .or_else(|| self.get_double("dheight"))
                .unwrap_or(360.0)
                .max(2.0);
            let max_w = max_width.clamp(160, 1920) as f64;
            let scale = if src_w > max_w { max_w / src_w } else { 1.0 };
            let mut w = ((src_w * scale).round() as u32).max(2);
            let mut h = ((src_h * scale).round() as u32).max(2);
            w &= !1;
            h &= !1;
            w = w.max(2);
            h = h.max(2);

            let stride = (w as usize) * 4;
            let needed = stride * (h as usize);
            if self.pixel_buf.len() != needed {
                self.pixel_buf.resize(needed, 0);
            } else {
                self.pixel_buf.fill(0);
            }
            let mut size = [w as c_int, h as c_int];
            let format = CString::new("bgra").unwrap();
            let mut stride_val = stride;
            let mut params = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_SIZE,
                    data: size.as_mut_ptr().cast::<c_void>(),
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_FORMAT,
                    data: format.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_STRIDE,
                    data: (&mut stride_val as *mut usize).cast::<c_void>(),
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_SW_POINTER,
                    data: self.pixel_buf.as_mut_ptr().cast::<c_void>(),
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            let rc = unsafe { (self.fn_render_render)(self.render_ctx, params.as_mut_ptr()) };
            if rc >= 0 && self.pixel_buf.iter().any(|&b| b != 0) {
                RgbaImage::from_raw(w, h, self.pixel_buf.clone())
                    .map(|img| (img, matched_ts))
                    .ok_or_else(|| "Failed building decoded BGRA frame buffer".to_string())
            } else {
                Err("libmpv returned empty frame buffer".to_string())
            }
        };

        // Immediately release file handle (important for active .mkv.ffq-part staging files on Windows).
        self.set_prop_str("start", "none");
        self.expected_path = None;
        self.file_ready = false;
        self.run_command(&["stop"]);
        let _ = unsafe { (self.fn_render_update)(self.render_ctx) };
        res
    }
}

#[derive(Clone)]
pub struct MpvPlayer {
    core: Arc<Mutex<MpvCore>>,
}

impl MpvStatus {
    pub fn pending() -> Self {
        Self {
            available: false,
            library_path: None,
            install_hint: libmpv_install_hint(),
        }
    }
}

impl MpvPlayer {
    /// Loads `libmpv` at most once and returns both the detected status and an
    /// initialized player instance when available.
    pub fn init_with_status() -> (MpvStatus, Option<Self>) {
        let install_hint = libmpv_install_hint();
        match MpvCore::open_with_path() {
            Ok((core, path)) => (
                MpvStatus {
                    available: true,
                    library_path: Some(path),
                    install_hint,
                },
                Some(Self {
                    core: Arc::new(Mutex::new(core)),
                }),
            ),
            Err((found_path, _err)) => (
                MpvStatus {
                    available: found_path.is_some(),
                    library_path: found_path,
                    install_hint,
                },
                None,
            ),
        }
    }

    pub fn load_file(&self, path: &str, autoplay: bool) {
        if let Ok(mut core) = self.core.lock() {
            core.pixel_buf.fill(0);
            core.expected_path = Some(path.to_string());
            core.file_ready = false;
            core.set_prop_str("pause", if autoplay { "no" } else { "yes" });
            core.run_command(&["loadfile", path, "replace"]);
            // Flush any pending render-update flag left over from the previous file.
            let _ = unsafe { (core.fn_render_update)(core.render_ctx) };
        }
    }

    pub fn is_loaded_path(&self, path: &str) -> bool {
        let Ok(core) = self.core.lock() else {
            return false;
        };
        core.expected_path.as_deref() == Some(path)
            && core.get_string("path").as_deref() == Some(path)
            && !core.get_flag("idle-active")
    }

    pub fn set_paused(&self, paused: bool) {
        if let Ok(core) = self.core.lock() {
            core.set_prop_str("pause", if paused { "yes" } else { "no" });
        }
    }

    pub fn set_muted(&self, muted: bool) {
        if let Ok(core) = self.core.lock() {
            core.set_prop_str("mute", if muted { "yes" } else { "no" });
        }
    }

    pub fn seek_absolute(&self, secs: f64) {
        if let Ok(core) = self.core.lock() {
            let s = format!("{:.3}", secs.max(0.0));
            core.run_command(&["seek", &s, "absolute", "exact"]);
        }
    }

    pub fn seek_relative(&self, delta_secs: f64) {
        if let Ok(core) = self.core.lock() {
            let s = format!("{:.3}", delta_secs);
            core.run_command(&["seek", &s, "relative", "exact"]);
        }
    }

    pub fn stop(&self) {
        if let Ok(mut core) = self.core.lock() {
            core.pixel_buf.fill(0);
            core.expected_path = None;
            core.file_ready = false;
            core.set_prop_str("pause", "yes");
            core.run_command(&["stop"]);
            let _ = unsafe { (core.fn_render_update)(core.render_ctx) };
        }
    }

    pub fn stop_and_release(&self, timeout: std::time::Duration) {
        self.stop();
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let released = self
                .core
                .lock()
                .map(|core| core.get_flag("idle-active") || core.get_string("path").is_none())
                .unwrap_or(true);
            if released || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    pub fn poll_frame(&self, width: u32, height: u32, force_render: bool) -> Option<MpvFrameUpdate> {
        let mut core = self.core.lock().ok()?;
        Some(core.poll_frame(width, height, force_render))
    }
}

/// Lazy, in-process `libmpv` single-frame grabber used by GPUI live/comparison previews
/// without spawning short-lived `ffmpeg.exe` child processes.
pub struct MpvFrameGrabber {
    core: Mutex<Option<MpvCore>>,
}

impl Default for MpvFrameGrabber {
    fn default() -> Self {
        Self::new()
    }
}

impl MpvFrameGrabber {
    pub fn new() -> Self {
        Self {
            core: Mutex::new(None),
        }
    }

    pub fn ensure_ready(&self) -> Result<(), String> {
        let mut guard = self.core.lock().map_err(|_| "Grabber lock poisoned".to_string())?;
        if guard.is_none() {
            let (core, _) = MpvCore::open_with_options(true, true).map_err(|(_, e)| e)?;
            *guard = Some(core);
        }
        Ok(())
    }

    pub fn decode_frame_at(
        &self,
        path: &Path,
        seek_secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        let mut guard = self.core.lock().map_err(|_| "Grabber lock poisoned".to_string())?;
        if guard.is_none() {
            let (core, _) = MpvCore::open_with_options(true, true).map_err(|(_, e)| e)?;
            *guard = Some(core);
        }
        guard
            .as_mut()
            .ok_or_else(|| "libmpv grabber unavailable".to_string())?
            .decode_frame_at_time(path, seek_secs, max_width)
    }

    pub fn release(&self) {
        if let Ok(mut guard) = self.core.lock() {
            *guard = None;
        }
    }
}

pub fn render_image_from_bgra(img: RgbaImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![Frame::new(img)]))
}

/// Compute amplified pixel-difference visualization + MAE% + PSNR dB directly from
/// two in-memory BGRA frames (zero JPEG encode/decode round-trip).
pub fn compute_frame_delta_bgra(
    orig_bgra: &RgbaImage,
    enc_bgra: &RgbaImage,
    gain: f64,
) -> (Arc<RenderImage>, f64, f64) {
    use image::{imageops::FilterType, Rgba};
    let (w, h) = enc_bgra.dimensions();
    let resized_orig;
    let orig_ref = if orig_bgra.dimensions() != (w, h) {
        resized_orig = image::imageops::resize(orig_bgra, w, h, FilterType::Triangle);
        &resized_orig
    } else {
        orig_bgra
    };

    let gain_clamped = gain.clamp(1.0, 32.0);
    let mut delta_img = RgbaImage::new(w, h);
    let mut abs_sum: u64 = 0;
    let mut sq_sum: u64 = 0;
    let total_channels = (w as u64) * (h as u64) * 3;

    for (x, y, ep) in enc_bgra.enumerate_pixels() {
        let op = orig_ref.get_pixel(x, y);
        let d0 = (op[0] as i32 - ep[0] as i32).unsigned_abs();
        let d1 = (op[1] as i32 - ep[1] as i32).unsigned_abs();
        let d2 = (op[2] as i32 - ep[2] as i32).unsigned_abs();
        abs_sum += (d0 + d1 + d2) as u64;
        sq_sum += (d0 * d0 + d1 * d1 + d2 * d2) as u64;

        let s0 = ((d0 as f64) * gain_clamped).min(255.0) as u8;
        let s1 = ((d1 as f64) * gain_clamped).min(255.0) as u8;
        let s2 = ((d2 as f64) * gain_clamped).min(255.0) as u8;
        delta_img.put_pixel(x, y, Rgba([s0, s1, s2, 255]));
    }

    let mae_pct = if total_channels > 0 {
        (abs_sum as f64 / total_channels as f64) / 255.0 * 100.0
    } else {
        0.0
    };
    let mse = if total_channels > 0 {
        sq_sum as f64 / total_channels as f64
    } else {
        0.0
    };
    let psnr_db = if mse > 1e-9 {
        20.0 * (255.0f64 / mse.sqrt()).log10()
    } else {
        99.9
    };

    (render_image_from_bgra(delta_img), mae_pct, psnr_db)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn compute_frame_delta_bgra_reports_exact_metrics_for_identical_and_different_frames() {
        let a = RgbaImage::from_pixel(4, 4, Rgba([20, 40, 60, 255]));
        let (_img_same, mae_same, psnr_same) = compute_frame_delta_bgra(&a, &a, 4.0);
        assert_eq!(mae_same, 0.0);
        assert_eq!(psnr_same, 99.9);

        let b = RgbaImage::from_pixel(4, 4, Rgba([30, 50, 70, 255]));
        let (_img_diff, mae_diff, psnr_diff) = compute_frame_delta_bgra(&a, &b, 4.0);
        assert!((mae_diff - (10.0 / 255.0 * 100.0)).abs() < 1e-6);
        assert!((psnr_diff - (20.0 * (255.0_f64 / 10.0).log10())).abs() < 1e-4);
    }
}
