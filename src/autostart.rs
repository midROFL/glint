// Starting with Windows, at high priority and without administrator rights.
//
// A sign-in task is used because Windows delays ordinary startup apps. If
// Windows refuses the task, the ordinary startup list is used instead.

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VARIANT;

const run_key: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const name: PCWSTR = w!("Glint");
// only auto-start passes this, so opening it by hand stays at normal priority
pub const flag: &str = "--high";
pub const turn_on: &str = "--autostart";

pub fn raise_priority() {
    unsafe {
        let _ = SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn task_xml(exe: &str, user: &str) -> String {
    let (exe, user) = (escape(exe), escape(user));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Glint when you sign in.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>{flag}</Arguments></Exec></Actions>
</Task>"#
    )
}

fn definition() -> Option<String> {
    let exe = std::env::current_exe().ok()?.to_string_lossy().to_string();
    let user =
        format!("{}\\{}", std::env::var("USERDOMAIN").ok()?, std::env::var("USERNAME").ok()?);
    Some(task_xml(&exe, &user))
}

fn folder() -> Result<ITaskFolder> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_ALL)?;
        let none = VARIANT::default();
        s.Connect(&none, &none, &none, &none)?;
        s.GetFolder(&BSTR::from("\\"))
    }
}

fn register() -> Result<()> {
    let xml = definition().ok_or_else(|| Error::from(E_FAIL))?;
    let none = VARIANT::default();
    unsafe {
        folder()?.RegisterTask(
            &BSTR::from("Glint"),
            &BSTR::from(xml.as_str()),
            TASK_CREATE_OR_UPDATE.0,
            &none,
            &none,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &none,
        )?;
    }
    Ok(())
}

fn has_task() -> bool {
    unsafe {
        folder()
            .and_then(|f| f.GetTask(&BSTR::from("Glint")))
            .and_then(|t| t.Enabled())
            .is_ok_and(|on| on.as_bool())
    }
}

fn has_run_entry() -> bool {
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, run_key, name, RRF_RT_REG_SZ, None, None, None)
            == ERROR_SUCCESS
    }
}

fn remove_run_entry() {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, run_key, name);
    }
}

fn add_run_entry() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let line: Vec<u16> =
        format!("\"{}\" {flag}", exe.display()).encode_utf16().chain([0]).collect();
    unsafe {
        let bytes = line.len() as u32 * 2;
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            run_key,
            name,
            REG_SZ.0,
            Some(line.as_ptr() as *const _),
            bytes,
        );
    }
}

pub fn enabled() -> bool {
    has_task() || has_run_entry()
}

pub fn set(on: bool) {
    if !on {
        if has_task() {
            unsafe {
                let _ = folder().and_then(|f| f.DeleteTask(&BSTR::from("Glint"), 0));
            }
        }
        remove_run_entry();
    } else if register().is_ok() {
        remove_run_entry(); // never both
    } else {
        add_run_entry();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_is_safe_and_unlimited() {
        let x = task_xml(r"C:\A & B\<glint>.exe", "PC\\me");
        assert!(x.contains(r"<Command>C:\A &amp; B\&lt;glint&gt;.exe</Command>"));
        assert!(x.contains("<Arguments>--high</Arguments>"));
        assert!(x.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(x.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    }
}
