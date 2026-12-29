use std::collections::{HashMap, HashSet};

use serde_json::Value;

use kwikpaste_core::settings::{CopySoundTone, ListDensity, ListStyle};

use super::shortcuts::{DOUBLE_TAP_KEYS, DOUBLE_TAP_KEYWORDS};
use super::*;

fn pointer(path: &str) -> String {
    format!("/{}", path.replace('.', "/"))
}

#[test]
fn tab_subgroups_keep_related_rows_together() {
    let cases: [(&[Section], &str, &[&str]); 2] = [
        (
            &window_sections(),
            "cards",
            &[
                "appearance.textMaxLines",
                "appearance.imageMaxHeight",
                "appearance.fileMaxCount",
            ],
        ),
        (
            &shortcut_sections(),
            "globalShortcuts",
            &["shortcuts.screenshotOcr", "shortcuts.screenshotTranslate"],
        ),
    ];
    for (sections, section_id, expected) in cases {
        let ids = sections
            .iter()
            .filter(|section| section.id == section_id)
            .flat_map(|section| &section.settings)
            .map(|setting| setting.id)
            .collect::<Vec<_>>();
        assert!(
            ids.windows(expected.len()).any(|window| window == expected),
            "{section_id}: {ids:?}"
        );
    }
}

#[test]
fn double_tap_rows_are_primary_and_side_always_visible() {
    use kwikpaste_core::settings::DoubleTapKey;

    let rows = shortcut_settings();
    let key = rows
        .iter()
        .find(|row| row.id == "shortcuts.doubleTap")
        .unwrap();
    let side = rows
        .iter()
        .find(|row| row.id == "shortcuts.doubleTapSide")
        .unwrap();
    assert!(!key.advanced && !side.advanced);
    assert_eq!(key.path, Some(SettingKey::DoubleTapKey));
    assert_eq!(side.path, Some(SettingKey::DoubleTapSide));
    assert_eq!(side.parent, Some(key.id));
    // doubleTap 不是开关：父项开启了多个触发方式（双击/鼠标等），始终可配，子项不被收起。
    let mut settings = Settings::default();
    assert!(!side.is_collapsed(&settings));
    settings.shortcuts.double_tap.key = DoubleTapKey::Control;
    assert!(!side.is_collapsed(&settings));
    let open_clipboard = rows
        .iter()
        .find(|row| row.id == "shortcuts.openClipboard")
        .unwrap();
    assert_eq!(key.parent, Some(open_clipboard.id));
    assert!(!key.is_collapsed(&Settings::default()));
    #[cfg(target_os = "windows")]
    assert!(!DOUBLE_TAP_KEYS.contains(&"command"));
    #[cfg(target_os = "macos")]
    assert!(DOUBLE_TAP_KEYS.contains(&"command"));
    for keyword in DOUBLE_TAP_KEYWORDS {
        assert!(key.keywords.contains(keyword));
    }
}

#[test]
fn sidebar_order_and_moved_settings_keep_their_new_home() {
    let tabs = tabs();
    assert_eq!(
        tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
        [
            TabId::General,
            TabId::Shortcuts,
            TabId::Window,
            TabId::Symbols,
            TabId::Paste,
            TabId::Capture,
            TabId::Organize,
            TabId::Data,
            TabId::Sync,
            TabId::Extensions,
            TabId::About,
        ]
    );
    assert!(tabs[..2].iter().all(|tab| tab.group == Group::App));
    assert!(tabs[2..7].iter().all(|tab| tab.group == Group::Clipboard));
    assert!(tabs[7..].iter().all(|tab| tab.group == Group::Data));
    let find = |id| {
        tabs.iter()
            .find_map(|tab| {
                tab.sections.iter().find_map(|section| {
                    section
                        .settings
                        .iter()
                        .find(|setting| setting.id == id)
                        .map(|setting| (tab.id, section.id, setting.advanced))
                })
            })
            .unwrap()
    };
    assert_eq!(
        find("appearance.language"),
        (TabId::General, "appearance", false)
    );
    assert_eq!(find("actions.visible"), (TabId::Window, "cards", false));
    assert_eq!(
        find("appearance.panelLayout"),
        (TabId::Window, "layout", false)
    );
    assert_eq!(find("emoji.cellStroke"), (TabId::Symbols, "symbols", false));
    assert_eq!(
        find("appearance.headerRow"),
        (TabId::Window, "cards", false)
    );
    assert_eq!(
        find("search.defaultFocus"),
        (TabId::Window, "window", false)
    );
    assert_eq!(
        find("appearance.showOriginalPreview"),
        (TabId::Window, "preview", false)
    );
    assert_eq!(find("motion.effects"), (TabId::General, "motion", false));
    assert_eq!(
        find("window.smoothScroll"),
        (TabId::General, "motion", false)
    );
    assert_eq!(find("capture.order"), (TabId::Capture, "capture", false));
    assert_eq!(
        find("source.excludedApps"),
        (TabId::Capture, "sourceFilter", false)
    );
    assert_eq!(
        find("organizing.groupBarLayout"),
        (TabId::Organize, "groupBar", false)
    );
    assert_eq!(
        find("autoGroupRules"),
        (TabId::Organize, "organizeRules", false)
    );
    assert_eq!(
        find("customRules"),
        (TabId::Organize, "organizeRules", false)
    );
    assert_eq!(find("copy.updateOnReuse"), (TabId::Organize, "sort", false));
    assert_eq!(
        find("actions.deleteConfirm"),
        (TabId::Organize, "deleteProtection", false)
    );
    for id in [
        "history.retention",
        "history.maxCount",
        "history.rules",
        "localData.storageLimit",
        "localData.storageLimitAction",
    ] {
        assert_eq!(find(id), (TabId::Data, "retention", false));
    }
    for id in [
        "history.cleanupStatus",
        "localData.cleanCache",
        "localData.missingFiles",
        "localData.clearHistory",
    ] {
        assert_eq!(find(id), (TabId::Data, "cleanup", false));
    }
    assert_eq!(
        find("localData.dataDirectory"),
        (TabId::Data, "backup", false)
    );
    assert_eq!(
        find("control.reopenOnboarding"),
        (TabId::About, "about", false)
    );
    assert_eq!(
        find("diagnostics.reportProblem"),
        (TabId::About, "diagnostics", false)
    );
    // Data 页签固定在索引 7，扩展页签在索引 9（中间有同步页签）。
    assert_eq!(tabs[7].sections[0].settings[0].id, "overview.dashboard");
    assert_eq!(tabs[9].sections[0].settings[0].id, "extensions.manager");
    // Onboarding consumes this entire list, including advanced shortcuts.
    assert!(
        shortcut_settings()
            .iter()
            .any(|setting| setting.id == "shortcuts.openPreference" && setting.advanced)
    );
}

#[test]
fn merged_pages_and_shortcuts_sections_have_tabs_without_advanced_rows() {
    for (sections, names) in [
        (
            general_sections(),
            &["startup", "appearance", "motion", "network"][..],
        ),
        (
            window_sections(),
            &["window", "preview", "layout", "cards", "categoryTags"][..],
        ),
        (
            shortcut_sections(),
            &["globalShortcuts", "panelShortcuts", "shortcutPause"][..],
        ),
    ] {
        assert_eq!(
            sections
                .iter()
                .map(|section| section.id)
                .collect::<Vec<_>>(),
            names
        );
        assert!(
            sections
                .iter()
                .flat_map(|section| &section.settings)
                .all(|row| !row.advanced)
        );
    }
}

#[test]
fn admin_permission_is_available_for_every_mode() {
    assert!(
        tabs()
            .iter()
            .flat_map(|tab| &tab.sections)
            .all(|section| !section.settings.is_empty())
    );
    #[cfg(target_os = "windows")]
    assert!(
        tabs()
            .iter()
            .flat_map(|tab| &tab.sections)
            .flat_map(|section| &section.settings)
            .any(|row| row.id == "permissions.runAsAdministrator")
    );
}

#[test]
fn startup_puts_permissions_below_autostart_and_keeps_tray_icon() {
    let sections = general_sections();
    assert!(sections.iter().all(|section| section.id != "permissions"));
    let startup = sections
        .iter()
        .find(|section| section.id == "startup")
        .unwrap();
    assert_eq!(startup.settings[0].id, "control.autoStart");
    assert!(
        startup
            .settings
            .iter()
            .any(|setting| setting.id == "control.trayIcon")
    );
    #[cfg(target_os = "windows")]
    assert_eq!(startup.settings[1].id, "permissions.runAsAdministrator");
    #[cfg(target_os = "macos")]
    assert_eq!(startup.settings[1].id, "permissions.accessibility");
}

#[test]
fn custom_density_keeps_header_and_spacing_dependencies_across_sections() {
    let mut settings = Settings::default();
    let sections = window_sections();
    let collapsed = |id: &str, current: &Settings| {
        sections
            .iter()
            .flat_map(|section| &section.settings)
            .find(|row| row.id == id)
            .unwrap()
            .is_collapsed(current)
    };
    settings.clipboard.display.density = ListDensity::Standard;
    assert!(collapsed("appearance.headerRow", &settings));
    assert!(collapsed("appearance.itemPadding", &settings));
    settings.clipboard.display.density = ListDensity::Custom;
    settings.clipboard.display.list_style = ListStyle::Card;
    assert!(!collapsed("appearance.headerRow", &settings));
    assert!(!collapsed("appearance.itemPadding", &settings));
    assert!(!collapsed("appearance.itemGap", &settings));
    settings.clipboard.display.list_style = ListStyle::Seamless;
    assert!(collapsed("appearance.itemGap", &settings));
    assert!(!collapsed("appearance.headerRow", &settings));
}

#[test]
fn keep_rules_visible_and_keep_clear_in_cleanup_tab() {
    let sections = data_sections();
    assert_eq!(
        sections
            .iter()
            .map(|section| section.id)
            .collect::<Vec<_>>(),
        [
            "overview",
            "sourceAppMerge",
            "retention",
            "cleanup",
            "backup"
        ]
    );
    let rule = sections
        .iter()
        .flat_map(|section| &section.settings)
        .find(|setting| setting.id == "history.rules")
        .unwrap();
    assert!(!rule.advanced);
    let by_id = |id: &str| sections.iter().find(|section| section.id == id).unwrap();
    assert_eq!(
        by_id("retention")
            .settings
            .iter()
            .map(|setting| setting.id)
            .collect::<Vec<_>>(),
        [
            "history.retention",
            "history.maxCount",
            "history.rules",
            "localData.storageLimit",
            "localData.storageLimitAction",
        ]
    );
    assert_eq!(
        by_id("cleanup")
            .settings
            .iter()
            .map(|setting| setting.id)
            .collect::<Vec<_>>(),
        [
            "history.cleanupStatus",
            "localData.cleanCache",
            "localData.missingFiles",
            "localData.clearHistory",
        ]
    );
    assert!(
        sections
            .iter()
            .flat_map(|section| &section.settings)
            .any(|item| item.id == "localData.missingFiles")
    );
}

#[test]
fn ids_are_unique_and_paths_name_real_settings() {
    let defaults = serde_json::to_value(Settings::default()).unwrap_or(Value::Null);
    let mut ids = HashSet::new();
    for tab in tabs() {
        for section in &tab.sections {
            for setting in &section.settings {
                assert!(ids.insert(setting.id), "duplicate id {}", setting.id);
                if let Some(key) = setting.path {
                    let path = key.path();
                    assert!(
                        defaults.pointer(&pointer(path)).is_some(),
                        "{} has no settings key {path}",
                        setting.id
                    );
                }
            }
        }
    }
}

#[test]
fn children_follow_their_parent_in_the_same_tab() {
    for tab in tabs() {
        let mut seen = HashMap::new();
        for section in &tab.sections {
            assert!(
                section.settings.iter().any(|row| !row.advanced),
                "{}",
                section.id
            );
            for setting in &section.settings {
                if let Some(parent) = setting.parent {
                    let (parent_section, advanced) = seen
                        .get(parent)
                        .copied()
                        .unwrap_or_else(|| panic!("{} must come after {parent}", setting.id));
                    assert_eq!(setting.advanced, advanced);
                    if setting.id != "appearance.headerRow" {
                        assert_eq!(parent_section, section.id);
                    }
                }
                seen.insert(setting.id, (section.id, setting.advanced));
            }
        }
    }
}

#[test]
fn copy_and_paste_sound_rows_live_in_their_own_tabs_and_collapse_with_the_switch() {
    assert!(
        capture_sections()
            .iter()
            .flat_map(|section| &section.settings)
            .all(|setting| !setting.id.starts_with("copy.sound")
                && !setting.id.starts_with("paste.sound"))
    );
    let sections = paste_sections();
    assert_eq!(
        sections
            .iter()
            .map(|section| section.id)
            .collect::<Vec<_>>(),
        ["copy", "paste"]
    );

    let cases = [
        (
            &sections[0],
            "copy.sound",
            "clipboard.feedback.copySoundVolume",
            true,
        ),
        (
            &sections[1],
            "paste.sound",
            "clipboard.feedback.pasteSoundVolume",
            false,
        ),
    ];
    for (section, sound_id, volume_path, is_copy) in cases {
        let sound = &section.settings;
        let toggle_index = sound
            .iter()
            .position(|setting| setting.id == sound_id)
            .unwrap();
        let ids: Vec<_> = sound[toggle_index..].iter().map(|row| row.id).collect();
        assert_eq!(
            ids,
            [
                sound_id,
                &format!("{sound_id}.tone"),
                &format!("{sound_id}.custom"),
                &format!("{sound_id}.volume")
            ]
        );
        let volume = &sound[toggle_index + 3];
        assert_eq!(volume.path_str(), volume_path);
        assert!(matches!(
            volume.control,
            Control::Slider { min: 0, max: 100 }
        ));

        let mut settings = Settings::default();
        assert!(!sound[toggle_index].is_collapsed(&settings));
        for row in &sound[toggle_index + 1..] {
            assert_eq!(row.parent, Some(sound_id));
            assert!(row.is_collapsed(&settings));
        }
        if is_copy {
            settings.clipboard.feedback.copy_sound = true;
        } else {
            settings.clipboard.feedback.paste_sound = true;
        }
        assert!(
            sound[toggle_index..]
                .iter()
                .filter(|row| row.id != format!("{sound_id}.custom").as_str())
                .all(|row| !row.is_collapsed(&settings))
        );
        assert!(sound[toggle_index + 2].is_collapsed(&settings));
        if is_copy {
            settings.clipboard.feedback.copy_sound_tone = CopySoundTone::Custom;
        } else {
            settings.clipboard.feedback.paste_sound_tone = CopySoundTone::Custom;
        }
        assert!(!sound[toggle_index + 2].is_collapsed(&settings));

        for keyword in ["音效", "提示音", "声音"] {
            assert!(super::super::view::search_matches(
                keyword,
                "",
                sound[toggle_index].keywords
            ));
        }
        for keyword in ["音量", "音效", "试听", "volume", "sound", "preview"] {
            assert!(super::super::view::search_matches(
                keyword,
                "",
                volume.keywords
            ));
        }
    }
}
#[test]
fn image_text_status_lives_only_in_extensions() {
    let capture = capture_sections();
    let rows: Vec<_> = capture
        .iter()
        .flat_map(|section| &section.settings)
        .collect();
    assert!(rows.iter().all(|setting| setting.id != "ocr.enabled"));
    assert!(rows.iter().all(|setting| setting.id != "ocr.status"));
    let extensions = extensions_sections();
    assert!(
        extensions
            .iter()
            .flat_map(|section| &section.settings)
            .any(|setting| setting.id == "ocr.status"
                && matches!(setting.control, Control::ImageTextStatus))
    );
    let tabs = tabs();
    let sync = tabs.iter().position(|tab| tab.id == TabId::Sync).unwrap();
    assert_eq!(tabs[sync + 1].id, TabId::Extensions);
    let manager = &extensions[0].settings[0];
    assert!(manager.control.full_width());
    for keyword in ["扩展", "插件", "extension", "plugin", "OCR", "文字识别"] {
        assert!(super::super::view::search_matches(
            keyword,
            "",
            manager.keywords
        ));
    }
}

#[test]
fn tab_id_index_follows_sidebar_order() {
    assert_eq!(TabId::COUNT, tabs().len());
    for (index, tab) in tabs().iter().enumerate() {
        assert_eq!(tab.id.index(), index);
    }
}
