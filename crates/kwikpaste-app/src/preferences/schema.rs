//! 偏好窗的结构：分类（侧栏）→ 分组 → 设置项。
//!
//! 设置项 id 是 i18n key（`preferences:schema.settings.<id>.*`）与搜索跳转的目标，挪动分类时保持不变；
//! `path` 是 `settings.json` 的点分 camelCase 路径，读值和写补丁都按它走。

use std::sync::LazyLock;

use super::icons::PrefIcon;
use kwikpaste_core::settings::paths::SettingKey;

mod about;
mod appearance;
mod capture;
mod data;
mod extensions;
mod general;
mod organize;
mod paste;
mod shortcuts;
mod symbols;
mod window;

pub(super) use self::shortcuts::shortcut_settings;
use self::{
    about::about_sections, appearance::appearance_sections, capture::capture_sections,
    data::data_sections, extensions::extensions_sections, general::general_sections,
    organize::organize_sections, paste::paste_sections, shortcuts::shortcut_sections,
    symbols::symbols_sections, window::window_sections,
};

use kwikpaste_core::settings::{ListStyle, MouseKey, Settings};

/// 侧栏分类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabId {
    General,
    Shortcuts,
    Appearance,
    Window,
    Symbols,
    Paste,
    Capture,
    Organize,
    Data,
    Sync,
    Extensions,
    About,
}

impl TabId {
    pub fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Shortcuts => "shortcuts",
            Self::Appearance => "appearance",
            Self::Window => "window",
            Self::Symbols => "symbols",
            Self::Paste => "paste",
            Self::Capture => "capture",
            Self::Organize => "organize",
            Self::Data => "data",
            Self::Sync => "sync",
            Self::Extensions => "extensions",
            Self::About => "about",
        }
    }
}

/// 侧栏里分隔线隔开的三组。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    App,
    Clipboard,
    Data,
}

pub struct Tab {
    pub id: TabId,
    pub group: Group,
    pub icon: PrefIcon,
    pub sections: Vec<Section>,
}

pub struct Section {
    pub id: &'static str,
    pub settings: Vec<Setting>,
}

/// 带示意图的磁贴：选项本身有视觉含义的设置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TilesKind {
    Theme,
    Material,
    ListStyle,
    PanelLayout,
    WindowPosition,
    EmojiCellStroke,
}

impl TilesKind {
    pub fn values(self) -> &'static [&'static str] {
        match self {
            Self::Theme => &["auto", "light", "dark"],
            Self::Material => &["default", "mica", "acrylic"],
            Self::ListStyle => LIST_STYLES,
            Self::PanelLayout => PANEL_LAYOUTS,
            Self::WindowPosition => WINDOW_POSITIONS,
            Self::EmojiCellStroke => EMOJI_CELL_STROKES,
        }
    }
}

/// 权限行的种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionKind {
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    Accessibility,
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    FullDiskAccess,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    RunAsAdministrator,
}

/// 下拉或分段的选项：值的文案取 `schema.settings.<id>.options.<value>`；快捷键选项直接显示按键。
#[derive(Clone, Copy, Debug)]
pub enum Options {
    Values(&'static [&'static str]),
    /// 数字取值（列表间距、内边距），文案同样按值取。
    Numbers(&'static [u64]),
    /// `(值, 快捷键字面量)`：快速粘贴的修饰键。
    Shortcuts(&'static [(&'static str, &'static str)]),
}

/// 设置项右侧的控件。
#[derive(Clone, Copy, Debug)]
pub enum Control {
    Switch,
    /// 选项多或文案长：下拉。
    Select(Options),
    /// 两到六个短选项：分段控件，全部选项一眼可见。
    Segmented(Options),
    Number {
        min: u64,
        max: u64,
        suffix: Option<&'static str>,
    },
    Slider {
        min: u8,
        max: u8,
    },
    Tiles(TilesKind),
    /// 要记录的内容类型：一组复选框，提交时展开成 `capture.<kind>` 五个开关。
    CaptureKinds,
    /// 采集优先级：可拖动排序的列表。
    CaptureOrder,
    /// 卡片上显示哪些快捷按钮及顺序。
    ActionVisibility,
    /// 左右并列的内置与自定义分组栏设置，直接拖动排序与勾选显隐。
    GroupBarLayout,
    /// 忽略的应用：一行加「管理」对话框。
    AppExclusion,
    /// 打开时选中的分组。
    GroupSelect,
    /// 按钮。
    Action {
        danger: bool,
    },
    Permission(PermissionKind),
    /// 保留时长：数值加单位。
    Retention,
    /// 按类型、来源、大小的清理规则。
    RetentionRules,
    /// 用户文本匹配规则列表。
    CustomRules,
    /// 按来源应用自动归入分组的规则列表。
    AutoGroupRules,
    /// 清理状态与「立即清理」。
    CleanupStatus,
    /// 数据概览。
    StorageOverview,
    /// 局域网同步的设备、配对与连接控制面板。
    LanSync,
    /// 官方扩展的安装、更新与启用控制面板。
    Extensions,
    /// 图片文字识别的进度、结果和系统能力（开关下面的一行，按状态换标题和按钮）。
    ImageTextStatus,
    ShortcutRecorder,
    /// 剪贴板窗口内的按键表，点按键重新录制。
    PanelShortcuts,
    /// 卡片分类标签的显隐与颜色列表。
    CategoryTags,
}

impl Control {
    /// 采集类型、采集顺序、清理规则和磁贴需要整行宽度，换到标题下方单独一行。
    pub fn full_width(self) -> bool {
        matches!(
            self,
            Self::Tiles(_)
                | Self::CaptureKinds
                | Self::CaptureOrder
                | Self::RetentionRules
                | Self::CustomRules
                | Self::AutoGroupRules
                | Self::LanSync
                | Self::Extensions
                | Self::PanelShortcuts
                | Self::CategoryTags
        )
    }
}

pub struct Setting {
    pub id: &'static str,
    /// 放在所属分组的更多选项里；首次引导忽略此标记。
    pub advanced: bool,
    /// 作为子项缩进展示，但不折叠、不显示收起按钮。
    pub indented: bool,
    pub keywords: &'static [&'static str],
    pub control: Control,
    /// 对应的设置键；按钮、概览这类没有设置值的行为 `None`。
    pub path: Option<SettingKey>,
    /// 子项：父开关关闭时整行收起。
    pub parent: Option<&'static str>,
    pub disabled_when: Option<fn(&Settings) -> bool>,
}

impl Setting {
    const fn new(id: &'static str, control: Control) -> Self {
        Self {
            id,
            advanced: false,
            indented: false,
            keywords: &[],
            control,
            path: None,
            parent: None,
            disabled_when: None,
        }
    }

    /// 对应的 `settings.json` 点分路径；没有设置值时返回空串。
    pub fn path_str(&self) -> &'static str {
        self.path.map_or("", SettingKey::path)
    }

    const fn advanced(mut self) -> Self {
        self.advanced = true;
        self.indented = true;
        self
    }

    const fn indented(mut self) -> Self {
        self.indented = true;
        self
    }

    const fn path(mut self, path: SettingKey) -> Self {
        self.path = Some(path);
        self
    }

    const fn keywords(mut self, keywords: &'static [&'static str]) -> Self {
        self.keywords = keywords;
        self
    }

    const fn child_of(
        mut self,
        parent: &'static str,
        disabled_when: fn(&Settings) -> bool,
    ) -> Self {
        self.parent = Some(parent);
        self.disabled_when = Some(disabled_when);
        self
    }

    /// 只是不可用、不收起（不是父开关的子项）。
    const fn disabled_when(mut self, disabled_when: fn(&Settings) -> bool) -> Self {
        self.disabled_when = Some(disabled_when);
        self
    }

    pub fn is_disabled(&self, settings: &Settings) -> bool {
        self.disabled_when
            .is_some_and(|disabled| disabled(settings))
    }

    /// 父开关关闭时子项整行收起，搜索可引导用户前往父项。
    pub fn is_collapsed(&self, settings: &Settings) -> bool {
        self.parent.is_some() && self.is_disabled(settings)
    }
}

/// 鼠标键位绑定下拉的选项；文案统一取 `binding.options.<value>`。
pub(super) const MOUSE_KEYS: &[&str] = &[
    "disabled",
    "leftClick",
    "leftDoubleClick",
    "middle",
    "side1",
    "side2",
];
const LIST_STYLES: &[&str] = &["card", "seamless"];
const PANEL_LAYOUTS: &[&str] = &["single", "split"];
const WINDOW_POSITIONS: &[&str] = &["followCursor", "center", "remember"];
/// 表情格子描边的四种效果，与 `EmojiCellStroke` 的 serde 值一致。
const EMOJI_CELL_STROKES: &[&str] = &["off", "hover", "always", "strong"];
/// 快速粘贴的修饰键：显示顺序，快捷键字面量与 `QuickPasteModifiers::accelerator` 一致。
pub const QUICK_PASTE_MODIFIERS: &[(&str, &str)] = &[
    ("disabled", "Disabled"),
    ("controlShift", "Control+Shift"),
    ("controlAlt", "Control+Alt"),
    ("altShift", "Alt+Shift"),
    ("alt", "Alt"),
    ("control", "Control"),
];
/// 与 Rust `MIN_STORAGE_LIMIT_MB` 一致；上限 1 TB。
pub const STORAGE_LIMIT_MIN_MB: u64 = 100;
pub const STORAGE_LIMIT_MAX_MB: u64 = 1024 * 1024;

/// 全部分类。平台条件：`portable` 时不显示以管理员身份运行（计划任务记着 exe 路径）。
/// 结构只随 `portable` 变化，偏好窗每帧都要遍历，所以各建一次后共用。
pub fn tabs(portable: bool) -> &'static [Tab] {
    static INSTALLED: LazyLock<Vec<Tab>> = LazyLock::new(|| build_tabs(false));
    static PORTABLE: LazyLock<Vec<Tab>> = LazyLock::new(|| build_tabs(true));
    if portable { &PORTABLE } else { &INSTALLED }
}

fn build_tabs(portable: bool) -> Vec<Tab> {
    vec![
        Tab {
            id: TabId::General,
            group: Group::App,
            icon: PrefIcon::Settings,
            sections: general_sections(portable),
        },
        Tab {
            id: TabId::Shortcuts,
            group: Group::App,
            icon: PrefIcon::Keyboard,
            sections: shortcut_sections(),
        },
        Tab {
            id: TabId::Appearance,
            group: Group::App,
            icon: PrefIcon::Palette,
            sections: appearance_sections(),
        },
        Tab {
            id: TabId::Window,
            group: Group::Clipboard,
            icon: PrefIcon::PanelTop,
            sections: window_sections(),
        },
        Tab {
            id: TabId::Symbols,
            group: Group::Clipboard,
            icon: PrefIcon::Smile,
            sections: symbols_sections(),
        },
        Tab {
            id: TabId::Paste,
            group: Group::Clipboard,
            icon: PrefIcon::ClipboardPaste,
            sections: paste_sections(),
        },
        Tab {
            id: TabId::Capture,
            group: Group::Clipboard,
            icon: PrefIcon::ClipboardPlus,
            sections: capture_sections(),
        },
        Tab {
            id: TabId::Organize,
            group: Group::Clipboard,
            icon: PrefIcon::FolderTree,
            sections: organize_sections(),
        },
        Tab {
            id: TabId::Data,
            group: Group::Data,
            icon: PrefIcon::Database,
            sections: data_sections(),
        },
        Tab {
            id: TabId::Sync,
            group: Group::Data,
            icon: PrefIcon::FolderSync,
            sections: vec![Section {
                id: "lanSync",
                settings: vec![
                    Setting::new("sync.lan.devices", Control::LanSync).keywords(&[
                        "sync", "lan", "network", "pair", "device", "ipv4", "ipv6", "remote",
                        "server", "docker", "cloud", "internet",
                    ]),
                ],
            }],
        },
        Tab {
            id: TabId::Extensions,
            group: Group::Data,
            icon: PrefIcon::Puzzle,
            sections: extensions_sections(),
        },
        Tab {
            id: TabId::About,
            group: Group::Data,
            icon: PrefIcon::Info,
            sections: about_sections(),
        },
    ]
}

const PAUSE_KEYWORDS: &[&str] = &[
    "游戏",
    "全屏",
    "game",
    "fullscreen",
    "full screen",
    "exclude",
    "pause",
];

const SCREENSHOT_KEYWORDS: &[&str] = &[
    "shortcut",
    "hotkey",
    "快捷键",
    "screenshot",
    "截图",
    "ocr",
    "translate",
    "翻译",
];

#[cfg(test)]
mod tests;
