mod optimizer;
mod vault;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use vault::{load_vault, save_vault, SecretAccount};

pub const PARK_X: i32 = -30000;
pub const PARK_Y: i32 = 0;
pub const MIN_CAP_PCT: f64 = 0.5;
pub const MAX_CAP_PCT: f64 = 12.5;
pub const CONFIRM_HITS: u32 = 2;
const BACKOFF_STEPS_SECS: [u64; 5] = [15, 30, 60, 120, 300];

struct AppBehaviorState {
    minimize_to_tray: AtomicBool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    MiddleLeft,
    Center,
    MiddleRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationConfig {
    pub watchdog_enabled: bool,
    pub watchdog_interval_sec: u64,
    pub watchdog_confirm_hits: u32,
    pub watchdog_heartbeat_grace_sec: u64,
    pub rejoin_stable_reset_sec: u64,
    pub rejoin_max_attempts: u32,
    pub afk_enabled: bool,
    pub afk_interval_min: u64,
    pub afk_anchor: Anchor,
    pub afk_margin_px: i32,
    pub afk_send_space: bool,
    pub afk_block_input: bool,
    pub afk_restore_focus_cursor: bool,
    pub afk_send_to_back: bool,
    pub afk_warning_sec: u64,
    pub afk_max_sec: u64,
    pub perf_hard_cpu_cap_enabled: bool,
    pub perf_cap_per_client_pct: f64,
    pub perf_priority_class: u32,
    pub perf_core_split_enabled: bool,
    pub perf_eco_qos_enabled: bool,
    pub perf_ram_trim_enabled: bool,
    pub perf_mute_unfocused: bool,
    pub framing_hide_title_bars: bool,
    pub framing_respect_fullscreen: bool,
    pub parking_enabled: bool,
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            watchdog_enabled: false,
            watchdog_interval_sec: 10,
            watchdog_confirm_hits: CONFIRM_HITS,
            watchdog_heartbeat_grace_sec: 60,
            rejoin_stable_reset_sec: 90,
            rejoin_max_attempts: 10,
            afk_enabled: false,
            afk_interval_min: 15,
            afk_anchor: Anchor::BottomLeft,
            afk_margin_px: 16,
            afk_send_space: false,
            afk_block_input: false,
            afk_restore_focus_cursor: true,
            afk_send_to_back: false,
            afk_warning_sec: 3,
            afk_max_sec: 20,
            perf_hard_cpu_cap_enabled: false,
            perf_cap_per_client_pct: 5.0,
            perf_priority_class: 0x0000_0040,
            perf_core_split_enabled: false,
            perf_eco_qos_enabled: false,
            perf_ram_trim_enabled: false,
            perf_mute_unfocused: false,
            framing_hide_title_bars: false,
            framing_respect_fullscreen: true,
            parking_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinTarget {
    pub account_id: u64,
    pub place_id: u64,
    pub job_id: Option<String>,
    pub private_link_code: Option<String>,
    pub launch_mode: String,
    pub last_joined_at: u64,
    pub stable_since: Option<u64>,
}

pub struct SharedAutomation {
    pub win_lock: Arc<Mutex<()>>,
    pub config: Arc<RwLock<AutomationConfig>>,
    pub targets: Arc<Mutex<HashMap<u32, JoinTarget>>>,
    pub parked: Arc<Mutex<HashSet<isize>>>,
    pub popped: Arc<Mutex<HashSet<isize>>>,
    pub original_frames: Arc<Mutex<HashMap<isize, (isize, isize)>>>,
    pub resize_backoff: Arc<Mutex<HashMap<isize, Instant>>>,
}

impl SharedAutomation {
    pub fn new(config: AutomationConfig) -> Self {
        Self {
            win_lock: Arc::new(Mutex::new(())),
            config: Arc::new(RwLock::new(config)),
            targets: Arc::new(Mutex::new(HashMap::new())),
            parked: Arc::new(Mutex::new(HashSet::new())),
            popped: Arc::new(Mutex::new(HashSet::new())),
            original_frames: Arc::new(Mutex::new(HashMap::new())),
            resize_backoff: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

#[derive(Serialize)]
pub struct RobloxAccount {
    id: u64,
    username: String,
    display_name: String,
    avatar_url: String,
}

#[derive(Serialize)]
pub struct GameInfo {
    universe_id: u64,
    name: String,
    description: String,
    creator: String,
    banner_url: String,
}

#[derive(Serialize)]
pub struct CatalogGame {
    pub universe_id: u64,
    pub place_id: u64,
    pub name: String,
    pub creator: String,
    pub playing: u64,
    pub thumbnail_url: String,
}

#[derive(Serialize)]
pub struct RobloxVersionInfo {
    version: String,
    client_version_upload: String,
}

#[derive(Serialize)]
pub struct PublicServer {
    id: String,
    playing: u32,
    max_players: u32,
    ping: u32,
    fps: f64,
}

#[derive(Serialize, Clone)]
struct LoginCapturedPayload {
    account_key: String,
    username: Option<String>,
    password: Option<String>,
    cookie: String,
}

#[derive(Debug, Clone, Serialize)]
struct ClientSnapshot {
    pid: u32,
    hwnd: isize,
    has_window: bool,
    in_game: bool,
    error_matched: bool,
    last_error_code: Option<String>,
}

#[cfg(target_os = "windows")]
fn park_window(hwnd: isize, parked: &Mutex<HashSet<isize>>, popped: &Mutex<HashSet<isize>>) -> bool {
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
fn unpark_window(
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

struct ParkingRestoreGuard {
    parked: Arc<Mutex<HashSet<isize>>>,
    popped: Arc<Mutex<HashSet<isize>>>,
}

impl Drop for ParkingRestoreGuard {
    fn drop(&mut self) {
        let hwnds: Vec<isize> = self
            .parked
            .lock()
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        for hwnd in hwnds {
            #[cfg(target_os = "windows")]
            unpark_window(hwnd, 40, 40, &self.parked, &self.popped);
            #[cfg(not(target_os = "windows"))]
            let _ = hwnd;
        }
    }
}

#[cfg(target_os = "windows")]
fn strip_title_bar(hwnd: isize, originals: &Mutex<HashMap<isize, (isize, isize)>>) -> bool {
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
        SetWindowLongPtrW(h, GWL_STYLE, style & !mask);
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
fn restore_frame(hwnd: isize, originals: &Mutex<HashMap<isize, (isize, isize)>>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    };
    if let Some((style, exstyle)) = originals.lock().ok().and_then(|mut m| m.remove(&hwnd)) {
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

fn should_skip_resize(backoff: &Mutex<HashMap<isize, Instant>>, hwnd: isize) -> bool {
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

fn record_resize_refusal(backoff: &Mutex<HashMap<isize, Instant>>, hwnd: isize, cooldown: Duration) {
    if let Ok(mut map) = backoff.lock() {
        map.insert(hwnd, Instant::now() + cooldown);
    }
}

struct FrameRestoreGuard {
    originals: Arc<Mutex<HashMap<isize, (isize, isize)>>>,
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

fn clamp_cpu_cap_rate(pct: f64) -> u32 {
    (pct.clamp(MIN_CAP_PCT, MAX_CAP_PCT) * 100.0).round() as u32
}

fn split_core_masks(total_cores: usize, count: usize) -> Vec<usize> {
    if total_cores == 0 || count == 0 {
        return Vec::new();
    }
    let chunk = (total_cores / count).max(1);
    (0..count)
        .map(|i| {
            let start = (i * chunk) % total_cores;
            let mut mask = 0usize;
            for c in 0..chunk {
                let idx = (start + c) % total_cores;
                if idx < usize::BITS as usize {
                    mask |= 1usize << idx;
                }
            }
            mask
        })
        .collect()
}

fn cleanup_stale_pids<V>(map: &mut HashMap<u32, V>, alive: &HashSet<u32>) {
    map.retain(|pid, _| alive.contains(pid));
}

#[cfg(target_os = "windows")]
struct JobObjectGuard {
    handle: *mut core::ffi::c_void,
}

#[cfg(target_os = "windows")]
unsafe impl Send for JobObjectGuard {}
#[cfg(target_os = "windows")]
unsafe impl Sync for JobObjectGuard {}

#[cfg(target_os = "windows")]
impl JobObjectGuard {
    fn create_with_cpu_cap(cap_pct: f64) -> Result<Self, String> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectCpuRateControlInformation, SetInformationJobObject,
            JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0,
            JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
        };
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_null() {
                return Err("CreateJobObjectW failed".to_string());
            }
            let info = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE
                    | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 {
                    CpuRate: clamp_cpu_cap_rate(cap_pct),
                },
            };
            let ok = SetInformationJobObject(
                handle,
                JobObjectCpuRateControlInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32,
            );
            if ok == 0 {
                windows_sys::Win32::Foundation::CloseHandle(handle);
                return Err("SetInformationJobObject failed".to_string());
            }
            Ok(Self { handle })
        }
    }

    fn assign_pid(&self, pid: u32) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
        };
        unsafe {
            let proc_h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
            if proc_h.is_null() {
                return false;
            }
            let ok = AssignProcessToJobObject(self.handle, proc_h) != 0;
            CloseHandle(proc_h);
            ok
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for JobObjectGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn set_eco_qos(pid: u32, enable: bool) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, ProcessPowerThrottling, SetProcessInformation,
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if enable {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
        };
        let ok = SetProcessInformation(
            h,
            ProcessPowerThrottling,
            &state as *const _ as *const _,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        ) != 0;
        CloseHandle(h);
        ok
    }
}

#[derive(Default)]
struct PerfManager {
    #[cfg(target_os = "windows")]
    job: Option<JobObjectGuard>,
    assigned_pids: HashMap<u32, ()>,
    last_cap_rate: Option<u32>,
}

impl PerfManager {
    fn tick(
        &mut self,
        hard_cap_enabled: bool,
        cap_pct: f64,
        eco_qos_enabled: bool,
        core_split_enabled: bool,
        alive_pids: &[u32],
    ) {
        let alive_set: HashSet<u32> = alive_pids.iter().copied().collect();
        cleanup_stale_pids(&mut self.assigned_pids, &alive_set);
        #[cfg(target_os = "windows")]
        {
            if hard_cap_enabled {
                let rate = clamp_cpu_cap_rate(cap_pct);
                if self.job.is_none() || self.last_cap_rate != Some(rate) {
                    self.job = JobObjectGuard::create_with_cpu_cap(cap_pct).ok();
                    self.last_cap_rate = Some(rate);
                    self.assigned_pids.clear();
                }
                if let Some(ref job) = self.job {
                    for &pid in alive_pids {
                        if !self.assigned_pids.contains_key(&pid) && job.assign_pid(pid) {
                            self.assigned_pids.insert(pid, ());
                        }
                    }
                }
            } else {
                self.job = None;
                self.last_cap_rate = None;
                self.assigned_pids.clear();
            }
            for &pid in alive_pids {
                let _ = set_eco_qos(pid, eco_qos_enabled);
            }
        }
        if core_split_enabled && !alive_pids.is_empty() {
            let cores = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1);
            let masks = split_core_masks(cores, alive_pids.len());
            #[cfg(target_os = "windows")]
            for (&pid, &mask) in alive_pids.iter().zip(masks.iter()) {
                unsafe {
                    use windows_sys::Win32::Foundation::CloseHandle;
                    use windows_sys::Win32::System::Threading::{
                        OpenProcess, SetProcessAffinityMask, PROCESS_SET_INFORMATION,
                    };
                    let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
                    if !h.is_null() {
                        SetProcessAffinityMask(h, mask);
                        CloseHandle(h);
                    }
                }
            }
        }
    }
}

fn compute_anchor_point(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    anchor: Anchor,
    margin_px: i32,
) -> (i32, i32) {
    let w = (right - left).max(1);
    let h = (bottom - top).max(1);
    let mx = margin_px.clamp(0, w / 2);
    let my = margin_px.clamp(0, h / 2);
    let x = match anchor {
        Anchor::TopLeft | Anchor::MiddleLeft | Anchor::BottomLeft => left + mx,
        Anchor::TopCenter | Anchor::Center | Anchor::BottomCenter => left + w / 2,
        Anchor::TopRight | Anchor::MiddleRight | Anchor::BottomRight => right - mx,
    };
    let y = match anchor {
        Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => top + my,
        Anchor::MiddleLeft | Anchor::Center | Anchor::MiddleRight => top + h / 2,
        Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => bottom - my,
    };
    (x.clamp(left, right - 1), y.clamp(top, bottom - 1))
}

#[cfg(target_os = "windows")]
struct BlockInputGuard(bool);

#[cfg(target_os = "windows")]
impl BlockInputGuard {
    fn engage(enable: bool) -> Self {
        if enable {
            unsafe {
                return Self(windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput(1) != 0);
            }
        }
        Self(false)
    }
}

#[cfg(target_os = "windows")]
impl Drop for BlockInputGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput(0);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn send_afk_input_to_window(
    hwnd: isize,
    anchor: Anchor,
    margin_px: i32,
    send_space: bool,
    restore_focus_cursor: bool,
    send_to_back: bool,
) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, VK_SPACE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, GetWindowRect, SetCursorPos, SetForegroundWindow,
        SetWindowPos, HWND_BOTTOM, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };

    unsafe {
        let h = hwnd as *mut _;
        let prev_fg = GetForegroundWindow();
        let mut prev_cursor = POINT { x: 0, y: 0 };
        let _ = GetCursorPos(&mut prev_cursor);

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        if GetWindowRect(h, &mut rect) == 0 {
            return;
        }

        let (x, y) = compute_anchor_point(rect.left, rect.top, rect.right, rect.bottom, anchor, margin_px);
        let _ = SetForegroundWindow(h);
        std::thread::sleep(Duration::from_millis(60));
        let _ = SetCursorPos(x, y);

        let mouse_down = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_LEFTDOWN,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let mouse_up = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_LEFTUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let click_inputs = [mouse_down, mouse_up];
        SendInput(2, click_inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);

        if send_space {
            std::thread::sleep(Duration::from_millis(50));
            let key_down = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_SPACE,
                        wScan: 0,
                        dwFlags: 0,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            let key_up = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VK_SPACE,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            let key_inputs = [key_down, key_up];
            SendInput(2, key_inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
        }

        if send_to_back {
            SetWindowPos(h, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        if restore_focus_cursor {
            let _ = SetCursorPos(prev_cursor.x, prev_cursor.y);
            if !prev_fg.is_null() {
                let _ = SetForegroundWindow(prev_fg);
            }
        }
    }
}

fn compute_backoff_secs(attempt: u32) -> u64 {
    BACKOFF_STEPS_SECS[(attempt as usize).min(BACKOFF_STEPS_SECS.len() - 1)]
}

fn parse_log_line(line: &str) -> (bool, Option<String>) {
    let lower = line.to_ascii_lowercase();
    if lower.contains("disconnect")
        || lower.contains("error code")
        || lower.contains("kicked")
        || lower.contains("lost connection")
        || lower.contains("same account launched")
    {
        let code = line
            .split("Error Code")
            .nth(1)
            .or_else(|| line.split("error code").nth(1))
            .map(|s| {
                s.trim_start_matches(|c: char| !c.is_ascii_digit())
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty());
        return (true, code);
    }
    (false, None)
}

fn scan_player_log_error_for_launch(last_joined_at_secs: u64) -> (bool, Option<String>) {
    let Ok(local_app_data) = std::env::var("LOCALAPPDATA") else {
        return (false, None);
    };
    let log_dir = PathBuf::from(local_app_data).join("Roblox").join("logs");
    let Ok(entries) = std::fs::read_dir(&log_dir) else {
        return (false, None);
    };
    let best = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            n.contains("player") && n.ends_with(".log")
        })
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let created = meta
                .created()
                .or_else(|_| meta.modified())
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_secs();
            let diff = created.abs_diff(last_joined_at_secs);
            if diff <= 120 {
                Some((diff, e.path()))
            } else {
                None
            }
        })
        .min_by_key(|(diff, _)| *diff);

    let Some((_, log_path)) = best else {
        return (false, None);
    };
    let Ok(content) = std::fs::read_to_string(log_path) else {
        return (false, None);
    };
    for line in content.lines().rev().take(40) {
        let (m, c) = parse_log_line(line);
        if m {
            return (true, c);
        }
    }
    (false, None)
}

fn build_protocol_uri(target: &JoinTarget) -> String {
    let mut uri = format!("roblox://experiences/start?placeId={}", target.place_id);
    if target.launch_mode != "place_only" {
        if let Some(ref jid) = target.job_id {
            if !jid.trim().is_empty() {
                uri.push_str(&format!("&gameInstanceId={}", jid));
            }
        }
        if let Some(ref code) = target.private_link_code {
            if !code.trim().is_empty() {
                uri.push_str(&format!("&linkCode={}", code));
            }
        }
    }
    uri
}

#[derive(Default)]
struct RejoinSupervisor {
    unhealthy_hits: HashMap<u32, u32>,
    rejoin_attempts: HashMap<u64, u32>,
    in_flight: HashSet<u64>,
    next_retry_at: HashMap<u64, Instant>,
}

impl RejoinSupervisor {
    fn record_snapshot(&mut self, snap: &ClientSnapshot, account_id: u64, confirm_hits: u32) -> bool {
        let threshold = if confirm_hits == 0 {
            CONFIRM_HITS
        } else {
            confirm_hits
        };
        if snap.in_game && !snap.error_matched {
            self.unhealthy_hits.remove(&snap.pid);
            return false;
        }
        let hits = self.unhealthy_hits.entry(snap.pid).or_insert(0);
        *hits += 1;
        *hits >= threshold && !self.in_flight.contains(&account_id)
    }

    fn try_begin_rejoin(&mut self, account_id: u64, now: Instant) -> Option<Duration> {
        if self.in_flight.contains(&account_id) {
            return None;
        }
        if let Some(&retry_at) = self.next_retry_at.get(&account_id) {
            if now < retry_at {
                return None;
            }
        }
        self.in_flight.insert(account_id);
        let attempt = *self.rejoin_attempts.get(&account_id).unwrap_or(&0);
        let delay = Duration::from_secs(compute_backoff_secs(attempt));
        self.rejoin_attempts.insert(account_id, attempt + 1);
        self.next_retry_at.insert(account_id, now + delay);
        Some(delay)
    }

    fn finish_rejoin(&mut self, account_id: u64) {
        self.in_flight.remove(&account_id);
    }

    fn reset_if_stable(&mut self, account_id: u64, stable_elapsed: Duration, grace: Duration) -> bool {
        if stable_elapsed >= grace {
            self.rejoin_attempts.remove(&account_id);
            self.next_retry_at.remove(&account_id);
            return true;
        }
        false
    }
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == 259
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pid;
        false
    }
}

fn open_protocol_uri(uri: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", uri])
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = uri;
        Err("Protocol launch is Windows-only".to_string())
    }
}

fn get_app_launcher_dir() -> Result<PathBuf, String> {
    let exe_dir = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .ok_or_else(|| "Could not determine app directory".to_string())?
        .to_path_buf();
    let launcher_dir = exe_dir.join("roblox-launcher");
    std::fs::create_dir_all(&launcher_dir).map_err(|e| e.to_string())?;
    Ok(launcher_dir)
}

fn find_local_roblox_exe(launcher_dir: &PathBuf) -> Option<PathBuf> {
    let direct = launcher_dir.join("RobloxPlayerBeta.exe");
    if direct.exists() {
        return Some(direct);
    }
    if let Ok(entries) = std::fs::read_dir(launcher_dir.join("Versions")) {
        for e in entries.flatten() {
            let c = e.path().join("RobloxPlayerBeta.exe");
            if c.exists() {
                return Some(c);
            }
        }
    }
    if let Ok(lad) = std::env::var("LOCALAPPDATA") {
        if let Ok(entries) = std::fs::read_dir(PathBuf::from(lad).join("Roblox").join("Versions")) {
            for e in entries.flatten() {
                let c = e.path().join("RobloxPlayerBeta.exe");
                if c.exists() {
                    return Some(c);
                }
            }
        }
    }
    None
}

#[tauri::command]
fn set_minimize_to_tray(state: tauri::State<AppBehaviorState>, enabled: bool) {
    state.minimize_to_tray.store(enabled, Ordering::Relaxed);
}

#[tauri::command]
fn apply_resource_optimization(enabled: bool) -> Result<optimizer::OptimizationReport, String> {
    optimizer::optimize_roblox_processes(enabled)
}

#[tauri::command]
fn get_automation_config(state: tauri::State<SharedAutomation>) -> Result<AutomationConfig, String> {
    state
        .config
        .read()
        .map(|c| c.clone())
        .map_err(|_| "Failed to read automation config".to_string())
}

#[tauri::command]
fn update_automation_config(
    app: AppHandle,
    state: tauri::State<SharedAutomation>,
    config: AutomationConfig,
) -> Result<(), String> {
    let mut guard = state
        .config
        .write()
        .map_err(|_| "Failed to write automation config".to_string())?;
    *guard = config;
    let _ = app.emit("perf:updated", &*guard);
    Ok(())
}

#[tauri::command]
fn bind_join_target(
    app: AppHandle,
    state: tauri::State<SharedAutomation>,
    pid: u32,
    target: JoinTarget,
) -> Result<(), String> {
    state
        .targets
        .lock()
        .map_err(|_| "Failed to lock targets".to_string())?
        .insert(pid, target.clone());
    let _ = app.emit("watchdog:rejoined", &target);
    Ok(())
}

#[tauri::command]
fn set_window_parked(
    state: tauri::State<SharedAutomation>,
    hwnd: isize,
    park: bool,
) -> Result<bool, String> {
    let _lock = state
        .win_lock
        .lock()
        .map_err(|_| "Failed to acquire win_lock".to_string())?;
    #[cfg(target_os = "windows")]
    return Ok(if park {
        park_window(hwnd, &state.parked, &state.popped)
    } else {
        unpark_window(hwnd, 40, 40, &state.parked, &state.popped)
    });
    #[cfg(not(target_os = "windows"))]
    Ok(false)
}

#[tauri::command]
fn set_title_bar_hidden(
    app: AppHandle,
    state: tauri::State<SharedAutomation>,
    hwnd: isize,
    hidden: bool,
) -> Result<(), String> {
    let _lock = state
        .win_lock
        .lock()
        .map_err(|_| "Failed to acquire win_lock".to_string())?;
    if should_skip_resize(&state.resize_backoff, hwnd) {
        let _ = app.emit("framing:backoff", hwnd);
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    if hidden {
        if !strip_title_bar(hwnd, &state.original_frames) {
            record_resize_refusal(&state.resize_backoff, hwnd, Duration::from_secs(5));
        }
    } else {
        restore_frame(hwnd, &state.original_frames);
    }
    Ok(())
}

#[tauri::command]
async fn check_latest_roblox_version() -> Result<RobloxVersionInfo, String> {
    let resp: Value = reqwest::Client::new()
        .get("https://clientsettings.roblox.com/v2/client-version/WindowsPlayer")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    Ok(RobloxVersionInfo {
        version: resp["version"].as_str().unwrap_or("").to_string(),
        client_version_upload: resp["clientVersionUpload"]
            .as_str()
            .ok_or("Missing clientVersionUpload")?
            .to_string(),
    })
}

#[tauri::command]
async fn download_and_run_roblox_installer() -> Result<String, String> {
    let path = get_app_launcher_dir()?.join("RobloxPlayerInstaller.exe");
    let bytes = reqwest::Client::new()
        .get("https://www.roblox.com/download/client")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Command::new(&path).spawn().map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
async fn search_roblox_games(query: String, limit: Option<u32>) -> Result<Vec<CatalogGame>, String> {
    let client = reqwest::Client::new();
    let q = if query.trim().is_empty() {
        "simulator"
    } else {
        query.trim()
    };
    let resp: Value = client
        .get(format!(
            "https://apis.roblox.com/search-api/omni-search?searchQuery={}&sessionId=rofarm&pageType=all&maxRows={}",
            q.replace(' ', "%20"),
            limit.unwrap_or(20)
        ))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let mut games = Vec::new();
    let mut uids = Vec::new();
    if let Some(groups) = resp["searchResults"].as_array() {
        for group in groups {
            if group["contentGroupType"].as_str() != Some("Game") {
                continue;
            }
            if let Some(contents) = group["contents"].as_array() {
                for g in contents {
                    let uid = g["universeId"].as_u64().unwrap_or(0);
                    let pid = g["rootPlaceId"].as_u64().unwrap_or(0);
                    if uid == 0 || pid == 0 {
                        continue;
                    }
                    uids.push(uid.to_string());
                    games.push(CatalogGame {
                        universe_id: uid,
                        place_id: pid,
                        name: g["name"].as_str().unwrap_or("Unknown").to_string(),
                        creator: g["creatorName"].as_str().unwrap_or("Roblox").to_string(),
                        playing: g["playerCount"].as_u64().unwrap_or(0),
                        thumbnail_url: String::new(),
                    });
                }
            }
        }
    }
    if !uids.is_empty() {
        if let Ok(r) = client
            .get(format!(
                "https://thumbnails.roblox.com/v1/games/icons?universeIds={}&size=256x256&format=Png&isCircular=false",
                uids.join(",")
            ))
            .send()
            .await
        {
            if let Ok(tv) = r.json::<Value>().await {
                if let Some(data) = tv["data"].as_array() {
                    for item in data {
                        let tid = item["targetId"].as_u64().unwrap_or(0);
                        if let Some(game) = games.iter_mut().find(|g| g.universe_id == tid) {
                            game.thumbnail_url = item["imageUrl"].as_str().unwrap_or("").to_string();
                        }
                    }
                }
            }
        }
    }
    Ok(games)
}

#[tauri::command]
async fn get_public_servers(
    place_id: u64,
    sort_order: String,
    limit: Option<u32>,
) -> Result<Vec<PublicServer>, String> {
    let order = if sort_order.eq_ignore_ascii_case("asc") {
        "Asc"
    } else {
        "Desc"
    };
    let resp: Value = reqwest::Client::new()
        .get(format!(
            "https://games.roblox.com/v1/games/{}/servers/Public?sortOrder={}&limit={}",
            place_id,
            order,
            limit.unwrap_or(100)
        ))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    Ok(resp["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|s| PublicServer {
                    id: s["id"].as_str().unwrap_or("").to_string(),
                    playing: s["playing"].as_u64().unwrap_or(0) as u32,
                    max_players: s["maxPlayers"].as_u64().unwrap_or(0) as u32,
                    ping: s["ping"].as_u64().unwrap_or(0) as u32,
                    fps: s["fps"].as_f64().unwrap_or(0.0),
                })
                .collect()
        })
        .unwrap_or_default())
}

#[tauri::command]
async fn launch_account_to_server(
    app: AppHandle,
    state: tauri::State<'_, SharedAutomation>,
    account_id: u64,
    place_id: u64,
    job_id: Option<String>,
    custom_launcher: Option<String>,
) -> Result<String, String> {
    let vault = load_vault(&app)?;
    let acc = vault
        .get(&account_id)
        .ok_or("Account credentials not found in vault")?;
    let cookie = acc.cookie.trim().trim_start_matches(".ROBLOSECURITY=");
    if cookie.is_empty() {
        return Err("No .ROBLOSECURITY cookie saved".to_string());
    }
    let launcher_dir = get_app_launcher_dir()?;
    let exe_to_run = custom_launcher
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .or_else(|| find_local_roblox_exe(&launcher_dir))
        .ok_or("Roblox executable not found")?;
    let client = reqwest::Client::new();
    let csrf = client
        .post("https://auth.roblox.com/v1/authentication-ticket")
        .header("Cookie", format!(".ROBLOSECURITY={}", cookie))
        .header("Origin", "https://www.roblox.com")
        .header("Referer", "https://www.roblox.com/")
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .headers()
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .ok_or("Failed to get CSRF token")?
        .to_string();
    let ticket_resp = client
        .post("https://auth.roblox.com/v1/authentication-ticket")
        .header("Cookie", format!(".ROBLOSECURITY={}", cookie))
        .header("X-CSRF-TOKEN", csrf)
        .header("Origin", "https://www.roblox.com")
        .header("Referer", "https://www.roblox.com/")
        .header("Content-Type", "application/json")
        .body("{}")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let ticket = ticket_resp
        .headers()
        .get("rbx-authentication-ticket")
        .and_then(|v| v.to_str().ok())
        .ok_or("Failed to get auth ticket")?
        .to_string();
    let launcher_url = match job_id.as_deref().filter(|j| !j.trim().is_empty()) {
        Some(jid) => format!(
            "https://assetgame.roblox.com/game/PlaceLauncher.ashx?request=RequestGameJob&placeId={}&gameId={}",
            place_id, jid
        ),
        None => format!(
            "https://assetgame.roblox.com/game/PlaceLauncher.ashx?request=RequestGame&placeId={}",
            place_id
        ),
    };
    let now_dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let child = Command::new(&exe_to_run)
        .args([
            "--app",
            "-t",
            &ticket,
            "-j",
            &launcher_url,
            "-b",
            &now_dur.as_millis().to_string(),
        ])
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Ok(mut t) = state.targets.lock() {
        t.insert(
            child.id(),
            JoinTarget {
                account_id,
                place_id,
                job_id,
                private_link_code: None,
                launch_mode: "ticket".to_string(),
                last_joined_at: now_dur.as_secs(),
                stable_since: None,
            },
        );
    }
    Ok(format!(
        "Launched @{} into Place {} (PID {})",
        acc.username,
        place_id,
        child.id()
    ))
}

#[tauri::command]
async fn get_roblox_accounts(user_ids: Vec<u64>) -> Result<Vec<RobloxAccount>, String> {
    let client = reqwest::Client::new();
    let mut out = Vec::new();
    for id in user_ids {
        let resp = client
            .get(format!("https://users.roblox.com/v1/users/{}", id))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            continue;
        }
        let u: Value = resp.json().await.map_err(|e| e.to_string())?;
        let avatar_url = match client
            .get(format!(
                "https://thumbnails.roblox.com/v1/users/avatar?userIds={}&size=420x420&format=Png&isCircular=false",
                id
            ))
            .send()
            .await
        {
            Ok(r) => r
                .json::<Value>()
                .await
                .ok()
                .and_then(|v| v["data"][0]["imageUrl"].as_str().map(str::to_string))
                .unwrap_or_default(),
            Err(_) => String::new(),
        };
        out.push(RobloxAccount {
            id,
            username: u["name"].as_str().unwrap_or("Unknown").to_string(),
            display_name: u["displayName"].as_str().unwrap_or("Unknown").to_string(),
            avatar_url,
        });
    }
    Ok(out)
}

#[tauri::command]
async fn get_game_thumbnail(place_id: u64) -> Result<GameInfo, String> {
    let client = reqwest::Client::new();
    let uid = client
        .get(format!(
            "https://apis.roblox.com/universes/v1/places/{}/universe",
            place_id
        ))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json::<Value>()
        .await
        .map_err(|e| e.to_string())?["universeId"]
        .as_u64()
        .ok_or("Missing universeId")?;
    let (name, description, creator) = match client
        .get(format!(
            "https://games.roblox.com/v1/games?universeIds={}",
            uid
        ))
        .send()
        .await
    {
        Ok(r) => r
            .json::<Value>()
            .await
            .ok()
            .map(|v| {
                let d = &v["data"][0];
                (
                    d["name"].as_str().unwrap_or("Place").to_string(),
                    d["description"].as_str().unwrap_or("").to_string(),
                    d["creator"]["name"]
                        .as_str()
                        .unwrap_or("Unknown")
                        .to_string(),
                )
            })
            .unwrap_or_else(|| (format!("Place {}", place_id), String::new(), "Unknown".to_string())),
        Err(_) => (format!("Place {}", place_id), String::new(), "Unknown".to_string()),
    };
    let banner_url = client
        .get(format!(
            "https://thumbnails.roblox.com/v1/games/icons?universeIds={}&size=512x512&format=Png&isCircular=false",
            uid
        ))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json::<Value>()
        .await
        .map_err(|e| e.to_string())?["data"][0]["imageUrl"]
        .as_str()
        .unwrap_or("")
        .to_string();
    Ok(GameInfo {
        universe_id: uid,
        name,
        description,
        creator,
        banner_url,
    })
}

#[tauri::command]
async fn login_with_cookie(cookie: String) -> Result<RobloxAccount, String> {
    let clean = cookie.trim().trim_start_matches(".ROBLOSECURITY=").to_string();
    if clean.is_empty() {
        return Err("Cookie cannot be empty".to_string());
    }
    let client = reqwest::Client::new();
    let resp = client
        .get("https://users.roblox.com/v1/users/authenticated")
        .header("Cookie", format!(".ROBLOSECURITY={}", clean))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err("Invalid cookie".to_string());
    }
    let d: Value = resp.json().await.map_err(|e| e.to_string())?;
    let id = d["id"].as_u64().ok_or("Missing user ID")?;
    let avatar_url = client
        .get(format!(
            "https://thumbnails.roblox.com/v1/users/avatar?userIds={}&size=420x420&format=Png&isCircular=false",
            id
        ))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json::<Value>()
        .await
        .map_err(|e| e.to_string())?["data"][0]["imageUrl"]
        .as_str()
        .unwrap_or("")
        .to_string();
    Ok(RobloxAccount {
        id,
        username: d["name"].as_str().unwrap_or("Unknown").to_string(),
        display_name: d["displayName"].as_str().unwrap_or("Unknown").to_string(),
        avatar_url,
    })
}

#[tauri::command]
async fn open_account_profile_window(
    app: AppHandle,
    account_key: String,
    username: Option<String>,
    password: Option<String>,
) -> Result<String, String> {
    let label = format!("login_{}", account_key);
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.set_focus();
        return Ok(format!("Focused {}", label));
    }
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("profiles")
        .join(&account_key);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let _win = WebviewWindowBuilder::new(
        &app,
        &label,
        WebviewUrl::External("https://www.roblox.com/login".parse().unwrap()),
    )
    .title(format!("Roblox Login — {}", account_key))
    .inner_size(520.0, 680.0)
    .center()
    .data_directory(dir)
    .build()
    .map_err(|e| e.to_string())?;
    let app_c = app.clone();
    let lbl_c = label.clone();
    tokio::spawn(async move {
        let rurl: tauri::Url = "https://www.roblox.com".parse().unwrap();
        for _ in 0..300 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let Some(w) = app_c.get_webview_window(&lbl_c) else {
                break;
            };
            if let Ok(u) = w.url() {
                if u.as_str().contains("roblox.com") && !u.as_str().contains("/login") {
                    if let Ok(cookies) = w.cookies_for_url(rurl.clone()) {
                        if let Some(c) = cookies.iter().find(|c| c.name() == ".ROBLOSECURITY") {
                            let _ = app_c.emit(
                                "account-logged-in",
                                LoginCapturedPayload {
                                    account_key,
                                    username,
                                    password,
                                    cookie: c.value().to_string(),
                                },
                            );
                            let _ = w.close();
                            break;
                        }
                    }
                }
            }
        }
    });
    Ok(format!("Opened {}", label))
}

#[tauri::command]
async fn refresh_account_profiles(app: AppHandle, account_keys: Vec<String>) -> Result<(), String> {
    let base = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("profiles");
    for key in account_keys {
        let dir = base.join(&key);
        if !dir.exists() {
            continue;
        }
        if let Ok(win) = WebviewWindowBuilder::new(
            &app,
            format!("bg_refresh_{}", key),
            WebviewUrl::External("https://www.roblox.com/home".parse().unwrap()),
        )
        .visible(false)
        .data_directory(dir)
        .build()
        {
            tokio::time::sleep(Duration::from_secs(4)).await;
            let _ = app.emit("profile-refreshed", &key);
            let _ = win.close();
        }
    }
    Ok(())
}

#[tauri::command]
fn save_account_credentials(
    app: AppHandle,
    id: u64,
    username: String,
    password: String,
    cookie: String,
) -> Result<(), String> {
    let mut m = load_vault(&app)?;
    m.insert(
        id,
        SecretAccount {
            id,
            username,
            password,
            cookie,
        },
    );
    save_vault(&app, &m)
}

#[tauri::command]
fn get_account_credentials(app: AppHandle, id: u64) -> Result<Option<SecretAccount>, String> {
    Ok(load_vault(&app)?.get(&id).cloned())
}

#[tauri::command]
fn delete_account_credentials(app: AppHandle, id: u64) -> Result<(), String> {
    let mut m = load_vault(&app)?;
    m.remove(&id);
    save_vault(&app, &m)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let automation = SharedAutomation::new(AutomationConfig::default());
    let _parking_guard = ParkingRestoreGuard {
        parked: automation.parked.clone(),
        popped: automation.popped.clone(),
    };
    let _frame_guard = FrameRestoreGuard {
        originals: automation.original_frames.clone(),
    };

    tauri::Builder::default()
        .manage(AppBehaviorState {
            minimize_to_tray: AtomicBool::new(true),
        })
        .manage(automation)
        .setup(|app| {
            let show_i = MenuItem::with_id(app, "show", "Show RoFarm", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_i, &quit_i])?;
            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(false)
                .tooltip("RoFarm — Roblox Account Manager")
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "quit" => {
                        let state = app.state::<SharedAutomation>();
                        let parked_hwnds: Vec<isize> = state
                            .parked
                            .lock()
                            .map(|s| s.iter().copied().collect())
                            .unwrap_or_default();
                        for hwnd in parked_hwnds {
                            #[cfg(target_os = "windows")]
                            unpark_window(hwnd, 40, 40, &state.parked, &state.popped);
                        }
                        let framed_hwnds: Vec<isize> = state
                            .original_frames
                            .lock()
                            .map(|m| m.keys().copied().collect())
                            .unwrap_or_default();
                        for hwnd in framed_hwnds {
                            #[cfg(target_os = "windows")]
                            restore_frame(hwnd, &state.original_frames);
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = e
                    {
                        if let Some(w) = tray.app_handle().get_webview_window("main") {
                            let _ = w.unminimize();
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut supervisor = RejoinSupervisor::default();
                let mut perf_mgr = PerfManager::default();
                let mut last_afk = Instant::now();
                let mut last_perf = Instant::now();
                loop {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    let state = handle.state::<SharedAutomation>();
                    let cfg = match state.config.read() {
                        Ok(c) => c.clone(),
                        Err(_) => continue,
                    };
                    let alive_pids: Vec<u32> = state
                        .targets
                        .lock()
                        .map(|m| m.keys().copied().filter(|&p| is_pid_alive(p)).collect())
                        .unwrap_or_default();

                    if last_perf.elapsed() >= Duration::from_secs(10) {
                        last_perf = Instant::now();
                        perf_mgr.tick(
                            cfg.perf_hard_cpu_cap_enabled,
                            cfg.perf_cap_per_client_pct,
                            cfg.perf_eco_qos_enabled,
                            cfg.perf_core_split_enabled,
                            &alive_pids,
                        );
                        if cfg.perf_eco_qos_enabled || cfg.perf_ram_trim_enabled {
                            let _ = optimizer::optimize_roblox_processes(cfg.perf_eco_qos_enabled);
                        }
                        let _ = handle.emit("perf:updated", &cfg);
                    }
                    if cfg.afk_enabled
                        && last_afk.elapsed() >= Duration::from_secs(cfg.afk_interval_min.max(1) * 60)
                    {
                        last_afk = Instant::now();
                        let _lock = match state.win_lock.lock() {
                            Ok(l) => l,
                            Err(_) => continue,
                        };
                        let _ = handle.emit("afk:pass_started", cfg.afk_anchor);
                        #[cfg(target_os = "windows")]
                        let _ig = BlockInputGuard::engage(cfg.afk_block_input);

                        let hwnds: Vec<isize> = state
                            .parked
                            .lock()
                            .map(|s| s.iter().copied().collect())
                            .unwrap_or_default();
                        for hwnd in hwnds {
                            #[cfg(target_os = "windows")]
                            {
                                unpark_window(hwnd, 40, 40, &state.parked, &state.popped);
                                std::thread::sleep(Duration::from_millis(180));
                                send_afk_input_to_window(
                                    hwnd,
                                    cfg.afk_anchor,
                                    cfg.afk_margin_px,
                                    cfg.afk_send_space,
                                    cfg.afk_restore_focus_cursor,
                                    cfg.afk_send_to_back,
                                );
                                std::thread::sleep(Duration::from_millis(120));
                                if cfg.parking_enabled {
                                    park_window(hwnd, &state.parked, &state.popped);
                                }
                            }
                            #[cfg(not(target_os = "windows"))]
                            let _ = hwnd;
                        }
                        let _ = handle.emit("afk:pass_completed", ());
                    }
                    if cfg.watchdog_enabled {
                        let targets: Vec<(u32, JoinTarget)> = state
                            .targets
                            .lock()
                            .map(|m| m.iter().map(|(&p, t)| (p, t.clone())).collect())
                            .unwrap_or_default();
                        let now = Instant::now();
                        let now_secs = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs();
                        for (pid, target) in targets {
                            let alive = is_pid_alive(pid);
                            let (log_err, log_code) = if alive {
                                scan_player_log_error_for_launch(target.last_joined_at)
                            } else {
                                (false, None)
                            };
                            if alive {
                                supervisor.reset_if_stable(
                                    target.account_id,
                                    Duration::from_secs(now_secs.saturating_sub(target.last_joined_at)),
                                    Duration::from_secs(cfg.rejoin_stable_reset_sec),
                                );
                            }
                            let snap = ClientSnapshot {
                                pid,
                                hwnd: 0,
                                has_window: alive,
                                in_game: alive && !log_err,
                                error_matched: !alive || log_err,
                                last_error_code: log_code,
                            };
                            if supervisor.record_snapshot(
                                &snap,
                                target.account_id,
                                cfg.watchdog_confirm_hits,
                            ) {
                                let _ = handle.emit("watchdog:kick_detected", &snap);
                                if let Some(delay) = supervisor.try_begin_rejoin(target.account_id, now) {
                                    let _ = handle.emit(
                                        "watchdog:rejoin_scheduled",
                                        (target.account_id, delay.as_secs()),
                                    );
                                    let uri = build_protocol_uri(&target);
                                    if let Err(e) = open_protocol_uri(&uri) {
                                        let _ = handle.emit(
                                            "watchdog:rejoin_failed",
                                            (target.account_id, e),
                                        );
                                    } else {
                                        let _ = handle.emit("watchdog:rejoined", &target);
                                    }
                                    supervisor.finish_rejoin(target.account_id);
                                }
                            }
                        }
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|w, e| {
            if w.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = e {
                    if w.state::<AppBehaviorState>()
                        .minimize_to_tray
                        .load(Ordering::Relaxed)
                    {
                        api.prevent_close();
                        let _ = w.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            set_minimize_to_tray,
            apply_resource_optimization,
            get_automation_config,
            update_automation_config,
            bind_join_target,
            set_window_parked,
            set_title_bar_hidden,
            check_latest_roblox_version,
            download_and_run_roblox_installer,
            search_roblox_games,
            get_public_servers,
            launch_account_to_server,
            get_roblox_accounts,
            get_game_thumbnail,
            login_with_cookie,
            open_account_profile_window,
            refresh_account_profiles,
            save_account_credentials,
            get_account_credentials,
            delete_account_credentials
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
