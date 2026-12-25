//! 开机自启。
//!
//! macOS：`~/Library/LaunchAgents/<name>.plist`（`auto-launch` 的 LaunchAgent 模式）。
//! Windows：由 [`crate::win::autostart::AdminTask`] 统一承担自启与提权，不写注册表 Run 项。
//!
//! 开发版、自测必须传和正式版不同的名字（由 identifier 派生），否则会改掉本机已安装应用的启动项。

#[cfg(target_os = "macos")]
use std::io;
#[cfg(target_os = "macos")]
use std::path::Path;

#[cfg(target_os = "macos")]
use auto_launch::{AutoLaunch, AutoLaunchBuilder};

/// 自启及静默更新重启的参数：首实例隐藏进托盘，第二实例不唤起窗口。
pub const AUTO_LAUNCH_ARG: &str = "--auto-launch";

/// macOS 的启动项。
#[cfg(target_os = "macos")]
pub struct Autostart {
    inner: AutoLaunch,
    name: String,
}

#[cfg(target_os = "macos")]
impl Autostart {
    /// `name` 是 plist 名，`exe` 是要启动的可执行文件。
    pub fn new(name: &str, exe: &Path) -> io::Result<Self> {
        let inner = AutoLaunchBuilder::new()
            .set_app_name(name)
            .set_app_path(&exe.to_string_lossy())
            .set_args(&[AUTO_LAUNCH_ARG])
            .build()
            .map_err(io::Error::other)?;

        Ok(Self {
            inner,
            name: name.to_owned(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// 系统里是否注册了这个启动项（并且没在任务管理器里被禁用）。
    pub fn is_enabled(&self) -> io::Result<bool> {
        self.inner.is_enabled().map_err(io::Error::other)
    }

    /// 打开或关闭。
    pub fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        if enabled {
            self.inner.enable().map_err(io::Error::other)
        } else {
            self.inner.disable().map_err(io::Error::other)
        }
    }
}
