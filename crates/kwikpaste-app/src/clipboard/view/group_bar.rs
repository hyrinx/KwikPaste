//! 头部下方的分组栏：左侧功能切换（剪贴板 / 表情 / 颜文字）、中间当前功能的分类、右侧自定义分组。
//!
//! - 单栏一条栏：功能切换 + 剪贴板分类（收藏开关与文本 / 图片等分类）或工具分类页签 + 自定义分组；
//! - 双栏拆成两条：左栏是剪贴板（收藏、分类与自定义分组），右栏是工具（表情 / 颜文字切换与当前工具页签）；
//! - 剪贴板的收藏与分类按偏好 `clipboard.window.groupBar` 显示和排序；收藏是独立开关，可与分类、分组叠加；
//! - 自定义分组只有剪贴板有，右键可以编辑、隐藏、删除；隐藏的分组不出现在栏上，放不下的收进「更多」菜单；
//! - 右侧「新增 / 更多」固定在右端，左侧放不下时在按钮前渐隐裁掉，不会把按钮顶出栏外；
//! - 工具分类页签放不下时横向滚动（滚轮也映射为横向），选中的页签自动滚进可见区。

use std::sync::Arc;

use gpui::{
    AnyElement, Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px,
};
use kwikpaste_core::settings::{GroupBarEntry, SmoothScroll};
use kwikpaste_emoji::EmojiCategoryId;
use kwikpaste_kaomoji::KaomojiCategoryId;
use kwikpaste_ui::{
    Glyph, IconButtonLook as Look, IconName, MenuEntry, MenuItem, MenuTrigger, context_menu,
    group_icon_path, icon_button, motion, separator, tab_strip,
    theme::{self, panel, space},
};

use crate::{
    clipboard::{
        model::filter::{Category, ListFilter, Range, entry_category},
        source::Group,
    },
    i18n::t,
    platform::window_drag::WindowDragArea as _,
};

/// 按钮、栏内留白及分隔线（含左右边距）的设计宽度，按 16 px 的 rem 基准换算。
const BUTTON: f32 = 24.;
const PADDING: f32 = 12.;
const SEPARATOR: f32 = 1. + 2. * 4.;
const BAR_GAP: f32 = panel::BAR_GAP.0 * 16.;

/// 分组栏放哪些按钮。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarMode {
    /// 单栏：功能切换、当前功能分类与自定义分组。
    Full,
    /// 双栏的左栏：剪贴板的收藏、分类与自定义分组。
    Clipboard,
    /// 双栏的右栏：工具切换（表情 / 颜文字）与当前工具的分类页签。
    Tools,
}

/// 分组栏发给主窗口的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupBarEvent {
    /// 点击收藏开关：在收藏与全部之间切换。
    ToggleRange,
    ToggleCategory(Category),
    ToggleGroup(Arc<str>),
    EditGroup(Group),
    HideGroup(Group),
    DeleteGroup(Group),
    NewGroup,
    ManageGroups,
    /// 点击「剪贴板」功能按钮：切回剪贴板页面。
    OpenClipboard,
    /// 点击表情按钮：主窗口在列表与表情页面之间切换。
    OpenEmoji,
    /// 表情模式下点击分类页签。
    SelectEmoji(EmojiCategoryId),
    /// 点击颜文字按钮：主窗口在剪贴板 / 表情与颜文字页面之间切换。
    OpenKaomoji,
    /// 颜文字模式下点击分类页签。
    SelectKaomoji(KaomojiCategoryId),
}

/// 分组栏当前处于哪个选择器页面。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerMode {
    Emoji(EmojiCategoryId),
    Kaomoji(KaomojiCategoryId),
}

pub struct GroupBar {
    mode: BarMode,
    entries: Vec<GroupBarEntry>,
    groups: Vec<Group>,
    range: Range,
    category: Option<Category>,
    group_id: Option<Arc<str>>,
    /// 选择器模式：`None` 为剪贴板；`Some` 时分类区渲染表情或颜文字页签，
    /// 值是当前选中的分类页签。
    picker: Option<PickerMode>,
    /// 工具分类页签的横向滚动位置。
    tabs_scroll: ScrollHandle,
    /// 最近一次滚进可见区的页签（工具种类、序号、页签数）：变化时在下一帧对齐滚动。
    tabs_reveal: Option<(u8, usize, usize)>,
    /// 页签切换动画的档位：跟随剪贴板窗口的平滑滚动设置。
    smooth_scroll: SmoothScroll,
    hints: bool,
}

impl EventEmitter<GroupBarEvent> for GroupBar {}

/// 两端保留相同内边距，按钮间距固定 4 px；能放下的自定义分组内联，其余收进「更多」菜单。
/// 新增与更多共享一个槽位，切换时保持靠右对齐。
fn bar_layout(width: f32, buttons: usize, separators: usize, groups: usize) -> usize {
    let fixed = PADDING * 2. + (buttons + 1) as f32 * BUTTON + separators as f32 * SEPARATOR;
    let gaps = (buttons + separators + 1) as f32;
    let room = (width - fixed - gaps * BAR_GAP).max(0.);

    groups.min((room / (BUTTON + BAR_GAP)).floor() as usize)
}

/// 把选中的分类页签滚进可见区：只在它落在视口外时移动最少的距离。
fn reveal_tab(handle: &ScrollHandle, selected: usize, count: usize, rem: gpui::Pixels) {
    let viewport = handle.bounds().size.width.as_f32();
    if viewport <= 0. || count == 0 {
        return;
    }

    let rem = rem.as_f32();
    let pitch = (panel::TAB_SIDE.0 + panel::TAB_GAP.0) * rem;
    let tab = panel::TAB_SIDE.0 * rem;
    let content = count as f32 * pitch - panel::TAB_GAP.0 * rem;
    let max_offset = (content - viewport).max(0.);
    let left = selected as f32 * pitch;
    let right = left + tab;
    let current = (-handle.offset().x.as_f32()).clamp(0., max_offset);
    let target = if left < current {
        left
    } else if right > current + viewport {
        right - viewport
    } else {
        current
    };
    let target = target.clamp(0., max_offset);

    if (target - current).abs() > 0.5 {
        handle.set_offset(point(px(-target), px(0.)));
    }
}

/// 内置按钮的图标和文案，偏好设置里的分组栏管理也用。
pub(crate) fn entry_glyph(entry: GroupBarEntry) -> (IconName, SharedString) {
    let (icon, key) = match entry {
        GroupBarEntry::Favorite => (IconName::GroupFavorite, "favorite"),
        GroupBarEntry::Text => (IconName::GroupText, "text"),
        GroupBarEntry::Color => (IconName::GroupColor, "color"),
        GroupBarEntry::Path => (IconName::GroupPath, "path"),
        GroupBarEntry::Image => (IconName::GroupImage, "image"),
        GroupBarEntry::Files => (IconName::GroupFiles, "files"),
        GroupBarEntry::Audio => (IconName::GroupAudio, "audio"),
        GroupBarEntry::Archive => (IconName::GroupArchive, "archive"),
        GroupBarEntry::Code => (IconName::GroupCode, "code"),
        GroupBarEntry::Executable => (IconName::GroupExecutable, "executable"),
        GroupBarEntry::Font => (IconName::GroupFont, "font"),
        GroupBarEntry::Design => (IconName::GroupDesign, "design"),
        GroupBarEntry::Link => (IconName::Link, "link"),
        GroupBarEntry::Video => (IconName::GroupVideo, "video"),
        GroupBarEntry::Document => (IconName::GroupDocument, "document"),
        GroupBarEntry::Cloud => (IconName::GroupCloud, "cloud"),
        GroupBarEntry::Email => (IconName::Mail, "email"),
    };
    (icon, t(&format!("clipboard:groups.{key}")))
}

impl GroupBar {
    /// `entries` 是偏好里显示的内置按钮（收藏开关与各分类）；工具栏不使用它。
    pub fn new(mode: BarMode, entries: Vec<GroupBarEntry>) -> Self {
        Self {
            mode,
            entries,
            groups: Vec::new(),
            range: Range::All,
            category: None,
            group_id: None,
            picker: None,
            tabs_scroll: ScrollHandle::new(),
            tabs_reveal: None,
            smooth_scroll: SmoothScroll::default(),
            hints: false,
        }
    }

    pub fn entries(&self) -> &[GroupBarEntry] {
        &self.entries
    }

    pub fn set_entries(&mut self, entries: Vec<GroupBarEntry>, cx: &mut Context<Self>) {
        self.entries = entries;
        cx.notify();
    }

    pub fn set_mode(&mut self, mode: BarMode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.tabs_reveal = None;
            cx.notify();
        }
    }

    pub fn set_groups(&mut self, groups: Vec<Group>, cx: &mut Context<Self>) {
        self.groups = groups;
        cx.notify();
    }

    /// 分组栏上可见的自定义分组的 id（Tab 循环用）。
    pub fn visible_ids(&self) -> Vec<Arc<str>> {
        self.groups
            .iter()
            .filter(|group| !group.is_hidden)
            .map(|group| group.id.clone())
            .collect()
    }

    pub fn set_filter(&mut self, filter: &ListFilter, cx: &mut Context<Self>) {
        self.range = filter.range;
        self.category = filter.category;
        self.group_id = filter.group_id.clone();
        cx.notify();
    }

    /// 切换表情模式并同步页签选中态（宿主在页面切换、页签点击时调用）。
    pub fn set_emoji_mode(&mut self, mode: Option<EmojiCategoryId>, cx: &mut Context<Self>) {
        self.set_picker(mode.map(PickerMode::Emoji), cx);
    }

    /// 切换颜文字模式并同步页签选中态（宿主在页面切换、页签点击时调用）。
    pub fn set_kaomoji_mode(&mut self, mode: Option<KaomojiCategoryId>, cx: &mut Context<Self>) {
        self.set_picker(mode.map(PickerMode::Kaomoji), cx);
    }

    fn set_picker(&mut self, picker: Option<PickerMode>, cx: &mut Context<Self>) {
        if self.picker != picker {
            self.picker = picker;
            cx.notify();
        }
    }

    pub fn set_hints(&mut self, hints: bool, cx: &mut Context<Self>) {
        if self.hints != hints {
            self.hints = hints;
            cx.notify();
        }
    }

    /// 页签切换动画跟随全局平滑滚动档位（剪贴板窗口设置）。
    pub fn set_smooth_scroll(&mut self, speed: SmoothScroll, cx: &mut Context<Self>) {
        if self.smooth_scroll != speed {
            self.smooth_scroll = speed;
            cx.notify();
        }
    }

    /// 收藏开关：选中时只看收藏，再点取消回到全部。
    fn favorite_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.range == Range::Favorite;
        let (icon, label) = entry_glyph(GroupBarEntry::Favorite);
        let hint = self.hints.then(|| SharedString::from("Q"));

        icon_button(
            cx,
            "group-favorite",
            Glyph::Icon(icon),
            label,
            hint,
            look("group-favorite", selected, window, cx),
        )
        .role(Role::Tab)
        .aria_selected(selected)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(GroupBarEvent::ToggleRange)))
        .into_any_element()
    }

    /// 左侧功能切换里的「剪贴板」按钮。
    fn clipboard_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.picker.is_none();
        icon_button(
            cx,
            "group-clipboard",
            Glyph::Icon(IconName::ClipboardList),
            t("clipboard:groups.clipboard"),
            None,
            look("group-clipboard", selected, window, cx),
        )
        .role(Role::Tab)
        .aria_selected(selected)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(GroupBarEvent::OpenClipboard)))
        .into_any_element()
    }

    /// 表情页面的入口按钮。
    fn emoji_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let open = matches!(self.picker, Some(PickerMode::Emoji(_)));
        icon_button(
            cx,
            "group-emoji",
            Glyph::Icon(IconName::Smile),
            kwikpaste_emoji::texts(cx).entry,
            None,
            look("group-emoji", open, window, cx),
        )
        .role(Role::Tab)
        .aria_selected(open)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(GroupBarEvent::OpenEmoji)))
        .into_any_element()
    }

    /// 颜文字页面的入口按钮：与表情入口并排。
    fn kaomoji_button(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let open = matches!(self.picker, Some(PickerMode::Kaomoji(_)));
        icon_button(
            cx,
            "group-kaomoji",
            Glyph::Icon(IconName::Kaomoji),
            kwikpaste_kaomoji::texts(cx).entry,
            None,
            look("group-kaomoji", open, window, cx),
        )
        .role(Role::Tab)
        .aria_selected(open)
        .on_click(cx.listener(|_, _, _, cx| cx.emit(GroupBarEvent::OpenKaomoji)))
        .into_any_element()
    }

    /// 表情模式的分类页签（分类区替换剪贴板分类）。
    fn emoji_tab_button(
        &self,
        position: usize,
        icon: IconName,
        category: EmojiCategoryId,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.picker == Some(PickerMode::Emoji(category));
        // 选中态的底色由页签行里的滑动指示块画，按钮自己只加深图标。
        let look = if selected {
            Look::TabActive
        } else {
            Look::Text
        };

        icon_button(
            cx,
            SharedString::from(format!("emoji-tab-{position}")),
            Glyph::Icon(icon),
            label,
            None,
            look,
        )
        .role(Role::Tab)
        .aria_selected(selected)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(GroupBarEvent::SelectEmoji(category))))
        .into_any_element()
    }

    /// 颜文字模式的分类页签。
    fn kaomoji_tab_button(
        &self,
        position: usize,
        icon: IconName,
        category: KaomojiCategoryId,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.picker == Some(PickerMode::Kaomoji(category));
        let look = if selected {
            Look::TabActive
        } else {
            Look::Text
        };

        icon_button(
            cx,
            SharedString::from(format!("kaomoji-tab-{position}")),
            Glyph::Icon(icon),
            label,
            None,
            look,
        )
        .role(Role::Tab)
        .aria_selected(selected)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(GroupBarEvent::SelectKaomoji(category))))
        .into_any_element()
    }

    /// 当前工具的分类页签：放不下时横向滚动，选中页签在下一帧滚进可见区。
    fn render_tabs(
        &mut self,
        picker: PickerMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (strip_id, kind, buttons, selected, count, duration) = match picker {
            PickerMode::Emoji(current) => {
                let tabs = kwikpaste_emoji::tabs(cx);
                let selected = tabs
                    .iter()
                    .position(|tab| current == tab.category)
                    .unwrap_or(0);
                let count = tabs.len();
                let mut buttons = Vec::with_capacity(count);
                for (position, tab) in tabs.into_iter().enumerate() {
                    buttons.push(self.emoji_tab_button(
                        position,
                        tab.icon,
                        tab.category,
                        tab.label,
                        cx,
                    ));
                }
                (
                    "group-emoji-tabs",
                    1u8,
                    buttons,
                    selected,
                    count,
                    motion::indicator_duration(self.smooth_scroll != SmoothScroll::Off),
                )
            }
            PickerMode::Kaomoji(current) => {
                let tabs = kwikpaste_kaomoji::tabs(cx);
                let selected = tabs
                    .iter()
                    .position(|tab| current == tab.category)
                    .unwrap_or(0);
                let count = tabs.len();
                let mut buttons = Vec::with_capacity(count);
                for (position, tab) in tabs.into_iter().enumerate() {
                    buttons.push(self.kaomoji_tab_button(
                        position,
                        tab.icon,
                        tab.category,
                        tab.label,
                        cx,
                    ));
                }
                (
                    "group-kaomoji-tabs",
                    2u8,
                    buttons,
                    selected,
                    count,
                    motion::indicator_duration(self.smooth_scroll != SmoothScroll::Off),
                )
            }
        };
        let key = (kind, selected, count);
        if self.tabs_reveal != Some(key) {
            self.tabs_reveal = Some(key);
            let handle = self.tabs_scroll.clone();
            let rem = window.rem_size();
            window.on_next_frame(move |window, _| {
                reveal_tab(&handle, selected, count, rem);
                window.refresh();
            });
        }

        let strip = tab_strip(
            strip_id,
            buttons,
            Some(selected),
            panel::TAB_GAP,
            duration,
            cx,
        );
        div()
            .id(SharedString::from(format!("{strip_id}-scroll")))
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .track_scroll(&self.tabs_scroll)
            .child(strip)
            .into_any_element()
    }

    fn category_button(
        &self,
        kind: Category,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, entry) = match kind {
            Category::Text => ("group-text", GroupBarEntry::Text),
            Category::Color => ("group-color", GroupBarEntry::Color),
            Category::Path => ("group-path", GroupBarEntry::Path),
            Category::Image => ("group-image", GroupBarEntry::Image),
            Category::Files => ("group-files", GroupBarEntry::Files),
            Category::Audio => ("group-audio", GroupBarEntry::Audio),
            Category::Archive => ("group-archive", GroupBarEntry::Archive),
            Category::Code => ("group-code", GroupBarEntry::Code),
            Category::Executable => ("group-executable", GroupBarEntry::Executable),
            Category::Font => ("group-font", GroupBarEntry::Font),
            Category::Design => ("group-design", GroupBarEntry::Design),
            Category::Link => ("group-link", GroupBarEntry::Link),
            Category::Video => ("group-video", GroupBarEntry::Video),
            Category::Document => ("group-document", GroupBarEntry::Document),
            Category::Cloud => ("group-cloud", GroupBarEntry::Cloud),
            Category::Email => ("group-email", GroupBarEntry::Email),
        };
        let (icon, label) = entry_glyph(entry);
        let selected = self.category == Some(kind);
        // 选中态的底色由分类区里的滑动指示块画，按钮自己只加深图标（与表情页签一致）。
        let look = if selected {
            Look::TabActive
        } else {
            Look::Text
        };

        icon_button(cx, id, Glyph::Icon(icon), label, None, look)
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(GroupBarEvent::ToggleCategory(kind))))
            .role(Role::Tab)
            .aria_selected(selected)
            .into_any_element()
    }

    /// 剪贴板分类区的一个偏好按钮：收藏是开关，其余是分类。
    fn entry_button(
        &self,
        entry: GroupBarEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match entry_category(entry) {
            Some(kind) => self.category_button(kind, window, cx),
            None => self.favorite_button(window, cx),
        }
    }

    fn custom_button(
        &self,
        group: &Group,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.group_id.as_deref() == Some(&*group.id);
        let id = group.id.clone();
        let entity = cx.entity().downgrade();
        let menu_group = group.clone();

        let button = icon_button(
            cx,
            SharedString::from(format!("group-custom-{}", group.id)),
            Glyph::Path(group_icon_path(&group.icon)),
            SharedString::from(group.name.to_string()),
            None,
            look(
                SharedString::from(format!("group-custom-{}", group.id)),
                selected,
                window,
                cx,
            ),
        )
        .role(Role::Tab)
        .aria_selected(selected)
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(GroupBarEvent::ToggleGroup(id.clone()));
        }));

        context_menu(button, move |_, _| group_menu(&menu_group, entity.clone()))
    }

    fn more_button(
        &self,
        overflow: Vec<Group>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = overflow
            .iter()
            .any(|group| self.group_id.as_deref() == Some(&*group.id));
        let current = self.group_id.clone();
        let entity = cx.entity().downgrade();
        let hint = self.hints.then(|| SharedString::from("N"));

        MenuTrigger::new("group-more")
            .child(icon_button(
                cx,
                "group-more-button",
                Glyph::Icon(IconName::Ellipsis),
                t("clipboard:groups.more"),
                hint,
                look("group-more-button", selected, window, cx),
            ))
            .dropdown(move |_, _| {
                let mut entries: Vec<MenuEntry> = overflow
                    .iter()
                    .map(|group| {
                        let id = group.id.clone();
                        let entity = entity.clone();
                        MenuItem::new(SharedString::from(group.name.to_string()), move |_, cx| {
                            entity
                                .update(cx, |_, cx| {
                                    cx.emit(GroupBarEvent::ToggleGroup(id.clone()));
                                })
                                .ok();
                        })
                        .icon_path(group_icon_path(&group.icon))
                        .checked(current.as_deref() == Some(&*group.id))
                        .into()
                    })
                    .collect();
                entries.push(MenuEntry::Separator);
                entries.extend(create_entries(entity.clone()));
                entries
            })
    }

    fn create_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        let hint = self.hints.then(|| SharedString::from("N"));

        let button = icon_button(
            cx,
            "group-create",
            Glyph::Icon(IconName::Plus),
            t("clipboard:groups.add"),
            hint,
            Look::Text,
        )
        .on_click(cx.listener(|_, _, _, cx| cx.emit(GroupBarEvent::NewGroup)));

        context_menu(button, move |_, _| {
            let entity = entity.clone();
            vec![
                MenuItem::new(t("clipboard:groups.manage"), move |_, cx| {
                    entity
                        .update(cx, |_, cx| cx.emit(GroupBarEvent::ManageGroups))
                        .ok();
                })
                .into(),
            ]
        })
    }

    /// 剪贴板分类区：收藏开关与各分类按偏好顺序排成一行，外面包一个滑动指示块。
    /// 指示块只高亮当前激活的分类页签；收藏是独立开关，与选中分类可同时点亮，保持自带
    /// 的 Chip 底色过渡。时长跟随全局平滑滚动档位，与表情页签一致。
    fn clipboard_entries(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let buttons: Vec<AnyElement> = self
            .entries
            .iter()
            .copied()
            .map(|entry| self.entry_button(entry, window, cx))
            .collect();
        let selected = self.category.and_then(|kind| {
            self.entries
                .iter()
                .position(|entry| entry_category(*entry) == Some(kind))
        });
        let duration = motion::indicator_duration(self.smooth_scroll != SmoothScroll::Off);

        tab_strip(
            "clipboard-category-slide",
            buttons,
            selected,
            panel::BAR_GAP,
            duration,
            cx,
        )
    }
}

/// 范围、分类和自定义分组可以同时选中，按按钮分别过渡。
fn look(
    id: impl Into<gpui::ElementId>,
    selected: bool,
    window: &mut Window,
    cx: &gpui::App,
) -> Look {
    Look::Chip(motion::toggle(
        id,
        selected,
        theme::motion::MICRO,
        window,
        cx,
    ))
}

/// 自定义分组的右键菜单：编辑、隐藏、删除。
fn group_menu(group: &Group, entity: gpui::WeakEntity<GroupBar>) -> Vec<MenuEntry> {
    let edit = group.clone();
    let hide = group.clone();
    let delete = group.clone();
    let edit_entity = entity.clone();
    let hide_entity = entity.clone();

    vec![
        MenuItem::new(t("clipboard:groups.edit"), move |_, cx| {
            edit_entity
                .update(cx, |_, cx| cx.emit(GroupBarEvent::EditGroup(edit.clone())))
                .ok();
        })
        .into(),
        MenuItem::new(t("clipboard:groups.hide"), move |_, cx| {
            hide_entity
                .update(cx, |_, cx| cx.emit(GroupBarEvent::HideGroup(hide.clone())))
                .ok();
        })
        .into(),
        MenuEntry::Separator,
        MenuItem::new(t("clipboard:groups.delete"), move |_, cx| {
            entity
                .update(cx, |_, cx| {
                    cx.emit(GroupBarEvent::DeleteGroup(delete.clone()))
                })
                .ok();
        })
        .danger()
        .into(),
    ]
}

fn create_entries(entity: gpui::WeakEntity<GroupBar>) -> Vec<MenuEntry> {
    let manage = entity.clone();

    vec![
        MenuItem::new(t("clipboard:groups.add"), move |_, cx| {
            entity
                .update(cx, |_, cx| cx.emit(GroupBarEvent::NewGroup))
                .ok();
        })
        .into(),
        MenuItem::new(t("clipboard:groups.manage"), move |_, cx| {
            manage
                .update(cx, |_, cx| cx.emit(GroupBarEvent::ManageGroups))
                .ok();
        })
        .into(),
    ]
}

impl Render for GroupBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut width = window.viewport_size().width.as_f32() / window.rem_size().as_f32() * 16.;
        if self.mode != BarMode::Full {
            // 双栏两列等宽，每条分组栏占一半。
            width /= 2.;
        }
        let bar = div()
            .id(match self.mode {
                BarMode::Clipboard => "clipboard-clipboard-group-bar",
                BarMode::Tools => "clipboard-tools-group-bar",
                BarMode::Full => "clipboard-group-bar",
            })
            .role(Role::TabList)
            .aria_label(t("clipboard:accessibility.groupBar"))
            .flex()
            .flex_none()
            .w_full()
            .items_center()
            .gap(panel::BAR_GAP)
            .overflow_hidden()
            .px(panel::PADDING_X)
            .pb(space(1.5));
        // 与 24 px 按钮同高，切换剪贴板 / 工具页签时整条栏的高度不跳。
        let drag_area = div().flex_1().min_w_0().h(space(6.)).window_drag_area();

        let mut leading: Vec<AnyElement>;
        let mut separators = 0usize;
        match self.mode {
            // 双栏右栏：左侧工具切换，中间当前工具分类页签，没有自定义分组。
            BarMode::Tools => {
                leading = vec![
                    self.emoji_button(window, cx),
                    self.kaomoji_button(window, cx),
                ];
                match self.picker {
                    Some(picker) => {
                        leading.push(separator(cx).into_any_element());
                        leading.push(self.render_tabs(picker, window, cx));
                    }
                    None => leading.push(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(space(6.))
                            .window_drag_area()
                            .into_any_element(),
                    ),
                }
                return bar.children(leading);
            }
            // 单栏：左侧功能切换；选择器页面中间是工具页签，剪贴板页面中间是收藏与分类。
            BarMode::Full => {
                leading = vec![
                    self.clipboard_button(window, cx),
                    self.emoji_button(window, cx),
                    self.kaomoji_button(window, cx),
                ];
                if let Some(picker) = self.picker {
                    leading.push(separator(cx).into_any_element());
                    leading.push(self.render_tabs(picker, window, cx));
                    return bar.children(leading);
                }
                leading.push(separator(cx).into_any_element());
                separators = 1;
                leading.push(self.clipboard_entries(window, cx));
            }
            // 双栏左栏：只有剪贴板的收藏、分类与自定义分组。
            BarMode::Clipboard => {
                leading = vec![self.clipboard_entries(window, cx)];
            }
        }

        let visible: Vec<Group> = self
            .groups
            .iter()
            .filter(|group| !group.is_hidden)
            .cloned()
            .collect();
        let inline = bar_layout(
            width,
            // 收藏与分类被包进同一个滑动指示块容器，布局按实际按钮数而不是容器数计数。
            leading.len().saturating_sub(separators + 1) + self.entries.len(),
            separators + 1,
            visible.len(),
        );
        let overflow: Vec<Group> = visible.iter().skip(inline).cloned().collect();

        let customs: Vec<AnyElement> = visible
            .iter()
            .take(inline)
            .map(|group| self.custom_button(group, window, cx))
            .collect();
        let action = if overflow.is_empty() {
            self.create_button(cx)
        } else {
            self.more_button(overflow, window, cx)
        };

        // 左侧内容占满剩余宽度并裁切；右端动作按钮固定在槽位里，始终贴右不随左侧内容移动。
        let content = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(panel::BAR_GAP)
            .overflow_hidden()
            .children(leading)
            .when(!customs.is_empty(), |row| {
                row.child(separator(cx)).children(customs)
            })
            .child(drag_area)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(space(6.))
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(
                            crate::platform::material::panel_surface(cx).opacity(0.),
                            0.,
                        ),
                        linear_color_stop(crate::platform::material::panel_surface(cx), 1.),
                    )),
            );

        bar.child(content).child(action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 按宽度计算可内联的自定义分组数：单栏默认（10 个按钮）与双栏左栏（7 个按钮）。
    #[test]
    fn the_default_panel_fits_custom_groups_by_width() {
        // 剪贴板、表情、颜文字 | 收藏、文本、图片、文件、链接、视频、文档 |
        assert_eq!(bar_layout(360., 10, 2, 20), 0);
        assert_eq!(bar_layout(500., 10, 2, 20), 5);
        assert_eq!(bar_layout(526., 10, 2, 20), 6);

        // 双栏左栏：收藏、全部分类 |（没有功能切换）。
        assert_eq!(bar_layout(360., 7, 1, 20), 3);
        assert_eq!(bar_layout(200., 7, 1, 20), 0);
    }

    #[test]
    fn group_actions_fit_at_minimum_width_and_when_space_is_tight() {
        // 含链接的完整内置栏在固定 4 px 间距下至少占 358 px；面板宽 360 px，末尾按钮不被裁切。
        for width in 358..=600 {
            let width = width as f32;
            let inline = bar_layout(width, 10, 2, 30);
            let used = PADDING * 2.
                + (11 + inline) as f32 * BUTTON
                + 2. * SEPARATOR
                + (13 + inline) as f32 * BAR_GAP;
            assert!(used <= width + 0.001);
            assert!(width - used < BUTTON + BAR_GAP);
        }
        assert_eq!(bar_layout(360., 6, 2, 2), 2);
    }
}
