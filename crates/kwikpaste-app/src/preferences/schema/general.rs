use kwikpaste_core::settings::paths::SettingKey;

use super::*;

#[cfg(target_os = "windows")]
const TRAY_CLICK: &[&str] = &["clipboard", "preference"];

const LANGUAGES: &[&str] = &["zh-CN", "en-US"];
const TEXT_SIZES: &[&str] = &["small", "standard", "large"];
const SMOOTH_SCROLLS: &[&str] = &["off", "fast", "standard", "slow"];
/// 界面动画的播放方式，与 `MotionMode` 的 serde 值一致。
const MOTION_MODES: &[&str] = &["followSystem", "always", "off"];

/// 「通用与外观」页：启动与权限、主题与语言、界面动画、离线模式。
pub(super) fn general_sections(portable: bool) -> Vec<Section> {
    vec![
        Section {
            id: "startup",
            settings: startup_settings(portable),
        },
        Section {
            id: "appearance",
            settings: vec![
                Setting::new("appearance.theme", Control::Tiles(TilesKind::Theme))
                    .path(SettingKey::Theme)
                    .keywords(&["theme", "dark", "light", "夜间", "暗色", "亮色"]),
                Setting::new("appearance.material", Control::Tiles(TilesKind::Material))
                    .path(SettingKey::Material)
                    .keywords(&[
                        "material",
                        "mica",
                        "frosted",
                        "blur",
                        "transparency",
                        "透明",
                        "模糊",
                    ]),
                Setting::new(
                    "appearance.language",
                    Control::Select(Options::Values(LANGUAGES)),
                )
                .path(SettingKey::Language)
                .keywords(&["language", "locale", "english"]),
                Setting::new(
                    "appearance.textSize",
                    Control::Segmented(Options::Values(TEXT_SIZES)),
                )
                .path(SettingKey::TextSize)
                .keywords(&[
                    "font",
                    "text",
                    "size",
                    "scale",
                    "zoom",
                    "字号",
                    "字体",
                    "文字大小",
                ]),
            ],
        },
        Section {
            id: "motion",
            settings: vec![
                Setting::new(
                    "motion.effects",
                    Control::Segmented(Options::Values(MOTION_MODES)),
                )
                .path(SettingKey::Motion)
                .keywords(&[
                    "motion",
                    "animation",
                    "animate",
                    "transition",
                    "reduce",
                    "动效",
                    "动画",
                    "过渡",
                    "减弱",
                ]),
                Setting::new(
                    "window.smoothScroll",
                    Control::Segmented(Options::Values(SMOOTH_SCROLLS)),
                )
                .path(SettingKey::SmoothScroll)
                .keywords(&[
                    "scroll", "smooth", "wheel", "mouse", "speed", "滚动", "滚轮", "平滑", "速度",
                ]),
            ],
        },
        Section {
            id: "network",
            settings: vec![
                Setting::new("control.offlineMode", Control::Switch)
                    .path(SettingKey::OfflineMode)
                    .keywords(&[
                        "offline", "network", "internet", "privacy", "update", "离线", "断网",
                        "联网", "外网", "隐私",
                    ]),
            ],
        },
    ]
}

/// 开机自启、平台权限与托盘/程序坞图标；管理员权限紧跟开机自启，便携版不提供。
fn startup_settings(portable: bool) -> Vec<Setting> {
    let mut settings = vec![
        Setting::new("control.autoStart", Control::Switch)
            .path(SettingKey::AutoStart)
            .keywords(&["startup", "login", "autostart"]),
    ];
    #[cfg(target_os = "macos")]
    settings.extend([
        Setting::new(
            "permissions.accessibility",
            Control::Permission(PermissionKind::Accessibility),
        )
        .keywords(&["accessibility", "permission", "paste", "macos"]),
        Setting::new(
            "permissions.fullDiskAccess",
            Control::Permission(PermissionKind::FullDiskAccess),
        )
        .keywords(&["full disk", "permission", "privacy", "macos"]),
    ]);
    #[cfg(target_os = "windows")]
    if !portable {
        settings.push(
            Setting::new(
                "permissions.runAsAdministrator",
                Control::Permission(PermissionKind::RunAsAdministrator),
            )
            .keywords(&["administrator", "admin", "permission", "windows", "uac"]),
        );
    }
    settings.push(
        Setting::new("control.trayIcon", Control::Switch)
            .path(SettingKey::TrayIcon)
            .keywords(&["tray", "menu bar", "system"]),
    );
    #[cfg(target_os = "windows")]
    settings.push(
        // macOS 单击菜单栏图标弹出菜单，没有可选的单击行为。
        Setting::new(
            "control.trayClick",
            Control::Segmented(Options::Values(TRAY_CLICK)),
        )
        .path(SettingKey::TrayClick)
        .keywords(&["tray", "click", "preferences", "clipboard"])
        .child_of("control.trayIcon", |settings| !settings.general.tray_icon),
    );
    #[cfg(target_os = "macos")]
    settings.push(
        Setting::new("control.dockIcon", Control::Switch)
            .path(SettingKey::DockIcon)
            .keywords(&["dock", "taskbar", "icon"]),
    );
    settings
}
