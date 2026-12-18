use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AutomationConfig {
    // Watchdog & Rejoin
    pub watchdog_enabled: bool,
    pub watchdog_interval_sec: u64,
    pub watchdog_confirm_hits: u32,
    pub watchdog_heartbeat_grace_sec: u64,
    pub rejoin_stable_reset_sec: u64,
    pub rejoin_max_attempts: u32,

    // Anti-AFK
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

    // Performance
    pub perf_hard_cpu_cap_enabled: bool,
    pub perf_cap_per_client_pct: f64, // clamped 0.5..=12.5
    pub perf_priority_class: u32,
    pub perf_core_split_enabled: bool,
    pub perf_eco_qos_enabled: bool,
    pub perf_ram_trim_enabled: bool,
    pub perf_mute_unfocused: bool,

    // Framing
    pub framing_hide_title_bars: bool,
    pub framing_respect_fullscreen: bool,

    // Background Parking
    pub parking_enabled: bool,
}

impl Default for AutomationConfig {
    fn default() -> Self {
        Self {
            watchdog_enabled: false,
            watchdog_interval_sec: 10,
            watchdog_confirm_hits: 2,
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
            perf_priority_class: 0x0000_0040, // IDLE_PRIORITY_CLASS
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
pub struct JoinTarget {
    pub account_id: u64,
    pub place_id: u64,
    pub job_id: Option<String>,
    pub private_link_code: Option<String>,
    pub launch_mode: String, // "protocol" | "place_only" | "ticket"
    pub last_joined_at: u64,
    pub stable_since: Option<u64>,
}

pub struct SharedAutomation {
    /// Global coordination lock across align, parking, Anti-AFK, Watchdog, and rejoin.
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
