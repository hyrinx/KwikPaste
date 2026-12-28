use kwikpaste_core::settings::paths::SettingKey;

use super::*;

pub(super) fn capture_sections() -> Vec<Section> {
    vec![
        Section {
            id: "capture",
            settings: vec![
                Setting::new("capture.kinds", Control::CaptureKinds)
                    .path(SettingKey::Capture)
                    .keywords(&[
                        "text",
                        "plain",
                        "html",
                        "rtf",
                        "rich text",
                        "image",
                        "picture",
                        "file",
                        "folder",
                        "record",
                    ]),
                Setting::new("capture.order", Control::CaptureOrder)
                    .path(SettingKey::CaptureOrder)
                    .keywords(&[
                        "priority",
                        "order",
                        "format",
                        "rich text",
                        "格式优先级",
                        "采集顺序",
                    ]),
                Setting::new(
                    "capture.maxTextMb",
                    Control::Number {
                        min: 0,
                        max: u64::from(u32::MAX),
                        suffix: Some("mb"),
                    },
                )
                .path(SettingKey::CaptureMaxTextMb)
                .keywords(&["text", "size", "limit", "mb"]),
                Setting::new(
                    "capture.maxImageMb",
                    Control::Number {
                        min: 0,
                        max: u64::from(u32::MAX),
                        suffix: Some("mb"),
                    },
                )
                .path(SettingKey::CaptureMaxImageMb)
                .keywords(&["image", "picture", "size", "limit", "mb"]),
            ],
        },
        Section {
            id: "mergeLines",
            settings: vec![
                Setting::new("capture.mergeLinesApps", Control::AppExclusion)
                    .path(SettingKey::CaptureMergeLinesAppIds)
                    .keywords(&["pdf", "line break", "newline", "换行", "回车", "app"]),
            ],
        },
        Section {
            id: "sourceFilter",
            settings: vec![
                Setting::new("source.excludedApps", Control::AppExclusion)
                    .path(SettingKey::ExcludedAppIds)
                    .keywords(&["exclude", "ignore", "app", "source", "黑名单", "排除应用"]),
            ],
        },
        Section {
            id: "sensitive",
            settings: vec![
                Setting::new("sensitive.collectSecrets", Control::Switch)
                    .path(SettingKey::CollectSecrets)
                    .keywords(&["token", "key", "secret", "code"]),
                Setting::new("sensitive.redactSecrets", Control::Switch)
                    .path(SettingKey::RedactSecrets)
                    .keywords(&["token", "key", "secret", "redact", "mask"]),
            ],
        },
    ]
}
