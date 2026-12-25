use kwikpaste_core::settings::paths::SettingKey;
use kwikpaste_core::settings::{ListDensity, ListStyle, Settings};

use super::*;

const OPEN_RANGES: &[&str] = &["preserve", "all", "favorite"];
const OPEN_CATEGORIES: &[&str] = &[
    "preserve", "all", "text", "image", "files", "link", "cloud", "video", "document", "email",
];
const HOVER_DELAYS: &[&str] = &["ms300", "ms500", "ms1000"];
const TEXT_VIEWS: &[&str] = &["plain", "words"];
/// 预览窗与卡片之间可选的距离（px）。
const PREVIEW_GAPS: &[u64] = &[0, 8, 16, 28, 40, 56];
const LIST_DENSITIES: &[&str] = &["comfortable", "standard", "compact", "custom"];
/// 自定义密度可选的条目间距与上下内边距（px），与列表的映射一一对应。
const LIST_ITEM_GAPS: &[u64] = &[0, 2, 4, 6, 8, 12];
const LIST_PADDINGS_Y: &[u64] = &[2, 4, 6, 8];
const DISPLAY_COUNTS: &[u64] = &[1, 2, 3, 4, 5];

fn not_custom_density(settings: &Settings) -> bool {
    settings.clipboard.display.density != ListDensity::Custom
}

/// 「窗口与卡片」页：窗口行为、搜索、预览、布局、卡片内容与分类标签。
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
        Section {
            id: "layout",
            settings: vec![
                Setting::new(
                    "appearance.panelLayout",
                    Control::Tiles(TilesKind::PanelLayout),
                )
                .path(SettingKey::Layout)
                .keywords(&[
                    "layout", "split", "column", "favorite", "group", "sidebar", "两栏", "分栏",
                ]),
                Setting::new("appearance.listStyle", Control::Tiles(TilesKind::ListStyle))
                    .path(SettingKey::ListStyle)
                    .keywords(&["list", "card", "seamless", "divider", "style"]),
                Setting::new(
                    "appearance.listDensity",
                    Control::Segmented(Options::Values(LIST_DENSITIES)),
                )
                .path(SettingKey::Density)
                .keywords(&["density", "compact", "spacing", "height", "custom"]),
                // 无间风格条目贴边排列，间距不生效，一并收起。
                Setting::new(
                    "appearance.itemGap",
                    Control::Segmented(Options::Numbers(LIST_ITEM_GAPS)),
                )
                .path(SettingKey::CustomLayoutItemGap)
                .keywords(&["density", "gap", "spacing", "margin"])
                .child_of("appearance.listDensity", |settings| {
                    not_custom_density(settings)
                        || settings.clipboard.display.list_style == ListStyle::Seamless
                }),
                Setting::new(
                    "appearance.itemPadding",
                    Control::Segmented(Options::Numbers(LIST_PADDINGS_Y)),
                )
                .path(SettingKey::CustomLayoutPaddingY)
                .keywords(&["density", "padding", "height"])
                .child_of("appearance.listDensity", not_custom_density),
            ],
        },
        Section {
            id: "cards",
            settings: vec![
                Setting::new("appearance.headerRow", Control::Switch)
                    .path(SettingKey::CustomLayoutHeaderRow)
                    .keywords(&[
                        "density",
                        "header",
                        "time",
                        "type",
                        "icon",
                        "记录信息",
                        "头部行",
                    ])
                    .child_of("appearance.listDensity", not_custom_density),
                Setting::new("actions.visible", Control::ActionVisibility)
                    .path(SettingKey::ItemActions)
                    .keywords(&["action", "hover", "buttons", "快捷动作", "悬停按钮"]),
                Setting::new("paste.quickSnippets", Control::Switch)
                    .path(SettingKey::QuickSnippets)
                    .keywords(&["quick", "snippet", "extract", "number", "code"]),
                Setting::new("paste.quickSnippetColors", Control::Switch)
                    .path(SettingKey::QuickSnippetColors)
                    .keywords(&["quick", "snippet", "color", "highlight"])
                    .child_of("paste.quickSnippets", |settings| {
                        !settings.clipboard.display.quick_snippets
                    }),
                Setting::new(
                    "appearance.textMaxLines",
                    Control::Segmented(Options::Numbers(DISPLAY_COUNTS)),
                )
                .path(SettingKey::TextMaxLines)
                .keywords(&["density", "text", "line", "compact"]),
                Setting::new(
                    "appearance.imageMaxHeight",
                    Control::Number {
                        min: 20,
                        max: 100,
                        suffix: Some("px"),
                    },
                )
                .path(SettingKey::ImageMaxHeight)
                .keywords(&["density", "image", "height", "thumbnail"]),
                Setting::new(
                    "appearance.fileMaxCount",
                    Control::Segmented(Options::Numbers(DISPLAY_COUNTS)),
                )
                .path(SettingKey::FileMaxCount)
                .keywords(&["density", "file", "count", "array"]),
            ],
        },
        Section {
            id: "categoryTags",
            settings: vec![
                Setting::new("appearance.categoryTags", Control::CategoryTags)
                    .path(SettingKey::CategoryTags)
                    .keywords(&[
                        "tag", "badge", "category", "color", "hide", "文件", "分类", "标签",
                        "颜色", "隐藏",
                    ]),
            ],
        },
    ]
}
