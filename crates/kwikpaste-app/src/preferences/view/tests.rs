use gpui::{Keystroke, Modifiers};

use kwikpaste_core::backup::BackupContainerMode;
use kwikpaste_core::settings::CaptureKind;
use kwikpaste_core::settings::Settings;

use super::{
    backup_confirmation_required, format_socket_address, reorder_capture_kinds, search_matches,
    shortcut_conflicts, shortcut_conflicts_with_settings, shortcut_from_keystroke,
};

#[test]
fn shortcut_conflicts_ignore_modifier_order() {
    assert!(shortcut_conflicts("Alt+X", "X+Alt"));
    assert!(!shortcut_conflicts("Alt+X", "Alt+C"));
    assert!(!shortcut_conflicts("", "Alt+X"));
}

#[test]
fn shortcut_conflicts_name_the_other_setting_including_quick_paste() {
    let mut settings = Settings::default();
    settings.shortcuts.open_clipboard = "Alt+C".to_owned();
    settings.shortcuts.paste_plain = "Alt+P".to_owned();
    for (id, candidate, expected) in [
        (
            "shortcuts.openClipboard",
            "P+Alt",
            Some("shortcuts.pastePlain"),
        ),
        (
            "shortcuts.openClipboard",
            "X+Alt",
            Some("shortcuts.openPreference"),
        ),
        (
            "shortcuts.openPreference",
            "C+Alt",
            Some("shortcuts.openClipboard"),
        ),
        (
            "shortcuts.pastePlain",
            "X+Alt",
            Some("shortcuts.openPreference"),
        ),
        (
            "shortcuts.pastePlain",
            &settings.shortcuts.screenshot_translate.clone(),
            Some("shortcuts.screenshotTranslate"),
        ),
        ("shortcuts.openClipboard", "Alt+C", None),
        ("shortcuts.openClipboard", "", None),
        ("shortcuts.pastePlain", "Alt+Control+1", None),
    ] {
        assert_eq!(
            shortcut_conflicts_with_settings(id, candidate, &settings),
            expected
        );
    }

    settings.shortcuts.quick_paste.modifiers =
        kwikpaste_core::settings::QuickPasteModifiers::ControlAlt;
    for digit in ["1", "3", "9", "0"] {
        assert_eq!(
            shortcut_conflicts_with_settings(
                "shortcuts.pastePlain",
                &format!("Alt+Control+{digit}"),
                &settings
            ),
            Some("shortcuts.quickPaste")
        );
    }
    assert_eq!(
        shortcut_conflicts_with_settings("shortcuts.quickPaste", "Alt+Control+3", &settings),
        None
    );
    settings.shortcuts.paste_plain = "Control+Alt+3".to_owned();
    {
        let id = "shortcuts.quickPaste";
        assert_eq!(
            shortcut_conflicts_with_settings(id, "Alt+3+Control", &settings),
            Some("shortcuts.pastePlain")
        );
    }
    assert_eq!(
        shortcut_conflicts_with_settings("shortcuts.doubleTap", "Alt+3+Control", &settings),
        None
    );
    assert_eq!(
        shortcut_conflicts_with_settings("shortcuts.doubleTapSide", "Alt+3+Control", &settings),
        None
    );
}

#[test]
fn section_headings_avoid_repeating_localized_tab_names() {
    for title in ["外观", "Appearance"] {
        assert_eq!(
            super::section_heading(title, title.into(), false, true),
            None
        );
        assert_eq!(
            super::section_heading(title, title.into(), true, false),
            Some(title.into()),
        );
    }
    assert_eq!(
        super::section_heading("外观", "卡片内容".into(), false, true),
        Some("卡片内容".into()),
    );
}

#[test]
fn search_matches_titles_and_keywords() {
    assert!(search_matches(
        "tray",
        "System startup",
        &["tray", "system"]
    ));
    assert!(!search_matches(
        "missing",
        "System startup",
        &["tray", "system"]
    ));
}

#[test]
fn socket_addresses_keep_ipv6_literals_parseable() {
    assert_eq!(format_socket_address("127.0.0.1", 41573), "127.0.0.1:41573");
    assert_eq!(
        format_socket_address("fe80::1%12", 41573),
        "[fe80::1%12]:41573"
    );
    assert_eq!(
        format_socket_address("[fe80::1%12]", 41573),
        "[fe80::1%12]:41573"
    );
}

#[test]
fn recorded_shortcut_uses_1x_modifier_order_and_physical_key() {
    let keystroke = Keystroke {
        modifiers: Modifiers {
            alt: true,
            shift: true,
            ..Modifiers::default()
        },
        key: "x".to_owned(),
        key_char: Some("x".to_owned()),
    };
    assert_eq!(
        shortcut_from_keystroke(&keystroke).as_deref(),
        Some("Alt+Shift+X")
    );
}

#[test]
fn every_onboarding_shortcut_has_a_settings_path() {
    for id in [
        "shortcuts.openClipboard",
        "shortcuts.openPreference",
        "shortcuts.pastePlain",
    ] {
        assert_eq!(super::shortcut_path(id), Some(id));
    }
}

#[test]
fn modifier_free_recording_accepts_only_function_keys() {
    for (key, expected) in [
        ("f", None),
        ("F", None),
        ("f1", Some("F1")),
        ("f24", Some("F24")),
        ("f25", None),
    ] {
        assert_eq!(
            shortcut_from_keystroke(&Keystroke {
                modifiers: Modifiers::default(),
                key: key.to_owned(),
                key_char: None,
            })
            .as_deref(),
            expected
        );
    }
}

#[test]
fn recorded_punctuation_restores_the_shift_gpui_folds_into_the_key() {
    let recorded = |key: &str, shift: bool| {
        shortcut_from_keystroke(&Keystroke {
            modifiers: Modifiers {
                control: true,
                shift,
                ..Modifiers::default()
            },
            key: key.to_owned(),
            key_char: None,
        })
    };
    assert_eq!(recorded("`", false).as_deref(), Some("Control+`"));
    assert_eq!(recorded("~", false).as_deref(), Some("Control+Shift+`"));
    assert_eq!(recorded("!", false).as_deref(), Some("Control+Shift+1"));
    assert_eq!(
        recorded("up", true).as_deref(),
        Some("Control+Shift+ArrowUp")
    );
}

#[cfg(target_os = "windows")]
#[test]
fn recorded_win_key_is_super_not_control() {
    let keystroke = Keystroke {
        modifiers: Modifiers {
            platform: true,
            ..Modifiers::default()
        },
        key: "c".to_owned(),
        key_char: None,
    };
    assert_eq!(
        shortcut_from_keystroke(&keystroke).as_deref(),
        Some("Super+C")
    );
}

#[test]
fn every_backup_mode_requires_import_confirmation() {
    assert!(backup_confirmation_required(BackupContainerMode::Plain));
    assert!(backup_confirmation_required(BackupContainerMode::Encrypted));
}

#[test]
fn capture_order_drag_reorders_without_dropping_kinds() {
    let mut order = CaptureKind::default_order();
    let last = order.len() - 1;
    assert!(reorder_capture_kinds(&mut order, CaptureKind::Files, last));
    assert_eq!(order.len(), CaptureKind::default_order().len());
    assert_eq!(order.last(), Some(&CaptureKind::Files));
    assert!(!reorder_capture_kinds(&mut order, CaptureKind::Files, last));
}
