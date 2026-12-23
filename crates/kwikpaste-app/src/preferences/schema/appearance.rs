use kwikpaste_core::settings::paths::SettingKey;
use kwikpaste_core::settings::{ListDensity, Settings};

use super::*;

const LANGUAGES: &[&str] = &["zh-CN", "en-US"];

const TEXT_SIZES: &[&str] = &["small", "standard", "large"];
const LIST_DENSITIES: &[&str] = &["comfortable", "standard", "compact", "custom"];
/// 自定义密度可选的条目间距与上下内边距（px），与列表的映射一一对应。
const LIST_ITEM_GAPS: &[u64] = &[0, 2, 4, 6, 8, 12];
const LIST_PADDINGS_Y: &[u64] = &[2, 4, 6, 8];
const DISPLAY_COUNTS: &[u64] = &[1, 2, 3, 4, 5];

const SMOOTH_SCROLLS: &[&str] = &["off", "fast", "standard", "slow"];
/// 界面动画的播放方式，与 `MotionMode` 的 serde 值一致。
const MOTION_MODES: &[&str] = &["followSystem", "always", "off"];

fn not_custom_density(settings: &Settings) -> bool {
    settings.clipboard.display.density != ListDensity::Custom
}

pub(super) fn appearance_sections() -> Vec<Section> {
    vec![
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
