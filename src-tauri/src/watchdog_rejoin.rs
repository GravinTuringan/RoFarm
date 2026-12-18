use crate::automation_state::JoinTarget;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const CONFIRM_HITS: u32 = 2;
const BACKOFF_STEPS_SECS: [u64; 5] = [15, 30, 60, 120, 300];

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
    let idx = (attempt as usize).min(BACKOFF_STEPS_SECS.len() - 1);
    BACKOFF_STEPS_SECS[idx]
}

pub fn parse_log_line(line: &str) -> (bool, Option<String>) {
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

pub fn scan_latest_player_log_error() -> (bool, Option<String>) {
    let Ok(local_app_data) = std::env::var("LOCALAPPDATA") else {
        return (false, None);
    };
    let log_dir = PathBuf::from(local_app_data).join("Roblox").join("logs");
    let Ok(entries) = std::fs::read_dir(&log_dir) else {
        return (false, None);
    };

    let latest = entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.contains("player") && name.ends_with(".log")
        })
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());

    let Some(entry) = latest else {
        return (false, None);
    };
    let Ok(content) = std::fs::read_to_string(entry.path()) else {
        return (false, None);
    };

    for line in content.lines().rev().take(40) {
        let (matched, code) = parse_log_line(line);
        if matched {
            return (true, code);
        }
    }
    (false, None)
}

pub fn build_protocol_uri(target: &JoinTarget) -> String {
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
pub struct RejoinSupervisor {
    pub unhealthy_hits: HashMap<u32, u32>,
    pub rejoin_attempts: HashMap<u64, u32>,
    pub in_flight: HashSet<u64>,
    pub next_retry_at: HashMap<u64, Instant>,
}

impl RejoinSupervisor {
    pub fn record_snapshot(&mut self, snap: &ClientSnapshot, account_id: u64, confirm_hits: u32) -> bool {
        let threshold = if confirm_hits == 0 { CONFIRM_HITS } else { confirm_hits };
        if snap.in_game && !snap.error_matched {
            self.unhealthy_hits.remove(&snap.pid);
            return false;
        }
        let hits = self.unhealthy_hits.entry(snap.pid).or_insert(0);
        *hits += 1;
        *hits >= threshold && !self.in_flight.contains(&account_id)
    }

    pub fn try_begin_rejoin(&mut self, account_id: u64, now: Instant) -> Option<Duration> {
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

    pub fn finish_rejoin(&mut self, account_id: u64) {
        self.in_flight.remove(&account_id);
    }

    pub fn reset_if_stable(&mut self, account_id: u64, stable_elapsed: Duration, grace: Duration) -> bool {
        if stable_elapsed >= grace {
            self.rejoin_attempts.remove(&account_id);
            self.next_retry_at.remove(&account_id);
            return true;
        }
        false
    }
}
