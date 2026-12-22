//! 设置项的点分路径，与 `settings.json` 的 camelCase 键一一对应。
//!
//! 宿主收到 [`crate::CoreEvent::SettingsUpdated`] 后用 [`super::SettingsDelta::touches`] 判断要不要重排列表、
//! 重注册快捷键等；路径写成常量，界面各处共用，不在调用处手拼字符串。

/// 离线模式（`General::offline_mode`）。
pub const OFFLINE_MODE: &str = "general.offlineMode";

/// 用户定义的文本正则规则。
pub const CUSTOM_RULES: &str = "clipboard.customRules";

/// 文本摘要最多显示行数（`Display::text_max_lines`）。
pub const TEXT_MAX_LINES: &str = "clipboard.display.textMaxLines";
/// 图片卡片显示高度上限（`Display::image_max_height`）。
pub const IMAGE_MAX_HEIGHT: &str = "clipboard.display.imageMaxHeight";
/// 列表样式：卡片或贴边（`Display::list_style`）。
pub const LIST_STYLE: &str = "clipboard.display.listStyle";
/// 面板布局：单栏或双栏（`Display::layout`）。
pub const LAYOUT: &str = "clipboard.display.layout";
/// 列表疏密（`Display::density`）。
pub const DENSITY: &str = "clipboard.display.density";
/// 自定义疏密下的各项尺寸（`Display::custom_layout`）。
pub const CUSTOM_LAYOUT: &str = "clipboard.display.customLayout";
/// 文件记录最多显示的条目数（`Display::file_max_count`）。
pub const FILE_MAX_COUNT: &str = "clipboard.display.fileMaxCount";
/// 文本记录下方的快捷信息（`Display::quick_snippets`）。
pub const QUICK_SNIPPETS: &str = "clipboard.display.quickSnippets";
/// 快捷信息及预览文字按类型着色（`Display::quick_snippet_colors`）。
pub const QUICK_SNIPPET_COLORS: &str = "clipboard.display.quickSnippetColors";
/// 卡片分类标签的显隐与自定义颜色（`Clipboard::category_tags`）。
pub const CATEGORY_TAGS: &str = "clipboard.categoryTags";
/// 打开剪贴板窗口时回到列表顶部（`Window::scroll_to_top_on_open`）。
pub const SCROLL_TO_TOP_ON_OPEN: &str = "clipboard.window.scrollToTopOnOpen";
/// 界面动效总开关（`Appearance::motion`）。
pub const MOTION: &str = "appearance.motion";
/// 鼠标键位到动作的统一绑定表（`Content::mouse_bindings`）。
pub const MOUSE_BINDINGS: &str = "clipboard.content.mouseBindings";
/// 历史列表默认排序（`Content::sort`）。
pub const SORT: &str = "clipboard.content.sort";
/// 粘贴图片到桌面或资源管理器时自动作为文件（`Content::paste_image_as_file`）。
pub const PASTE_IMAGE_AS_FILE: &str = "clipboard.content.pasteImageAsFile";

/// 改了就要重新排版列表的设置。
pub const LIST_LAYOUT: [&str; 8] = [
    LAYOUT,
    TEXT_MAX_LINES,
    IMAGE_MAX_HEIGHT,
    LIST_STYLE,
    DENSITY,
    CUSTOM_LAYOUT,
    FILE_MAX_COUNT,
    QUICK_SNIPPETS,
];

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::settings::{Settings, SettingsDelta};

    const ALL: [&str; 15] = [
        CUSTOM_RULES,
        LAYOUT,
        TEXT_MAX_LINES,
        IMAGE_MAX_HEIGHT,
        LIST_STYLE,
        DENSITY,
        CUSTOM_LAYOUT,
        FILE_MAX_COUNT,
        QUICK_SNIPPETS,
        CATEGORY_TAGS,
        SCROLL_TO_TOP_ON_OPEN,
        MOTION,
        MOUSE_BINDINGS,
        SORT,
        PASTE_IMAGE_AS_FILE,
    ];

    fn pointer(path: &str) -> String {
        format!("/{}", path.replace('.', "/"))
    }

    /// 按路径建一个只改这一项的 patch，值取默认设置里的原值。
    fn patch_for(path: &str, value: Value) -> Value {
        path.rsplit('.')
            .fold(value, |inner, key| json!({ key: inner }))
    }

    /// 每个路径都对应设置文件里真实存在的键，改到它时 delta 能判断出来，改别处时不会误判。
    #[test]
    fn every_path_names_a_real_setting_and_is_seen_by_the_delta() {
        let defaults = serde_json::to_value(Settings::default()).unwrap();

        for path in ALL {
            let value = defaults
                .pointer(&pointer(path))
                .unwrap_or_else(|| panic!("{path} is not a settings key"))
                .clone();
            let delta = SettingsDelta::from_patch(&patch_for(path, value));

            assert!(delta.touches(path), "{path}");
            for other in ALL.iter().filter(|other| **other != path) {
                assert!(!delta.touches(other), "{path} should not touch {other}");
            }
        }
    }

    #[test]
    fn replacing_the_display_section_touches_every_layout_setting() {
        let delta = SettingsDelta::from_patch(&json!({"clipboard": {"display": null}}));

        for path in LIST_LAYOUT {
            assert!(delta.touches(path), "{path}");
        }
        assert!(!delta.touches(MOUSE_BINDINGS));
        assert!(SettingsDelta::replaced().touches(SCROLL_TO_TOP_ON_OPEN));
    }
}
