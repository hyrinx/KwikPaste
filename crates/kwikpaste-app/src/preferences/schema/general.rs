use kwikpaste_core::settings::paths::SettingKey;

use super::*;

#[cfg(target_os = "windows")]
const TRAY_CLICK: &[&str] = &["clipboard", "preference"];

pub(super) fn general_sections(portable: bool) -> Vec<Section> {
    let mut sections = vec![Section {
        id: "startup",
        settings: vec![
            Setting::new("control.autoStart", Control::Switch)
                .path(SettingKey::AutoStart)
                .keywords(&["startup", "login", "autostart"]),
            Setting::new("control.trayIcon", Control::Switch)
                .path(SettingKey::TrayIcon)
                .keywords(&["tray", "menu bar", "system"]),
            // macOS 单击菜单栏图标弹出菜单，没有可选的单击行为。
            #[cfg(target_os = "windows")]
            Setting::new(
                "control.trayClick",
                Control::Segmented(Options::Values(TRAY_CLICK)),
            )
            .path(SettingKey::TrayClick)
            .keywords(&["tray", "click", "preferences", "clipboard"])
            .child_of("control.trayIcon", |settings| !settings.general.tray_icon),
            #[cfg(target_os = "macos")]
            Setting::new("control.dockIcon", Control::Switch)
                .path(SettingKey::DockIcon)
                .keywords(&["dock", "taskbar", "icon"]),
        ],
    }];
    sections.push(Section {
        id: "network",
        settings: vec![
            Setting::new("control.offlineMode", Control::Switch)
                .path(SettingKey::OfflineMode)
                .keywords(&[
                    "offline", "network", "internet", "privacy", "update", "离线", "断网", "联网",
                    "外网", "隐私",
                ]),
        ],
    });
    let mut permissions = vec![
        #[cfg(target_os = "macos")]
        Setting::new(
            "permissions.accessibility",
            Control::Permission(PermissionKind::Accessibility),
        )
        .keywords(&["accessibility", "permission", "paste", "macos"]),
        #[cfg(target_os = "macos")]
        Setting::new(
            "permissions.fullDiskAccess",
            Control::Permission(PermissionKind::FullDiskAccess),
        )
        .keywords(&["full disk", "permission", "privacy", "macos"]),
    ];
    if cfg!(target_os = "windows") && !portable {
        permissions.push(
            Setting::new(
                "permissions.runAsAdministrator",
                Control::Permission(PermissionKind::RunAsAdministrator),
            )
            .keywords(&["administrator", "admin", "permission", "windows", "uac"]),
        );
    }
    if !permissions.is_empty() {
        sections.push(Section {
            id: "permissions",
            settings: permissions,
        });
    }
    sections
}
