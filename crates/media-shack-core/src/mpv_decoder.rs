//! Reusable in-process libmpv frame decoder for comparison previews.
//! One mpv instance is retained and reused across source/output seeks; no
//! ffmpeg child process is started for each frame.
use image::RgbaImage;
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const FORMAT_FLAG: c_int = 3;
const FORMAT_DOUBLE: c_int = 5;
const PARAM_INVALID: c_int = 0;
const PARAM_API_TYPE: c_int = 1;
const PARAM_SW_SIZE: c_int = 17;
const PARAM_SW_FORMAT: c_int = 18;
const PARAM_SW_STRIDE: c_int = 19;
const PARAM_SW_POINTER: c_int = 20;

#[repr(C)]
struct RenderParam {
    param_type: c_int,
    data: *mut c_void,
}

type Create = unsafe extern "C" fn() -> *mut c_void;
type Initialize = unsafe extern "C" fn(*mut c_void) -> c_int;
type Terminate = unsafe extern "C" fn(*mut c_void);
type SetOption = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type SetProperty = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type GetProperty = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type Free = unsafe extern "C" fn(*mut c_void);
type Command = unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int;
type RenderCreate = unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut RenderParam) -> c_int;
type Render = unsafe extern "C" fn(*mut c_void, *mut RenderParam) -> c_int;
type RenderUpdate = unsafe extern "C" fn(*mut c_void) -> u64;
type RenderFree = unsafe extern "C" fn(*mut c_void);

struct DecoderCore {
    _lib: Library,
    handle: *mut c_void,
    render: *mut c_void,
    terminate: Terminate,
    set_property: SetProperty,
    get_property: GetProperty,
    free: Free,
    command: Command,
    render_frame: Render,
    render_update: RenderUpdate,
    render_free: RenderFree,
    pixels: Vec<u8>,
}
unsafe impl Send for DecoderCore {}

impl Drop for DecoderCore {
    fn drop(&mut self) {
        unsafe {
            if !self.render.is_null() {
                (self.render_free)(self.render);
            }
            if !self.handle.is_null() {
                (self.terminate)(self.handle);
            }
        }
    }
}

impl DecoderCore {
    fn library_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if let Ok(p) = std::env::var("LIBMPV_PATH") {
            if !p.trim().is_empty() {
                paths.push(PathBuf::from(p));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                #[cfg(target_os = "macos")]
                paths.extend([
                    dir.join("../Frameworks/libmpv.2.dylib"),
                    dir.join("libmpv.2.dylib"),
                ]);
                #[cfg(target_os = "windows")]
                paths.extend([dir.join("libmpv-2.dll"), dir.join("mpv-2.dll")]);
                #[cfg(all(unix, not(target_os = "macos")))]
                paths.extend([dir.join("../lib/libmpv.so.2"), dir.join("libmpv.so.2")]);
            }
        }
        #[cfg(target_os = "macos")]
        paths.extend([
            PathBuf::from("/opt/homebrew/lib/libmpv.2.dylib"),
            PathBuf::from("/opt/homebrew/lib/libmpv.dylib"),
            PathBuf::from("/usr/local/lib/libmpv.2.dylib"),
            PathBuf::from("/Applications/IINA.app/Contents/Frameworks/libmpv.2.dylib"),
            PathBuf::from("/Applications/IINA.app/Contents/Frameworks/libmpv.dylib"),
            PathBuf::from("/Applications/mpv.app/Contents/MacOS/lib/libmpv.2.dylib"),
            PathBuf::from("libmpv.2.dylib"),
            PathBuf::from("libmpv.dylib"),
        ]);
        #[cfg(target_os = "windows")]
        paths.extend([PathBuf::from("libmpv-2.dll"), PathBuf::from("mpv-2.dll")]);
        #[cfg(all(unix, not(target_os = "macos")))]
        paths.extend([PathBuf::from("libmpv.so.2"), PathBuf::from("libmpv.so")]);
        paths
    }

    fn open() -> Result<Self, String> {
        let mut last = String::from("libmpv was not found");
        let mut loaded = None;
        for path in Self::library_paths() {
            if path.is_absolute() && !path.exists() {
                continue;
            }
            match unsafe { Library::new(&path) } {
                Ok(lib) => {
                    loaded = Some(lib);
                    break;
                }
                Err(e) => last = format!("{}: {e}", path.display()),
            }
        }
        let lib = loaded.ok_or(last)?;
        unsafe {
            let create: Create = *lib.get(b"mpv_create\0").map_err(|e| e.to_string())?;
            let init: Initialize = *lib.get(b"mpv_initialize\0").map_err(|e| e.to_string())?;
            let terminate: Terminate = *lib
                .get(b"mpv_terminate_destroy\0")
                .map_err(|e| e.to_string())?;
            let set_option: SetOption = *lib
                .get(b"mpv_set_option_string\0")
                .map_err(|e| e.to_string())?;
            let set_property: SetProperty = *lib
                .get(b"mpv_set_property_string\0")
                .map_err(|e| e.to_string())?;
            let get_property: GetProperty =
                *lib.get(b"mpv_get_property\0").map_err(|e| e.to_string())?;
            let free: Free = *lib.get(b"mpv_free\0").map_err(|e| e.to_string())?;
            let command: Command = *lib.get(b"mpv_command\0").map_err(|e| e.to_string())?;
            let render_create: RenderCreate = *lib
                .get(b"mpv_render_context_create\0")
                .map_err(|e| e.to_string())?;
            let render_frame: Render = *lib
                .get(b"mpv_render_context_render\0")
                .map_err(|e| e.to_string())?;
            let render_update: RenderUpdate = *lib
                .get(b"mpv_render_context_update\0")
                .map_err(|e| e.to_string())?;
            let render_free: RenderFree = *lib
                .get(b"mpv_render_context_free\0")
                .map_err(|e| e.to_string())?;
            let handle = create();
            if handle.is_null() {
                return Err("mpv_create returned null".into());
            }
            for (key, val) in [
                ("vo", "libmpv"),
                ("hwdec", "auto-copy"),
                ("keep-open", "yes"),
                ("pause", "yes"),
                ("ao", "null"),
                ("mute", "yes"),
                ("aid", "no"),
                ("sid", "no"),
                ("cache", "no"),
                ("demuxer-readahead-secs", "0"),
                ("hr-seek", "yes"),
            ] {
                if let (Ok(k), Ok(v)) = (CString::new(key), CString::new(val)) {
                    set_option(handle, k.as_ptr(), v.as_ptr());
                }
            }
            let rc = init(handle);
            if rc < 0 {
                terminate(handle);
                return Err(format!("mpv_initialize failed ({rc})"));
            }
            let api = CString::new("sw").unwrap();
            let mut params = [
                RenderParam {
                    param_type: PARAM_API_TYPE,
                    data: api.as_ptr() as *mut c_void,
                },
                RenderParam {
                    param_type: PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            let mut render = std::ptr::null_mut();
            let rc = render_create(&mut render, handle, params.as_mut_ptr());
            if rc < 0 || render.is_null() {
                terminate(handle);
                return Err(format!("mpv software render init failed ({rc})"));
            }
            Ok(Self {
                _lib: lib,
                handle,
                render,
                terminate,
                set_property,
                get_property,
                free,
                command,
                render_frame,
                render_update,
                render_free,
                pixels: Vec::new(),
            })
        }
    }

    fn property_string(&self, key: &str) -> Option<String> {
        let name = CString::new(key).ok()?;
        let mut ptr: *mut c_char = std::ptr::null_mut();
        let rc = unsafe {
            (self.get_property)(
                self.handle,
                name.as_ptr(),
                1,
                (&mut ptr as *mut *mut c_char).cast(),
            )
        };
        if rc < 0 || ptr.is_null() {
            return None;
        }
        let value = unsafe { std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned() };
        unsafe { (self.free)(ptr.cast()) };
        Some(value)
    }
    fn property_double(&self, key: &str) -> Option<f64> {
        let name = CString::new(key).ok()?;
        let mut value = 0.0f64;
        let rc = unsafe {
            (self.get_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_DOUBLE,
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
            (self.get_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_FLAG,
                (&mut value as *mut c_int).cast(),
            ) >= 0
                && value != 0
        }
    }
    fn set_string(&self, key: &str, value: &str) {
        if let (Ok(k), Ok(v)) = (CString::new(key), CString::new(value)) {
            unsafe {
                (self.set_property)(self.handle, k.as_ptr(), v.as_ptr());
            }
        }
    }
    fn command(&self, args: &[&str]) {
        let strings: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
        let mut ptrs: Vec<*const c_char> = strings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe {
            (self.command)(self.handle, ptrs.as_ptr());
        }
    }

    fn decode(
        &mut self,
        path: &Path,
        seek_secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        if !path.is_file() {
            return Err(format!("Media file not found: {}", path.display()));
        }
        let path_str = path.to_string_lossy().into_owned();
        let start_value = if seek_secs > 0.05 {
            format!("+{:.3}", seek_secs)
        } else {
            "none".to_string()
        };
        self.set_string("start", &start_value);
        self.set_string("pause", "yes");
        self.command(&["loadfile", &path_str, "replace"]);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut ready = false;
        let mut opened = false;
        while Instant::now() < deadline {
            let flags = unsafe { (self.render_update)(self.render) };
            let matches = self.property_string("path").as_deref() == Some(path_str.as_str());
            if matches
                && !self.property_flag("idle-active")
                && self.property_flag("vo-configured")
                && self.property_double("time-pos").is_some()
            {
                opened = true;
                if flags & 1 != 0 || ready {
                    break;
                }
                ready = true;
            }
            if matches && self.property_flag("eof-reached") && !self.property_flag("vo-configured")
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        if !opened {
            self.command(&["stop"]);
            return Err("libmpv did not configure a decodable video frame".into());
        }
        let matched = self
            .property_double("time-pos")
            .unwrap_or(seek_secs)
            .max(0.0);
        let src_w = self
            .property_double("video-params/w")
            .unwrap_or(640.0)
            .max(2.0);
        let src_h = self
            .property_double("video-params/h")
            .unwrap_or(360.0)
            .max(2.0);
        let scale = (max_width.max(160) as f64 / src_w).min(1.0);
        let mut w = ((src_w * scale).round() as u32).max(2) & !1;
        let mut h = ((src_h * scale).round() as u32).max(2) & !1;
        w = w.max(2);
        h = h.max(2);
        let stride = w as usize * 4;
        self.pixels.resize(stride * h as usize, 0);
        let mut size = [w as c_int, h as c_int];
        let fmt = CString::new("bgra").unwrap();
        let mut row = stride;
        let mut params = [
            RenderParam {
                param_type: PARAM_SW_SIZE,
                data: size.as_mut_ptr().cast(),
            },
            RenderParam {
                param_type: PARAM_SW_FORMAT,
                data: fmt.as_ptr() as *mut c_void,
            },
            RenderParam {
                param_type: PARAM_SW_STRIDE,
                data: (&mut row as *mut usize).cast(),
            },
            RenderParam {
                param_type: PARAM_SW_POINTER,
                data: self.pixels.as_mut_ptr().cast(),
            },
            RenderParam {
                param_type: PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        let rc = unsafe { (self.render_frame)(self.render, params.as_mut_ptr()) };
        if rc < 0 || self.pixels.iter().all(|&b| b == 0) {
            self.command(&["stop"]);
            return Err(format!("libmpv returned no frame pixels ({rc})"));
        }
        let mut rgba = self.pixels.clone();
        for px in rgba.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let image = RgbaImage::from_raw(w, h, rgba).ok_or("Invalid decoded frame dimensions")?;
        self.command(&["stop"]);
        let _ = unsafe { (self.render_update)(self.render) };
        Ok((image, matched))
    }
}

/// Lazy, reusable in-process decoder. Its single libmpv instance is retained
/// across all calls, including seeks from the GPUI and Tauri comparison UIs.
pub struct MpvFrameDecoder(Mutex<Option<DecoderCore>>);
impl Default for MpvFrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}
impl MpvFrameDecoder {
    pub fn new() -> Self {
        Self(Mutex::new(None))
    }
    pub fn decode_frame_at(
        &self,
        path: &Path,
        secs: f64,
        max_width: u32,
    ) -> Result<(RgbaImage, f64), String> {
        let mut guard = self.0.lock().map_err(|_| "mpv decoder lock poisoned")?;
        if guard.is_none() {
            *guard = Some(DecoderCore::open()?);
        }
        guard
            .as_mut()
            .ok_or("libmpv decoder unavailable")?
            .decode(path, secs, max_width)
    }
    pub fn available(&self) -> Result<(), String> {
        let mut guard = self.0.lock().map_err(|_| "mpv decoder lock poisoned")?;
        if guard.is_none() {
            *guard = Some(DecoderCore::open()?);
        }
        Ok(())
    }
    pub fn release(&self) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = None;
        }
    }
}
