//! 开机自启与以管理员身份运行的接线。
//!
//! 以系统真实状态为唯一真相源，不写配置文件，也不写 `HKCU\Run`：
//! - Windows：一个用户级计划任务同时承担两件事——`<LogonTrigger>` 是开机自启，
//!   `<RunLevel>HighestAvailable</RunLevel>` 是以管理员身份启动，`<Command>` 是归属的 exe。
//!   所有模式共用同一任务名。开关直接反映任务指向本 exe 时的定义；任务指向另一个仍存在的
//!   exe 或旧路径（残留）时不覆盖也不删除，只有用户主动打开开关才同名删旧建新、接管任务。
//! - macOS：LaunchAgent 是否已启用；同样直接读系统，不落设置。
//!
//! [`elevate_if_configured`]：启动最早期（单实例判重之前），任务指向本 exe 且为管理员权限、
//! 当前却没提权时，走计划任务 `schtasks /Run /I` 拉起提权的进程，调用方退出；不弹 UAC。自测跳过。
//!
//! 非提权实例首次打开「管理员权限启动」时，系统不允许直接注册 `HighestAvailable` 任务，只通过
//! 一次 `ShellExecuteW("runas")` 拉起提权副本，带 [`ADMIN_ENABLE_ARG`] 安装任务；之后启动都走任务。

use gpui::{App, Context};

use crate::identity;
#[cfg(target_os = "windows")]
use crate::selftest;

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const ADMIN_ENABLE_ARG: &str = "--kwikpaste-enable-admin";

#[cfg(target_os = "macos")]
const OFFICIAL_ENTRY: &str = "KwikPaste";
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const OFFICIAL_TASK: &str = "KwikPasteAdmin";

/// 是否用正式版的名字：只有正式身份的非自测进程。
fn official() -> bool {
    identity::identifier() == kwikpaste_core::APP_IDENTIFIER
}

/// 提权与自启共用的计划任务名：不含 exe 路径，用户主动接管时同名删旧建新即可重新指向。
#[cfg(target_os = "windows")]
fn task_name() -> String {
    if official() {
        OFFICIAL_TASK.to_owned()
    } else {
        format!("{}.admin", identity::identifier())
    }
}

#[cfg(target_os = "macos")]
fn entry_name() -> String {
    if official() {
        OFFICIAL_ENTRY.to_owned()
    } else {
        identity::identifier().to_owned()
    }
}

/// 系统里登记的状态快照 `(开机自启, 管理员身份启动)`；偏好页只在打开窗口和切换后查一次，
/// 不在渲染里同步拉起 `schtasks`。每次查任务都吃掉几百毫秒，调用方放后台线程。
pub fn registered_state() -> (bool, bool) {
    #[cfg(target_os = "windows")]
    {
        use kwikpaste_os::win::autostart::AdminTask;

        let Ok(exe) = std::env::current_exe() else {
            return (false, false);
        };
        AdminTask::new(&task_name())
            .state_for(&exe)
            .map_or((false, false), |state| {
                (state.auto_start, state.run_as_admin)
            })
    }
    #[cfg(target_os = "macos")]
    {
        let auto_start = entry()
            .and_then(|entry| Ok(entry.is_enabled()?))
            .unwrap_or(false);
        (auto_start, false)
    }
}

/// 后台读取 [`registered_state`]，读完后在 UI 线程调用 `apply`（传实体与 `Entity` 上下文）。
pub fn registered_state_async<T: 'static>(
    cx: &mut Context<T>,
    apply: impl FnOnce((bool, bool), &mut T, &mut Context<T>) + 'static,
) {
    let entity = cx.entity().downgrade();
    cx.spawn(async move |_, cx| {
        let state = registered_state();
        let _ = entity.update(cx, |this, cx| apply(state, this, cx));
    })
    .detach();
}

/// 切换开机自启：打开时接管任务（同名删旧建新，管理员权限保持本 exe 原有设置），
/// 关闭时只在任务指向本 exe 时更新或删除；任务属于别的程序或旧路径时关闭开关不碰它。
pub fn set_auto_start(checked: bool) {
    #[cfg(target_os = "windows")]
    {
        use kwikpaste_os::win::autostart::{AdminTask, TaskSpec};

        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let task = AdminTask::new(&task_name());
        let result = match task.state_for(&exe) {
            Some(current) => {
                let spec = TaskSpec {
                    auto_start: checked,
                    run_as_admin: current.run_as_admin,
                };
                if !spec.auto_start && !spec.run_as_admin {
                    task.delete()
                } else if task.is_ready(&exe, spec) {
                    return;
                } else {
                    task.create(&exe, spec)
                }
            }
            None if checked => task.create(
                &exe,
                TaskSpec {
                    auto_start: true,
                    run_as_admin: false,
                },
            ),
            None => return,
        };
        log_task_result(&task, result);
    }
    #[cfg(target_os = "macos")]
    {
        let Ok(entry) = entry() else {
            log::error!("autostart is unavailable");
            return;
        };
        set_autostart(&entry, checked);
    }
}

/// 后台执行 [`set_auto_start`]，完成后在 UI 线程读取最新状态并调用 `done(实体, 状态)`。
pub fn set_auto_start_async<T: 'static>(
    cx: &mut App,
    checked: bool,
    done: impl FnOnce(&mut T, &mut App, (bool, bool)) + 'static,
    entity: gpui::WeakEntity<T>,
) {
    cx.spawn(async move |cx| {
        set_auto_start(checked);
        let state = registered_state();
        let _ = entity.update(cx, |this, cx| done(this, cx, state));
    })
    .detach();
}

/// 关闭「管理员权限启动」：只在任务指向本 exe 时把 `RunLevel` 降回普通权限；仍开着开机自启
/// 就保留任务，否则删除。当前进程已经提权的话无法当场降权，保持到退出。别的程序的任务不碰。
pub fn disable_run_as_admin() {
    #[cfg(target_os = "windows")]
    {
        use kwikpaste_os::win::autostart::{AdminTask, TaskSpec};

        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let task = AdminTask::new(&task_name());
        let Some(current) = task.state_for(&exe) else {
            return;
        };
        if !current.run_as_admin {
            return;
        }
        let spec = TaskSpec {
            auto_start: current.auto_start,
            run_as_admin: false,
        };
        let result = if spec.auto_start {
            task.create(&exe, spec)
        } else {
            task.delete()
        };
        log_task_result(&task, result);
    }
    #[cfg(target_os = "macos")]
    {}
}

/// 切换「管理员权限启动」开关，并随后重启为管理员（用户只点一次开关，确认一次 UAC）。
/// - 打开：
///   - 已提权：直接改写任务为 `HighestAvailable` 并继续（当前已是管理员）；
///   - 未提权：经一次 UAC 拉起带 `--kwikpaste-enable-admin` 的副本；副本改好任务后由计划任务
///     `/Run /I` 拉起完整管理员主实例并退出，当前实例随即退出（`enable_via_uac` 负责放手单实例
///     与热键）。UAC 取消则原实例继续运行、开关保持关。
/// - 关闭：把任务降回 `LeastPrivilege`（仍开着开机自启就保留任务，否则删除），当前进程保持
///   原权限直到下次启动。
pub fn set_run_as_admin(cx: &mut App, checked: bool) {
    #[cfg(target_os = "windows")]
    {
        use kwikpaste_os::win::admin::{ADMIN_RESTARTED_ARG, is_running_as_admin, launch_with_uac};

        if !checked {
            disable_run_as_admin();
            cx.refresh_windows();
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        if is_running_as_admin() {
            if let Err(err) = restart_as_admin(cx) {
                log::warn!("administrator task was not updated: {err:#}");
            }
            cx.refresh_windows();
            return;
        }
        let mut args: Vec<String> = kwikpaste_os::args()
            .skip(1)
            .filter(|arg| arg != ADMIN_ENABLE_ARG && arg != ADMIN_RESTARTED_ARG)
            .collect();
        args.push(ADMIN_ENABLE_ARG.to_owned());
        // UAC 副本改好任务后由计划任务拉起管理员主实例；这边先放手热键与单实例并退出。
        super::hotkey::unregister_all(cx);
        super::instance::release(cx);
        let outcome = cx
            .background_executor()
            .spawn(async move { launch_with_uac(&exe, &args) });
        cx.spawn(async move |cx| {
            let launched = outcome.await;
            let _ = cx.update(|cx| {
                if launched {
                    cx.quit();
                    return;
                }
                super::hotkey::reregister(cx);
                if let Err(err) = super::instance::reclaim(cx) {
                    log::warn!("instance could not be reclaimed: {err:#}");
                }
                cx.refresh_windows();
            });
        })
        .detach();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (cx, checked);
    }
}

/// 后台执行 [`set_run_as_admin`]，完成后读取最新状态并在 UI 线程调用 `done(实体, 状态)`。
/// 打开时 UAC 副本改任务需要时间：轮询等任务变成 `HighestAvailable`（最多约 20 秒），
/// 用户在 UAC 里点取消或超时则按实际状态显示（仍为关）。
pub fn set_run_as_admin_async<T: 'static>(
    cx: &mut App,
    checked: bool,
    done: impl FnOnce(&mut T, &mut App, (bool, bool)) + 'static,
    entity: gpui::WeakEntity<T>,
) {
    cx.spawn(async move |cx| {
        let _ = cx.update(|cx| set_run_as_admin(cx, checked));
        let mut state = registered_state();
        if checked && !state.1 {
            for _ in 0..100 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                state = registered_state();
                if state.1 {
                    break;
                }
            }
        }
        let _ = entity.update(cx, |this, cx| done(this, cx, state));
    })
    .detach();
}

/// 由 UAC 副本（带 [`ADMIN_ENABLE_ARG`]）在启动最早期调用：把指向本 exe 的计划任务改为
/// `HighestAvailable`（保留原开机自启设置），再经计划任务 `/Run /I` 拉起带重启标记的完整
/// 管理员主实例，然后退出副本。返回 `true` 表示已交给计划任务、调用方直接退出（单实例判重
/// 之前）。副本从不占用单实例，也不碰热键。
pub fn apply_admin_enable_from_uac() -> bool {
    #[cfg(target_os = "windows")]
    {
        use kwikpaste_os::win::admin::{
            ADMIN_RESTARTED_ARG, has_restart_marker, is_running_as_admin,
        };
        use kwikpaste_os::win::autostart::{AdminTask, TaskSpec, launch_elevated};

        let args_all: Vec<String> = kwikpaste_os::args().collect();
        if !is_running_as_admin() || !args_all.iter().any(|arg| arg == ADMIN_ENABLE_ARG) {
            return false;
        }
        if has_restart_marker(args_all.iter().cloned()) {
            return false;
        }
        let Ok(exe) = std::env::current_exe() else {
            return true;
        };
        let task = AdminTask::new(&task_name());
        let auto_start = task.state_for(&exe).is_some_and(|state| state.auto_start);
        let spec = TaskSpec {
            auto_start,
            run_as_admin: true,
        };
        if let Err(err) = task.create(&exe, spec) {
            log::warn!("admin task {} could not be updated: {err}", task.name());
            return false;
        }
        let mut next: Vec<String> = args_all
            .iter()
            .skip(1)
            .filter(|arg| *arg != ADMIN_ENABLE_ARG)
            .cloned()
            .collect();
        next.push(ADMIN_RESTARTED_ARG.to_owned());
        if launch_elevated(&task, &exe, &next, spec) {
            log::info!(
                "admin task {} set to highest available; relaunched",
                task.name()
            );
        } else {
            log::warn!(
                "admin task {} updated but relaunch through task failed",
                task.name()
            );
        }
        true
    }
    #[cfg(target_os = "macos")]
    {
        false
    }
}

/// 启动最早期调用（单实例判重之前）：任务指向本 exe 且要求以管理员运行、当前没提权时
/// 走计划任务拉起提权的进程并返回 `true`，调用方应直接退出；不读配置文件、不弹 UAC。
/// 任务不存在、指向别的路径或当前未开启提权时什么都不做。自测、`--quit`、带了重启标记的进程跳过。
pub fn elevate_if_configured() -> bool {
    #[cfg(target_os = "windows")]
    {
        use kwikpaste_os::win::admin::{
            ADMIN_RESTARTED_ARG, has_restart_marker, is_running_as_admin,
        };
        use kwikpaste_os::win::autostart::{AdminTask, launch_elevated};

        if selftest::active() || kwikpaste_os::args().any(|arg| arg == super::instance::QUIT) {
            return false;
        }
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let task = AdminTask::new(&task_name());
        let Some(state) = task.state_for(&exe) else {
            return false;
        };
        if !state.run_as_admin || is_running_as_admin() {
            return false;
        }
        if has_restart_marker(kwikpaste_os::args()) {
            return false;
        }
        let mut args: Vec<String> = kwikpaste_os::args().skip(1).collect();
        args.push(ADMIN_RESTARTED_ARG.to_owned());
        let launched = launch_elevated(&task, &exe, &args, state);
        if launched {
            log::info!("relaunched as administrator");
        } else {
            log::warn!("the administrator relaunch was unavailable or failed; running unelevated");
        }
        launched
    }
    #[cfg(target_os = "macos")]
    false
}

/// 「立即以管理员身份重启」（已提权时）：直接改写计划任务为 `HighestAvailable`。
fn restart_as_admin(cx: &mut App) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use kwikpaste_os::win::autostart::{AdminTask, TaskSpec};

        let _ = cx;
        let exe = std::env::current_exe()?;
        let task = AdminTask::new(&task_name());
        let auto_start = task
            .state_for(&exe)
            .is_some_and(|current| current.auto_start);
        task.create(
            &exe,
            TaskSpec {
                auto_start,
                run_as_admin: true,
            },
        )
        .map_err(Into::into)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        anyhow::bail!("administrator launch is only available on Windows")
    }
}

#[cfg(target_os = "windows")]
fn log_task_result(task: &kwikpaste_os::win::autostart::AdminTask, result: std::io::Result<()>) {
    match result {
        Ok(()) => log::info!("admin task {} synced", task.name()),
        Err(err) => log::warn!("admin task {} not synced: {err}", task.name()),
    }
}

#[cfg(target_os = "macos")]
fn entry() -> anyhow::Result<kwikpaste_os::autostart::Autostart> {
    let exe = std::env::current_exe()?;
    Ok(kwikpaste_os::autostart::Autostart::new(
        &entry_name(),
        &exe,
    )?)
}

#[cfg(target_os = "macos")]
fn set_autostart(entry: &kwikpaste_os::autostart::Autostart, enabled: bool) {
    match entry.set_enabled(enabled) {
        Ok(()) => log::info!(
            "autostart {} ({})",
            if enabled { "on" } else { "off" },
            entry.name()
        ),
        Err(err) => log::error!("autostart could not be turned {enabled}: {err:#}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_builds_never_use_the_official_names() {
        // 测试进程用的是开发身份。
        assert!(!official());
        #[cfg(target_os = "windows")]
        {
            assert_ne!(task_name(), OFFICIAL_TASK);
            assert!(task_name().ends_with(".admin"));
        }
        #[cfg(target_os = "macos")]
        {
            assert_ne!(entry_name(), OFFICIAL_ENTRY);
            assert!(entry_name().starts_with("com.fastthree.kwikpaste.native-dev"));
        }
    }
}
