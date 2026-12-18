use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct OptimizationReport {
    pub enabled: bool,
    pub matched_processes: usize,
    pub updated_processes: usize,
    pub failed_processes: usize,
    pub working_set_trimmed: usize,
    pub notes: Vec<String>,
}

#[cfg(target_os = "windows")]
pub fn optimize_roblox_processes(enabled: bool) -> Result<OptimizationReport, String> {
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, SetPriorityClass, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA,
    };

    let mut report = OptimizationReport {
        enabled,
        matched_processes: 0,
        updated_processes: 0,
        failed_processes: 0,
        working_set_trimmed: 0,
        notes: Vec::new(),
    };

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return Err("CreateToolhelp32Snapshot failed".to_string());
        }

        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe_name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();

                if exe_name == "robloxplayerbeta.exe" {
                    report.matched_processes += 1;
                    let pid = entry.th32ProcessID;
                    let handle = OpenProcess(
                        PROCESS_SET_INFORMATION | PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION,
                        0,
                        pid,
                    );

                    if handle.is_null() {
                        report.failed_processes += 1;
                    } else {
                        let priority = if enabled {
                            IDLE_PRIORITY_CLASS
                        } else {
                            NORMAL_PRIORITY_CLASS
                        };
                        if SetPriorityClass(handle, priority) != 0 {
                            report.updated_processes += 1;
                        } else {
                            report.failed_processes += 1;
                        }

                        if enabled && K32EmptyWorkingSet(handle) != 0 {
                            report.working_set_trimmed += 1;
                        }
                        CloseHandle(handle);
                    }
                }

                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }

        CloseHandle(snap);
    }

    if enabled {
        report.notes.push(
            "Applied IDLE priority and trimmed working sets for matching RobloxPlayerBeta.exe processes."
                .to_string(),
        );
    } else {
        report.notes
            .push("Restored NORMAL priority for matching RobloxPlayerBeta.exe processes.".to_string());
    }

    Ok(report)
}

#[cfg(not(target_os = "windows"))]
pub fn optimize_roblox_processes(enabled: bool) -> Result<OptimizationReport, String> {
    Ok(OptimizationReport {
        enabled,
        matched_processes: 0,
        updated_processes: 0,
        failed_processes: 0,
        working_set_trimmed: 0,
        notes: vec!["Resource optimization is only supported on Windows.".to_string()],
    })
}
