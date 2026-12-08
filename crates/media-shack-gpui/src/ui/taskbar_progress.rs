#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TaskbarProgressState {
    #[default]
    None,
    Normal(u64),
    Paused(u64),
    Error(u64),
    Indeterminate,
}

#[cfg(target_os = "windows")]
pub fn set_window_taskbar_progress(window: &gpui_kit::Window, state: TaskbarProgressState) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        ITaskbarList3, TaskbarList, TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL,
        TBPF_PAUSED,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let hwnd = match handle.as_raw() {
        RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut core::ffi::c_void),
        _ => return,
    };

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(taskbar): windows::core::Result<ITaskbarList3> =
            CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)
        else {
            return;
        };
        if taskbar.HrInit().is_err() {
            return;
        }
        match state {
            TaskbarProgressState::None => {
                let _ = taskbar.SetProgressState(hwnd, TBPF_NOPROGRESS);
            }
            TaskbarProgressState::Indeterminate => {
                let _ = taskbar.SetProgressState(hwnd, TBPF_INDETERMINATE);
            }
            TaskbarProgressState::Normal(pct) => {
                let _ = taskbar.SetProgressState(hwnd, TBPF_NORMAL);
                let _ = taskbar.SetProgressValue(hwnd, pct.min(100), 100);
            }
            TaskbarProgressState::Paused(pct) => {
                let _ = taskbar.SetProgressState(hwnd, TBPF_PAUSED);
                let _ = taskbar.SetProgressValue(hwnd, pct.min(100), 100);
            }
            TaskbarProgressState::Error(pct) => {
                let _ = taskbar.SetProgressState(hwnd, TBPF_ERROR);
                let _ = taskbar.SetProgressValue(hwnd, pct.min(100), 100);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn set_window_taskbar_progress(_window: &gpui_kit::Window, _state: TaskbarProgressState) {}
