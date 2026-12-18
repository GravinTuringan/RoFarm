use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
pub fn strip_title_bar(
    hwnd: isize,
    originals: &Mutex<HashMap<isize, (isize, isize)>>,
) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_CAPTION, WS_DLGFRAME,
        WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
    };

    unsafe {
        let h = hwnd as *mut _;
        let style = GetWindowLongPtrW(h, GWL_STYLE);
        let exstyle = GetWindowLongPtrW(h, GWL_EXSTYLE);

        if let Ok(mut map) = originals.lock() {
            map.entry(hwnd).or_insert((style, exstyle));
        }

        let mask = (WS_CAPTION
            | WS_THICKFRAME
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_SYSMENU
            | WS_DLGFRAME) as isize;
        let new_style = style & !mask;
        SetWindowLongPtrW(h, GWL_STYLE, new_style);
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    true
}

#[cfg(target_os = "windows")]
pub fn restore_frame(hwnd: isize, originals: &Mutex<HashMap<isize, (isize, isize)>>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    };

    let saved = originals.lock().ok().and_then(|mut m| m.remove(&hwnd));
    if let Some((style, exstyle)) = saved {
        unsafe {
            let h = hwnd as *mut _;
            SetWindowLongPtrW(h, GWL_STYLE, style);
            SetWindowLongPtrW(h, GWL_EXSTYLE, exstyle);
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

pub fn should_skip_resize(backoff: &Mutex<HashMap<isize, Instant>>, hwnd: isize) -> bool {
    if let Ok(mut map) = backoff.lock() {
        if let Some(&until) = map.get(&hwnd) {
            if Instant::now() < until {
                return true;
            }
            map.remove(&hwnd);
        }
    }
    false
}

pub fn record_resize_refusal(
    backoff: &Mutex<HashMap<isize, Instant>>,
    hwnd: isize,
    cooldown: Duration,
) {
    if let Ok(mut map) = backoff.lock() {
        map.insert(hwnd, Instant::now() + cooldown);
    }
}

pub struct FrameRestoreGuard {
    pub originals: Arc<Mutex<HashMap<isize, (isize, isize)>>>,
}

impl Drop for FrameRestoreGuard {
    fn drop(&mut self) {
        let keys: Vec<isize> = self
            .originals
            .lock()
            .map(|m| m.keys().copied().collect())
            .unwrap_or_default();
        for hwnd in keys {
            #[cfg(target_os = "windows")]
            restore_frame(hwnd, &self.originals);
            #[cfg(not(target_os = "windows"))]
            let _ = hwnd;
        }
    }
}
