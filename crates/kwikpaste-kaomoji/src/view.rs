//! 颜文字选择器视图：所有分类区块纵向排列在一个可滚动区域里，分类页签只做区块定位。
//!
//! 点击条目只发 [`KaomojiEvent::PasteKaomoji`]，写剪贴板与模拟粘贴由宿主（主面板）完成；
//! 最近使用与常用在本视图内落盘。

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    AnyElement, App, ClickEvent, Context, DispatchPhase, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Radians, Render, Role, ScrollDelta, ScrollEvent, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point,
    prelude::FluentBuilder as _, px,
};
use kwikpaste_core::settings::{AutoPaste, SmoothScroll};
use kwikpaste_ui::{
    Glyph, Icon, IconButtonLook as Look, IconName, KpStyled as _, MenuEntry, MenuItem, ScrollArea,
    TooltipExt as _, context_menu, has_dialog, icon_button, menu_open,
    motion::{self, ScrollGlide},
    panel_footer, tab_strip,
    theme::{self, TextSize, px_rems, radius, space},
};

use crate::{
    data::{KAOMOJI_CATEGORIES, KaomojiCategoryId, KaomojiItem, data},
    favorites, folded, recent,
    texts::{self, KaomojiTexts},
};

/// 条目高度（设计 px）。
const CHIP_HEIGHT: f32 = 32.;
/// 每次渲染一个区块里的条目数远小于 1000，用它生成条目元素 id。
const SECTION_STRIDE: usize = 1000;
/// 网格左右内边距默认值：与面板内容列一致（12），宿主按剪贴板列表风格同步。
const DEFAULT_CONTENT_PADDING: f32 = 12.;
/// 平滑滚动的基准时间常数（秒）：与剪贴板列表、表情视图同一套动画参数。
const TAU_S: f32 = 0.030;
/// 滚轮一行的距离（设计 px）：与 Chromium 在 Windows 上相同（100/3 px）。
const WHEEL_LINE: f32 = 100. / 3.;

/// 平滑滚动的每帧状态：滚轮目标增量的剩余量与上帧时间。
struct Motion {
    /// 还没滚完的滚轮增量（px）。
    wheel: f32,
    last_frame: Option<Instant>,
    /// 上一帧的时长（秒），钳到 1/60。
    dt: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            wheel: 0.,
            last_frame: None,
            dt: 1. / 60.,
        }
    }
}

/// 平滑滚动档位对应的时间常数；关闭时返回 `None`（不拦截滚轮，走原生滚动）。
fn wheel_tau(speed: SmoothScroll) -> Option<f32> {
    match speed {
        SmoothScroll::Off => None,
        SmoothScroll::Fast => Some(0.030),
        SmoothScroll::Standard => Some(0.070),
        SmoothScroll::Slow => Some(0.120),
    }
}

/// 本帧推进剩余增量的比例，剩最后不足 1px 时直接到位。
fn eased_step(remaining: f32, fraction: f32) -> f32 {
    let step = remaining * fraction;
    if step.abs() < 1. {
        remaining.signum() * remaining.abs().min(1.)
    } else {
        step
    }
}

/// 颜文字视图发给宿主的事件。
#[derive(Clone, Debug)]
pub enum KaomojiEvent {
    /// 用户选择了一条颜文字：宿主写剪贴板并模拟粘贴。
    PasteKaomoji(SharedString),
    /// 用户请求仅复制（右键菜单或点击=复制）：宿主写剪贴板但不注入粘贴键。
    CopyKaomoji(SharedString),
    /// 底栏设置按钮：宿主打开偏好设置窗口。
    OpenSettings,
    /// 页签切换后同步宿主分组栏的高亮。
    CategoryChanged(KaomojiCategoryId),
}

/// 视图需要的持久化文件路径：宿主按应用数据目录传入，crate 不感知目录布局。
#[derive(Clone, Debug)]
pub struct KaomojiPaths {
    pub recent: PathBuf,
    pub favorites: PathBuf,
    pub folded: PathBuf,
}

/// 页面形态：`Panel` 占满列表区（分类页签由宿主分组栏渲染）；`Rail` 嵌在双栏右栏（横排页签在顶部）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KaomojiLayout {
    /// 占满列表区，无自带分类栏。
    Panel,
    /// 双栏右栏：分类页签横排在顶部。
    Rail,
}

/// 区块里的一个条目：内置项存数据下标，最近与常用项存运行时数据。
#[derive(Clone, Debug)]
enum Cell {
    Builtin(usize),
    Recent(RuntimeCell),
    Favorite(RuntimeCell),
}

/// 最近使用 / 常用条目：解析好文本与展示名，渲染热路径不再反查静态名称表。
#[derive(Clone, Debug, Eq, PartialEq)]
struct RuntimeCell {
    text: SharedString,
    name: SharedString,
}

impl RuntimeCell {
    fn resolve(text: &str) -> Self {
        let text_value = SharedString::from(text);
        let name = data().name_of(text).unwrap_or_else(|| text_value.clone());
        Self {
            text: text_value,
            name,
        }
    }
}

impl From<&str> for RuntimeCell {
    fn from(text: &str) -> Self {
        Self::resolve(text)
    }
}

/// 一次点击要执行的动作。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ClickAction {
    Paste,
    Copy,
}

/// 一个分类区块（或搜索结果区块）。
struct SectionData {
    /// 所属分类；搜索结果为 `None`。
    category: Option<KaomojiCategoryId>,
    /// 区块标题；搜索结果没有标题。
    label: Option<SharedString>,
    folded: bool,
    cells: Vec<Cell>,
}

/// 底栏正在展示的悬停条目。
#[derive(Clone, Debug, PartialEq, Eq)]
struct HoverInfo {
    key: SharedString,
    name: SharedString,
    category: SharedString,
}

pub struct KaomojiView {
    paths: KaomojiPaths,
    layout: KaomojiLayout,
    /// 当前选中的分类页签。
    category: KaomojiCategoryId,
    /// 搜索词来自宿主的搜索框，匹配结果时再小写化。
    query: SharedString,
    recent: Vec<String>,
    favorites: Vec<String>,
    /// 被收起的分类：这些区块只留标题行。
    folded: HashSet<KaomojiCategoryId>,
    smooth_scroll: SmoothScroll,
    /// 平滑滚动：滚轮拦截与每帧衰减由 [`Self::run_motion`] 驱动，档位跟宿主设置。
    motion: Motion,
    auto_paste: AutoPaste,
    scroll: ScrollHandle,
    /// 指针下的条目（底栏据此显示分类与名称）。
    hovered: Option<HoverInfo>,
    /// 网格左右内边距（设计 px）：与剪贴板列表的内容列对齐（卡片与无间风格都是 12）。
    content_padding_x: f32,
    /// 下次渲染后要定位到的分类锚点。
    pending: Option<KaomojiCategoryId>,
    /// 定位前需等待的渲染帧数：让新布局（搜索态退出、展开折叠）先提交。
    pending_frames: u8,
    /// 分类定位的滚动补间：按帧滑向目标区块，用户滚动时立即让位。
    scroll_to: ScrollGlide,
    /// 下次渲染后回到内容顶部（搜索词变化时）。
    scroll_top_pending: bool,
}

impl EventEmitter<KaomojiEvent> for KaomojiView {}

impl KaomojiView {
    /// 初始展示「最近使用」（空集时由空态文案接管）。
    pub fn new(paths: KaomojiPaths, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        let recent = recent::load(&paths.recent);
        let favorites = favorites::load(&paths.favorites);
        let folded = folded::load(&paths.folded);
        Self {
            paths,
            layout: KaomojiLayout::Panel,
            category: KaomojiCategoryId::Recent,
            query: SharedString::from(""),
            recent,
            favorites,
            folded,
            smooth_scroll: SmoothScroll::Standard,
            motion: Motion::default(),
            auto_paste: AutoPaste::default(),
            scroll: ScrollHandle::new(),
            hovered: None,
            content_padding_x: DEFAULT_CONTENT_PADDING,
            pending: None,
            pending_frames: 0,
            scroll_to: ScrollGlide::default(),
            scroll_top_pending: false,
        }
    }

    /// 网格左右内边距与剪贴板列表的内容列对齐（卡片 12 / 无间 12），保持两个页面的视觉边距一致。
    pub fn set_content_padding_x(&mut self, padding: f32, cx: &mut Context<Self>) {
        let padding = padding.max(0.);
        if self.content_padding_x != padding {
            self.content_padding_x = padding;
            cx.notify();
        }
    }

    /// 主搜索框的关键词（宿主防抖后转发）；颜文字模式下只作用于颜文字筛选。
    pub fn set_query(&mut self, keyword: &str, cx: &mut Context<Self>) {
        self.query = SharedString::from(keyword.to_string());
        self.pending = None;
        self.scroll_to.cancel();
        self.hovered = None;
        self.scroll_top_pending = true;
        cx.notify();
    }

    /// 切换页面形态（宿主在面板布局或页面切换时调用）。
    pub fn set_layout(&mut self, layout: KaomojiLayout, cx: &mut Context<Self>) {
        if self.layout != layout {
            self.layout = layout;
            cx.notify();
        }
    }

    /// 选中内置分类（宿主分组栏页签切换时调用）：清空搜索并定位到对应区块。
    pub fn select_category(&mut self, id: KaomojiCategoryId, cx: &mut Context<Self>) {
        self.category = id;
        if self.folded.remove(&id) {
            folded::save(&self.paths.folded, &self.folded);
        }
        self.query = SharedString::from("");
        self.pending = Some(id);
        self.pending_frames = 1;
        self.scroll_to.cancel();
        self.motion.wheel = 0.;
        self.scroll_top_pending = false;
        self.hovered = None;
        cx.notify();
    }

    /// 分组栏页签的选中态。
    pub fn selected_category(&self) -> KaomojiCategoryId {
        self.category
    }

    /// 跟随宿主设置的平滑滚动档位（滚轮衰减与页签切换动画）。
    pub fn set_smooth_scroll(&mut self, speed: SmoothScroll, cx: &mut Context<Self>) {
        if self.smooth_scroll != speed {
            self.smooth_scroll = speed;
            if speed == SmoothScroll::Off {
                self.scroll_to.cancel();
            }
            cx.notify();
        }
    }

    /// 每帧推进平滑滚动：滚轮目标增量按指数衰减逼近，分类定位按补间滑向目标区块。
    fn run_motion(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        let now = Instant::now();
        let dt = self
            .motion
            .last_frame
            .map(|last| (now - last).as_secs_f32())
            .unwrap_or(1. / 60.);
        self.motion.last_frame = Some(now);
        self.motion.dt = dt.clamp(0.001, 1. / 60.);

        if self.motion.wheel.abs() > 0.5 {
            self.scroll_to.cancel();
            let tau = wheel_tau(self.smooth_scroll).unwrap_or(TAU_S);
            let step = eased_step(self.motion.wheel, 1. - (-self.motion.dt / tau).exp());
            self.scroll_by(step);
            self.motion.wheel -= step;
            window.request_animation_frame();
        } else {
            self.motion.wheel = 0.;
        }

        let actual = -self.scroll.offset().y.as_f32();
        if let Some(step) = self.scroll_to.step(now, actual) {
            self.scroll_by(step);
            window.request_animation_frame();
        }
    }

    /// 按正数向下、负数向上的方向平移滚动视口，钳在可滚范围内。
    fn scroll_by(&self, distance: f32) {
        let offset = self.scroll.offset();
        let max = self.scroll.max_offset();
        let y = (offset.y - px(distance)).clamp(-max.y, px(0.));
        self.scroll.set_offset(point(offset.x, y));
    }

    /// 接管鼠标滚轮的行增量：累计到目标，随后 [`Self::run_motion`] 分帧滚完。
    /// 系统滚轮行增量向上为正而滚动向下为正：取负对齐方向（同剪贴板列表、表情）。
    fn on_wheel_lines(&mut self, lines: f32, window: &Window, cx: &mut Context<Self>) {
        let distance = -lines * px_rems(WHEEL_LINE).to_pixels(window.rem_size()).as_f32();
        self.scroll_to.cancel();
        if wheel_tau(self.smooth_scroll).is_none() || cx.reduce_motion() {
            self.scroll_by(distance);
        } else {
            self.motion.wheel += distance;
        }
        cx.notify();
    }

    /// 跟随剪贴板条目的点击动作设置（单击 / 双击粘贴或复制）。
    pub fn set_auto_paste(&mut self, auto_paste: AutoPaste, cx: &mut Context<Self>) {
        if self.auto_paste != auto_paste {
            self.auto_paste = auto_paste;
            cx.notify();
        }
    }

    /// 一次点击在当前设置下的动作；`None` 表示这次点击不触发任何动作。
    fn click_action(&self, click_count: usize) -> Option<ClickAction> {
        click_action(self.auto_paste, click_count)
    }

    /// 记录一次使用：置顶去重并落盘，然后通知宿主执行粘贴。
    fn pick(&mut self, text: SharedString, cx: &mut Context<Self>) {
        self.recent = recent::record(&self.paths.recent, &text);
        self.hovered = None;
        cx.notify();
        cx.emit(KaomojiEvent::PasteKaomoji(text));
    }

    /// 记录一次使用后通知宿主仅复制（与 [`Self::pick`] 的差别只是不注入粘贴键）。
    fn copy(&mut self, text: SharedString, cx: &mut Context<Self>) {
        self.recent = recent::record(&self.paths.recent, &text);
        self.hovered = None;
        cx.notify();
        cx.emit(KaomojiEvent::CopyKaomoji(text));
    }

    /// 切换一条颜文字的常用状态（右键菜单）：写盘并重渲染。
    fn toggle_favorite(&mut self, text: &str, cx: &mut Context<Self>) {
        let (items, _) = favorites::toggle(&self.paths.favorites, text);
        self.favorites = items;
        self.hovered = None;
        cx.notify();
    }

    /// 切换一个分类区块的折叠态（点击标题行）。
    fn toggle_folded(&mut self, category: KaomojiCategoryId, cx: &mut Context<Self>) {
        if !self.folded.insert(category) {
            self.folded.remove(&category);
        }
        folded::save(&self.paths.folded, &self.folded);
        self.scroll_to.cancel();
        self.hovered = None;
        cx.notify();
    }

    /// 记录指针当前停在的条目（底栏显示分类与名称）。
    fn hover_chip(
        &mut self,
        key: &str,
        name: SharedString,
        category: SharedString,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if !hovered || self.hovered.as_ref().is_some_and(|info| info.key == key) {
            return;
        }
        self.hovered = Some(HoverInfo {
            key: SharedString::from(key),
            name,
            category,
        });
        cx.notify();
    }

    /// 内置分类的全部数据条目（按数据默认顺序）。
    fn builtin_cells(&self, category: KaomojiCategoryId) -> Vec<Cell> {
        data()
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.category == category)
            .map(|(index, _)| Cell::Builtin(index))
            .collect()
    }

    /// 构建当前要展示的区块：搜索时是单一结果区块，否则是各分类区块（空区块跳过）。
    fn build_sections(&self, cx: &App) -> Vec<SectionData> {
        let query = self.query.trim().to_lowercase();
        if !query.is_empty() {
            let cells: Vec<Cell> = data()
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| matches_query(item, &query))
                .map(|(index, _)| Cell::Builtin(index))
                .collect();
            if cells.is_empty() {
                return Vec::new();
            }
            return vec![SectionData {
                category: None,
                label: None,
                folded: false,
                cells,
            }];
        }

        let texts = texts::texts(cx);
        let mut sections = Vec::with_capacity(KAOMOJI_CATEGORIES.len());
        for definition in KAOMOJI_CATEGORIES {
            let cells: Vec<Cell> = match definition.id {
                KaomojiCategoryId::Recent => self
                    .recent
                    .iter()
                    .map(|text| Cell::Recent(RuntimeCell::resolve(text)))
                    .collect(),
                KaomojiCategoryId::Favorite => self
                    .favorites
                    .iter()
                    .map(|text| Cell::Favorite(RuntimeCell::resolve(text)))
                    .collect(),
                category => self.builtin_cells(category),
            };
            if cells.is_empty() {
                continue;
            }
            sections.push(SectionData {
                category: Some(definition.id),
                label: Some(texts.category(definition.id)),
                folded: self.folded.contains(&definition.id),
                cells,
            });
        }
        sections
    }

    /// 分类页签的点击处理：记录锚点，渲染时定位到对应区块。
    fn click_category_tab(&mut self, category: KaomojiCategoryId, cx: &mut Context<Self>) {
        self.category = category;
        self.pending = Some(category);
        self.pending_frames = 1;
        self.scroll_to.cancel();
        self.motion.wheel = 0.;
        self.scroll_top_pending = false;
        cx.emit(KaomojiEvent::CategoryChanged(category));
        cx.notify();
    }

    fn category_button(
        &self,
        id: SharedString,
        icon: IconName,
        category: KaomojiCategoryId,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.category == category;
        let look = if selected {
            Look::TabActive
        } else {
            Look::Text
        };

        icon_button(cx, id, Glyph::Icon(icon), label, None, look)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.click_category_tab(category, cx);
            }))
            .role(Role::Tab)
            .aria_selected(selected)
            .into_any_element()
    }

    /// `Rail` 形态的分类页签：单行排列，选中块在页签之间滑动。
    fn render_tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let texts = texts::texts(cx);
        let mut buttons = Vec::with_capacity(KAOMOJI_CATEGORIES.len());
        let mut selected = 0;
        for (position, definition) in KAOMOJI_CATEGORIES.iter().enumerate() {
            if definition.id == self.category {
                selected = position;
            }
            let id = SharedString::from(format!("kaomoji-tab-{position}"));
            buttons.push(self.category_button(
                id,
                definition.icon,
                definition.id,
                texts.category(definition.id),
                cx,
            ));
        }

        div()
            .flex()
            .flex_none()
            .flex_row()
            .items_center()
            .px(theme::panel::PADDING_X)
            .pt(space(2.))
            .child(tab_strip(
                "kaomoji-tab-strip",
                buttons,
                Some(selected),
                theme::panel::TAB_GAP,
                kwikpaste_ui::motion::indicator_duration(self.smooth_scroll != SmoothScroll::Off),
                cx,
            ))
            .into_any_element()
    }

    fn footer_status(&self, texts: &KaomojiTexts, matched: usize) -> SharedString {
        if let Some(hover) = &self.hovered {
            return texts::with_values(
                &texts.footer_item,
                &[
                    ("category", hover.category.as_ref()),
                    ("name", hover.name.as_ref()),
                ],
            );
        }
        if !self.query.trim().is_empty() {
            return texts::with_count(&texts.footer_search_results, matched);
        }
        texts::with_count(&texts.footer_total, data().items.len())
    }

    /// 底栏：左侧状态文案，右侧设置按钮（与剪贴板页脚同一套布局）。
    fn render_footer(&self, matched: usize, cx: &mut Context<Self>) -> AnyElement {
        let tokens = theme::semantic(cx);
        let footer_texts = texts::texts(cx);
        let status = self.footer_status(&footer_texts, matched);

        panel_footer()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .kp_text(TextSize::Xs)
                    .text_color(tokens.text.muted)
                    .child(div().truncate().child(status)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space(1.))
                    .child(
                        icon_button(
                            cx,
                            "kaomoji-footer-settings",
                            Glyph::Icon(IconName::SettingLine),
                            footer_texts.footer_settings,
                            None,
                            Look::Text,
                        )
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(KaomojiEvent::OpenSettings);
                        })),
                    ),
            )
            .into_any_element()
    }

    fn render_section(
        &self,
        index: usize,
        section: &SectionData,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = theme::semantic(cx);
        let padding_x = px_rems(self.content_padding_x);
        let mut container = div().flex().flex_col().w_full();

        if let Some(label) = section.label.clone() {
            let category = section.category;
            let folded = section.folded;
            let color = if folded {
                tokens.text.muted
            } else {
                tokens.text.secondary
            };
            container = container.child(
                div()
                    .id(("kaomoji-section", index))
                    .cursor_pointer()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(space(2.))
                    .h(px_rems(36.))
                    .px(padding_x)
                    .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
                        if let Some(category) = category {
                            view.toggle_folded(category, cx);
                        }
                    }))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(TextSize::Sm.font_size())
                            .color(color)
                            .when(folded, |icon| {
                                icon.rotate(Radians(-std::f32::consts::FRAC_PI_2))
                            }),
                    )
                    .child(
                        div()
                            .kp_text(TextSize::Sm)
                            .text_color(color)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(label),
                    ),
            );
        }

        if !section.folded {
            let chips: Vec<AnyElement> = section
                .cells
                .iter()
                .enumerate()
                .map(|(column, cell)| {
                    chip_element(self, cell.clone(), index * SECTION_STRIDE + column, cx)
                })
                .collect();
            container = container.child(
                div()
                    .flex()
                    .flex_wrap()
                    .w_full()
                    .gap(space(1.5))
                    .px(padding_x)
                    .pt(space(1.))
                    .when(section.label.is_none(), |grid| grid.pt(space(4.)))
                    .pb(space(3.))
                    .children(chips),
            );
        }

        container.into_any_element()
    }
}

/// 点击在当前设置下的动作（与剪贴板条目的 [`AutoPaste`] 共用同一份语义）。
fn click_action(auto_paste: AutoPaste, click_count: usize) -> Option<ClickAction> {
    let double = click_count >= 2;
    match auto_paste {
        AutoPaste::Disabled => None,
        AutoPaste::SingleClickPaste => Some(ClickAction::Paste),
        AutoPaste::SingleClickCopy => Some(ClickAction::Copy),
        AutoPaste::DoubleClickPaste | AutoPaste::DoubleClickView if double => {
            Some(ClickAction::Paste)
        }
        AutoPaste::DoubleClickCopy if double => Some(ClickAction::Copy),
        AutoPaste::DoubleClickPaste | AutoPaste::DoubleClickView | AutoPaste::DoubleClickCopy => {
            None
        }
    }
}

/// 搜索匹配：查询词为小写；匹配文本、名称、关键词、分类名与拼音。
fn matches_query(item: &KaomojiItem, lowered_query: &str) -> bool {
    item.search_text.contains(lowered_query)
}

/// 条目的文本与展示名；内置数据下标越界时返回 `None`。
fn cell_text_and_name(cell: &Cell) -> Option<(SharedString, SharedString)> {
    match cell {
        Cell::Builtin(index) => data()
            .items
            .get(*index)
            .map(|item| (item.text.clone(), item.name.clone())),
        Cell::Recent(item) | Cell::Favorite(item) => Some((item.text.clone(), item.name.clone())),
    }
}

fn cell_category(cell: &Cell) -> Option<KaomojiCategoryId> {
    match cell {
        Cell::Builtin(index) => data().items.get(*index).map(|item| item.category),
        Cell::Recent(_) => Some(KaomojiCategoryId::Recent),
        Cell::Favorite(_) => Some(KaomojiCategoryId::Favorite),
    }
}

fn menu_entity_is_favorite(entity: &gpui::WeakEntity<KaomojiView>, cx: &App, text: &str) -> bool {
    entity
        .upgrade()
        .is_some_and(|entity| entity.read(cx).favorites.iter().any(|item| item == text))
}

/// 一个颜文字条目：指针停在上面时铺底，点击按宿主设置粘贴或复制。
fn chip_element(
    _view: &KaomojiView,
    cell: Cell,
    cell_id: usize,
    cx: &mut Context<KaomojiView>,
) -> AnyElement {
    let Some((text, name)) = cell_text_and_name(&cell) else {
        return div().into_any_element();
    };
    let tokens = theme::semantic(cx);
    let category = cell_category(&cell)
        .map(|category| texts::texts(cx).category(category))
        .unwrap_or_default();
    let picked = text.clone();
    let paste_text = text.clone();
    let copy_text = text.clone();
    let favorite_text = text.clone();
    let hover_key = text.clone();
    let hover_name = name.clone();
    let hover_category = category;

    let element = div()
        .id(("kaomoji-chip", cell_id))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px_rems(CHIP_HEIGHT))
        .px(space(2.5))
        .rounded(radius::SM)
        .border_1()
        .border_color(tokens.border.subtle)
        .bg(tokens.fill.subtle)
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(tokens.item.hover)
                .border_color(tokens.border.default)
        })
        .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
            let Some(action) = view.click_action(event.click_count()) else {
                return;
            };
            match action {
                ClickAction::Paste => view.pick(picked.clone(), cx),
                ClickAction::Copy => view.copy(picked.clone(), cx),
            }
        }))
        .kp_tooltip_with_hover(
            name,
            cx.listener(move |view, hovered: &bool, _, cx| {
                view.hover_chip(
                    &hover_key,
                    hover_name.clone(),
                    hover_category.clone(),
                    *hovered,
                    cx,
                );
            }),
        )
        .child(text);

    let entity = cx.entity().downgrade();
    let menu_texts = texts::texts(cx);
    let (menu_paste, menu_copy, menu_add, menu_remove) = (
        menu_texts.menu_paste,
        menu_texts.menu_copy,
        menu_texts.menu_add_favorite,
        menu_texts.menu_remove_favorite,
    );

    context_menu(element, move |_, cx| {
        let is_favorite = menu_entity_is_favorite(&entity, cx, &favorite_text);
        let paste_entity = entity.clone();
        let copy_entity = entity.clone();
        let favorite_entity = entity.clone();
        let paste_text = paste_text.clone();
        let copy_text = copy_text.clone();
        let favorite_text = favorite_text.clone();

        vec![
            MenuItem::new(menu_paste.clone(), move |_, cx| {
                paste_entity
                    .update(cx, |view, cx| view.pick(paste_text.clone(), cx))
                    .ok();
            })
            .into(),
            MenuItem::new(menu_copy.clone(), move |_, cx| {
                copy_entity
                    .update(cx, |view, cx| view.copy(copy_text.clone(), cx))
                    .ok();
            })
            .into(),
            MenuEntry::Separator,
            MenuItem::new(
                if is_favorite {
                    menu_remove.clone()
                } else {
                    menu_add.clone()
                },
                move |_, cx| {
                    favorite_entity
                        .update(cx, |view, cx| view.toggle_favorite(&favorite_text, cx))
                        .ok();
                },
            )
            .into(),
        ]
    })
    .into_any_element()
}

impl Render for KaomojiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 平滑滚动先于布局推进（request_animation_frame 驱动每帧重渲染）。
        self.run_motion(window, cx);
        let tokens = theme::semantic(cx);
        let sections = self.build_sections(cx);
        let matched: usize = sections.iter().map(|section| section.cells.len()).sum();

        // `bounds_for_item` 返回的是上一帧布局；搜索态退出或展开折叠分类会改变本帧行高，
        // 故先渲染一帧让新布局提交，下一帧再取真实 bounds 启动补间。
        if self.pending.is_some() && self.pending_frames > 0 {
            self.pending_frames -= 1;
            window.request_animation_frame();
        } else if let Some(category) = self.pending.take()
            && let Some(index) = sections
                .iter()
                .position(|section| section.category == Some(category))
        {
            let target = self.scroll.bounds_for_item(index).map(|bounds| {
                let max = self.scroll.max_offset().y.as_f32();
                (bounds.top() - self.scroll.bounds().top())
                    .as_f32()
                    .clamp(0., max)
            });
            if let Some(target) = target
                && self.smooth_scroll != SmoothScroll::Off
                && !cx.reduce_motion()
            {
                let current = -self.scroll.offset().y.as_f32();
                let viewport = self.scroll.bounds().size.height.as_f32();
                self.scroll_to = ScrollGlide::start(
                    current,
                    target,
                    motion::scroll_glide_duration((target - current).abs(), viewport),
                );
                window.request_animation_frame();
            } else {
                self.scroll_to.cancel();
                self.scroll.scroll_to_top_of_item(index);
            }
        }
        if self.scroll_top_pending {
            self.scroll_top_pending = false;
            self.scroll_to.cancel();
            self.scroll.scroll_to_item(0);
        }

        let body: AnyElement = if sections.is_empty() {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .kp_text(TextSize::Sm)
                        .text_color(tokens.text.muted)
                        .child(texts::texts(cx).empty),
                )
                .into_any_element()
        } else {
            let children: Vec<AnyElement> = sections
                .iter()
                .enumerate()
                .map(|(index, section)| self.render_section(index, section, cx))
                .collect();
            let entity = cx.entity().downgrade();
            let intercept = wheel_tau(self.smooth_scroll).is_some() && !cx.reduce_motion();
            // 滚轮拦截层：capture 阶段先于滚动区接管鼠标滚轮的行增量（触控板像素增量放行），
            // 由 run_motion 分帧滚完；关闭平滑滚动或系统减少动画时不注册，走原生滚动。
            let wheel = canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    if !intercept {
                        return;
                    }
                    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture
                            || !bounds.contains(&event.position)
                            || has_dialog(window, cx)
                            || menu_open(window)
                        {
                            return;
                        }
                        let ScrollDelta::Lines(lines) = event.delta else {
                            return;
                        };
                        if let Some(view) = entity.upgrade() {
                            view.update(cx, |view, cx| view.on_wheel_lines(lines.y, window, cx));
                            cx.stop_propagation();
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full();
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h_0()
                .child(
                    ScrollArea::new("kaomoji-scroll-area", &self.scroll)
                        .direct_children()
                        .flex()
                        .flex_col()
                        .size_full()
                        .children(children),
                )
                .child(wheel)
                .into_any_element()
        };

        let main = div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex_col()
            .child(body);
        let footer = self.render_footer(matched, cx);

        match self.layout {
            KaomojiLayout::Panel => div()
                .flex()
                .flex_1()
                .min_h_0()
                .flex_col()
                .child(main)
                .child(footer)
                .into_any_element(),
            KaomojiLayout::Rail => div()
                .flex()
                .flex_1()
                .min_h_0()
                .flex_col()
                .child(self.render_tabs(cx))
                .child(main)
                .child(footer)
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ClickAction, RuntimeCell, click_action, matches_query};
    use crate::data::{KaomojiCategoryId, data};
    use kwikpaste_core::settings::AutoPaste;

    #[test]
    fn search_matches_text_name_keywords_and_pinyin() {
        let data = data();
        let Some(happy) = data.items.iter().find(|item| item.text == "(＾▽＾)") else {
            panic!("数据里应包含开心笑条目 (＾▽＾)");
        };
        assert!(matches_query(happy, "开心"));
        assert!(matches_query(happy, "kaixin"));
        assert!(matches_query(happy, "kai xin"));
        assert!(matches_query(happy, "kx"));
        assert!(matches_query(happy, "happy"));
        assert!(matches_query(happy, "(＾▽＾)"));
        assert!(!matches_query(happy, "不存在的词"));
        // 分类名也可搜到：搜「卖萌」命中可爱分类的全部条目。
        let cute = data
            .items
            .iter()
            .filter(|item| item.category == KaomojiCategoryId::Cute)
            .filter(|item| matches_query(item, "卖萌"))
            .count();
        assert_eq!(
            cute,
            data.items
                .iter()
                .filter(|item| item.category == KaomojiCategoryId::Cute)
                .count()
        );
    }

    #[test]
    fn runtime_cell_resolves_known_and_unknown_texts() {
        let Some(known) = data().items.first() else {
            panic!("颜文字数据不应为空");
        };
        let cell = RuntimeCell::resolve(&known.text);
        assert_eq!(cell.text, known.text);
        assert_eq!(cell.name, known.name);

        let unknown = RuntimeCell::resolve("(custom)");
        assert_eq!(unknown.text, "(custom)");
        assert_eq!(unknown.name, "(custom)");
    }

    #[test]
    fn click_action_follows_auto_paste_setting() {
        assert_eq!(
            click_action(AutoPaste::SingleClickPaste, 1),
            Some(ClickAction::Paste)
        );
        assert_eq!(
            click_action(AutoPaste::SingleClickCopy, 1),
            Some(ClickAction::Copy)
        );
        assert_eq!(click_action(AutoPaste::DoubleClickPaste, 1), None);
        assert_eq!(
            click_action(AutoPaste::DoubleClickPaste, 2),
            Some(ClickAction::Paste)
        );
        assert_eq!(
            click_action(AutoPaste::DoubleClickCopy, 2),
            Some(ClickAction::Copy)
        );
        assert_eq!(
            click_action(AutoPaste::DoubleClickView, 2),
            Some(ClickAction::Paste)
        );
        assert_eq!(click_action(AutoPaste::Disabled, 1), None);
    }
}
