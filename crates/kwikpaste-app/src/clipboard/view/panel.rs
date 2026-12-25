//! 主窗口（附录 D §3）：头部、分组栏、列表与页脚，以及整窗的按键。
//!
//! 按键都绑在 [`KEY_CONTEXT`] 上，焦点在列表或搜索框里都会命中；搜索框聚焦时由
//! [`super::SEARCH_CONTEXT`] 的绑定把 ↑/↓/Enter/Esc/Tab 交给列表。

use std::{rc::Rc, sync::Arc};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, Focusable as _,
    InteractiveElement as _, IntoElement, ModifiersChangedEvent, MouseDownEvent,
    ParentElement as _, Render, Styled as _, Subscription, Window, div,
};
use kwikpaste_core::{
    CoreEvent,
    settings::{
        GroupBarEntry, ListLayout, Settings, SmoothScroll, WINDOW_OPEN_GROUP_PREFIX,
        WINDOW_OPEN_SELECTION_ALL, WindowOpenCategorySelection, WindowOpenRangeSelection,
        paths::LAYOUT,
    },
};
use kwikpaste_emoji::{EmojiEvent, EmojiLayout, EmojiPaths, EmojiView, data::EmojiCategoryId};
use kwikpaste_kaomoji::{
    KaomojiCategoryId, KaomojiEvent, KaomojiLayout, KaomojiPaths, KaomojiView,
};
use kwikpaste_ui::{
    ConfirmSpec, close_dialog, confirm, has_dialog, menu_open, theme,
    toast::{self, Toast},
};

use super::{
    CopySelected, DeleteSelected, Dismiss, EditContent, EditNote, FocusSearch, KEY_CONTEXT,
    NewGroup, NextCategory, NextGroup, OpenPreferences, OpenSelected, PasteSelected,
    PasteSelectedPlain, PinWindow, PreviousCategory, PreviousGroup, QuickPaste, SelectAll,
    SelectNext, SelectPrevious, ShowShortcuts, SplitSelected, ToggleFavorite, TogglePinned,
    ToggleRange, TranslateSelected, ViewSelected,
    editing::{self, EditTarget},
    group_bar::{BarMode, GroupBar, GroupBarEvent},
    group_dialogs,
    header::{Header, HeaderEvent, SearchMode},
    host::ItemHost,
    list::{ClipboardList, ListIntent},
    pin, request_panel, shortcuts,
};
use crate::{
    clipboard::{
        model::{
            filter::{Category, ListFilter, Range, SearchFilters, adjacent_group, bar_categories},
            item::ListItem,
            layout::LayoutSpec,
        },
        source::{ClipboardSource, Group},
    },
    i18n::{t, t_args},
    platform::{CoreEvents, EditTrigger, Panel, PanelCommand, PanelEvent, Trigger, TriggerSource},
};

/// 菜单打开时主窗口的按键动作都不响应：菜单不处理的键（例如 ←/→ 落在没有子菜单的项上、Mod+D）
/// 会冒泡到主窗口的绑定，而按键只该作用于菜单。
/// 切分类时按目标在分类栏中的相对位置决定入场方向：向右 +1、向左 -1、未变 0。
/// 「全部」位于分类栏最左侧之前，因此进出「全部」也有明确方向。
fn category_slide_direction(
    before: Option<Category>,
    after: Option<Category>,
    entries: &[GroupBarEntry],
) -> f32 {
    if before == after {
        return 0.;
    }
    let categories = bar_categories(entries);
    let position = |category: Option<Category>| -> Option<isize> {
        category
            .and_then(|kind| categories.iter().position(|&entry| entry == kind))
            .map(|index| index as isize)
            .or(if category.is_none() { Some(-1) } else { None })
    };
    match (position(before), position(after)) {
        (Some(from), Some(to)) if to > from => 1.,
        (Some(from), Some(to)) if to < from => -1.,
        _ => 0.,
    }
}

fn unless_menu<A: 'static>(
    handler: impl Fn(&mut ClipboardPanel, &A, &mut Window, &mut Context<ClipboardPanel>) + 'static,
) -> impl Fn(&mut ClipboardPanel, &A, &mut Window, &mut Context<ClipboardPanel>) + 'static {
    move |panel, action, window, cx| {
        if menu_open(window) {
            return;
        }
        handler(panel, action, window, cx);
    }
}

/// 主窗口发给宿主的意图：宿主一侧还没有的能力（偏好设置窗口）先只发事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelIntent {
    OpenPreferences,
}

pub struct ClipboardPanel {
    source: Arc<dyn ClipboardSource>,
    list: Entity<ClipboardList>,
    header: Entity<Header>,
    groups: Entity<GroupBar>,
    group_list: Vec<Group>,
    groups_loaded: bool,
    key_hints: bool,
    /// 单栏当前展示的页面：剪贴板列表、表情或颜文字。
    page: PanelPage,
    /// 双栏右栏当前显示的工具（表情或颜文字）。
    tool_page: PanelPage,
    /// 表情视图；首次进入该页面时创建。
    emoji: Option<Entity<EmojiView>>,
    /// 颜文字视图；首次进入该页面时创建。
    kaomoji: Option<Entity<KaomojiView>>,
    /// 双栏布局的右栏工具栏；单栏时为 `None`。
    side: Option<SidePane>,
    /// 焦点在右栏：搜索框作用于右栏的工具。
    side_active: bool,
    /// 已经排了一次切换布局，等它执行。
    layout_pending: bool,
    /// 显示/隐藏与设置同步引发的分类变化不触发入场动画。
    suppress_category_slide: bool,
    core_events: Option<Entity<CoreEvents>>,
    _subscriptions: Vec<Subscription>,
}

/// 主窗口当前展示的页面（分组栏表情 / 颜文字按钮切换）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelPage {
    /// 剪贴板列表（默认）。
    Clipboard,
    /// 表情选择器，占满列表区。
    Emoji,
    /// 颜文字页面，占满列表区。
    Kaomoji,
}

/// 双栏的右栏：工具栏（功能切换与当前工具的分类页签），内容由表情 / 颜文字视图提供；
/// 随布局切回单栏一起释放。
struct SidePane {
    bar: Entity<GroupBar>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelIntent> for ClipboardPanel {}

impl ClipboardPanel {
    pub fn new(
        source: Arc<dyn ClipboardSource>,
        host: Rc<dyn ItemHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // 列表先建：面板事件按订阅顺序送达，列表先处理 Shown（回到顶部、拿焦点），主窗口再按设置
        // 调整筛选条件。
        let list = cx.new(|cx| ClipboardList::new(source.clone(), host.clone(), window, cx));
        let header = cx.new(|cx| Header::new(window, cx));
        let entries = list.read(cx).settings().clipboard.window.group_bar.clone();
        let groups = cx.new(|_| GroupBar::new(BarMode::Full, entries));
        let list_focus = list.read(cx).focus_handle(cx);

        let mut subscriptions = vec![
            cx.subscribe_in(&header, window, Self::on_header_event),
            cx.subscribe_in(&groups, window, Self::on_group_event),
            cx.subscribe_in(&list, window, Self::on_list_intent),
            cx.on_focus_in(&list_focus, window, |panel, _, cx| {
                panel.set_side_active(false, cx);
            }),
        ];
        if let Some(panel) = cx.try_global::<Panel>() {
            let events = panel.events().clone();
            subscriptions.push(cx.subscribe_in(
                &events,
                window,
                |panel, _, event: &PanelEvent, window, cx| {
                    panel.on_panel_event(*event, window, cx);
                },
            ));
        }

        let mut panel = Self {
            source,
            list,
            header,
            groups,
            group_list: Vec::new(),
            groups_loaded: false,
            key_hints: false,
            page: PanelPage::Clipboard,
            tool_page: PanelPage::Emoji,
            emoji: None,
            kaomoji: None,
            side: None,
            side_active: false,
            layout_pending: false,
            suppress_category_slide: false,
            core_events: None,
            _subscriptions: subscriptions,
        };
        panel.reload_groups(cx);
        panel.reload_filter_apps(cx);
        panel
    }

    pub fn list(&self) -> &Entity<ClipboardList> {
        &self.list
    }

    pub fn header(&self) -> &Entity<Header> {
        &self.header
    }

    fn on_list_intent(
        &mut self,
        list: &Entity<ClipboardList>,
        intent: &ListIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match intent {
            ListIntent::SplitWords { id } => {
                list.update(cx, |list, cx| list.split_words(id.clone(), cx));
            }
            ListIntent::Changed => {}
            ListIntent::ShowShortcuts => shortcuts::show(window, cx),
            ListIntent::OpenPreferences => self.emit_intent(PanelIntent::OpenPreferences, cx),
            ListIntent::ClearFilters => {
                self.clear_search(window, cx);
                self.suppress_category_slide = true;
                self.update_filter(
                    |filter| {
                        filter.category = None;
                        filter.group_id = None;
                    },
                    cx,
                );
                self.suppress_category_slide = false;
            }
            ListIntent::Paste { id, plain } => {
                log::debug!("paste intent handled by panel host: {id} plain={plain}");
            }
            ListIntent::PasteSnippet { id, .. } => {
                log::debug!("paste snippet intent handled by panel host: {id}");
            }
            ListIntent::DragOut { id } => {
                log::debug!("drag-out intent handled by panel host: {id}");
            }
        }
    }

    /// 全部自定义分组（含隐藏的），按排序。
    pub fn group_list(&self) -> &[Group] {
        &self.group_list
    }

    /// 跟随 core 的事件：记录变化、设置变化交给列表，分组变化重读分组。
    pub fn follow_core_events(&mut self, events: &Entity<CoreEvents>, cx: &mut Context<Self>) {
        self.list
            .update(cx, |list, cx| list.follow_core_events(events, cx));
        self.core_events = Some(events.clone());
        self._subscriptions.push(cx.subscribe(
            events,
            |panel, _, event: &CoreEvent, cx| match event {
                CoreEvent::GroupsUpdated => panel.reload_groups(cx),
                CoreEvent::SettingsUpdated { settings, .. } => panel.apply_settings(settings, cx),
                _ => {}
            },
        ));
    }

    /// 分组栏按钮变了：换按钮，隐藏的按钮不再选中。布局在渲染时对齐（见 `sync_layout`），这里只要求重画。
    fn apply_settings(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        let entries = &settings.clipboard.window.group_bar;
        if self.groups.read(cx).entries() != entries.as_slice() {
            let entries = entries.clone();
            self.groups
                .update(cx, |bar, cx| bar.set_entries(entries, cx));
            self.suppress_category_slide = true;
            self.update_filter(|_| {}, cx);
            self.suppress_category_slide = false;
        }
        let split = settings.clipboard.display.layout == ListLayout::Split;
        if split != self.side.is_some() {
            cx.notify();
        }
        self.header
            .update(cx, |header, cx| header.set_split(split, cx));
        let speed = settings.clipboard.window.smooth_scroll;
        // 表情页签的切换动画与列表平滑滚动是同一个档位。
        self.groups
            .update(cx, |bar, cx| bar.set_smooth_scroll(speed, cx));
        if let Some(side) = &self.side {
            side.bar
                .update(cx, |bar, cx| bar.set_smooth_scroll(speed, cx));
        }
        if let Some(view) = &self.emoji {
            let auto_paste = settings.clipboard.content.mouse_bindings.as_auto_paste();
            let cell_stroke = settings.symbols.emoji.cell_stroke;
            view.update(cx, |view, cx| {
                view.set_smooth_scroll(speed, cx);
                view.set_auto_paste(auto_paste, cx);
                view.set_cell_stroke(cell_stroke, cx);
            });
        }
        if let Some(view) = &self.kaomoji {
            let auto_paste = settings.clipboard.content.mouse_bindings.as_auto_paste();
            view.update(cx, |view, cx| {
                view.set_smooth_scroll(speed, cx);
                view.set_auto_paste(auto_paste, cx);
            });
        }
        // 列表风格变了（无间/卡片），表情网格与颜文字页的边距跟着变。
        self.sync_emoji_padding(cx);
        self.sync_kaomoji_padding(cx);
    }

    // ------------------------------------------------------------ 双栏

    fn split(&self, cx: &App) -> bool {
        self.list.read(cx).settings().clipboard.display.layout == ListLayout::Split
    }

    /// 按键作用的剪贴板列表（双栏右栏是工具，不再有第二条列表）。
    fn current(&self) -> Entity<ClipboardList> {
        self.list.clone()
    }

    fn set_side_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.side_active == active {
            return;
        }

        self.side_active = active;
        if self.key_hints {
            self.list
                .update(cx, |list, cx| list.set_key_hints(!active, cx));
        }
        if self.side.is_some() {
            self.sync_search_mode(cx);
            let keyword = self.header.read(cx).input().value(cx).trim().to_string();
            if !keyword.is_empty() {
                self.apply_keyword(Arc::from(keyword), cx);
            }
        }
    }

    /// 布局与设置不一致时，在渲染之外切换一次。
    fn sync_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout_pending || self.split(cx) == self.side.is_some() {
            return;
        }

        self.layout_pending = true;
        cx.defer_in(window, |panel, window, cx| {
            panel.layout_pending = false;
            panel.apply_layout(window, cx);
        });
    }

    /// 切到双栏：左栏固定剪贴板（收藏、分类与自定义分组），右栏是工具栏；切回单栏：释放右栏并回到剪贴板页。
    fn apply_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let split = self.split(cx);
        if split == self.side.is_some() {
            return;
        }

        if !split {
            let was_side_active = self.side_active;
            self.side = None;
            self.side_active = false;
            if self.page != PanelPage::Clipboard {
                self.set_page(PanelPage::Clipboard, window, cx);
            } else if was_side_active {
                // 右栏的搜索词跟着搜索框回到左栏，列表与输入框保持一致。
                let keyword = self.header.read(cx).input().value(cx).trim().to_string();
                self.apply_keyword(Arc::from(keyword), cx);
            }
            let speed = self.list.read(cx).settings().clipboard.window.smooth_scroll;
            self.groups.update(cx, |bar, cx| {
                bar.set_mode(BarMode::Full, cx);
                bar.set_smooth_scroll(speed, cx);
            });
            self.list
                .update(cx, |list, cx| list.set_key_hints(self.key_hints, cx));
            self.sync_pickers(cx);
            self.sync_search_mode(cx);
            cx.notify();
            return;
        }

        // 双栏里左栏始终是剪贴板，主栏不再承载工具页；右栏工具记在 `tool_page`。
        if self.page != PanelPage::Clipboard {
            match self.page {
                PanelPage::Emoji => {
                    if let Some(emoji) = &self.emoji {
                        emoji.update(cx, |view, cx| view.set_query("", cx));
                    }
                }
                PanelPage::Kaomoji => {
                    if let Some(kaomoji) = &self.kaomoji {
                        kaomoji.update(cx, |view, cx| view.set_query("", cx));
                    }
                }
                PanelPage::Clipboard => {}
            }
            self.page = PanelPage::Clipboard;
            let keyword = self.header.read(cx).input().value(cx).trim().to_string();
            self.apply_keyword(Arc::from(keyword), cx);
        }
        let speed = self.list.read(cx).settings().clipboard.window.smooth_scroll;
        self.groups.update(cx, |bar, cx| {
            bar.set_mode(BarMode::Clipboard, cx);
            bar.set_smooth_scroll(speed, cx);
            bar.set_emoji_mode(None, cx);
        });
        let side = self.open_side(speed, window, cx);
        self.side = Some(side);
        self.side_active = false;
        self.ensure_page_view(self.tool_page, window, cx);
        self.sync_pickers(cx);
        self.sync_search_mode(cx);
        self.list
            .update(cx, |list, cx| list.set_key_hints(self.key_hints, cx));
        cx.notify();
    }

    /// 建双栏右栏的工具栏：只放工具切换与页签状态，内容由表情 / 颜文字视图提供。
    fn open_side(
        &mut self,
        speed: SmoothScroll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SidePane {
        let hints = self.key_hints;
        let bar = cx.new(|_| GroupBar::new(BarMode::Tools, Vec::new()));
        bar.update(cx, |bar, cx| {
            bar.set_smooth_scroll(speed, cx);
            bar.set_hints(hints, cx);
        });
        let subscription = cx.subscribe_in(&bar, window, Self::on_side_group_event);

        SidePane {
            bar,
            _subscriptions: vec![subscription],
        }
    }

    /// 同步两条分组栏的选择器状态：单栏主栏按页面显示工具页签；双栏左栏无页签、右栏按 `tool_page`。
    fn sync_pickers(&mut self, cx: &mut Context<Self>) {
        let emoji = self
            .emoji
            .as_ref()
            .map(|view| view.read(cx).selected_category());
        let kaomoji = self
            .kaomoji
            .as_ref()
            .map(|view| view.read(cx).selected_category());

        let main_page = if self.side.is_none() {
            self.page
        } else {
            PanelPage::Clipboard
        };
        self.groups.update(cx, |bar, cx| {
            set_bar_picker(bar, main_page, emoji, kaomoji, cx)
        });
        if let Some(side) = &self.side {
            let tool = self.tool_page;
            side.bar
                .update(cx, |bar, cx| set_bar_picker(bar, tool, emoji, kaomoji, cx));
        }
    }

    /// 搜索框当前服务的页面：单栏跟随页面；双栏跟随焦点所在栏（左栏剪贴板，右栏当前工具）。
    fn search_page(&self) -> PanelPage {
        match &self.side {
            Some(_) if self.side_active => self.tool_page,
            Some(_) => PanelPage::Clipboard,
            None => self.page,
        }
    }

    fn sync_search_mode(&mut self, cx: &mut Context<Self>) {
        let mode = Self::search_mode(self.search_page());
        self.header
            .update(cx, |header, cx| header.set_mode(mode, cx));
    }

    fn on_side_group_event(
        &mut self,
        _: &Entity<GroupBar>,
        event: &GroupBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 右栏工具栏的任何点击都属于右栏：搜索框随之作用于当前工具。
        self.set_side_active(true, cx);
        match event {
            GroupBarEvent::OpenEmoji => self.open_tool(PanelPage::Emoji, window, cx),
            GroupBarEvent::OpenKaomoji => self.open_tool(PanelPage::Kaomoji, window, cx),
            GroupBarEvent::SelectEmoji(category) => self.select_emoji_tab(*category, cx),
            GroupBarEvent::SelectKaomoji(category) => self.select_kaomoji_tab(*category, cx),
            // 其余事件只会在剪贴板分组栏上出现。
            _ => {}
        }
    }

    /// 双栏右栏切换工具（单栏时交给 `set_page`）。
    fn open_tool(&mut self, page: PanelPage, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.is_none() {
            self.set_page(page, window, cx);
            return;
        }
        if self.tool_page == page {
            return;
        }

        let previous = self.tool_page;
        self.tool_page = page;
        match previous {
            PanelPage::Emoji => {
                if let Some(emoji) = &self.emoji {
                    emoji.update(cx, |view, cx| view.set_query("", cx));
                }
            }
            PanelPage::Kaomoji => {
                if let Some(kaomoji) = &self.kaomoji {
                    kaomoji.update(cx, |view, cx| view.set_query("", cx));
                }
            }
            PanelPage::Clipboard => {}
        }

        self.ensure_page_view(page, window, cx);
        let keyword = self.header.read(cx).input().value(cx).trim().to_string();
        match page {
            PanelPage::Emoji => {
                if let Some(emoji) = &self.emoji {
                    emoji.update(cx, |view, cx| {
                        view.set_query(&keyword, cx);
                        view.set_layout(EmojiLayout::Panel, cx);
                    });
                }
            }
            PanelPage::Kaomoji => {
                if let Some(kaomoji) = &self.kaomoji {
                    kaomoji.update(cx, |view, cx| {
                        view.set_query(&keyword, cx);
                        view.set_layout(KaomojiLayout::Panel, cx);
                    });
                }
            }
            PanelPage::Clipboard => {}
        }
        self.sync_pickers(cx);
        if self.side_active {
            self.sync_search_mode(cx);
        }
        cx.notify();
    }

    /// 按页面创建对应工具视图（剪贴板页不需要）。
    fn ensure_page_view(&mut self, page: PanelPage, window: &mut Window, cx: &mut Context<Self>) {
        match page {
            PanelPage::Clipboard => {}
            PanelPage::Emoji => self.ensure_emoji(window, cx),
            PanelPage::Kaomoji => self.ensure_kaomoji(window, cx),
        }
    }

    /// 清掉表情 / 颜文字视图的查询词（隐藏重开回到默认页）。
    fn clear_tool_queries(&mut self, cx: &mut Context<Self>) {
        if let Some(emoji) = &self.emoji {
            emoji.update(cx, |view, cx| view.set_query("", cx));
        }
        if let Some(kaomoji) = &self.kaomoji {
            kaomoji.update(cx, |view, cx| view.set_query("", cx));
        }
    }

    // ------------------------------------------------------------ 分组

    /// 重读自定义分组；选中的分组已不存在时回到全部。
    pub fn reload_groups(&mut self, cx: &mut Context<Self>) {
        let future = self.source.groups();

        cx.spawn(async move |panel, cx| {
            let result = future.await;
            panel
                .update(cx, |panel, cx| match result {
                    Ok(groups) => panel.apply_groups(groups, cx),
                    Err(err) => log::warn!("clipboard groups could not be loaded: {err:#}"),
                })
                .ok();
        })
        .detach();
    }

    fn apply_groups(&mut self, groups: Vec<Group>, cx: &mut Context<Self>) {
        let selected = self.list.read(cx).filter().group_id.clone();
        if let Some(selected) = selected
            && !groups.iter().any(|group| group.id == selected)
        {
            self.update_filter(|filter| filter.group_id = None, cx);
        }
        self.groups_loaded = true;
        self.group_list = groups.clone();
        self.groups
            .update(cx, |bar, cx| bar.set_groups(groups.clone(), cx));
        self.list.update(cx, |list, cx| list.set_groups(groups, cx));
    }

    /// 改筛选条件：列表重载，分组栏跟着高亮。分组栏上隐藏的按钮不会被选中（Mod+Q、打开时选中）。
    fn update_filter(&mut self, change: impl FnOnce(&mut ListFilter), cx: &mut Context<Self>) {
        let mut filter = self.list.read(cx).filter().clone();
        let before = filter.category;
        change(&mut filter);
        filter.keep_to_bar(self.groups.read(cx).entries());
        let direction = if self.suppress_category_slide {
            0.
        } else {
            let bar = self.groups.read(cx);
            category_slide_direction(before, filter.category, bar.entries())
        };
        self.groups
            .update(cx, |bar, cx| bar.set_filter(&filter, cx));
        self.list.update(cx, |list, cx| {
            list.set_filter(filter, cx);
            if direction != 0. {
                list.start_category_slide(direction, cx);
            }
        });
    }

    fn toggle_group(&mut self, id: Arc<str>, cx: &mut Context<Self>) {
        self.update_filter(
            |filter| {
                filter.group_id = if filter.group_id.as_ref() == Some(&id) {
                    None
                } else {
                    Some(id)
                };
            },
            cx,
        );
    }

    /// ←/→：在分组栏显示的分类之间切换。
    fn cycle_category(&mut self, forward: bool, cx: &mut Context<Self>) {
        let categories = bar_categories(self.groups.read(cx).entries());
        let Some(kind) = self
            .list
            .read(cx)
            .filter()
            .adjacent_category(forward, &categories)
        else {
            return;
        };
        self.update_filter(|filter| filter.category = Some(kind), cx);
    }

    /// ←/→ 作用于当前栏：剪贴板页循环分类，工具页循环当前工具的分类页签。
    fn cycle_active_category(&mut self, forward: bool, cx: &mut Context<Self>) {
        match self.search_page() {
            PanelPage::Clipboard => self.cycle_category(forward, cx),
            PanelPage::Emoji => {
                let Some(current) = self
                    .emoji
                    .as_ref()
                    .map(|view| view.read(cx).selected_category())
                else {
                    return;
                };
                let tabs = kwikpaste_emoji::tabs(cx);
                let Some(index) = tabs.iter().position(|tab| tab.category == current) else {
                    return;
                };
                let count = tabs.len();
                if count == 0 {
                    return;
                }
                let next = if forward {
                    (index + 1) % count
                } else {
                    (index + count - 1) % count
                };
                if let Some(tab) = tabs.get(next) {
                    self.select_emoji_tab(tab.category, cx);
                }
            }
            PanelPage::Kaomoji => {
                let Some(current) = self
                    .kaomoji
                    .as_ref()
                    .map(|view| view.read(cx).selected_category())
                else {
                    return;
                };
                let tabs = kwikpaste_kaomoji::tabs(cx);
                let Some(index) = tabs.iter().position(|tab| tab.category == current) else {
                    return;
                };
                let count = tabs.len();
                if count == 0 {
                    return;
                }
                let next = if forward {
                    (index + 1) % count
                } else {
                    (index + count - 1) % count
                };
                if let Some(tab) = tabs.get(next) {
                    self.select_kaomoji_tab(tab.category, cx);
                }
            }
        }
    }

    fn toggle_category(&mut self, kind: Category, cx: &mut Context<Self>) {
        self.update_filter(
            |filter| {
                filter.category = if filter.category == Some(kind) {
                    None
                } else {
                    Some(kind)
                };
            },
            cx,
        );
    }

    fn on_group_event(
        &mut self,
        _: &Entity<GroupBar>,
        event: &GroupBarEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            GroupBarEvent::ToggleRange => {
                self.update_filter(|filter| filter.range = filter.range.toggled(), cx);
            }
            GroupBarEvent::ToggleCategory(kind) => self.toggle_category(*kind, cx),
            GroupBarEvent::ToggleGroup(id) => self.toggle_group(id.clone(), cx),
            GroupBarEvent::EditGroup(group) => self.edit_group(Some(group.clone()), window, cx),
            GroupBarEvent::HideGroup(group) => self.hide_group(group.clone(), window, cx),
            GroupBarEvent::DeleteGroup(group) => self.delete_group(group.clone(), window, cx),
            GroupBarEvent::NewGroup => self.edit_group(None, window, cx),
            GroupBarEvent::ManageGroups => self.manage_groups(window, cx),
            GroupBarEvent::OpenClipboard => {
                if self.page != PanelPage::Clipboard {
                    self.set_page(PanelPage::Clipboard, window, cx);
                }
            }
            GroupBarEvent::OpenEmoji => self.open_emoji(window, cx),
            GroupBarEvent::SelectEmoji(category) => self.select_emoji_tab(*category, cx),
            GroupBarEvent::OpenKaomoji => self.open_kaomoji(window, cx),
            GroupBarEvent::SelectKaomoji(category) => self.select_kaomoji_tab(*category, cx),
        }
    }

    /// 表情模式下分组栏的分类页签：更新视图选中态并同步页签高亮。
    fn select_emoji_tab(&mut self, category: EmojiCategoryId, cx: &mut Context<Self>) {
        if let Some(emoji) = &self.emoji {
            emoji.update(cx, |view, cx| view.select_category(category, cx));
        }
        self.sync_pickers(cx);
    }

    /// 颜文字模式下分组栏的分类页签：更新视图选中态并同步页签高亮。
    fn select_kaomoji_tab(&mut self, category: KaomojiCategoryId, cx: &mut Context<Self>) {
        if let Some(kaomoji) = &self.kaomoji {
            kaomoji.update(cx, |view, cx| view.select_category(category, cx));
        }
        self.sync_pickers(cx);
    }

    /// 进入表情页面（大分类切换）；已在表情页时再点无操作，切回靠「剪贴板」功能按钮或 Esc。
    fn open_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tool(PanelPage::Emoji, window, cx);
    }

    /// 进入颜文字页面；已在颜文字页时再点无操作，切回靠「剪贴板」功能按钮或 Esc。
    fn open_kaomoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tool(PanelPage::Kaomoji, window, cx);
    }

    /// 自测与截图：直接进入表情页面并选中一个分类（`KP_PANEL_DEMO=emoji-*` 用）。
    #[doc(hidden)]
    pub(crate) fn demo_emoji(
        &mut self,
        category: EmojiCategoryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_emoji(window, cx);
        self.select_emoji_tab(category, cx);
        cx.notify();
    }

    /// 自测与截图：直接进入颜文字页面并选中一个分类（`KP_PANEL_DEMO=kaomoji-*` 用）。
    #[doc(hidden)]
    pub(crate) fn demo_kaomoji(
        &mut self,
        category: KaomojiCategoryId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_kaomoji(window, cx);
        self.select_kaomoji_tab(category, cx);
        cx.notify();
    }

    /// 搜索框在当前页面下应使用的模式。
    fn search_mode(page: PanelPage) -> SearchMode {
        match page {
            PanelPage::Clipboard => SearchMode::Clipboard,
            PanelPage::Emoji => SearchMode::Emoji,
            PanelPage::Kaomoji => SearchMode::Kaomoji,
        }
    }

    /// 单栏切换页面：分组栏选择器、搜索框模式与焦点跟随；工具视图首次进入时创建。
    fn set_page(&mut self, page: PanelPage, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        let previous = self.page;
        self.page = page;
        if matches!(page, PanelPage::Emoji | PanelPage::Kaomoji) {
            self.tool_page = page;
        }

        // 离开的页面清掉它自己的查询词（搜索框的文字留给下一个页面）。
        match previous {
            PanelPage::Clipboard => {}
            PanelPage::Emoji => {
                if let Some(emoji) = &self.emoji {
                    emoji.update(cx, |view, cx| view.set_query("", cx));
                }
            }
            PanelPage::Kaomoji => {
                if let Some(kaomoji) = &self.kaomoji {
                    kaomoji.update(cx, |view, cx| view.set_query("", cx));
                }
            }
        }

        let keyword = self.header.read(cx).input().value(cx).trim().to_string();
        match page {
            PanelPage::Clipboard => {
                // 表情 / 颜文字期间输入的词就是主搜索框里的词，切回列表时当场生效。
                self.apply_keyword(Arc::from(keyword), cx);
                let focus = self.current().read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
            PanelPage::Emoji => {
                self.ensure_emoji(window, cx);
                if let Some(emoji) = &self.emoji {
                    emoji.update(cx, |view, cx| {
                        view.set_query(&keyword, cx);
                        view.set_layout(EmojiLayout::Panel, cx);
                    });
                }
            }
            PanelPage::Kaomoji => {
                self.ensure_kaomoji(window, cx);
                if let Some(kaomoji) = &self.kaomoji {
                    kaomoji.update(cx, |view, cx| {
                        view.set_query(&keyword, cx);
                        view.set_layout(KaomojiLayout::Panel, cx);
                    });
                }
            }
        }
        self.sync_pickers(cx);
        if self.side.is_none() {
            self.sync_search_mode(cx);
        }
        cx.notify();
    }

    /// 首次进入表情页面时创建视图并订阅粘贴事件；core 没启动时页面保持空。
    fn ensure_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.emoji.is_some() {
            return;
        }
        let Some(core) = crate::core_host::core(cx) else {
            return;
        };
        let paths = core.paths();
        let Ok(state_dir) = paths.state_dir() else {
            return;
        };
        let Ok(data_dir) = paths.app_data_dir() else {
            return;
        };
        let view = cx.new(|cx| {
            EmojiView::new(
                EmojiPaths {
                    recent: state_dir.join("emoji-recent.json"),
                    favorites: data_dir.join("emoji").join("emoji-favorites.json"),
                    folded: state_dir.join("emoji-folded.json"),
                },
                window,
                cx,
            )
        });
        self._subscriptions
            .push(cx.subscribe_in(&view, window, Self::on_emoji_event));
        let settings = self.list.read(cx).settings();
        let speed = settings.clipboard.window.smooth_scroll;
        let auto_paste = settings.clipboard.content.mouse_bindings.as_auto_paste();
        let cell_stroke = settings.symbols.emoji.cell_stroke;
        view.update(cx, |view, cx| {
            view.set_smooth_scroll(speed, cx);
            view.set_auto_paste(auto_paste, cx);
            view.set_cell_stroke(cell_stroke, cx);
        });
        self.emoji = Some(view);
        self.sync_emoji_padding(cx);
    }

    /// 首次进入颜文字页面时创建视图并订阅粘贴事件；core 没启动时页面保持空。
    fn ensure_kaomoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kaomoji.is_some() {
            return;
        }
        let Some(core) = crate::core_host::core(cx) else {
            return;
        };
        let paths = core.paths();
        let Ok(state_dir) = paths.state_dir() else {
            return;
        };
        let Ok(data_dir) = paths.app_data_dir() else {
            return;
        };
        let view = cx.new(|cx| {
            KaomojiView::new(
                KaomojiPaths {
                    recent: state_dir.join("kaomoji-recent.json"),
                    favorites: data_dir.join("kaomoji").join("kaomoji-favorites.json"),
                    folded: state_dir.join("kaomoji-folded.json"),
                },
                window,
                cx,
            )
        });
        self._subscriptions
            .push(cx.subscribe_in(&view, window, Self::on_kaomoji_event));
        let settings = self.list.read(cx).settings();
        let speed = settings.clipboard.window.smooth_scroll;
        let auto_paste = settings.clipboard.content.mouse_bindings.as_auto_paste();
        view.update(cx, |view, cx| {
            view.set_smooth_scroll(speed, cx);
            view.set_auto_paste(auto_paste, cx);
        });
        self.kaomoji = Some(view);
        self.sync_kaomoji_padding(cx);
    }

    /// 表情网格的左右内边距与剪贴板卡片对齐：卡片风格取卡片外边距、无间风格取卡片内容
    /// 内边距（两种风格下都是 12），与页头 / 分组栏 / 底栏是同一内容列，页间边距一致。
    fn sync_emoji_padding(&self, cx: &mut Context<Self>) {
        let Some(emoji) = &self.emoji else {
            return;
        };
        let padding = {
            let settings = self.list.read(cx).settings();
            let layout = LayoutSpec::from_settings(&settings.clipboard.display);
            if layout.seamless {
                layout.card_padding_x
            } else {
                layout.item_padding_x
            }
        };
        emoji.update(cx, |view, cx| view.set_content_padding_x(padding, cx));
    }

    /// 颜文字网格的左右内边距与剪贴板卡片对齐（同 [`Self::sync_emoji_padding`]）。
    fn sync_kaomoji_padding(&self, cx: &mut Context<Self>) {
        let Some(kaomoji) = &self.kaomoji else {
            return;
        };
        let padding = {
            let settings = self.list.read(cx).settings();
            let layout = LayoutSpec::from_settings(&settings.clipboard.display);
            if layout.seamless {
                layout.card_padding_x
            } else {
                layout.item_padding_x
            }
        };
        kaomoji.update(cx, |view, cx| view.set_content_padding_x(padding, cx));
    }

    /// 点击了某个 emoji：写剪贴板（回环抑制）并模拟粘贴；最近使用已在视图内落盘。
    /// 收尾与剪贴板条目同源：粘贴让出前台后才注入按键，复制后的隐藏、输入捕获与提示
    /// 都按剪贴板的同一套设置与文案走。
    fn on_emoji_event(
        &mut self,
        _: &Entity<EmojiView>,
        event: &EmojiEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.clone() {
            EmojiEvent::PasteEmoji(glyph) => self.paste_picker_text(glyph.to_string(), window, cx),
            // 右键菜单「仅复制」与「点击=复制」：写剪贴板但不注入粘贴键。
            EmojiEvent::CopyEmoji(glyph) => self.copy_picker_text(glyph.to_string(), window, cx),
            // 表情页底栏的设置按钮：打开偏好设置窗口。
            EmojiEvent::OpenSettings => self.emit_intent(PanelIntent::OpenPreferences, cx),
            // 滚动跟随：视口顶部进入新分类，同步分组栏页签高亮。
            EmojiEvent::CategoryChanged(_) => self.sync_pickers(cx),
        }
    }

    /// 颜文字页面的选择事件：与表情页同一套粘贴 / 复制收尾。
    fn on_kaomoji_event(
        &mut self,
        _: &Entity<KaomojiView>,
        event: &KaomojiEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.clone() {
            KaomojiEvent::PasteKaomoji(text) => {
                self.paste_picker_text(text.to_string(), window, cx)
            }
            KaomojiEvent::CopyKaomoji(text) => self.copy_picker_text(text.to_string(), window, cx),
            KaomojiEvent::OpenSettings => self.emit_intent(PanelIntent::OpenPreferences, cx),
            KaomojiEvent::CategoryChanged(_) => self.sync_pickers(cx),
        }
    }

    /// 选择器条目（表情、颜文字）的粘贴收尾：写剪贴板（回环抑制）并注入粘贴键。
    fn paste_picker_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let keep_visible = pin::pinned(cx);
        let task = crate::platform::paste::paste_text(cx, text, keep_visible);
        cx.spawn_in(window, async move |panel, cx| {
            if let Err(err) = task.await {
                let err = anyhow::anyhow!(err);
                panel
                    .update_in(cx, |_, window, cx| {
                        Self::toast_error("commands:labels.paste", &err, window, cx)
                    })
                    .ok();
            }
        })
        .detach();
    }

    /// 选择器条目（表情、颜文字）的仅复制收尾：复制后按设置提示并隐藏窗口。
    fn copy_picker_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let keep_visible = pin::pinned(cx);
        let hide_after_copy = self
            .list
            .read(cx)
            .settings()
            .clipboard
            .content
            .copy_then_hide_window;
        let task = crate::platform::paste::copy_text(cx, text);
        cx.spawn_in(window, async move |panel, cx| {
            let result = task.await;
            panel
                .update_in(cx, |_, window, cx| match result {
                    Ok(()) => {
                        toast::show(Toast::success(t("commands:messages.copied")), window, cx);
                        if keep_visible {
                            request_panel(cx, PanelCommand::SetInputCapture(false));
                        } else if hide_after_copy {
                            request_panel(
                                cx,
                                PanelCommand::Hide(Trigger::now(TriggerSource::Copy)),
                            );
                        }
                    }
                    Err(err) => {
                        let err = anyhow::anyhow!(err);
                        Self::toast_error("commands:labels.copy", &err, window, cx)
                    }
                })
                .ok();
        })
        .detach();
    }

    /// 新增（`None`）或编辑分组；保存后重读分组。
    pub(super) fn edit_group(
        &mut self,
        group: Option<Group>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        group_dialogs::edit_group(
            self.source.clone(),
            group,
            move |_, _, cx| {
                panel.update(cx, |panel, cx| panel.reload_groups(cx)).ok();
            },
            window,
            cx,
        );
    }

    /// 管理分组：任何写入之后重读分组。
    pub(super) fn manage_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = cx.entity().downgrade();
        group_dialogs::manage_groups(
            self.source.clone(),
            self.group_list.clone(),
            move |_, cx| {
                panel.update(cx, |panel, cx| panel.reload_groups(cx)).ok();
            },
            window,
            cx,
        );
    }

    /// 隐藏分组：名称和图标不变，只改显隐。
    fn hide_group(&mut self, group: Group, window: &mut Window, cx: &mut Context<Self>) {
        let name = group.name.clone();
        let future = self.source.hide_group(group);

        cx.spawn_in(window, async move |panel, cx| {
            let result = future.await;
            panel
                .update_in(cx, |panel, window, cx| {
                    match result {
                        Ok(()) => toast::show(
                            Toast::success(t_args(
                                "commands:messages.clipboardGroupHidden",
                                &[("group", &name)],
                            )),
                            window,
                            cx,
                        ),
                        Err(err) => Self::toast_error(
                            "commands:labels.saveClipboardGroup",
                            &err,
                            window,
                            cx,
                        ),
                    }
                    panel.reload_groups(cx);
                })
                .ok();
        })
        .detach();
    }

    /// 删除分组：先确认，组内记录回到未分组；删的是选中的分组时回到全部。
    fn delete_group(&mut self, group: Group, window: &mut Window, cx: &mut Context<Self>) {
        let answer = confirm(
            ConfirmSpec::new(t("clipboard:groups.delete"))
                .content(t_args(
                    "clipboard:groups.deleteConfirmDescription",
                    &[("group", &group.name)],
                ))
                .ok_text(t("common:actions.delete"))
                .cancel_text(t("common:actions.cancel"))
                .danger(),
            window,
            cx,
        );
        let source = self.source.clone();

        cx.spawn_in(window, async move |panel, cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let result = source.delete_group(group.id.clone()).await;
            panel
                .update_in(cx, |panel, window, cx| {
                    match result {
                        Ok(()) => {
                            toast::show(
                                Toast::success(t("commands:messages.clipboardGroupDeleted")),
                                window,
                                cx,
                            );
                            if panel.list.read(cx).filter().group_id.as_ref() == Some(&group.id) {
                                panel.update_filter(|filter| filter.group_id = None, cx);
                            }
                        }
                        Err(err) => Self::toast_error(
                            "commands:labels.deleteClipboardGroup",
                            &err,
                            window,
                            cx,
                        ),
                    }
                    panel.reload_groups(cx);
                })
                .ok();
        })
        .detach();
    }

    fn toast_error(label: &str, err: &anyhow::Error, window: &mut Window, cx: &mut Context<Self>) {
        log::warn!("{label} failed: {err:#}");
        let message = t_args(
            "commands:error",
            &[("label", &t(label)), ("message", &err.to_string())],
        );
        toast::show(Toast::error(message), window, cx);
    }

    fn emit_intent(&mut self, intent: PanelIntent, cx: &mut Context<Self>) {
        log::info!("panel intent: {intent:?}");
        cx.emit(intent);
    }

    // ------------------------------------------------------------ 头部与编辑态

    fn on_header_event(
        &mut self,
        _: &Entity<Header>,
        event: &HeaderEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            HeaderEvent::Keyword(keyword) => self.apply_keyword(keyword.clone(), cx),
            HeaderEvent::RequestEditing(trigger) => {
                editing::begin(EditTarget::Search, *trigger, cx);
            }
            HeaderEvent::TogglePin => self.toggle_pin(cx),
            HeaderEvent::ToggleLayout => self.toggle_layout(cx),
            HeaderEvent::Filters(search) => {
                let search = search.clone();
                self.update_filter(|filter| filter.search = search, cx);
            }
        }
    }

    fn apply_keyword(&mut self, keyword: Arc<str>, cx: &mut Context<Self>) {
        // 工具页面：主搜索框的词只筛当前页面，不进列表过滤器。
        match self.search_page() {
            PanelPage::Clipboard => self.update_filter(|filter| filter.keyword = keyword, cx),
            PanelPage::Emoji => {
                if let Some(emoji) = &self.emoji {
                    emoji.update(cx, |view, cx| view.set_query(&keyword, cx));
                }
            }
            PanelPage::Kaomoji => {
                if let Some(kaomoji) = &self.kaomoji {
                    kaomoji.update(cx, |view, cx| view.set_query(&keyword, cx));
                }
            }
        }
    }

    /// 粘贴类按键之前：搜索词还在防抖就当场应用，列表随即挂起按键，等新结果的第一页落地再执行。
    fn flush_keyword(&mut self, cx: &mut Context<Self>) {
        if let Some(keyword) = self
            .header
            .update(cx, |header, _| header.take_pending_keyword())
        {
            self.apply_keyword(keyword, cx);
        }
    }

    /// 重读筛选菜单里可选的来源应用。
    fn reload_filter_apps(&mut self, cx: &mut Context<Self>) {
        let future = self.source.history_apps();

        cx.spawn(async move |panel, cx| {
            let result = future.await;
            panel
                .update(cx, |panel, cx| match result {
                    Ok(apps) => panel
                        .header
                        .update(cx, |header, cx| header.set_apps(apps, cx)),
                    Err(err) => log::warn!("filter apps could not be loaded: {err:#}"),
                })
                .ok();
        })
        .detach();
    }

    fn focus_list(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.list.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    }

    fn focus_dialog_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = editing::dialog_input(cx) {
            input.focus(window, cx);
        }
    }

    /// 固定 / 取消固定窗口（头部图钉、Mod+P）：点外部不隐藏，粘贴、复制后留着面板。
    fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let pinned = !pin::pinned(cx);
        log::info!("panel pinned: {pinned}");
        pin::set_pinned(pinned, cx);
        self.header
            .update(cx, |header, cx| header.set_pinned(pinned, cx));
    }

    /// 左上角布局按钮：翻转单栏 / 双栏并持久化。和固定窗口一样立即更新 header（图标即时反馈），
    /// 右栏的增删由设置更新后的 `apply_settings` → `sync_layout` 在渲染时对齐。
    fn toggle_layout(&mut self, cx: &mut Context<Self>) {
        let split = self.split(cx);
        let next = !split;
        log::info!("panel layout split: {next}");
        self.header
            .update(cx, |header, cx| header.set_split(next, cx));

        let value = if next { "split" } else { "single" };
        let patch = crate::preferences::values::patch(LAYOUT, serde_json::json!(value));
        let Some(core) = crate::core_host::core(cx).cloned() else {
            return;
        };
        cx.spawn(async move |_, _| {
            if let Err(err) = core.update_settings(patch).await {
                log::error!("panel layout update failed: {err}");
            }
        })
        .detach();
    }

    /// 面板事件：显示时按设置重置筛选与搜索框，编辑态的进出交给对应的输入框。
    fn on_panel_event(&mut self, event: PanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PanelEvent::Shown => self.on_shown(window, cx),
            PanelEvent::Hidden => {
                self.header.update(cx, |header, cx| {
                    header.set_editing(false, cx);
                    header.set_type_panel_open(false, cx);
                    header.release_icons(window, cx);
                });
                // 表情图片在这里整批归还：隐藏时不在 render 中，动图集是安全的。
                if let Some(emoji) = self.emoji.clone() {
                    emoji.update(cx, |view, cx| view.release_images(window, cx));
                }
                if self.list.read(cx).settings().clipboard.search.clear_on_hide {
                    self.clear_search(window, cx);
                }
                self.set_key_hints(false, cx);
                // 还开着的分组弹框、确认框当作取消（隐藏时编辑态已经结束，再显示时名称框打不了字）。
                for _ in 0..4 {
                    if !has_dialog(window, cx) {
                        break;
                    }
                    close_dialog(window, cx);
                }
            }
            PanelEvent::EditingStarted => match editing::target(cx) {
                Some(EditTarget::Search) => {
                    self.header.update(cx, |header, cx| {
                        header.set_editing(true, cx);
                        header.focus_input(window, cx);
                    });
                }
                Some(EditTarget::Dialog) => self.focus_dialog_input(window, cx),
                _ => {}
            },
            PanelEvent::EditingRefused => match editing::target(cx) {
                Some(EditTarget::Search) => {
                    editing::clear(cx);
                    self.focus_list(window, cx);
                }
                // 没拿到前台也聚焦，Esc 仍能关掉弹框。
                Some(EditTarget::Dialog) => self.focus_dialog_input(window, cx),
                _ => {}
            },
            PanelEvent::EditingEnded => {
                self.header
                    .update(cx, |header, cx| header.set_editing(false, cx));
                editing::clear(cx);
                // 退出编辑态回到剪贴板列表，搜索框模式回落左栏用途。
                if self.side_active {
                    self.set_side_active(false, cx);
                }
                self.focus_list(window, cx);
            }
            PanelEvent::PopupDismissed => {}
        }
    }

    /// 显示时：清空搜索词，按“打开窗口时选中”的设置切换范围、
    /// 分类、分组；设置了默认聚焦搜索框时请求编辑态。
    fn on_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 隐藏重开回默认页：单栏回剪贴板，双栏右栏回表情。
        self.clear_tool_queries(cx);
        self.tool_page = PanelPage::Emoji;
        if self.page != PanelPage::Clipboard {
            self.set_page(PanelPage::Clipboard, window, cx);
        }
        self.apply_layout(window, cx);
        if self.side.is_some() {
            self.ensure_page_view(self.tool_page, window, cx);
        }
        self.sync_pickers(cx);
        // 左栏的列表显示时拿焦点（见 `ClipboardList::on_panel_event`），按键回到左栏。
        self.set_side_active(false, cx);
        if self.side.is_some() {
            self.sync_search_mode(cx);
        }
        self.reload_filter_apps(cx);
        let settings = self.list.read(cx).settings().clipboard.clone();
        let window_settings = settings.window;
        let clear = settings.search.clear_on_hide;
        let split = self.side.is_some();
        self.header
            .update(cx, |header, cx| header.set_split(split, cx));

        if clear {
            self.header
                .update(cx, |header, cx| header.clear(window, cx));
        }
        let startup_group = startup_group(
            &window_settings.select_group_on_open,
            &self.group_list,
            self.groups_loaded,
        );
        // 「打开时选中」的范围、分类、自定义分组在单双栏都作用于剪贴板列表；窗口显隐不做入场动画。
        self.suppress_category_slide = true;
        self.update_filter(
            |filter| {
                if clear {
                    filter.keyword = Arc::from("");
                    filter.search = SearchFilters::default();
                }
                match window_settings.select_range_on_open {
                    WindowOpenRangeSelection::Preserve => {}
                    WindowOpenRangeSelection::All => filter.range = Range::All,
                    WindowOpenRangeSelection::Favorite => filter.range = Range::Favorite,
                }
                match window_settings.select_category_on_open {
                    WindowOpenCategorySelection::Preserve => {}
                    WindowOpenCategorySelection::All => filter.category = None,
                    WindowOpenCategorySelection::Text => filter.category = Some(Category::Text),
                    WindowOpenCategorySelection::Image => filter.category = Some(Category::Image),
                    WindowOpenCategorySelection::Files => filter.category = Some(Category::Files),
                    WindowOpenCategorySelection::Link => filter.category = Some(Category::Link),
                    WindowOpenCategorySelection::Cloud => filter.category = Some(Category::Cloud),
                    WindowOpenCategorySelection::Video => filter.category = Some(Category::Video),
                    WindowOpenCategorySelection::Document => {
                        filter.category = Some(Category::Document)
                    }
                    WindowOpenCategorySelection::Email => filter.category = Some(Category::Email),
                }
                let group = window_settings.select_group_on_open.as_str();
                if group == WINDOW_OPEN_SELECTION_ALL {
                    filter.group_id = None;
                } else if group.starts_with(WINDOW_OPEN_GROUP_PREFIX) {
                    filter.group_id = startup_group;
                }
            },
            cx,
        );
        self.suppress_category_slide = false;

        if settings.search.default_focus {
            editing::begin(EditTarget::Search, EditTrigger::Keyboard, cx);
        }
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.header
            .update(cx, |header, cx| header.clear(window, cx));
        let clear = |filter: &mut ListFilter| {
            filter.keyword = Arc::from("");
            filter.search = SearchFilters::default();
        };
        self.update_filter(clear, cx);
    }

    fn set_key_hints(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.key_hints == on {
            return;
        }

        self.key_hints = on;
        self.header
            .update(cx, |header, cx| header.set_hints(on, cx));
        self.groups.update(cx, |bar, cx| bar.set_hints(on, cx));
        if let Some(side) = &self.side {
            side.bar.update(cx, |bar, cx| bar.set_hints(on, cx));
        }
        self.current()
            .update(cx, |list, cx| list.set_key_hints(on, cx));
    }

    // ------------------------------------------------------------ 按键

    /// Esc 按预览、多选、分组、分类、窗口的顺序逐层退出；双栏时焦点在右栏
    /// 先回到左栏。
    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        // 表情 / 颜文字页面没有可逐层退出的内部状态，Esc 直接回列表（再按才隐藏窗口）。
        if self.page != PanelPage::Clipboard {
            self.set_page(PanelPage::Clipboard, window, cx);
            return;
        }
        // 类型筛选弹窗张着时先收它。
        if self.header.update(cx, |header, cx| {
            let open = header.type_panel_open();
            if open {
                header.set_type_panel_open(false, cx);
            }
            open
        }) {
            return;
        }
        let current = self.current();
        if current.update(cx, |list, cx| list.dismiss_reorder(cx)) {
            return;
        }
        if current.update(cx, |list, cx| list.close_preview(cx)) {
            return;
        }
        if current.read(cx).selecting() {
            current.update(cx, |list, cx| list.exit_selection(cx));
            return;
        }
        if self.side_active {
            self.set_side_active(false, cx);
            self.focus_list(window, cx);
            return;
        }

        let filter = self.list.read(cx).filter().clone();
        if filter.group_id.is_some() {
            self.update_filter(|filter| filter.group_id = None, cx);
            return;
        }
        if filter.category.is_some() {
            self.update_filter(|filter| filter.category = None, cx);
            return;
        }

        request_panel(cx, PanelCommand::Hide(Trigger::now(TriggerSource::Ui)));
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.header.read(cx).editing() {
            self.header
                .update(cx, |header, cx| header.focus_input(window, cx));
            return;
        }

        editing::begin(EditTarget::Search, EditTrigger::Keyboard, cx);
    }

    /// 作用于当前项的快捷键；多选时不响应。
    fn with_active(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut ClipboardList, Arc<ListItem>, &mut Context<ClipboardList>),
    ) {
        self.current().update(cx, |list, cx| {
            if list.selecting() {
                return;
            }
            if let Some(item) = list.active_item() {
                act(list, item, cx);
            }
        });
    }
}

impl Render for ClipboardPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_layout(window, cx);
        let tokens = theme::semantic(cx);
        let surface = crate::platform::material::panel_surface(cx);

        let root = div()
            .id("clipboard-panel")
            .key_context(KEY_CONTEXT)
            .size_full()
            .flex()
            .flex_col()
            .bg(surface)
            .text_color(tokens.text.primary)
            .on_modifiers_changed(cx.listener(|panel, event: &ModifiersChangedEvent, _, cx| {
                panel.set_key_hints(event.modifiers.secondary(cx), cx);
            }))
            .on_action(cx.listener(unless_menu(|panel, _: &SelectPrevious, _, cx| {
                panel
                    .current()
                    .update(cx, |list, cx| list.select_previous(cx));
            })))
            .on_action(cx.listener(unless_menu(|panel, _: &SelectNext, _, cx| {
                panel.current().update(cx, |list, cx| list.select_next(cx));
            })))
            .on_action(cx.listener(unless_menu(|panel, _: &PasteSelected, _, cx| {
                panel.flush_keyword(cx);
                panel.current().update(cx, |list, cx| {
                    if list.preview_words(cx).is_some() {
                        // 预览里选了词：Enter 粘贴选中的词。
                        list.use_preview_words(true, cx);
                    } else if !list.selecting() {
                        list.paste_active(false, cx);
                    } else if let Some(item) = list.active_item() {
                        // 多选时 Enter 勾选 / 取消当前项。
                        list.toggle_checked(&item, cx);
                    }
                });
            })))
            .on_action(
                cx.listener(unless_menu(|panel, _: &PasteSelectedPlain, _, cx| {
                    panel.flush_keyword(cx);
                    panel.current().update(cx, |list, cx| {
                        if !list.selecting() {
                            list.paste_active(true, cx);
                        }
                    });
                })),
            )
            .on_action(cx.listener(unless_menu(Self::dismiss)))
            .on_action(cx.listener(unless_menu(Self::focus_search)))
            .on_action(cx.listener(unless_menu(|panel, _: &ToggleRange, _, cx| {
                panel.update_filter(|filter| filter.range = filter.range.toggled(), cx);
            })))
            .on_action(
                cx.listener(unless_menu(|panel, _: &PreviousCategory, _, cx| {
                    panel.cycle_active_category(false, cx);
                })),
            )
            .on_action(cx.listener(unless_menu(|panel, _: &NextCategory, _, cx| {
                panel.cycle_active_category(true, cx);
            })))
            .on_action(cx.listener(unless_menu(|panel, _: &NextGroup, _, cx| {
                panel.cycle_group(false, cx);
            })))
            .on_action(cx.listener(unless_menu(|panel, _: &PreviousGroup, _, cx| {
                panel.cycle_group(true, cx);
            })))
            .on_action(
                cx.listener(unless_menu(|panel, _: &CopySelected, window, cx| {
                    if panel.current().read(cx).preview_words(cx).is_some() {
                        panel
                            .current()
                            .update(cx, |list, cx| list.use_preview_words(false, cx));
                        return;
                    }
                    if panel.current().read(cx).selecting() {
                        panel
                            .current()
                            .update(cx, |list, cx| list.copy_checked(window, cx));
                        return;
                    }
                    panel.with_active(cx, |list, item, cx| {
                        list.copy(item.id.clone(), false, None, window, cx)
                    });
                })),
            )
            .on_action(
                cx.listener(unless_menu(|panel, _: &ToggleFavorite, window, cx| {
                    panel.with_active(cx, |list, item, cx| {
                        list.toggle_favorite(item.id.clone(), window, cx)
                    });
                })),
            )
            .on_action(
                cx.listener(unless_menu(|panel, _: &TogglePinned, window, cx| {
                    panel.with_active(cx, |list, item, cx| {
                        list.toggle_pinned(item.id.clone(), window, cx)
                    });
                })),
            )
            .on_action(cx.listener(unless_menu(|panel, _: &EditNote, window, cx| {
                panel.with_active(cx, |list, item, cx| {
                    list.edit_note(item.id.clone(), window, cx)
                });
            })))
            .on_action(
                cx.listener(unless_menu(|panel, _: &EditContent, window, cx| {
                    panel.with_active(cx, |list, item, cx| {
                        list.edit_content(item.id.clone(), window, cx)
                    });
                })),
            )
            .on_action(
                cx.listener(unless_menu(|panel, _: &ViewSelected, window, cx| {
                    panel.with_active(cx, |list, item, cx| list.view_item(&item, window, cx));
                })),
            )
            .on_action(
                cx.listener(unless_menu(|panel, _: &OpenSelected, window, cx| {
                    panel.with_active(cx, |list, _, cx| list.open_active(window, cx));
                })),
            )
            .on_action(cx.listener(unless_menu(|panel, _: &SplitSelected, _, cx| {
                panel.with_active(cx, |list, item, cx| list.split(&item, cx));
            })))
            .on_action(
                cx.listener(unless_menu(|panel, _: &TranslateSelected, window, cx| {
                    panel.with_active(cx, |list, item, cx| {
                        list.translate_active(&item, window, cx)
                    });
                })),
            )
            .on_action(
                cx.listener(unless_menu(|panel, _: &DeleteSelected, window, cx| {
                    panel.current().update(cx, |list, cx| {
                        if list.selecting() {
                            list.delete_checked(window, cx);
                        } else if let Some(item) = list.active_item() {
                            list.delete(item.id.clone(), window, cx);
                        }
                    });
                })),
            )
            .on_action(cx.listener(unless_menu(|panel, _: &SelectAll, window, cx| {
                panel.current().update(cx, |list, cx| {
                    if list.total() > 0 {
                        list.toggle_all(window, cx);
                    }
                });
            })))
            .on_action(
                cx.listener(unless_menu(|panel, action: &QuickPaste, _, cx| {
                    let key = action.key;
                    panel.flush_keyword(cx);
                    panel
                        .current()
                        .update(cx, |list, cx| list.quick_paste(key, cx));
                })),
            )
            .on_action(cx.listener(unless_menu(|panel, _: &PinWindow, _, cx| {
                panel.toggle_pin(cx)
            })))
            .on_action(
                cx.listener(unless_menu(|panel, _: &OpenPreferences, _, cx| {
                    panel.emit_intent(PanelIntent::OpenPreferences, cx);
                })),
            )
            .on_action(cx.listener(unless_menu(|panel, _: &ShowShortcuts, _, cx| {
                panel
                    .list
                    .update(cx, |_, cx| cx.emit(ListIntent::ShowShortcuts));
            })))
            .on_action(cx.listener(unless_menu(|panel, _: &NewGroup, window, cx| {
                panel.edit_group(None, window, cx);
            })))
            .child(self.header.clone());

        // 类型筛选弹窗锚定在窗口底部居中：锚点是一条零高度的通栏横条，横条本身不接收事件。
        let type_popover = self
            .header
            .update(cx, |header, cx| header.render_type_popover(cx));
        let root = root.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(gpui::px(0.))
                .child(type_popover),
        );

        // 按下列表区或工具栏就把搜索作用交给这一栏：Windows 面板从不激活，GPUI 不发焦点事件，
        // `on_focus_in` 不会触发。
        let column = |bar: Entity<GroupBar>, body: AnyElement, side: bool| {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(bar)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .capture_any_mouse_down(cx.listener(
                            move |panel, _: &MouseDownEvent, _, cx| {
                                panel.set_side_active(side, cx);
                            },
                        ))
                        .child(body),
                )
        };

        let left = column(
            self.groups.clone(),
            self.list.clone().into_any_element(),
            false,
        );
        let side_bar = self.side.as_ref().map(|side| side.bar.clone());
        let Some(side_bar) = side_bar else {
            // 单栏：剪贴板页显示列表；工具页由表情 / 颜文字视图占满列表区。
            let picker: Option<AnyElement> = match self.page {
                PanelPage::Emoji => self.emoji.clone().map(IntoElement::into_any_element),
                PanelPage::Kaomoji => self.kaomoji.clone().map(IntoElement::into_any_element),
                PanelPage::Clipboard => None,
            };
            return root.child(match picker {
                Some(picker) => column(self.groups.clone(), picker, false),
                None => left,
            });
        };

        // 双栏：左栏始终是剪贴板列表，右栏是当前工具的视图（视图不可用时保持空白）。
        let tool = match self.tool_page {
            PanelPage::Emoji => self.emoji.clone().map(IntoElement::into_any_element),
            PanelPage::Kaomoji => self.kaomoji.clone().map(IntoElement::into_any_element),
            PanelPage::Clipboard => None,
        };
        let tool: AnyElement = match tool {
            Some(tool) => tool,
            None => div().flex_1().into_any_element(),
        };
        root.child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(left)
                .child(div().flex_none().w(gpui::px(1.)).bg(tokens.border.divider))
                .child(column(side_bar, tool, true)),
        )
    }
}

impl ClipboardPanel {
    /// Tab / Shift+Tab：在可见的自定义分组间循环，落到当前分组上时取消。
    fn cycle_group(&mut self, reverse: bool, cx: &mut Context<Self>) {
        let visible = self.groups.read(cx).visible_ids();
        let current = self.list.read(cx).filter().group_id.clone();
        if let Some(next) = adjacent_group(&visible, current.as_deref(), reverse) {
            self.toggle_group(next, cx);
        }
    }
}

/// 把页面（剪贴板 / 工具及其选中分类）写进一条分组栏的页签状态。
fn set_bar_picker(
    bar: &mut GroupBar,
    page: PanelPage,
    emoji: Option<EmojiCategoryId>,
    kaomoji: Option<KaomojiCategoryId>,
    cx: &mut Context<GroupBar>,
) {
    match page {
        PanelPage::Emoji => match emoji {
            Some(category) => bar.set_emoji_mode(Some(category), cx),
            None => bar.set_emoji_mode(None, cx),
        },
        PanelPage::Kaomoji => match kaomoji {
            Some(category) => bar.set_kaomoji_mode(Some(category), cx),
            None => bar.set_emoji_mode(None, cx),
        },
        PanelPage::Clipboard => bar.set_emoji_mode(None, cx),
    }
}

/// 首次分组加载完成前沿用保存值，加载后只允许仍存在的分组。
fn startup_group(selection: &str, groups: &[Group], loaded: bool) -> Option<Arc<str>> {
    let id = selection.strip_prefix(WINDOW_OPEN_GROUP_PREFIX)?;
    (!loaded || groups.iter().any(|group| group.id.as_ref() == id)).then(|| Arc::from(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_group_drops_deleted_ids_after_loading() {
        let groups = vec![Group {
            id: Arc::from("kept"),
            name: Arc::from("Kept"),
            icon: Arc::from(""),
            is_hidden: false,
        }];
        assert_eq!(
            startup_group("group:kept", &groups, true).as_deref(),
            Some("kept")
        );
        assert_eq!(startup_group("group:deleted", &groups, true), None);
        assert_eq!(
            startup_group("group:kept", &[], false).as_deref(),
            Some("kept")
        );
        assert_eq!(startup_group("all", &groups, true), None);
        assert_eq!(startup_group("preserve", &groups, true), None);
    }
}
