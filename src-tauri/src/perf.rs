use std::collections::{HashMap, HashSet};

pub const MIN_CAP_PCT: f64 = 0.5;
pub const MAX_CAP_PCT: f64 = 12.5;

pub fn clamp_cpu_cap_rate(pct: f64) -> u32 {
    let clamped = pct.clamp(MIN_CAP_PCT, MAX_CAP_PCT);
    (clamped * 100.0).round() as u32
}

pub fn split_core_masks(total_cores: usize, count: usize) -> Vec<usize> {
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

pub fn cleanup_stale_pids<V>(map: &mut HashMap<u32, V>, alive: &HashSet<u32>) -> usize {
    let before = map.len();
    map.retain(|pid, _| alive.contains(pid));
    before.saturating_sub(map.len())
}

#[cfg(target_os = "windows")]
pub struct JobObjectGuard {
    handle: *mut core::ffi::c_void,
}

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

    pub fn assign_pid(&self, pid: u32) -> bool {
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
pub fn set_eco_qos(pid: u32, enable: bool) -> bool {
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
pub struct PerfManager {
    #[cfg(target_os = "windows")]
    job: Option<JobObjectGuard>,
    assigned_pids: HashMap<u32, ()>,
    last_cap_rate: Option<u32>,
}

impl PerfManager {
    pub fn tick(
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
            let _masks = split_core_masks(cores, alive_pids.len());
        }
    }
}
