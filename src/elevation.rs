//! Optional 1-click elevated mode via Windows Task Scheduler (`\Strom-Widget\Elevated`),
//! zero permanent Windows services, zero kernel drivers, 100% clean-room MIT.
//!
//! - Default launch stays 100% Zero-Admin.
//! - When opted in via Settings or the Network hover card CTA, a single UAC prompt creates
//!   a Task Scheduler entry (`RunLevel = HighestAvailable`) pointing to this portable EXE.
//! - While elevated, external URLs and folders are spawned strictly **unelevated** at Medium IL
//!   via `GetShellWindow()` (`explorer.exe`) token duplication so browsers never run as Admin.

use std::fs::OpenOptions;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_CANCELLED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::{
    DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TokenElevation, TokenPrimary,
    TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetSystemWindowsDirectoryW};
use windows::Win32::System::Threading::{
    CreateProcessWithTokenW, GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
    WaitForSingleObject, CREATE_PROCESS_LOGON_FLAGS, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, SW_HIDE};

pub const TASK_NAME: &str = r"\Strom-Widget\Elevated";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Resolves the canonical Windows directory (`C:\Windows`) without trusting `WINDIR` env var.
fn system_windows_dir() -> String {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemWindowsDirectoryW(Some(&mut buf)) } as usize;
    if len > 0 && len < buf.len() {
        String::from_utf16_lossy(&buf[..len])
    } else {
        r"C:\Windows".to_string()
    }
}

/// Resolves a binary inside `System32` (`C:\Windows\System32\schtasks.exe`) to prevent
/// binary planting next to the portable executable.
fn system32_exe(name: &str) -> String {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    let base = if len > 0 && len < buf.len() {
        String::from_utf16_lossy(&buf[..len])
    } else {
        format!(r"{}\System32", system_windows_dir())
    };
    format!("{base}\\{name}")
}

/// Escapes a folder/URL/file target safely for `CommandLineToArgvW` inside `explorer.exe`,
/// doubling any trailing backslashes (like `C:\` or `G:\dir\`) so they never escape the closing quote.
pub fn quote_explorer_arg(path: &str) -> String {
    let cleaned = path.replace('"', "");
    let trailing_bs = cleaned.bytes().rev().take_while(|&b| b == b'\\').count();
    if trailing_bs > 0 {
        let mut out = String::with_capacity(cleaned.len() + trailing_bs + 2);
        out.push('"');
        out.push_str(&cleaned);
        for _ in 0..trailing_bs {
            out.push('\\');
        }
        out.push('"');
        out
    } else {
        format!("\"{cleaned}\"")
    }
}

/// Validates an absolute local drive path and formats `/select,"<path>"` for `explorer.exe`.
/// Rejects empty strings, control characters, embedded quotes, non-absolute paths, and UNC
/// network paths (`\\server\share\...`, `\\?\UNC\...`) to prevent outbound SMB/NTLMv2 leaks.
/// Strips a leading extended-length drive prefix (`\\?\C:\...` -> `C:\...`) before quoting.
pub(crate) fn format_explorer_select_arg(exe_path: &str) -> Option<String> {
    if exe_path.is_empty()
        || exe_path.chars().any(|c| c.is_control())
        || exe_path.contains('"')
    {
        return None;
    }
    let normalized = exe_path.strip_prefix(r"\\?\").unwrap_or(exe_path);
    if normalized.starts_with(r"\\") || normalized.starts_with("//") {
        return None;
    }
    let bytes = normalized.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || (bytes[2] != b'\\' && bytes[2] != b'/')
    {
        return None;
    }
    if !Path::new(normalized).is_absolute() {
        return None;
    }
    Some(format!("/select,{}", quote_explorer_arg(normalized)))
}

struct OwnedHandle(HANDLE);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Returns `true` when the current process runs with an elevated administrator token.
pub fn is_elevated() -> bool {
    let mut token = HANDLE::default();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok.is_err() || token.is_invalid() {
        return false;
    }
    let _guard = OwnedHandle(token);
    let mut elev = TOKEN_ELEVATION::default();
    let mut ret_len: u32 = 0;
    let res = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    };
    res.is_ok() && elev.TokenIsElevated != 0
}

/// Checks whether the `\Strom-Widget\Elevated` Task Scheduler entry exists.
pub fn is_elevated_task_installed() -> bool {
    Command::new(system32_exe("schtasks.exe"))
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

/// Returns `true` only when `\Strom-Widget\Elevated` exists AND contains a `<LogonTrigger>`.
pub fn elevated_task_has_logon_trigger() -> bool {
    let Ok(out) = Command::new(system32_exe("schtasks.exe"))
        .args(["/Query", "/TN", TASK_NAME, "/XML"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    String::from_utf8_lossy(&out.stdout).contains("<LogonTrigger")
}

/// Escapes text safely for XML attribute/element bodies.
pub fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Builds a Task Scheduler 1.2 XML definition targeting `exe_path` with `HighestAvailable`
/// run level, no execution time limit, battery-safe flags, and an optional logon trigger.
pub fn build_elevated_task_xml(exe_path: &str, with_logon_trigger: bool) -> String {
    let escaped_exe = xml_escape(exe_path);
    let work_dir = Path::new(exe_path)
        .parent()
        .map(|p| xml_escape(&p.display().to_string()))
        .unwrap_or_default();
    let triggers = if with_logon_trigger {
        "  <Triggers>\r\n    <LogonTrigger>\r\n      <Enabled>true</Enabled>\r\n      <Delay>PT2S</Delay>\r\n    </LogonTrigger>\r\n  </Triggers>\r\n"
    } else {
        "  <Triggers />\r\n"
    };
    let work_dir_xml = if work_dir.is_empty() {
        String::new()
    } else {
        format!("      <WorkingDirectory>{work_dir}</WorkingDirectory>\r\n")
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
  <RegistrationInfo>\r\n\
    <Description>Strom-Widget elevated launcher (optional ETW per-app network rates &amp; full icons)</Description>\r\n\
  </RegistrationInfo>\r\n\
{triggers}\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
      <LogonType>InteractiveToken</LogonType>\r\n\
      <RunLevel>HighestAvailable</RunLevel>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <AllowHardTerminate>true</AllowHardTerminate>\r\n\
    <StartWhenAvailable>false</StartWhenAvailable>\r\n\
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
    <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
    <Enabled>true</Enabled>\r\n\
    <Hidden>false</Hidden>\r\n\
    <RunOnlyIfIdle>false</RunOnlyIfIdle>\r\n\
    <WakeToRun>false</WakeToRun>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <Priority>7</Priority>\r\n\
  </Settings>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec>\r\n\
      <Command>{escaped_exe}</Command>\r\n\
      <Arguments>--elevated-launch</Arguments>\r\n\
{work_dir_xml}\
    </Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    )
}

/// Writes UTF-16 LE BOM XML exclusively (`create_new(true)`) into `<Windows>\Temp`
/// (Admin-protected directory, preventing `%TEMP%` symlink/TOCTOU attacks) and registers
/// `\Strom-Widget\Elevated`. Must be called from an elevated process.
/// Note: HKCU Run autostart key is managed by the invoking unelevated parent so over-the-shoulder
/// UAC never mutates the wrong user's HKCU hive.
pub fn install_elevated_task_direct(exe_path: &str, with_logon_trigger: bool) -> Result<(), String> {
    let xml = build_elevated_task_xml(exe_path, with_logon_trigger);
    let mut bytes = Vec::with_capacity(2 + xml.len() * 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]); // UTF-16 LE BOM required by schtasks.exe
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }

    let admin_temp = Path::new(&system_windows_dir()).join("Temp");
    let pid = std::process::id();
    let mut tmp_path = None;
    for attempt in 0..5u64 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let candidate = admin_temp.join(format!("strom-widget-task-{pid}-{nanos}-{attempt}.xml"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut f) => {
                let wr = f.write_all(&bytes);
                drop(f);
                if let Err(e) = wr {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(format!("write task XML failed: {e}"));
                }
                tmp_path = Some(candidate);
                break;
            }
            Err(_) => continue,
        }
    }
    let Some(tmp_path) = tmp_path else {
        return Err("failed to create exclusive task XML in Windows\\Temp".into());
    };

    let tmp_str = tmp_path.to_string_lossy().to_string();
    let out = Command::new(system32_exe("schtasks.exe"))
        .args(["/Create", "/TN", TASK_NAME, "/XML", &tmp_str, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let _ = std::fs::remove_file(&tmp_path);

    let out = out.map_err(|e| format!("schtasks.exe failed: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("schtasks create failed ({}): {}", out.status, stderr.trim()));
    }
    Ok(())
}

/// Removes `\Strom-Widget\Elevated`. Must be called from an elevated process.
/// Note: HKCU Run autostart restoration is performed by the invoking user's process.
pub fn remove_elevated_task_direct() -> Result<(), String> {
    let out = Command::new(system32_exe("schtasks.exe"))
        .args(["/Delete", "/TN", TASK_NAME, "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("schtasks.exe failed: {e}"))?;
    // Treat "not found" as already removed so toggling off never gets stuck.
    if !out.status.success() && is_elevated_task_installed() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("schtasks delete failed ({}): {}", out.status, stderr.trim()));
    }
    Ok(())
}

/// Runs this same executable once via UAC (`lpVerb = "runas"`) with helper `args`.
/// Returns `Ok(true)` if helper exited 0, `Ok(false)` if the user cancelled UAC.
pub fn run_elevated_helper(args: &str) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let exe_wide: Vec<u16> = exe
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let args_wide: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe_wide.as_ptr()),
        lpParameters: PCWSTR(args_wide.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };

    if let Err(e) = unsafe { ShellExecuteExW(&mut sei) } {
        let last = unsafe { GetLastError() };
        if last == ERROR_CANCELLED || e.code().0 as u32 == 0x8007_04C7 {
            return Ok(false);
        }
        return Err(format!("UAC helper launch failed: {e}"));
    }
    if sei.hProcess.is_invalid() || sei.hProcess.0.is_null() {
        return Err("UAC helper returned no process handle".into());
    }
    let _proc_guard = OwnedHandle(sei.hProcess);
    let wait = unsafe { WaitForSingleObject(sei.hProcess, 30_000) };
    if wait.0 != 0 {
        return Err("UAC helper timed out".into());
    }
    let mut exit_code: u32 = 1;
    unsafe {
        let _ = GetExitCodeProcess(sei.hProcess, &mut exit_code);
    }
    if exit_code == 0 {
        Ok(true)
    } else {
        Err(format!("UAC helper exited with code {exit_code}"))
    }
}

/// Launches the registered elevated Task Scheduler entry without a UAC prompt.
pub fn launch_via_scheduled_task() -> bool {
    Command::new(system32_exe("schtasks.exe"))
        .args(["/Run", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

/// Spawns `exe_path` with `args` at normal Medium IL by duplicating `explorer.exe`'s shell token
/// when currently elevated (falls back to normal `Command` if not elevated or token copy fails).
pub fn spawn_unelevated_exe(exe_path: &str, args: &str) -> bool {
    if !is_elevated() {
        let mut cmd = Command::new(exe_path);
        if !args.is_empty() {
            for tok in args.split_whitespace() {
                cmd.arg(tok);
            }
        }
        cmd.creation_flags(CREATE_NO_WINDOW);
        return cmd.spawn().is_ok();
    }

    unsafe {
        let shell_hwnd = GetShellWindow();
        if shell_hwnd.0.is_null() {
            return false;
        }
        let mut shell_pid: u32 = 0;
        GetWindowThreadProcessId(shell_hwnd, Some(&mut shell_pid));
        if shell_pid == 0 {
            return false;
        }
        let Ok(shell_proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, shell_pid)
        else {
            return false;
        };
        let _proc_guard = OwnedHandle(shell_proc);
        let mut shell_tok = HANDLE::default();
        if OpenProcessToken(shell_proc, TOKEN_DUPLICATE, &mut shell_tok).is_err()
            || shell_tok.is_invalid()
        {
            return false;
        }
        let _tok_guard = OwnedHandle(shell_tok);
        let mut primary_tok = HANDLE::default();
        let dup_access = TOKEN_ASSIGN_PRIMARY
            | TOKEN_DUPLICATE
            | TOKEN_QUERY
            | TOKEN_ADJUST_DEFAULT
            | TOKEN_ADJUST_SESSIONID;
        if DuplicateTokenEx(
            shell_tok,
            dup_access,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary_tok,
        )
        .is_err()
            || primary_tok.is_invalid()
        {
            return false;
        }
        let _prim_guard = OwnedHandle(primary_tok);

        let full_cmd = if args.is_empty() {
            format!("\"{exe_path}\"")
        } else {
            format!("\"{exe_path}\" {args}")
        };
        let mut cmd_wide: Vec<u16> = full_cmd.encode_utf16().chain(std::iter::once(0)).collect();
        let work_dir_wide: Option<Vec<u16>> = Path::new(exe_path).parent().map(|p| {
            p.to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect()
        });
        let si = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        let res = CreateProcessWithTokenW(
            primary_tok,
            CREATE_PROCESS_LOGON_FLAGS(0),
            PCWSTR::null(),
            PWSTR(cmd_wide.as_mut_ptr()),
            windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(0),
            None,
            work_dir_wide
                .as_ref()
                .map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr())),
            &si,
            &mut pi,
        );
        if res.is_ok() {
            if !pi.hThread.is_invalid() && pi.hThread != INVALID_HANDLE_VALUE {
                let _ = CloseHandle(pi.hThread);
            }
            if !pi.hProcess.is_invalid() && pi.hProcess != INVALID_HANDLE_VALUE {
                let _ = CloseHandle(pi.hProcess);
            }
            true
        } else {
            false
        }
    }
}

/// Opens an `http(s)://` URL or local folder path strictly **unelevated** so clicking a link
/// while Strom-Widget runs in Admin mode never launches an Administrator browser or Explorer.
pub fn open_url_unelevated(target: &str) -> bool {
    if !is_elevated() {
        return open::that_detached(target).is_ok();
    }
    let explorer = format!("{}\\explorer.exe", system_windows_dir());
    let quoted = quote_explorer_arg(target);
    spawn_unelevated_exe(&explorer, &quoted)
}

/// Opens Windows Explorer highlighting `exe_path` strictly **unelevated** (Medium IL).
/// Uses `CommandExt::raw_arg` when unelevated and `CreateProcessWithTokenW` when elevated so
/// paths containing spaces (e.g. `C:\Program Files\App\a.exe`) are never split.
pub fn open_file_location_unelevated(exe_path: &str) -> bool {
    let Some(select_arg) = format_explorer_select_arg(exe_path) else {
        return false;
    };
    let explorer = format!("{}\\explorer.exe", system_windows_dir());
    if !is_elevated() {
        return Command::new(&explorer).raw_arg(&select_arg).spawn().is_ok();
    }
    spawn_unelevated_exe(&explorer, &select_arg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escape_and_task_xml_generation_handle_special_chars_and_autostart_trigger() {
        let raw = r#"C:\Tools\A & B <Test> "1"'2\Strom-Widget.exe"#;
        let escaped = xml_escape(raw);
        assert_eq!(
            escaped,
            r"C:\Tools\A &amp; B &lt;Test&gt; &quot;1&quot;&apos;2\Strom-Widget.exe"
        );

        let xml_no_trigger = build_elevated_task_xml(raw, false);
        assert!(xml_no_trigger.contains("encoding=\"UTF-16\""));
        assert!(xml_no_trigger.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml_no_trigger.contains("<Triggers />"));
        assert!(xml_no_trigger.contains("<Arguments>--elevated-launch</Arguments>"));
        assert!(xml_no_trigger.contains(&escaped));
        assert!(xml_no_trigger.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml_no_trigger.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));

        let xml_with_trigger = build_elevated_task_xml(r"G:\Übung\Strom-Widget.exe", true);
        assert!(xml_with_trigger.contains("<LogonTrigger>"));
        assert!(xml_with_trigger.contains("<Delay>PT2S</Delay>"));
        assert!(xml_with_trigger.contains("<WorkingDirectory>G:\\Übung</WorkingDirectory>"));
    }

    #[test]
    fn is_elevated_runs_safely() {
        let _ = is_elevated();
        assert!(system32_exe("schtasks.exe").to_ascii_lowercase().ends_with(r"\schtasks.exe"));
        assert_eq!(quote_explorer_arg(r"C:\"), r#""C:\\""#);
        assert_eq!(quote_explorer_arg(r"G:\dir\"), r#""G:\dir\\""#);
        assert_eq!(quote_explorer_arg("https://localhost:3000/"), "\"https://localhost:3000/\"");
    }

    #[test]
    fn open_file_location_validates_paths_and_preserves_spaces() {
        // Space paths are quoted verbatim inside `/select,"..."` (never split on whitespace).
        assert_eq!(
            quote_explorer_arg(r"C:\Program Files\App\a.exe"),
            r#""C:\Program Files\App\a.exe""#
        );
        assert_eq!(
            format_explorer_select_arg(r"C:\Program Files\App\a.exe"),
            Some(r#"/select,"C:\Program Files\App\a.exe""#.to_string())
        );
        // Extended-length local drive prefix `\\?\C:\...` is normalized to `C:\...`.
        assert_eq!(
            format_explorer_select_arg(r"\\?\C:\Program Files\App\a.exe"),
            Some(r#"/select,"C:\Program Files\App\a.exe""#.to_string())
        );

        // Negative cases: empty, relative, drive-relative, UNC/SMB, device paths, quotes, and control chars.
        for bad in [
            "",
            "   ",
            "notepad.exe",
            r".\app.exe",
            r"..\Windows\notepad.exe",
            r"C:relative.exe",
            r"\Windows\notepad.exe",
            r"\\server\share\a.exe",
            r"\\?\UNC\server\share\a.exe",
            r"\\.\C:\Windows\notepad.exe",
            "//server/share/a.exe",
            "C:\\Program Files\\\"evil\"\\a.exe",
            "C:\\Program Files\\App\\a.exe\r\n",
            "C:\\Program Files\\App\\a\0.exe",
            "C:\\Program Files\\App\\a\t.exe",
        ] {
            assert!(
                format_explorer_select_arg(bad).is_none(),
                "expected invalid path '{bad:?}' to be rejected"
            );
            assert!(
                !open_file_location_unelevated(bad),
                "open_file_location_unelevated must return false for '{bad:?}'"
            );
        }
    }
}
