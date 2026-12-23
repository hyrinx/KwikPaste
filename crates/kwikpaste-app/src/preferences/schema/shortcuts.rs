use kwikpaste_core::settings::paths::SettingKey;

use super::*;
use super::{PAUSE_KEYWORDS, SCREENSHOT_KEYWORDS};

#[cfg(target_os = "windows")]
pub(super) const DOUBLE_TAP_KEYS: &[&str] = &["disabled", "control", "shift", "alt"];
#[cfg(target_os = "macos")]
pub(super) const DOUBLE_TAP_KEYS: &[&str] = &["disabled", "control", "shift", "alt", "command"];
const KEY_SIDES: &[&str] = &["any", "left", "right"];

pub(super) const DOUBLE_TAP_KEYWORDS: &[&str] = &[
    "double tap",
    "double press",
    "双击",
    "ctrl",
    "shift",
    "alt",
    "option",
    "command",
    "modifier",
];

/// 快捷键页：全局快捷键、双击/Win+V/鼠标触发、快速粘贴、剪贴板窗口按键和停用规则。
pub(super) fn shortcut_sections() -> Vec<Section> {
    vec![
        Section {
            id: "globalShortcuts",
            settings: vec![
                Setting::new("shortcuts.openClipboard", Control::ShortcutRecorder)
                    .path(SettingKey::OpenClipboard)
                    .keywords(&[
                        "shortcut",
                        "hotkey",
                        "快捷键",
                        "open",
                        "double tap",
                        "双击",
                        "mouse",
                        "middle click",
                        "side button",
                        "鼠标",
                        "win",
                        "winv",
                        "clipboard history",
                    ]),
                Setting::new(
                    "shortcuts.doubleTap",
                    Control::Select(Options::Values(DOUBLE_TAP_KEYS)),
                )
                .path(SettingKey::DoubleTapKey)
                .keywords(DOUBLE_TAP_KEYWORDS)
                .child_of("shortcuts.openClipboard", |_| false),
                Setting::new(
                    "shortcuts.doubleTapSide",
                    Control::Select(Options::Values(KEY_SIDES)),
                )
                .path(SettingKey::DoubleTapSide)
                .keywords(DOUBLE_TAP_KEYWORDS)
                .child_of("shortcuts.doubleTap", |_| false),
                #[cfg(target_os = "windows")]
                Setting::new("shortcuts.winV", Control::Switch)
                    .path(SettingKey::WinV)
                    .keywords(&["win", "winv", "windows", "clipboard history", "super"]),
                Setting::new("shortcuts.pastePlain", Control::ShortcutRecorder)
                    .path(SettingKey::ShortcutsPastePlain)
                    .keywords(&[
                        "shortcut",
                        "hotkey",
                        "快捷键",
                        "plain",
                        "text",
                        "paste",
                        "纯文本",
                    ]),
                Setting::new("shortcuts.screenshotOcr", Control::ShortcutRecorder)
                    .path(SettingKey::ScreenshotOcr)
                    .keywords(SCREENSHOT_KEYWORDS),
                Setting::new("shortcuts.screenshotTranslate", Control::ShortcutRecorder)
                    .path(SettingKey::ScreenshotTranslate)
                    .keywords(SCREENSHOT_KEYWORDS),
                Setting::new(
                    "shortcuts.quickPaste",
                    Control::Select(Options::Shortcuts(QUICK_PASTE_MODIFIERS)),
                )
                .path(SettingKey::QuickPasteModifiers)
                .keywords(&[
                    "quick paste",
                    "快捷键",
                    "number",
                    "digit",
                    "paste",
                    "modifier",
                    "ctrl",
                    "alt",
                    "shift",
                ]),
                Setting::new("shortcuts.openPreference", Control::ShortcutRecorder)
                    .path(SettingKey::OpenPreference)
                    .keywords(&["shortcut", "hotkey", "快捷键", "preference"]),
            ],
        },
        Section {
            id: "panelShortcuts",
            settings: vec![
                Setting::new("shortcuts.panel", Control::PanelShortcuts).keywords(&[
                    "shortcut", "hotkey", "key", "window", "favorite", "pin", "copy", "delete",
                    "收藏", "置顶", "复制", "删除", "按键",
                ]),
            ],
        },
        Section {
            id: "shortcutPause",
            settings: vec![
                // TODO: macOS 还没有全屏判断（见 `kwikpaste_os::mac::trigger_pause`），先只在 Windows 显示。
                #[cfg(target_os = "windows")]
                Setting::new("shortcuts.pauseInFullscreen", Control::Switch)
                    .path(SettingKey::PauseInFullscreen)
                    .keywords(PAUSE_KEYWORDS),
                Setting::new("shortcuts.pauseApps", Control::AppExclusion)
                    .path(SettingKey::PauseAppIds)
                    .keywords(PAUSE_KEYWORDS),
            ],
        },
    ]
}

/// 首次引导使用完整列表，不按 advanced 标记折叠。
pub(in crate::preferences) fn shortcut_settings() -> Vec<Setting> {
    vec![
        Setting::new("shortcuts.openClipboard", Control::ShortcutRecorder)
            .path(SettingKey::OpenClipboard)
            .keywords(&["shortcut", "hotkey", "open"]),
        Setting::new(
            "shortcuts.doubleTap",
            Control::Select(Options::Values(DOUBLE_TAP_KEYS)),
        )
        .path(SettingKey::DoubleTapKey)
        .keywords(DOUBLE_TAP_KEYWORDS)
        .child_of("shortcuts.openClipboard", |_| false),
        Setting::new(
            "shortcuts.doubleTapSide",
            Control::Select(Options::Values(KEY_SIDES)),
        )
        .path(SettingKey::DoubleTapSide)
        .keywords(DOUBLE_TAP_KEYWORDS)
        .child_of("shortcuts.doubleTap", |_| false),
        #[cfg(target_os = "windows")]
        Setting::new("shortcuts.winV", Control::Switch)
            .path(SettingKey::WinV)
            .keywords(&["win", "winv", "windows", "clipboard history", "super"]),
        Setting::new("shortcuts.pastePlain", Control::ShortcutRecorder)
            .path(SettingKey::ShortcutsPastePlain)
            .keywords(&[
                "shortcut",
                "hotkey",
                "plain",
                "text",
                "paste",
                "format",
                "纯文本",
            ]),
        Setting::new(
            "shortcuts.quickPaste",
            Control::Select(Options::Shortcuts(QUICK_PASTE_MODIFIERS)),
        )
        .path(SettingKey::QuickPasteModifiers)
        .keywords(&[
            "quick paste",
            "number",
            "digit",
            "paste",
            "hotkey",
            "modifier",
            "ctrl",
            "alt",
            "shift",
        ]),
        Setting::new("shortcuts.openPreference", Control::ShortcutRecorder)
            .path(SettingKey::OpenPreference)
            .keywords(&["shortcut", "hotkey", "preference"])
            .advanced(),
        // TODO: macOS 还没有全屏判断（见 `kwikpaste_os::mac::trigger_pause`），先只在 Windows 显示。
        #[cfg(target_os = "windows")]
        Setting::new("shortcuts.pauseInFullscreen", Control::Switch)
            .path(SettingKey::PauseInFullscreen)
            .keywords(PAUSE_KEYWORDS)
            .advanced(),
        Setting::new("shortcuts.pauseApps", Control::AppExclusion)
            .path(SettingKey::PauseAppIds)
            .keywords(PAUSE_KEYWORDS)
            .advanced(),
    ]
}
