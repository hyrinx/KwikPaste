//! 开机自启与管理员启动共用的用户级计划任务。
//!
//! 任务 XML 就是唯一状态来源：
//! - 带 `<LogonTrigger>` 即开机自启；
//! - `RunLevel` 是 `HighestAvailable` 即管理员权限启动，否则普通权限；
//! - `<Command>` 是任务归属的 exe，只有指向当前 exe 才算本实例的状态（[`AdminTask::state_for`]）；
//! - Action 固定带 `--kwikpaste-admin-restarted`，防止提权循环。
//!
//! 提权相关的进程侧能力（令牌检测、UAC 拉起、重启标记）在 [`super::admin`]。
//! 开发版、自测任务名由 identifier 派生，绝不碰本机已安装应用的任务。

use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Globalization::{CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::PWSTR;

use super::admin::ADMIN_RESTARTED_ARG;
use crate::autostart::AUTO_LAUNCH_ARG;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 计划任务定义：登录自启与权限等级。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskSpec {
    pub auto_start: bool,
    pub run_as_admin: bool,
}

/// 开机自启与提权共用的计划任务。
pub struct AdminTask {
    name: String,
}

impl AdminTask {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// 任务存在，指向 `exe`，且触发器与权限等级都符合 `spec`。
    pub fn is_ready(&self, exe: &Path, spec: TaskSpec) -> bool {
        self.state_for(exe) == Some(spec)
    }

    /// 任务指向 `exe` 时的当前定义（开机自启来自 `<LogonTrigger>`，管理员启动来自
    /// `<RunLevel>`）；任务不存在或指向其他路径返回 `None`。系统状态即唯一真相源。
    pub fn state_for(&self, exe: &Path) -> Option<TaskSpec> {
        let xml = self.exported_xml()?;
        matches_command(&xml, exe).then(|| TaskSpec {
            auto_start: xml.contains("<LogonTrigger>"),
            run_as_admin: xml.contains(run_level(true)),
        })
    }

    /// （重）建任务：按同名删掉旧的，再按 `spec` 新建。`LeastPrivilege` 普通权限即可，
    /// `HighestAvailable` 需要调用方已提权。
    pub fn create(&self, exe: &Path, spec: TaskSpec) -> io::Result<()> {
        let sid = current_user_sid()?;
        let xml =
            std::env::temp_dir().join(format!("kwikpaste-admin-task-{}.xml", std::process::id()));
        std::fs::write(&xml, utf16le_with_bom(&task_xml(exe, spec, &sid)))?;
        let _ = schtasks(&["/Delete", "/TN", &self.name, "/F"]);
        let created = Command::new("schtasks")
            .args(["/Create", "/TN", &self.name, "/XML"])
            .arg(&xml)
            .arg("/F")
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = std::fs::remove_file(&xml);
        let created = created?;
        if created.status.success() {
            return Ok(());
        }

        Err(io::Error::other(format!(
            "schtasks /Create failed: {}",
            decode_output(&created.stderr).unwrap_or_default().trim()
        )))
    }

    /// 删任务；本来就没有也算成功。
    pub fn delete(&self) -> io::Result<()> {
        if !self.exists() {
            return Ok(());
        }
        let output = schtasks(&["/Delete", "/TN", &self.name, "/F"])?;
        if output.status.success() {
            return Ok(());
        }

        Err(io::Error::other(format!(
            "schtasks /Delete failed: {}",
            decode_output(&output.stderr).unwrap_or_default().trim()
        )))
    }

    /// `/I` 忽略任务条件：老任务带「仅接通电源时启动」时 `/Run` 会静默跳过却仍返回成功。
    fn run(&self) -> bool {
        schtasks(&["/Run", "/I", "/TN", &self.name]).is_ok_and(|output| output.status.success())
    }

    fn exists(&self) -> bool {
        schtasks(&["/Query", "/TN", &self.name]).is_ok_and(|output| output.status.success())
    }

    fn exported_xml(&self) -> Option<String> {
        let output = schtasks(&["/Query", "/TN", &self.name, "/XML"]).ok()?;
        if !output.status.success() {
            return None;
        }
        decode_output(&output.stdout)
    }
}

/// schtasks 重定向输出跟随控制台代码页（中文系统为 GBK），不是 UTF-8；XML 也可能是带 BOM 的
/// UTF-16。逐种尝试，避免含中文的路径比较失败。
fn decode_output(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16_string(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16_string(rest, u16::from_be_bytes);
    }
    if bytes.len() >= 2 && bytes.len().is_multiple_of(2) {
        let looks_utf16 = bytes.chunks_exact(2).all(|chunk| {
            matches!(
                u16::from_le_bytes([chunk[0], chunk[1]]),
                0x09 | 0x0A | 0x0D | 0x20..=0x7E | 0x3000..=0x9FFF | 0xFF00..=0xFFEF
            )
        });
        if looks_utf16 {
            return utf16_string(bytes, u16::from_le_bytes);
        }
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Some(text.to_owned());
    }

    let wide_len =
        unsafe { MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, None) };
    if wide_len <= 0 {
        return None;
    }
    let mut wide = vec![0u16; wide_len as usize];
    let written = unsafe {
        MultiByteToWideChar(
            CP_OEMCP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut wide),
        )
    };
    if written <= 0 {
        return None;
    }
    wide.truncate(written as usize);
    String::from_utf16(&wide).ok()
}

fn utf16_string(bytes: &[u8], from_bytes: fn([u8; 2]) -> u16) -> Option<String> {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|chunk| from_bytes([chunk[0], chunk[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

/// 以管理员身份再启动一次当前程序：只走计划任务，绝不弹 UAC。任务失效时按 `spec` 重建。
/// 成功启动返回 `true`（调用方随后退出）。
pub fn launch_elevated(task: &AdminTask, exe: &Path, args: &[String], spec: TaskSpec) -> bool {
    if !can_use_task_for_args(args) {
        return false;
    }
    if !task.is_ready(exe, spec)
        && let Err(err) = task.create(exe, spec)
    {
        log::warn!("admin task {} could not be created: {err}", task.name());
        return false;
    }

    task.run()
}

fn schtasks(args: &[&str]) -> io::Result<Output> {
    Command::new("schtasks")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

/// `schtasks /Run` 不能传参：只有丢掉参数也无妨的启动才能走任务。`--auto-launch` 只在单实例回调里
/// 识别重复自启，首个实例不读它，开机自启因此也走任务、不弹 UAC。
fn can_use_task_for_args(args: &[String]) -> bool {
    args.iter()
        .all(|arg| arg == ADMIN_RESTARTED_ARG || arg == AUTO_LAUNCH_ARG)
}

/// 按需启动或登录自启的任务定义，不设运行时长上限、允许并行实例。
fn task_xml(exe: &Path, spec: TaskSpec, sid: &str) -> String {
    let triggers = if spec.auto_start {
        format!(
            "  <Triggers>\n    <LogonTrigger>\n      <Enabled>true</Enabled>\n      <UserId>{}</UserId>\n    </LogonTrigger>\n  </Triggers>\n",
            xml_escape(sid)
        )
    } else {
        String::new()
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      {}
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
{triggers}  <Actions Context="Author">
    <Exec>
      <Command>{}</Command>
      <Arguments>{ADMIN_RESTARTED_ARG}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        run_level(spec.run_as_admin),
        xml_escape(&exe.to_string_lossy())
    )
}

fn run_level(elevated: bool) -> &'static str {
    if elevated {
        "<RunLevel>HighestAvailable</RunLevel>"
    } else {
        "<RunLevel>LeastPrivilege</RunLevel>"
    }
}

fn matches_command(xml: &str, exe: &Path) -> bool {
    command_from_xml(xml).is_some_and(|command| {
        command
            .to_string_lossy()
            .eq_ignore_ascii_case(&exe.to_string_lossy())
    })
}

fn command_from_xml(xml: &str) -> Option<PathBuf> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = start + xml[start..].find("</Command>")?;
    Some(PathBuf::from(xml_unescape(&xml[start..end])))
}

fn current_user_sid() -> io::Result<String> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
    let mut length = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut length) };
    if length == 0 {
        let _ = unsafe { CloseHandle(token) };
        return Err(io::Error::other("TokenUser length is zero"));
    }
    let mut buffer = vec![0u8; length as usize];
    let queried = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            length,
            &mut length,
        )
    };
    let _ = unsafe { CloseHandle(token) };
    queried?;
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut sid = PWSTR::null();
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid) }?;
    let result = unsafe { sid.to_string() }.map_err(io::Error::other)?;
    unsafe { LocalFree(Some(HLOCAL(sid.0.cast()))) };

    Ok(result)
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_unescape(value: &str) -> String {
    value
        .replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

/// 与 XML 声明的 `encoding="UTF-16"` 一致：带 BOM 的 UTF-16LE。
fn utf16le_with_bom(value: &str) -> Vec<u8> {
    [0xFEFF_u16]
        .into_iter()
        .chain(value.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn spec(auto_start: bool, run_as_admin: bool) -> TaskSpec {
        TaskSpec {
            auto_start,
            run_as_admin,
        }
    }

    #[test]
    fn autostart_launches_can_use_the_task() {
        assert!(can_use_task_for_args(&args(&[])));
        assert!(can_use_task_for_args(&args(&["--auto-launch"])));
        assert!(can_use_task_for_args(&args(&[
            "--auto-launch",
            ADMIN_RESTARTED_ARG
        ])));
        assert!(!can_use_task_for_args(&args(&[r"C:\history.kwikpastebak"])));
        assert!(!can_use_task_for_args(&args(&[
            "--auto-launch",
            "--unknown"
        ])));
    }

    #[test]
    fn task_xml_overrides_schtasks_defaults() {
        let exe = Path::new(r"C:\Program Files\KwikPaste\KwikPaste.exe");
        let xml = task_xml(exe, spec(true, true), "S-1-5-21-1");

        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<LogonTrigger>"));
        assert!(xml.contains("<UserId>S-1-5-21-1</UserId>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<Priority>4</Priority>"));
        assert!(xml.contains(r"<Command>C:\Program Files\KwikPaste\KwikPaste.exe</Command>"));
        assert!(xml.contains("<Arguments>--kwikpaste-admin-restarted</Arguments>"));
        assert!(matches_command(&xml, exe));
    }

    #[test]
    fn task_xml_switches_trigger_and_run_level() {
        let exe = Path::new(r"C:\KwikPaste.exe");
        let xml = task_xml(exe, spec(true, false), "S-1-5-21-1");
        assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert_eq!(xml.matches("<RunLevel>").count(), 1);
        assert!(xml.contains("<LogonTrigger>"));

        let xml = task_xml(exe, spec(false, true), "S-1-5-21-1");
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert_eq!(xml.matches("<RunLevel>").count(), 1);
        assert!(!xml.contains("<LogonTrigger>"));

        let xml = task_xml(exe, spec(false, false), "S-1-5-21-1");
        assert!(xml.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(!xml.contains("<LogonTrigger>"));
    }

    #[test]
    fn task_xml_escapes_the_path_and_is_utf16le_with_bom() {
        let xml = task_xml(
            Path::new(r"D:\Tools & <Apps>\KwikPaste.exe"),
            spec(false, true),
            "S-1-5-21-1",
        );
        assert!(xml.contains(r"<Command>D:\Tools &amp; &lt;Apps&gt;\KwikPaste.exe</Command>"));
        assert_eq!(
            command_from_xml(&xml),
            Some(PathBuf::from(r"D:\Tools & <Apps>\KwikPaste.exe"))
        );
        assert_eq!(
            utf16le_with_bom("<a/>"),
            [0xFF, 0xFE, b'<', 0, b'a', 0, b'/', 0, b'>', 0]
        );
    }

    #[test]
    fn decode_output_handles_utf16_boms_and_legacy_code_pages() {
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend("任务".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode_output(&utf16).as_deref(), Some("任务"));

        let mut be = vec![0xFE, 0xFF];
        be.extend("任务".encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(decode_output(&be).as_deref(), Some("任务"));

        let no_bom: Vec<u8> = "任务".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode_output(&no_bom).as_deref(), Some("任务"));

        assert_eq!(decode_output("plain".as_bytes()).as_deref(), Some("plain"));
    }
}
