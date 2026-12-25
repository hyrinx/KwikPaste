//! 以管理员身份运行：令牌检测、UAC 拉起与提权重启标记。
//!
//! 计划任务（开机自启与管理员启动共用的定义）在 [`super::autostart`]；本模块只负责
//! 提权相关的进程侧能力。`ADMIN_RESTARTED_ARG` 仍放在这里，供 updater 等处判断重启标记。

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

use super::args::quote_arg;

/// 提权后的进程带的参数：带着它就不再尝试提权。
pub const ADMIN_RESTARTED_ARG: &str = "--kwikpaste-admin-restarted";

/// 当前进程是否已提权。
pub fn is_running_as_admin() -> bool {
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0u32;
    let queried = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        )
    };
    let _ = unsafe { CloseHandle(token) };

    queried.is_ok() && elevation.TokenIsElevated != 0
}

/// 本次启动是否已经是提权重启。
pub fn has_restart_marker(args: impl IntoIterator<Item = String>) -> bool {
    args.into_iter().any(|arg| arg == ADMIN_RESTARTED_ARG)
}

/// 用 UAC 拉起已提权的当前程序（带 `--kwikpaste-enable-admin` 让新实例安装管理员任务）。
/// 仅非提权实例首次打开管理员启动时使用，之后启动都走计划任务。
pub fn launch_with_uac(exe: &Path, args: &[String]) -> bool {
    let params = args
        .iter()
        .map(|arg| quote_arg(arg))
        .collect::<Vec<_>>()
        .join(" ");
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let params: Vec<u16> = params.encode_utf16().chain(Some(0)).collect();
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(file.as_ptr()),
            PCWSTR(params.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    result.0 as usize > 32
}
