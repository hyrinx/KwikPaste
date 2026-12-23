use kwikpaste_core::settings::paths::SettingKey;

use super::*;

const OPEN_RANGES: &[&str] = &["preserve", "all", "favorite"];
const OPEN_CATEGORIES: &[&str] = &[
    "preserve", "all", "text", "image", "files", "link", "cloud", "video", "document",
];
const HOVER_DELAYS: &[&str] = &["ms300", "ms500", "ms1000"];
const TEXT_VIEWS: &[&str] = &["plain", "words"];
/// 预览窗与卡片之间可选的距离（px）。
const PREVIEW_GAPS: &[u64] = &[0, 8, 16, 28, 40, 56];

pub(super) fn window_sections() -> Vec<Section> {
    vec![
        Section {
            id: "window",
            settings: vec![
                Setting::new("window.position", Control::Tiles(TilesKind::WindowPosition))
                    .path(SettingKey::WindowPosition)
                    .keywords(&["window", "position", "cursor"]),
                Setting::new("window.scrollToTopOnOpen", Control::Switch)
                    .path(SettingKey::ScrollToTopOnOpen)
                    .keywords(&["window", "scroll", "top", "open"]),
                Setting::new(
                    "window.selectRangeOnOpen",
                    Control::Segmented(Options::Values(OPEN_RANGES)),
                )
                .path(SettingKey::SelectRangeOnOpen)
                .keywords(&["window", "range", "all", "favorite", "open"])
                .indented(),
                Setting::new(
                    "window.selectCategoryOnOpen",
                    Control::Select(Options::Values(OPEN_CATEGORIES)),
                )
                .path(SettingKey::SelectCategoryOnOpen)
                .keywords(&["window", "category", "kind", "all", "open"])
                .indented(),
                Setting::new("window.selectGroupOnOpen", Control::GroupSelect)
                    .path(SettingKey::SelectGroupOnOpen)
                    .keywords(&["window", "group", "folder", "all", "open"])
                    .indented(),
            ],
        },
        Section {
            id: "search",
            settings: vec![
                Setting::new("search.defaultFocus", Control::Switch)
                    .path(SettingKey::SearchDefaultFocus)
                    .keywords(&["search", "focus", "open"]),
                Setting::new("search.clearOnHide", Control::Switch)
                    .path(SettingKey::SearchClearOnHide)
                    .keywords(&["search", "clear", "hide"]),
            ],
        },
        Section {
            id: "preview",
            settings: vec![
                Setting::new("preview.hover", Control::Switch)
                    .path(SettingKey::PreviewHoverEnabled)
                    .keywords(&["preview", "hover"]),
                Setting::new(
                    "preview.delay",
                    Control::Segmented(Options::Values(HOVER_DELAYS)),
                )
                .path(SettingKey::PreviewHoverDelayMs)
                .keywords(&["preview", "delay", "hover"])
                .child_of("preview.hover", |settings| {
                    !settings.clipboard.preview.hover_enabled
                }),
                Setting::new("preview.space", Control::Switch)
                    .path(SettingKey::PreviewSpaceEnabled)
                    .keywords(&["space", "preview", "keyboard"]),
                Setting::new(
                    "preview.textView",
                    Control::Segmented(Options::Values(TEXT_VIEWS)),
                )
                .path(SettingKey::PreviewTextView)
                .keywords(&["preview", "text", "words", "split"]),
                Setting::new("appearance.showOriginalPreview", Control::Switch)
                    .path(SettingKey::ShowOriginalPreview)
                    .keywords(&["note", "hover", "original", "preview"]),
                Setting::new(
                    "preview.gap",
                    Control::Segmented(Options::Numbers(PREVIEW_GAPS)),
                )
                .path(SettingKey::PreviewGap)
                .keywords(&["preview", "gap", "spacing", "distance", "margin"]),
            ],
        },
    ]
}
