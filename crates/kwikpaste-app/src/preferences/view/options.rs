//! 设置项的下拉选项、标签文案与绑定键值转换。

use super::*;

pub(in crate::preferences) fn capture_kind_label(kind: CaptureKind) -> gpui::SharedString {
    let key = match kind {
        CaptureKind::Text => "text",
        CaptureKind::Html => "html",
        CaptureKind::Rtf => "rtf",
        CaptureKind::Image => "image",
        CaptureKind::Files => "files",
    };
    i18n::t(&format!("preferences:schema.captureKinds.{key}"))
}

pub(in crate::preferences) fn capture_kind_icon(kind: CaptureKind) -> PrefIcon {
    match kind {
        CaptureKind::Text => PrefIcon::ClipboardType,
        CaptureKind::Html => PrefIcon::FileCode,
        CaptureKind::Rtf => PrefIcon::FileType,
        CaptureKind::Image => PrefIcon::FileImage,
        CaptureKind::Files => PrefIcon::Files,
    }
}

pub(in crate::preferences) fn retention_label(
    value: u32,
    unit: RetentionUnit,
) -> gpui::SharedString {
    if matches!(unit, RetentionUnit::Forever) || value == 0 {
        return i18n::t("preferences:retentionRules.summary.keepForever");
    }
    let key = match unit {
        RetentionUnit::Minutes => "minutes",
        RetentionUnit::Hours => "hours",
        RetentionUnit::Days => "days",
        RetentionUnit::Weeks => "weeks",
        RetentionUnit::Months => "months",
        RetentionUnit::Forever => "forever",
    };
    i18n::t_args(
        &format!("preferences:retentionRules.durations.{key}"),
        &[("count", &value.to_string())],
    )
}

pub(in crate::preferences) fn retention_unit_key(unit: RetentionUnit) -> &'static str {
    match unit {
        RetentionUnit::Minutes => "minutes",
        RetentionUnit::Hours => "hours",
        RetentionUnit::Days => "days",
        RetentionUnit::Weeks => "weeks",
        RetentionUnit::Months => "months",
        RetentionUnit::Forever => "forever",
    }
}

pub(in crate::preferences) fn retention_unit_options() -> Vec<SelectOption> {
    ["minutes", "hours", "days", "weeks", "months", "forever"]
        .into_iter()
        .map(|key| {
            SelectOption::new(
                key,
                i18n::t(&format!("preferences:schema.retentionUnits.{key}")),
            )
        })
        .collect()
}

/// 下拉设置的候选项（值、当前语言的文字）。
pub(in crate::preferences) fn select_options(setting: &Setting) -> Vec<SelectOption> {
    text::options(setting)
        .into_iter()
        .map(|(value, label)| SelectOption::new(value, label))
        .collect()
}

/// 该键位被哪个动作占用（占用者不是当前动作才算冲突）。
pub(in crate::preferences) fn mouse_key_owner(
    key: MouseKey,
    self_action: MouseAction,
    settings: &Settings,
) -> Option<MouseAction> {
    if key == MouseKey::Disabled {
        return None;
    }
    settings
        .clipboard
        .content
        .mouse_bindings
        .action_for(key)
        .filter(|owner| *owner != self_action)
}

/// 下拉所在的绑定动作；只有复制/粘贴页的绑定下拉有这个身份。
pub(in crate::preferences) fn binding_action_of(setting_id: &str) -> Option<MouseAction> {
    match setting_id {
        "binding.copy" => Some(MouseAction::Copy),
        "binding.paste" => Some(MouseAction::Paste),
        _ => None,
    }
}

/// 动作对应的设置项，点击被占用键位时跳转过去。查看绑定没有独立设置项。
pub(in crate::preferences) fn binding_action_target(
    action: MouseAction,
) -> Option<(TabId, &'static str)> {
    match action {
        MouseAction::Copy => Some((TabId::Paste, "binding.copy")),
        MouseAction::Paste => Some((TabId::Paste, "binding.paste")),
        MouseAction::OpenClipboard => Some((TabId::Shortcuts, "shortcuts.openClipboard")),
        MouseAction::View => None,
    }
}

/// 鼠标键位绑定下拉：展示所有键位，被其它动作占用的键位用警告色显示。
pub(in crate::preferences) fn mouse_binding_options(
    setting: &Setting,
    settings: &Settings,
) -> Option<Vec<SelectOption>> {
    let action = binding_action_of(setting.id)?;

    Some(
        text::options(setting)
            .into_iter()
            .map(|(value, label)| {
                let option = SelectOption::new(value.clone(), label);
                match mouse_key_owner(mouse_key_from_value(&value), action, settings) {
                    Some(_) => option.warning(),
                    None => option,
                }
            })
            .collect(),
    )
}

pub(in crate::preferences) fn mouse_key_from_value(value: &str) -> MouseKey {
    match value {
        "leftClick" => MouseKey::LeftClick,
        "leftDoubleClick" => MouseKey::LeftDoubleClick,
        "middle" => MouseKey::Middle,
        "side1" => MouseKey::Side1,
        "side2" => MouseKey::Side2,
        _ => MouseKey::Disabled,
    }
}

pub(in crate::preferences) fn startup_group_label(value: &str) -> gpui::SharedString {
    i18n::t(&format!(
        "preferences:schema.settings.window.selectGroupOnOpen.options.{value}"
    ))
}

pub(in crate::preferences) fn retention_unit_from_key(key: &str) -> RetentionUnit {
    match key {
        "minutes" => RetentionUnit::Minutes,
        "hours" => RetentionUnit::Hours,
        "days" => RetentionUnit::Days,
        "weeks" => RetentionUnit::Weeks,
        "months" => RetentionUnit::Months,
        _ => RetentionUnit::Forever,
    }
}

pub(in crate::preferences) fn retention_rule_summary(rule: &RetentionRule) -> gpui::SharedString {
    let mut parts = Vec::new();
    if rule.categories.is_empty() {
        parts.push(i18n::t("preferences:retentionRules.summary.all").to_string());
    } else {
        parts.push(
            rule.categories
                .iter()
                .map(|category| category_label(*category).to_string())
                .collect::<Vec<_>>()
                .join("、"),
        );
    }
    if rule.min_size_kb > 0 {
        parts.push(
            i18n::t_args(
                "preferences:retentionRules.summary.larger",
                &[("size", &format!("{} KB", rule.min_size_kb))],
            )
            .to_string(),
        );
    }
    if rule.sensitive_only {
        parts.push(i18n::t("preferences:retentionRules.summary.sensitive").to_string());
    }
    if rule.unused_only {
        parts.push(i18n::t("preferences:retentionRules.summary.unused").to_string());
    }
    parts.join(" · ").into()
}

pub(in crate::preferences) fn category_label(category: ContentCategory) -> gpui::SharedString {
    let key = match category {
        ContentCategory::Text => "text",
        ContentCategory::Html => "html",
        ContentCategory::Rtf => "rtf",
        ContentCategory::Url => "url",
        ContentCategory::Cloud => "cloud",
        ContentCategory::Email => "email",
        ContentCategory::Color => "color",
        ContentCategory::Path => "path",
        ContentCategory::Image => "image",
        ContentCategory::Video => "video",
        ContentCategory::Document => "document",
        ContentCategory::Files => "files",
    };
    i18n::t(&format!("preferences:overview.categories.names.{key}"))
}

pub(in crate::preferences) fn format_socket_address(address: &str, port: u16) -> String {
    if address.starts_with('[') || !address.contains(':') {
        format!("{address}:{port}")
    } else {
        format!("[{address}]:{port}")
    }
}

pub(in crate::preferences) fn platform_label(
    platform: crate::clipboard::model::item::Platform,
) -> &'static str {
    match platform {
        crate::clipboard::model::item::Platform::Windows => "Windows",
        crate::clipboard::model::item::Platform::Macos => "macOS",
    }
}

/// 分类标签在剪贴板文案里的类型键（链接与网盘各有独立文案）。
pub(in crate::preferences) fn tag_type_key(kind: TagKind) -> &'static str {
    match kind {
        TagKind::Link => "url",
        TagKind::Cloud => "cloud",
        TagKind::Email => "email",
        TagKind::Color => "color",
        TagKind::Path => "path",
        TagKind::Image => "image",
        TagKind::Video => "video",
        TagKind::Audio => "audio",
        TagKind::Document => "document",
        TagKind::Archive => "archive",
        TagKind::Code => "code",
        TagKind::Executable => "executable",
        TagKind::Font => "font",
        TagKind::Design => "design",
        TagKind::Files => "files",
        TagKind::Directory => "directory",
    }
}

pub(in crate::preferences) fn is_hex_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}
