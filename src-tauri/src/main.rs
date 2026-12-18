// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    rofarm_lib::run()
}

pub mod automation {
    use serde::{Deserialize, Serialize};
    use std::collections::{HashMap, HashSet};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, RwLock};
    use std::time::{Duration, Instant};

    pub const PARK_X: i32 = -30000;
    pub const PARK_Y: i32 = 0;
    pub const MIN_CAP_PCT: f64 = 0.5;
    pub const MAX_CAP_PCT: f64 = 12.5;
    pub const CONFIRM_HITS: u32 = 2;
    const BACKOFF_STEPS_SECS: [u64; 5] = [15, 30, 60, 120, 300];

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

    #[cfg(target_os = "windows")]
    pub fn park_window(hwnd: isize, parked: &Mutex<HashSet<isize>>, popped: &Mutex<HashSet<isize>>) -> bool {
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
            SetWindowPos(h, std::ptr::null_mut(), PARK_X, PARK_Y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        if let Ok(mut p) = parked.lock() { p.insert(hwnd); }
        if let Ok(mut po) = popped.lock() { po.remove(&hwnd); }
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
            SetWindowPos(h, std::ptr::null_mut(), restore_x, restore_y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        if let Ok(mut p) = parked.lock() { p.remove(&hwnd); }
        if let Ok(mut po) = popped.lock() { po.insert(hwnd); }
        true
    }

    pub struct ParkingRestoreGuard {
        pub parked: Arc<Mutex<HashSet<isize>>>,
        pub popped: Arc<Mutex<HashSet<isize>>>,
    }

    impl Drop for ParkingRestoreGuard {
        fn drop(&mut self) {
            let hwnds: Vec<isize> = self.parked.lock().map(|s| s.iter().copied().collect()).unwrap_or_default();
            for hwnd in hwnds {
                #[cfg(target_os = "windows")]
                unpark_window(hwnd, 40, 40, &self.parked, &self.popped);
                #[cfg(not(target_os = "windows"))]
                let _ = hwnd;
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub fn strip_title_bar(hwnd: isize, originals: &Mutex<HashMap<isize, (isize, isize)>>) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WS_CAPTION, WS_DLGFRAME,
            WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
        };
        unsafe {
            let h = hwnd as *mut _;
            let style = GetWindowLongPtrW(h, GWL_STYLE);
            let exstyle = GetWindowLongPtrW(h, GWL_EXSTYLE);
            if let Ok(mut map) = originals.lock() { map.entry(hwnd).or_insert((style, exstyle)); }
            let mask = (WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_DLGFRAME) as isize;
            SetWindowLongPtrW(h, GWL_STYLE, style & !mask);
            SetWindowPos(h, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        true
    }

    #[cfg(target_os = "windows")]
    pub fn restore_frame(hwnd: isize, originals: &Mutex<HashMap<isize, (isize, isize)>>) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        };
        if let Some((style, exstyle)) = originals.lock().ok().and_then(|mut m| m.remove(&hwnd)) {
            unsafe {
                let h = hwnd as *mut _;
                SetWindowLongPtrW(h, GWL_STYLE, style);
                SetWindowLongPtrW(h, GWL_EXSTYLE, exstyle);
                SetWindowPos(h, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            }
        }
    }

    pub fn should_skip_resize(backoff: &Mutex<HashMap<isize, Instant>>, hwnd: isize) -> bool {
        if let Ok(mut map) = backoff.lock() {
            if let Some(&until) = map.get(&hwnd) {
                if Instant::now() < until { return true; }
                map.remove(&hwnd);
            }
        }
        false
    }

    pub fn record_resize_refusal(backoff: &Mutex<HashMap<isize, Instant>>, hwnd: isize, cooldown: Duration) {
        if let Ok(mut map) = backoff.lock() { map.insert(hwnd, Instant::now() + cooldown); }
    }

    pub struct FrameRestoreGuard {
        pub originals: Arc<Mutex<HashMap<isize, (isize, isize)>>>,
    }

    impl Drop for FrameRestoreGuard {
        fn drop(&mut self) {
            let keys: Vec<isize> = self.originals.lock().map(|m| m.keys().copied().collect()).unwrap_or_default();
            for hwnd in keys {
                #[cfg(target_os = "windows")]
                restore_frame(hwnd, &self.originals);
                #[cfg(not(target_os = "windows"))]
                let _ = hwnd;
            }
        }
    }

    pub fn clamp_cpu_cap_rate(pct: f64) -> u32 {
        (pct.clamp(MIN_CAP_PCT, MAX_CAP_PCT) * 100.0).round() as u32
    }

    pub fn split_core_masks(total_cores: usize, count: usize) -> Vec<usize> {
        if total_cores == 0 || count == 0 { return Vec::new(); }
        let chunk = (total_cores / count).max(1);
        (0..count).map(|i| {
            let start = (i * chunk) % total_cores;
            let mut mask = 0usize;
            for c in 0..chunk {
                let idx = (start + c) % total_cores;
                if idx < usize::BITS as usize { mask |= 1usize << idx; }
            }
            mask
        }).collect()
    }

    pub fn cleanup_stale_pids<V>(map: &mut HashMap<u32, V>, alive: &HashSet<u32>) {
        map.retain(|pid, _| alive.contains(pid));
    }

    #[cfg(target_os = "windows")]
    pub struct JobObjectGuard { handle: *mut core::ffi::c_void }
    #[cfg(target_os = "windows")]
    unsafe impl Send for JobObjectGuard {}
    #[cfg(target_os = "windows")]
    unsafe impl Sync for JobObjectGuard {}

    #[cfg(target_os = "windows")]
    impl JobObjectGuard {
        pub fn create_with_cpu_cap(cap_pct: f64) -> Result<Self, String> {
            use windows_sys::Win32::System::JobObjects::{
                CreateJobObjectW, JobObjectCpuRateControlInformation, SetInformationJobObject,
                JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0,
                JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
            };
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() { return Err("CreateJobObjectW failed".to_string()); }
                let info = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                    ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                    Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: clamp_cpu_cap_rate(cap_pct) },
                };
                let ok = SetInformationJobObject(handle, JobObjectCpuRateControlInformation, &info as *const _ as *const _, std::mem::size_of::<JOBOBJECT_CPU_RATE_CONTROL_INFORMATION>() as u32);
                if ok == 0 {
                    windows_sys::Win32::Foundation::CloseHandle(handle);
                    return Err("SetInformationJobObject failed".to_string());
                }
                Ok(Self { handle })
            }
        }

        pub fn assign_pid(&self, pid: u32) -> bool {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
            use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
            unsafe {
                let proc_h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
                if proc_h.is_null() { return false; }
                let ok = AssignProcessToJobObject(self.handle, proc_h) != 0;
                CloseHandle(proc_h);
                ok
            }
        }
    }

    #[cfg(target_os = "windows")]
    impl Drop for JobObjectGuard {
        fn drop(&mut self) {
            unsafe { if !self.handle.is_null() { windows_sys::Win32::Foundation::CloseHandle(self.handle); } }
        }
    }

    #[cfg(target_os = "windows")]
    pub fn set_eco_qos(pid: u32, enable: bool) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, ProcessPowerThrottling, SetProcessInformation,
            PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION,
        };
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
            if h.is_null() { return false; }
            let state = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: if enable { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
            };
            let ok = SetProcessInformation(h, ProcessPowerThrottling, &state as *const _ as *const _, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32) != 0;
            CloseHandle(h);
            ok
        }
    }

    #[derive(Default)]
    pub struct PerfManager {
        #[cfg(target_os = "windows")]
        job: Option<JobObjectGuard>,
        assigned_pids: HashMap<u32, ()>,
        last_cap_rate: Option<u32>,
    }

    impl PerfManager {
        pub fn tick(&mut self, hard_cap_enabled: bool, cap_pct: f64, eco_qos_enabled: bool, core_split_enabled: bool, alive_pids: &[u32]) {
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
                for &pid in alive_pids { let _ = set_eco_qos(pid, eco_qos_enabled); }
            }
            if core_split_enabled && !alive_pids.is_empty() {
                let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
                let _ = split_core_masks(cores, alive_pids.len());
            }
        }
    }

    pub fn compute_anchor_point(left: i32, top: i32, right: i32, bottom: i32, anchor: Anchor, margin_px: i32) -> (i32, i32) {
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
    pub struct BlockInputGuard(bool);
    #[cfg(target_os = "windows")]
    impl BlockInputGuard {
        pub fn engage(enable: bool) -> Self {
            if enable {
                unsafe { return Self(windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput(1) != 0); }
            }
            Self(false)
        }
    }
    #[cfg(target_os = "windows")]
    impl Drop for BlockInputGuard {
        fn drop(&mut self) {
            if self.0 { unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput(0); } }
        }
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct ClientSnapshot {
        pub pid: u32,
        pub hwnd: isize,
        pub has_window: bool,
        pub in_game: bool,
        pub error_matched: bool,
        pub last_error_code: Option<String>,
    }

    pub fn compute_backoff_secs(attempt: u32) -> u64 {
        BACKOFF_STEPS_SECS[(attempt as usize).min(BACKOFF_STEPS_SECS.len() - 1)]
    }

    pub fn parse_log_line(line: &str) -> (bool, Option<String>) {
        let lower = line.to_ascii_lowercase();
        if lower.contains("disconnect") || lower.contains("error code") || lower.contains("kicked") || lower.contains("lost connection") || lower.contains("same account launched") {
            let code = line.split("Error Code").nth(1).or_else(|| line.split("error code").nth(1)).map(|s| {
                s.trim_start_matches(|c: char| !c.is_ascii_digit()).chars().take_while(|c| c.is_ascii_digit()).collect::<String>()
            }).filter(|s| !s.is_empty());
            return (true, code);
        }
        (false, None)
    }

    pub fn scan_latest_player_log_error() -> (bool, Option<String>) {
        let Ok(local_app_data) = std::env::var("LOCALAPPDATA") else { return (false, None); };
        let log_dir = PathBuf::from(local_app_data).join("Roblox").join("logs");
        let Ok(entries) = std::fs::read_dir(&log_dir) else { return (false, None); };
        let Some(entry) = entries.flatten().filter(|e| {
            let n = e.file_name().to_string_lossy().to_ascii_lowercase();
            n.contains("player") && n.ends_with(".log")
        }).max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok()) else { return (false, None); };
        let Ok(content) = std::fs::read_to_string(entry.path()) else { return (false, None); };
        for line in content.lines().rev().take(40) {
            let (matched, code) = parse_log_line(line);
            if matched { return (true, code); }
        }
        (false, None)
    }

    pub fn build_protocol_uri(target: &JoinTarget) -> String {
        let mut uri = format!("roblox://experiences/start?placeId={}", target.place_id);
        if target.launch_mode != "place_only" {
            if let Some(ref jid) = target.job_id { if !jid.trim().is_empty() { uri.push_str(&format!("&gameInstanceId={}", jid)); } }
            if let Some(ref code) = target.private_link_code { if !code.trim().is_empty() { uri.push_str(&format!("&linkCode={}", code)); } }
        }
        uri
    }

    #[derive(Default)]
    pub struct RejoinSupervisor {
        pub unhealthy_hits: HashMap<u32, u32>,
        pub rejoin_attempts: HashMap<u64, u32>,
        pub in_flight: HashSet<u64>,
        pub next_retry_at: HashMap<u64, Instant>,
    }

    impl RejoinSupervisor {
        pub fn record_snapshot(&mut self, snap: &ClientSnapshot, account_id: u64, confirm_hits: u32) -> bool {
            let threshold = if confirm_hits == 0 { CONFIRM_HITS } else { confirm_hits };
            if snap.in_game && !snap.error_matched { self.unhealthy_hits.remove(&snap.pid); return false; }
            let hits = self.unhealthy_hits.entry(snap.pid).or_insert(0);
            *hits += 1;
            *hits >= threshold && !self.in_flight.contains(&account_id)
        }

        pub fn try_begin_rejoin(&mut self, account_id: u64, now: Instant) -> Option<Duration> {
            if self.in_flight.contains(&account_id) { return None; }
            if let Some(&retry_at) = self.next_retry_at.get(&account_id) { if now < retry_at { return None; } }
            self.in_flight.insert(account_id);
            let attempt = *self.rejoin_attempts.get(&account_id).unwrap_or(&0);
            let delay = Duration::from_secs(compute_backoff_secs(attempt));
            self.rejoin_attempts.insert(account_id, attempt + 1);
            self.next_retry_at.insert(account_id, now + delay);
            Some(delay)
        }

        pub fn finish_rejoin(&mut self, account_id: u64) { self.in_flight.remove(&account_id); }

        pub fn reset_if_stable(&mut self, account_id: u64, stable_elapsed: Duration, grace: Duration) -> bool {
            if stable_elapsed >= grace {
                self.rejoin_attempts.remove(&account_id);
                self.next_retry_at.remove(&account_id);
                return true;
            }
            false
        }
    }
}
