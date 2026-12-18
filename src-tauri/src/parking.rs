use std::collections::HashSet;
use std::sync::{Arc, Mutex};

pub const PARK_X: i32 = -30000;
pub const PARK_Y: i32 = 0;

#[cfg(target_os = "windows")]
pub fn park_window(
    hwnd: isize,
    parked: &Mutex<HashSet<isize>>,
    popped: &Mutex<HashSet<isize>>,
) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, SWP_NOACTIVATE,
        SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    unsafe {
        let h = hwnd as *mut _;
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let new_ex = (ex & !(WS_EX_APPWINDOW as isize)) | (WS_EX_TOOLWINDOW as isize);
        ShowWindow(h, SW_HIDE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, new_ex);
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            PARK_X,
            PARK_Y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        ShowWindow(h, SW_SHOWNOACTIVATE);
    }

    if let Ok(mut p) = parked.lock() {
        p.insert(hwnd);
    }
    if let Ok(mut po) = popped.lock() {
        po.remove(&hwnd);
    }
    true
}

#[cfg(target_os = "windows")]
pub fn unpark_window(
    hwnd: isize,
    restore_x: i32,
    restore_y: i32,
    parked: &Mutex<HashSet<isize>>,
    popped: &Mutex<HashSet<isize>>,
) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, SWP_NOACTIVATE,
        SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    unsafe {
        let h = hwnd as *mut _;
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let new_ex = (ex & !(WS_EX_TOOLWINDOW as isize)) | (WS_EX_APPWINDOW as isize);
        ShowWindow(h, SW_HIDE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, new_ex);
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            restore_x,
            restore_y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        ShowWindow(h, SW_SHOWNOACTIVATE);
    }

    if let Ok(mut p) = parked.lock() {
        p.remove(&hwnd);
    }
    if let Ok(mut po) = popped.lock() {
        po.insert(hwnd);
    }
    true
}

pub fn restore_all_parked(
    parked: &Mutex<HashSet<isize>>,
    popped: &Mutex<HashSet<isize>>,
) {
    let hwnds: Vec<isize> = parked
        .lock()
        .map(|s| s.iter().copied().collect())
        .unwrap_or_default();

    for hwnd in hwnds {
        #[cfg(target_os = "windows")]
        unpark_window(hwnd, 40, 40, parked, popped);
        #[cfg(not(target_os = "windows"))]
        let _ = (hwnd, popped);
    }
}

pub struct ParkingRestoreGuard {
    pub parked: Arc<Mutex<HashSet<isize>>>,
    pub popped: Arc<Mutex<HashSet<isize>>>,
}

impl Drop for ParkingRestoreGuard {
    fn drop(&mut self) {
        restore_all_parked(&self.parked, &self.popped);
    }
}
