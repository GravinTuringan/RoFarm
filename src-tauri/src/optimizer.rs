use serde::Serialize;

#[derive(Serialize, Clone)]
pub struct OptimizationReport {
    pub total_found: usize,
    pub throttled: usize,
    pub restored: usize,
    pub trimmed_ram: usize,
}

#[cfg(target_os = "windows")]
pub fn optimize_roblox_processes(enabled: bool) -> Result<OptimizationReport, String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, SetPriorityClass, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        PROCESS_QUERY_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_QUOTA,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    let mut report = OptimizationReport {
        total_found: 0,
        throttled: 0,
        restored: 0,
        trimmed_ram: 0,
    };

    unsafe {
        let fg_hwnd = GetForegroundWindow();
        let mut fg_pid: u32 = 0;
        if !fg_hwnd.is_null() {
            GetWindowThreadProcessId(fg_hwnd, &mut fg_pid);
        }

        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err("Failed to create process snapshot".to_string());
        }

        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe_name = OsString::from_wide(&entry.szExeFile[..len])
                    .to_string_lossy()
                    .to_lowercase();

                if exe_name == "robloxplayerbeta.exe" {
                    report.total_found += 1;
                    let pid = entry.th32ProcessID;
                    let is_focused = pid == fg_pid && fg_pid != 0;

                    let access = PROCESS_QUERY_INFORMATION
                        | PROCESS_SET_INFORMATION
                        | PROCESS_SET_QUOTA;
                    let handle = OpenProcess(access, 0, pid);

                    if !handle.is_null() {
                        if enabled && !is_focused {
                            if SetPriorityClass(handle, IDLE_PRIORITY_CLASS) != 0 {
                                report.throttled += 1;
                            }
                            if K32EmptyWorkingSet(handle) != 0 {
                                report.trimmed_ram += 1;
                            }
                        } else {
                            if SetPriorityClass(handle, NORMAL_PRIORITY_CLASS) != 0 {
                                report.restored += 1;
                            }
                        }
                        CloseHandle(handle);
                    }
                }

                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }

        CloseHandle(snapshot);
    }

    Ok(report)
}

#[cfg(not(target_os = "windows"))]
pub fn optimize_roblox_processes(_enabled: bool) -> Result<OptimizationReport, String> {
    Ok(OptimizationReport {
        total_found: 0,
        throttled: 0,
        restored: 0,
        trimmed_ram: 0,
    })
}
