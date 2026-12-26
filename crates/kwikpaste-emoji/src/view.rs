//! 表情选择器视图：所有分类区块连成一个整体滚动列表，页签只做锚点定位。
//!
//! 点击格子只发 [`EmojiEvent::PasteEmoji`]，写剪贴板与模拟粘贴由宿主（主面板）完成；
//! 最近使用在本视图内落盘。

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use gpui::{
    AnyElement, App, Canvas, ClickEvent, Context, DispatchPhase, EventEmitter,
    InteractiveElement as _, IntoElement, ListOffset, ListState, ParentElement as _, Radians,
    Render, Role, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, list, prelude::FluentBuilder as _, px,
};
use kwikpaste_core::settings::{AutoPaste, EmojiCellStroke, SmoothScroll};
use kwikpaste_ui::{
    Glyph, Icon, IconButtonLook as Look, IconName, KpStyled as _, ListScrollbar, MenuEntry,
    MenuItem, TooltipExt as _, context_menu, has_dialog, icon_button, menu_open,
    motion::{self, ScrollGlide},
    panel_footer, tab_strip,
    theme::{self, TextSize, px_rems, radius, space},
};

use crate::{
    data::{EMOJI_CATEGORIES, EmojiCategoryId, data},
    favorites, folded, recent,
    texts::{self, EmojiTexts},
};

/// 网格格子边长（设计 px）。
const CELL: f32 = 36.;
/// 格子间距（设计 px）。
const CELL_GAP: f32 = 4.;
/// 网格行高（设计 px）；分类标题行也用同一高度，列表总高才恒定：滚动条滑块按
/// 「已测量行 + 未测量行的统一高度提示」求内容总高，行高不一致会让滑块在滚动中反复变长变短。
const ROW: f32 = 40.;
/// 平滑滚动的基准时间常数（秒）：与剪贴板列表同一套动画参数。
const TAU_S: f32 = 0.030;
/// 滚轮一行的距离（设计 px）：与 Chromium 在 Windows 上相同（100/3 px）。
const WHEEL_LINE: f32 = 100. / 3.;
/// 一列占用的步长。
const CELL_STEP: f32 = CELL + CELL_GAP;
/// 网格左右内边距默认值：与面板内容列一致（12），宿主按剪贴板列表风格同步。
const DEFAULT_CONTENT_PADDING: f32 = 12.;

/// 平滑滚动的每帧状态：滚轮目标增量的剩余量与上帧时间（与剪贴板列表同款）。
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

/// 本帧推进剩余增量的比例，并在剩最后不足 1px 时直接到位。
fn eased_step(remaining: f32, fraction: f32) -> f32 {
    let step = remaining * fraction;
    if step.abs() < 1. {
        remaining.signum() * remaining.abs().min(1.)
    } else {
        step
    }
}

/// 表情视图发给宿主的事件。
#[derive(Clone, Debug)]
pub enum EmojiEvent {
    /// 用户选择了一个 emoji：宿主写剪贴板并模拟粘贴。
    PasteEmoji(SharedString),
    /// 用户请求仅复制一个 emoji（右键菜单）：宿主写剪贴板但不注入粘贴键。
    CopyEmoji(SharedString),
    /// 底栏设置按钮：宿主打开偏好设置窗口。
    OpenSettings,
    /// 滚动使视口顶部进入新分类：宿主据此同步分组栏页签高亮。
    CategoryChanged(EmojiCategoryId),
}

/// 视图需要的持久化文件路径：宿主按应用数据目录传入，crate 不感知目录布局。
#[derive(Clone, Debug)]
pub struct EmojiPaths {
    /// 最近使用列表。
    pub recent: PathBuf,
    /// 常用表情列表。
    pub favorites: PathBuf,
    /// 分类区块的折叠状态（被收起的分类）。
    pub folded: PathBuf,
}

/// 网格里的一个格子：内置项存数据下标，最近与常用项存运行时数据。
#[derive(Clone, Debug, Eq, PartialEq)]
enum Cell {
    Builtin(usize),
    Recent(RuntimeCell),
    Favorite(RuntimeCell),
}

/// 最近使用 / 常用格子：构建 `rows` 时一次性把字形和展示名解析好，
/// 渲染热路径只克隆 `SharedString`，不再二分查找名称或复制 `String`。
#[derive(Clone, Debug, Eq, PartialEq)]
struct RuntimeCell {
    glyph: SharedString,
    name: SharedString,
}

impl RuntimeCell {
    /// 按字形解析展示名：静态名称表查得到就用中文名，查不到退回字形本身。
    fn resolve(glyph: &str) -> Self {
        let glyph_text = SharedString::from(glyph);
        let name = data().name_of(glyph).unwrap_or_else(|| glyph_text.clone());
        Self {
            glyph: glyph_text,
            name,
        }
    }
}

impl From<&str> for RuntimeCell {
    fn from(glyph: &str) -> Self {
        Self::resolve(glyph)
    }
}

impl From<String> for RuntimeCell {
    fn from(glyph: String) -> Self {
        Self::resolve(&glyph)
    }
}

/// 一次点击要执行的动作。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ClickAction {
    Paste,
    Copy,
}

/// 整体滚动列表的一行：分类标题或一排格子。
enum Row {
    /// 分类标题，同时是页签的滚动锚点；`folded` 标记该区块被收起（下面没有格子行）。
    Header {
        label: SharedString,
        category: EmojiCategoryId,
        folded: bool,
    },
    /// 一排格子；`section` 是该排所属的分类（搜索结果没有分类，为 `None`）。
    Grid {
        section: Option<EmojiCategoryId>,
        cells: Vec<Cell>,
    },
}

/// 底栏计数：`index` 是 1 起的序号，`count` 是同一口径下的总数；
/// 最近使用 / 常用不计入总数，`section` 带上自身分类以便换成区块内计数。
struct Position {
    index: usize,
    count: usize,
    section: Option<EmojiCategoryId>,
}

/// 页面形态：`Panel` 占满列表区（分类页签由宿主分组栏渲染）；`Rail` 嵌在双栏右栏（横排页签在顶部）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmojiLayout {
    /// 占满列表区，无自带分类栏。
    Panel,
    /// 双栏右栏：分类页签横排在顶部。
    Rail,
}

pub struct EmojiView {
    paths: EmojiPaths,
    layout: EmojiLayout,
    /// 当前锚点页签（点击或宿主切换时更新）。
    category: EmojiCategoryId,
    /// 滚动跟随的高亮分类：视口顶部区块变化时发 [`EmojiEvent::CategoryChanged`]。
    followed: Option<EmojiCategoryId>,
    /// 搜索词来自宿主的搜索框（表情页面不渲染自己的输入框），匹配时再小写化。
    query: SharedString,
    recent: Vec<String>,
    favorites: Vec<String>,
    /// 被收起（折叠）的分类：整体列表里这些区块只留标题行。
    folded: HashSet<EmojiCategoryId>,
    /// 平滑滚动：滚轮拦截与每帧衰减由 [`Self::run_motion`] 驱动，档位跟宿主设置。
    smooth_scroll: SmoothScroll,
    /// 点击格子的动作：与剪贴板条目的「单击 / 双击粘贴或复制」是同一份设置。
    auto_paste: AutoPaste,
    /// 格子描边的展示效果（关闭 / 四种描边方案）。
    cell_stroke: EmojiCellStroke,
    motion: Motion,
    /// 整体列表的滚动状态（可变行高：标题行 + 网格行）。
    state: ListState,
    /// 网格列数：首帧按窗口宽估算，随后由 canvas 实测容器宽修正。
    columns: usize,
    /// 指针下的格子（行号、列号）：底栏据此显示「第 N / 总数 项 · 名称」。行集合重建后失效。
    hovered: Option<(usize, usize)>,
    /// 网格左右内边距（设计 px）：与剪贴板列表的内容列对齐（卡片与无间风格都是 12）。
    content_padding_x: f32,
    /// 上次渲染构建的行（渲染行回调按行号取）。
    rows: Vec<Row>,
    /// 行缓存失效：数据（搜索词/分类/最近/常用/列数/内边距）变化后重建，避免每帧全量重排。
    rows_dirty: bool,
    /// 重建后是否保持滚动位置：按「当前视口顶部所在分类区块 + 区块内行」实体锚定，
    /// 无论上方/下方增删行、折叠展开，视口看到的行内容都停在原屏幕位置；
    /// 数据集语义变化（搜索/切分类）才回顶。
    rows_preserve_scroll: bool,
    /// 下次渲染后要定位到的区块（页签锚点）。
    pending: Option<EmojiCategoryId>,
    /// 分类定位的滚动补间：按帧滑向目标标题行，用户滚动时立即让位。
    scroll_to: ScrollGlide,
    /// 预烘焙 PNG 图集：格子只画图片，不再走系统字体字形。
    pub(crate) png: crate::png_cache::PngCache,
    /// 最近一次折叠状态落盘的耗时（微秒，自测诊断用）。
    last_fold_save_us: f64,
}

impl EventEmitter<EmojiEvent> for EmojiView {}

/// 跑分读到的单帧列表几何。
#[derive(Clone, Copy, Debug, Default)]
pub struct BenchGeom {
    pub top_ix: usize,
    pub top_offset: f32,
    pub content_height: f32,
    pub top_row_y: f32,
}

impl EmojiView {
    /// 自测：按像素滚动（走 `ListState::scroll_by`，与原生滚动同一路径）。
    #[doc(hidden)]
    pub fn bench_scroll_by(&self, distance: f32) {
        self.state.scroll_by(px(distance));
    }

    /// 自测：页签定位的目标行下标（锚点）。
    #[doc(hidden)]
    pub fn bench_anchor(&self, category: EmojiCategoryId) -> usize {
        section_anchor(&self.rows, category)
    }

    /// 自测：当前帧的列表几何。
    #[doc(hidden)]
    pub fn bench_geom(&self) -> BenchGeom {
        let top = self.state.logical_scroll_top();
        let viewport = self.state.viewport_bounds();
        let top_row_y = self
            .state
            .bounds_for_item(top.item_ix)
            .map(|bounds| (bounds.top() - viewport.top()).as_f32())
            .unwrap_or(0.);
        BenchGeom {
            top_ix: top.item_ix,
            top_offset: top.offset_in_item.as_f32(),
            content_height: (self.state.max_offset_for_scrollbar().y + viewport.size.height)
                .as_f32(),
            top_row_y,
        }
    }

    /// 自测：PNG 路径的诊断数据（已解码、失败、排队、可见登记、命中、占位）。
    #[doc(hidden)]
    pub fn png_stats(&self) -> (usize, usize, usize, usize, u64, u64) {
        self.png.stats()
    }

    /// 自测：历代视口从出现到图片全显的计时记录。
    #[doc(hidden)]
    pub fn png_fills(&self) -> &[crate::png_cache::ViewportFill] {
        self.png.fills()
    }

    /// 自测：滚动全程拿不到图的格子总数（诊断）。
    #[doc(hidden)]
    pub fn png_placeholders(&self) -> u64 {
        self.png.placeholders()
    }

    /// 自测：当前视口中还没有图的格子数（收敛覆盖门禁的数据源）。
    #[doc(hidden)]
    pub fn png_viewport_uncovered(&self) -> usize {
        self.png.viewport_uncovered()
    }

    /// 首屏预热：用 list 的权威测量结果决定「解哪些图」。
    ///
    /// 预热必须早于 `sync`（`wanted` 由 list 渲染填充，晚一帧），而"首屏要哪些图"
    /// 只能由布局给出。paint 阶段 `ListState` 已完成 prepaint：这一帧真正渲染的行，
    /// 恰好是"已被测量"的行（`item_is_above/below_viewport` 都返回 `Some`），它们的
    /// 格子就是本帧 `wanted` 的全部内容。据此预热即"解的就是要渲染的"，不再按行数
    /// 估算，也不在预热后再 evict。
    fn prewarm_first_screen(&mut self, cx: &mut Context<Self>) {
        if self.png.is_prewarmed() || self.rows.is_empty() {
            return;
        }

        let mut glyphs: Vec<SharedString> = Vec::new();
        for (ix, row) in self.rows.iter().enumerate() {
            // 未测量的行落在视口 + overdraw 之外，这一帧不会渲染，不解。
            if self.state.item_is_above_viewport(ix).is_none()
                || self.state.item_is_below_viewport(ix).is_none()
            {
                continue;
            }
            let Row::Grid { cells, .. } = row else {
                continue;
            };
            for cell in cells {
                if let Some((glyph, _)) = cell_glyph_and_name(cell) {
                    glyphs.push(glyph);
                }
            }
        }

        self.png.prewarm(&glyphs, cx);
    }

    /// 自测：首帧布局求证——paint 阶段权威 bounds 是否已就绪，本帧真正渲染（已测量）
    /// 的行数、与视口相交的行数，以及各自覆盖的去重格子数。只采一次。
    #[doc(hidden)]
    fn capture_layout_probe(&mut self) {
        use crate::png_cache::{LayoutProbe, PngCache};

        if self.png.probe().sampled {
            return;
        }

        let viewport = self.state.viewport_bounds();
        let mut measured_rows = 0usize;
        let mut unmeasured_rows = 0usize;
        let mut visible_rows = 0usize;
        let mut visible_keys: HashSet<String> = HashSet::new();
        let mut measured_keys: HashSet<String> = HashSet::new();

        for (ix, row) in self.rows.iter().enumerate() {
            let (Some(above), Some(below)) = (
                self.state.item_is_above_viewport(ix),
                self.state.item_is_below_viewport(ix),
            ) else {
                unmeasured_rows += 1;
                continue;
            };
            measured_rows += 1;
            let Row::Grid { cells, .. } = row else {
                continue;
            };
            let visible = !above && !below;
            if visible {
                visible_rows += 1;
            }
            for cell in cells {
                let Some((glyph, _)) = cell_glyph_and_name(cell) else {
                    continue;
                };
                let key = PngCache::key_of(glyph.as_ref());
                if visible {
                    visible_keys.insert(key.clone());
                }
                measured_keys.insert(key);
            }
        }

        self.png.set_probe(LayoutProbe {
            viewport_h: viewport.size.height.as_f32(),
            viewport_w: viewport.size.width.as_f32(),
            measured_rows,
            unmeasured_rows,
            visible_rows,
            visible_keys: visible_keys.len(),
            measured_keys: measured_keys.len(),
            sampled: true,
        });
    }

    /// 自测：首帧布局求证快照（供跑分导出）。
    #[doc(hidden)]
    pub fn png_probe(&self) -> crate::png_cache::LayoutProbe {
        *self.png.probe()
    }

    /// 自测：首屏预热集合与首代视口的差集（多解 / 漏解）。
    #[doc(hidden)]
    pub fn png_prewarm_diff(&self) -> crate::png_cache::PrewarmDiff {
        self.png.prewarm_diff()
    }

    /// 面板隐藏时整批归还表情图片与图集占用。
    ///
    /// 滚动期间不做释放：`drop_image` 改图集会撞上当前帧的精灵引用。
    pub fn release_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.png.clear(window, cx);
    }

    /// 自测：总行数与计入底栏总数的格子数。
    #[doc(hidden)]
    pub fn bench_counts(&self) -> (usize, usize) {
        (self.rows.len(), cell_total(&self.rows))
    }

    /// 自测：清空折叠状态（跑分前确保所有分类处于展开态）。
    #[doc(hidden)]
    pub fn bench_reset_folded(&mut self, cx: &mut Context<Self>) {
        if self.folded.is_empty() {
            return;
        }
        self.folded.clear();
        folded::save(&self.paths.folded, &self.folded);
        self.rows_dirty = true;
        self.rows_preserve_scroll = false;
        cx.notify();
    }

    /// 自测：只定位到分类标题（等价点页签的 scroll_to 部分，不重建行、不改搜索词）。
    #[doc(hidden)]
    pub fn bench_scroll_to_category(&mut self, category: EmojiCategoryId, cx: &mut Context<Self>) {
        self.scroll_to.cancel();
        self.state.scroll_to(ListOffset {
            item_ix: section_anchor(&self.rows, category),
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// 自测：走 Rail 页签的点击入口定位到分类。
    #[doc(hidden)]
    pub fn bench_click_category_tab(&mut self, category: EmojiCategoryId, cx: &mut Context<Self>) {
        self.click_category_tab(category, cx);
    }

    /// 自测：切换一个分类区块的折叠态（与点击标题行同一路径）。
    #[doc(hidden)]
    pub fn bench_toggle_folded(&mut self, category: EmojiCategoryId, cx: &mut Context<Self>) {
        self.toggle_folded(category, cx);
    }

    /// 自测：分类区块当前的折叠态；区块为空（没有标题行）时返回 `None`。
    #[doc(hidden)]
    pub fn bench_section_folded(&self, category: EmojiCategoryId) -> Option<bool> {
        self.rows.iter().find_map(|row| match row {
            Row::Header {
                category: row_category,
                folded,
                ..
            } if *row_category == category => Some(*folded),
            _ => None,
        })
    }

    /// 自测：上一渲染帧画成占位的格子数。
    #[doc(hidden)]
    pub fn bench_frame_placeholders(&self) -> u64 {
        self.png.frame_placeholders()
    }

    /// 自测：当前内存里留存的图片 key。
    #[doc(hidden)]
    pub fn bench_retained_keys(&self) -> Vec<String> {
        self.png.retained_keys()
    }

    /// 自测：当前视口登记的图片 key。
    #[doc(hidden)]
    pub fn bench_visible_keys(&self) -> Vec<String> {
        self.png.visible_keys()
    }

    /// 自测：最近一次折叠状态落盘耗时（微秒）。
    #[doc(hidden)]
    pub fn bench_last_save_us(&self) -> f64 {
        self.last_fold_save_us
    }

    /// 自测：一步跳到列表最底部（等价 End 键/拖滚动条到底）。
    #[doc(hidden)]
    pub fn bench_scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        let last = self.rows.len().saturating_sub(1);
        self.state.scroll_to(ListOffset {
            item_ix: last,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// 自测：一步回到列表顶部。
    #[doc(hidden)]
    pub fn bench_scroll_to_top(&mut self, cx: &mut Context<Self>) {
        self.state.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        cx.notify();
    }

    /// 视口顶部当前所在的分类：从顶部行向上找最近的标题行（页签高亮跟随滚动的依据）。
    fn visible_category(&self) -> Option<EmojiCategoryId> {
        let reached = self
            .state
            .logical_scroll_top()
            .item_ix
            .min(self.rows.len().saturating_sub(1));
        self.rows
            .iter()
            .take(reached + 1)
            .rev()
            .find_map(|row| match row {
                Row::Header { category, .. } => Some(*category),
                Row::Grid { .. } => None,
            })
    }

    /// 初始展示「最近使用」（空集时由空态文案接管）。
    pub fn new(paths: EmojiPaths, window: &mut Window, _cx: &mut Context<Self>) -> Self {
        let recent = recent::load(&paths.recent);
        let favorites = favorites::load(&paths.favorites);
        let folded = folded::load(&paths.folded);
        Self {
            paths,
            layout: EmojiLayout::Panel,
            category: EmojiCategoryId::Recent,
            followed: None,
            query: SharedString::from(""),
            recent,
            favorites,
            folded,
            smooth_scroll: SmoothScroll::Standard,
            auto_paste: AutoPaste::default(),
            cell_stroke: EmojiCellStroke::default(),
            motion: Motion::default(),
            // overdraw 与剪贴板列表一致（200）：过大时每帧多渲染一屏的格子，滚动明显变沉。
            state: ListState::new(0, gpui::ListAlignment::Top, px(200.)),
            columns: Self::estimate_columns(window),
            hovered: None,
            content_padding_x: DEFAULT_CONTENT_PADDING,
            rows: Vec::new(),
            rows_dirty: true,
            rows_preserve_scroll: false,
            pending: None,
            scroll_to: ScrollGlide::default(),
            png: crate::png_cache::PngCache::embedded(),
            last_fold_save_us: 0.,
        }
    }

    /// 实测容器宽后更新列数（canvas 布局回调里调用）；宽度折算见 [`Self::render_width_probe`]。
    /// 列数是整数：列数不变就完全不动，杜绝浮点测量抖动。
    fn set_measured(&mut self, width: f32, cx: &mut Context<Self>) {
        let available = (width - 2. * self.content_padding_x).max(0.);
        let columns = Self::columns_for(available);
        if self.columns != columns {
            self.columns = columns;
            self.rows_dirty = true;
            self.rows_preserve_scroll = true;
            cx.notify();
        }
    }

    /// 网格左右内边距与剪贴板列表的内容列对齐（卡片 12 / 无间 12），保持两个页面的视觉边距一致。
    pub fn set_content_padding_x(&mut self, padding: f32, cx: &mut Context<Self>) {
        let padding = padding.max(0.);
        if self.content_padding_x != padding {
            self.content_padding_x = padding;
            self.rows_dirty = true;
            self.rows_preserve_scroll = true;
            cx.notify();
        }
    }

    /// 主搜索框的关键词（宿主防抖后转发）；表情模式下只作用于表情筛选。
    pub fn set_query(&mut self, keyword: &str, cx: &mut Context<Self>) {
        self.query = SharedString::from(keyword.to_string());
        self.pending = None;
        self.scroll_to.cancel();
        self.rows_dirty = true;
        self.rows_preserve_scroll = false;
        cx.notify();
    }

    /// 指针进入一个格子：它成为「当前格」。
    ///
    /// 离开时不清除，与剪贴板列表的当前项一致：指针扫过整屏时底栏不会来回跳。
    fn hover_cell(&mut self, index: (usize, usize), hovered: bool, cx: &mut Context<Self>) {
        if !hovered || self.hovered == Some(index) {
            return;
        }
        self.hovered = Some(index);
        cx.notify();
    }

    /// 切换页面形态（宿主在面板布局或页面切换时调用）。
    pub fn set_layout(&mut self, layout: EmojiLayout, cx: &mut Context<Self>) {
        if self.layout != layout {
            self.layout = layout;
            cx.notify();
        }
    }

    /// 选中内置分类（宿主分组栏页签切换时调用）：清空搜索并定位到对应区块。
    ///
    /// 页签点击的语义是「去看内容」：被收起的分类先展开，再定位到它的标题行。
    pub fn select_category(&mut self, id: EmojiCategoryId, cx: &mut Context<Self>) {
        self.category = id;
        if self.folded.remove(&id) {
            folded::save(&self.paths.folded, &self.folded);
        }
        self.query = SharedString::from("");
        self.pending = Some(self.category);
        self.scroll_to.cancel();
        self.rows_dirty = true;
        // 行重建前后保留当前视口内容，定位动画才能从用户正在看的位置起步。
        self.rows_preserve_scroll = true;
        cx.notify();
    }

    /// 分组栏页签的选中态。
    pub fn selected_category(&self) -> EmojiCategoryId {
        self.category
    }

    /// 跟随宿主设置的平滑滚动档位（剪贴板窗口设置）。
    pub fn set_smooth_scroll(&mut self, speed: SmoothScroll, cx: &mut Context<Self>) {
        if self.smooth_scroll != speed {
            self.smooth_scroll = speed;
            if speed == SmoothScroll::Off {
                self.scroll_to.cancel();
            }
            cx.notify();
        }
    }

    /// 跟随剪贴板条目的点击动作设置（单击 / 双击粘贴或复制）。
    pub fn set_auto_paste(&mut self, auto_paste: AutoPaste, cx: &mut Context<Self>) {
        if self.auto_paste != auto_paste {
            self.auto_paste = auto_paste;
            cx.notify();
        }
    }

    /// 跟随表情格子描边的展示效果设置。
    pub fn set_cell_stroke(&mut self, stroke: EmojiCellStroke, cx: &mut Context<Self>) {
        if self.cell_stroke != stroke {
            self.cell_stroke = stroke;
            cx.notify();
        }
    }

    /// 每帧推进平滑滚动：滚轮目标增量按指数衰减逼近，分类定位按补间滑向目标标题行。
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
            self.state.scroll_by(px(step));
            self.motion.wheel -= step;
            window.request_animation_frame();
        } else {
            self.motion.wheel = 0.;
        }

        let was_active = self.scroll_to.active();
        let actual = -self.state.scroll_px_offset_for_scrollbar().y.as_f32();
        if let Some(step) = self.scroll_to.step(now, actual) {
            self.state.scroll_by(px(step));
            window.request_animation_frame();
        } else if was_active {
            // 补间结束后重新跟随视口顶部，页签高亮与落位分类对齐。
            self.followed = None;
        }
    }

    /// 接管鼠标滚轮的行增量：累计到目标，随后 [`Self::run_motion`] 分帧滚完。
    /// 系统滚轮行增量向上为正而列表向下滚为正：取负对齐方向（同剪贴板列表）。
    fn on_wheel_lines(&mut self, lines: f32, window: &Window, cx: &mut Context<Self>) {
        let distance = -lines * px_rems(WHEEL_LINE).to_pixels(window.rem_size()).as_f32();
        self.scroll_to.cancel();
        self.motion.wheel += distance;
        cx.notify();
    }

    /// 切换一个字形的常用状态（右键菜单）：写盘、重建行并保持当前视图。
    fn toggle_favorite(&mut self, glyph: &str, cx: &mut Context<Self>) {
        let (glyphs, _) = favorites::toggle(&self.paths.favorites, glyph);
        self.favorites = glyphs;
        self.rows_dirty = true;
        self.rows_preserve_scroll = true;
        cx.notify();
    }

    /// 切换一个分类区块的折叠态（点击标题行）：收起时该区块只剩标题行，展开时补回格子。
    ///
    /// 折叠/展开会增删该区块标题行之下的一批格行；由 [`Self::rows_preserve_scroll`] 的
    /// 实体锚定恢复原视口内容：折叠的是视口上方区块时视口完全不动，折叠的正是视口所在
    /// 区块时视口顶部就近落在该区块标题行（页签定位是 `select_category` / Rail 页签的语义）。
    fn toggle_folded(&mut self, category: EmojiCategoryId, cx: &mut Context<Self>) {
        if !self.folded.insert(category) {
            self.folded.remove(&category);
        }
        let save_started = Instant::now();
        folded::save(&self.paths.folded, &self.folded);
        self.last_fold_save_us = save_started.elapsed().as_secs_f64() * 1e6;
        self.scroll_to.cancel();
        self.rows_dirty = true;
        self.rows_preserve_scroll = true;
        cx.notify();
    }

    /// 一个内置分类的全量下标（数据默认顺序），交 [`Row::Grid`] 渲染。
    fn builtin_indices(&self, category: EmojiCategoryId, _cx: &App) -> Vec<usize> {
        data()
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.category == category)
            .map(|(index, _)| index)
            .collect()
    }

    /// [`Self::builtin_indices`] 里可见的下标，交 [`Row::Grid`] 渲染。
    fn builtin_cells(&self, category: EmojiCategoryId, cx: &App) -> Vec<Cell> {
        self.builtin_indices(category, cx)
            .into_iter()
            .map(Cell::Builtin)
            .collect()
    }

    /// 记录一次使用：置顶去重并落盘，然后通知宿主执行粘贴。
    ///
    /// 最近列表的行在顶部区域会增减/重排，但使用表情不应改变当前视图：由
    /// [`Self::rows_preserve_scroll`] 的实体锚定保证——无论前面的行怎么变，
    /// 用户正在看的格子仍停留在原屏幕位置（锚定的是行内容实体而非像素）。
    fn pick(&mut self, glyph: SharedString, cx: &mut Context<Self>) {
        self.recent = recent::record(&self.paths.recent, &glyph);
        self.rows_dirty = true;
        self.rows_preserve_scroll = true;
        cx.notify();
        cx.emit(EmojiEvent::PasteEmoji(glyph));
    }

    /// 记录一次使用后通知宿主仅复制（与 [`Self::pick`] 的差别只是不注入粘贴键）。
    fn copy(&mut self, glyph: SharedString, cx: &mut Context<Self>) {
        self.recent = recent::record(&self.paths.recent, &glyph);
        self.rows_dirty = true;
        self.rows_preserve_scroll = true;
        cx.notify();
        cx.emit(EmojiEvent::CopyEmoji(glyph));
    }

    /// 一次点击在当前设置下的动作；`None` 表示这次点击不触发任何动作。
    ///
    /// 与剪贴板条目的 [`kwikpaste_core::settings::AutoPaste`] 共用同一份语义：单击 / 双击
    /// 决定触发时机，「查看」在表情页没有对应窗口，按粘贴处理。
    fn click_action(&self, click_count: usize) -> Option<ClickAction> {
        let double = click_count >= 2;
        match self.auto_paste {
            AutoPaste::Disabled => None,
            AutoPaste::SingleClickPaste => Some(ClickAction::Paste),
            AutoPaste::SingleClickCopy => Some(ClickAction::Copy),
            AutoPaste::DoubleClickPaste | AutoPaste::DoubleClickView if double => {
                Some(ClickAction::Paste)
            }
            AutoPaste::DoubleClickCopy if double => Some(ClickAction::Copy),
            AutoPaste::DoubleClickPaste
            | AutoPaste::DoubleClickView
            | AutoPaste::DoubleClickCopy => None,
        }
    }

    /// 把整体列表构建成行：搜索时是单一结果区块，否则是各分类区块连续排列（空区块跳过）。
    fn build_rows(&self, columns: usize, _cx: &App) -> Vec<Row> {
        let texts = texts::texts(_cx);
        let query = self.query.trim().to_lowercase();
        let mut rows = Vec::new();

        let push_section = |rows: &mut Vec<Row>,
                            label: SharedString,
                            category: EmojiCategoryId,
                            cells: Vec<Cell>| {
            if cells.is_empty() {
                return;
            }
            let folded = self.folded.contains(&category);
            rows.push(Row::Header {
                label,
                category,
                folded,
            });
            if folded {
                return;
            }
            for chunk in cells.chunks(columns) {
                rows.push(Row::Grid {
                    section: Some(category),
                    cells: chunk.to_vec(),
                });
            }
        };

        if !query.is_empty() {
            let cells: Vec<Cell> = data()
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.search_text.contains(&query))
                .map(|(index, _)| Cell::Builtin(index))
                .collect();
            for chunk in cells.chunks(columns) {
                rows.push(Row::Grid {
                    section: None,
                    cells: chunk.to_vec(),
                });
            }
            return rows;
        }

        // 整体列表：每个分类一个区块，标题行作为锚点；顺序固定为数据里的分类顺序。
        for definition in EMOJI_CATEGORIES {
            let cells: Vec<Cell> = match definition.id {
                EmojiCategoryId::Recent => self
                    .recent
                    .iter()
                    .map(|glyph| Cell::Recent(RuntimeCell::resolve(glyph)))
                    .collect(),
                EmojiCategoryId::Favorite => self
                    .favorites
                    .iter()
                    .map(|glyph| Cell::Favorite(RuntimeCell::resolve(glyph)))
                    .collect(),
                category => self.builtin_cells(category, _cx),
            };
            push_section(
                &mut rows,
                texts.category(definition.id),
                definition.id,
                cells,
            );
        }

        rows
    }

    /// 指针下格子：计数结果与显示名；坐标失效时为 `None`。
    fn hovered_cell(&self) -> Option<(Position, SharedString)> {
        let (row, column) = self.hovered?;
        let cell = match self.rows.get(row)? {
            Row::Grid { cells, .. } => cells.get(column)?,
            Row::Header { .. } => return None,
        };
        Some((
            cell_position(&self.rows, row, column)?,
            cell_display_name(cell),
        ))
    }

    /// 按窗口宽度估算网格列数：布局尺寸都是设计 px，视口像素按 16px 基准 rem 折算（同 [`px_rems`]）。
    /// `Rail` 形态嵌在双栏右栏（两列等宽），可用宽度是面板的一半；首帧之后由 canvas 实测修正。
    fn estimate_columns(window: &Window) -> usize {
        let width = window.viewport_size().width.as_f32() / window.rem_size().as_f32() * 16.;
        Self::columns_for((width - 2. * DEFAULT_CONTENT_PADDING).max(0.))
    }

    /// 设计 px 可用宽（已扣两侧内边距）下的列数。
    fn columns_for(available: f32) -> usize {
        ((available + CELL_GAP) / CELL_STEP).floor().max(1.) as usize
    }

    /// Rail 形态页签的点击处理：只登记目标分类，下一帧由 `pending` 定位到标题行。
    fn click_category_tab(&mut self, category: EmojiCategoryId, cx: &mut Context<Self>) {
        self.category = category;
        self.pending = Some(category);
        cx.notify();
    }

    fn category_button(
        &self,
        id: SharedString,
        icon: IconName,
        category: EmojiCategoryId,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.category == category;
        // 选中态的底色由页签行里的滑动指示块画，按钮自己只加深图标，切换时才不会闪一下。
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
        let mut buttons = Vec::with_capacity(EMOJI_CATEGORIES.len());
        let mut selected = 0;
        for (position, definition) in EMOJI_CATEGORIES.iter().enumerate() {
            if definition.id == self.category {
                selected = position;
            }
            let id = SharedString::from(format!("emoji-tab-{position}"));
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
                "emoji-tab-strip",
                buttons,
                Some(selected),
                theme::panel::TAB_GAP,
                kwikpaste_ui::motion::indicator_duration(self.smooth_scroll != SmoothScroll::Off),
                cx,
            ))
            .into_any_element()
    }
}

impl Render for EmojiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 平滑滚动先于布局推进（request_animation_frame 驱动每帧重渲染）。
        self.run_motion(window, cx);
        // 解码后按格子显示所需的物理像素尺寸重采样（见 `decode_key`）：CPU 缓冲与
        // GPU 图集都按显示尺寸而不是 72×72 源图计，DPI 2x 时也仅为逻辑 31px 的两倍。
        let side = (px_rems(CELL * 0.86).to_pixels(window.rem_size()).as_f32()
            * window.scale_factor())
        .round() as u32;
        self.png.set_decode_size(side);
        self.png.sync(window, cx);
        let tokens = theme::semantic(cx);
        // 行缓存：只在数据变化后全量重排，滚动与悬停不触发重建。
        if self.rows_dirty {
            // 重建前捕获视口锚点（见 [`capture_anchor`]）：锚定「当前视口顶部所在的分类区块 +
            // 区块内行号 + 行内偏移」，而不是只记像素。只记像素做不到内容级不偏移：
            // 顶部区块任意增删行都会让下方区块的绝对行号整体平移，恢复同一像素位置时
            // 顶到的已是别的行的内容；锚定区块实体后，无论上方怎么增删/折叠，恢复出来的
            // 仍是「同一行内容停在原屏幕位置」，上下方怎么变当前视口都不移位。
            let anchor = if self.rows_preserve_scroll {
                Some(capture_anchor(&self.rows, &self.state))
            } else {
                None
            };
            self.rows = self.build_rows(self.columns, cx);
            self.rows_dirty = false;
            // 行号变了，指针下格子的坐标随之失效。
            self.hovered = None;
            // 给未测量的行一个接近真实的行高，滚动条总量才不会从 0 长出来。
            let row_px = px_rems(ROW).to_pixels(window.rem_size());
            self.state
                .reset_with_uniform_height(self.rows.len(), row_px);
            if let Some(anchor) = anchor {
                // 所有行等高（标题与网格行都是 ROW），区块内行号与行内偏移在重建后换算回
                // 滚动位置精确无漂移；锚定区块消失（如最近使用清空）时退化为像素锚定。
                restore_anchor(&self.state, &self.rows, anchor, row_px.as_f32());
            }
            self.rows_preserve_scroll = false;
            // `png.sync` 用的是上一帧绘制登记的视口，本帧重建行后必须再要一帧，
            // 否则新视口的缺图要等下一次外部 notify 才会发起解码。
            window.request_animation_frame();
        }
        if let Some(category) = self.pending.take() {
            // 页签定位：标题行顶到视口顶端（`scroll_to_reveal_item` 是「刚好露出」语义，
            // 会把标题停在视口底部）。
            let anchor = section_anchor(&self.rows, category);
            let row_px = px_rems(ROW).to_pixels(window.rem_size()).as_f32();
            let max = self.state.max_offset_for_scrollbar().y.as_f32();
            let target = (anchor as f32 * row_px).min(max);
            let current = -self.state.scroll_px_offset_for_scrollbar().y.as_f32();
            self.followed = Some(category);
            if self.smooth_scroll != SmoothScroll::Off && !cx.reduce_motion() {
                let viewport = self.state.viewport_bounds().size.height.as_f32();
                self.scroll_to = ScrollGlide::start(
                    current,
                    target,
                    motion::scroll_glide_duration((target - current).abs(), viewport),
                );
                window.request_animation_frame();
            } else {
                self.scroll_to.cancel();
                self.state.scroll_to(ListOffset {
                    item_ix: anchor,
                    offset_in_item: px(0.),
                });
            }
        }
        // 页签高亮跟随滚动：视口顶部进入新分类时同步本视图页签与宿主分组栏（搜索态与定位补间中不跟随）。
        if self.query.is_empty() && !self.rows.is_empty() && !self.scroll_to.active() {
            let visible = self.visible_category();
            if self.followed != visible {
                self.followed = visible;
                if let Some(category) = visible {
                    self.category = category;
                    cx.emit(EmojiEvent::CategoryChanged(category));
                }
            }
        }

        let body: AnyElement = if self.rows.is_empty() {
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
            let entity = cx.entity().downgrade();
            let intercept = wheel_tau(self.smooth_scroll).is_some() && !cx.reduce_motion();
            // 滚轮拦截层：capture 阶段先于列表接管鼠标滚轮的行增量（触控板像素增量放行），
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
                .flex_1()
                .min_h_0()
                // 实测网格容器宽修正列数（估算受 rem 折算误差影响，实测后行刚好铺满）；
                // 排在列表之前：prepaint 已把行测量好，这个 paint 回调先于行绘制执行，
                // 首屏解码就能盖住随后的字形光栅化。
                .child(self.render_width_probe(cx))
                .child(
                    list(
                        self.state.clone(),
                        cx.processor(|view, ix, _, cx| view.render_row(ix, cx)),
                    )
                    .size_full(),
                )
                .child(ListScrollbar::new("emoji-scrollbar", &self.state))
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

        let footer = self.render_footer(cx);
        match self.layout {
            // 分类页签由宿主分组栏渲染，这里只有网格与底栏。
            EmojiLayout::Panel => div()
                .flex()
                .flex_1()
                .min_h_0()
                .flex_col()
                .child(main)
                .child(footer)
                .into_any_element(),
            EmojiLayout::Rail => div()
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

impl EmojiView {
    /// 底栏：左侧状态文案，右侧设置按钮（与剪贴板页脚同一套布局）。Panel 与 Rail 形态共用。
    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = theme::semantic(cx);
        let texts = texts::texts(cx);
        let status = self.footer_status(&texts);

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
                            "emoji-footer-settings",
                            Glyph::Icon(IconName::SettingLine),
                            texts.footer_settings,
                            None,
                            Look::Text,
                        )
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(EmojiEvent::OpenSettings);
                        })),
                    ),
            )
            .into_any_element()
    }

    /// 底栏左侧文案：指针停在格子上时是它的序号 / 总数与名称（与剪贴板页脚同款）；
    /// 最近使用 / 常用不计入总数，改按自身区块计数并带上区块名；否则是可见格子数（搜索态换成结果数）。
    fn footer_status(&self, texts: &EmojiTexts) -> SharedString {
        if let Some((position, name)) = self.hovered_cell() {
            let index = position.index.to_string();
            let count = position.count.to_string();
            let category = position.section.map(|section| texts.category(section));
            let mut values = vec![
                ("index", index.as_str()),
                ("count", count.as_str()),
                ("name", name.as_str()),
            ];
            if let Some(category) = &category {
                values.push(("category", category.as_str()));
            }
            let template = match category {
                Some(_) => &texts.footer_aux,
                None => &texts.footer_position,
            };
            return texts::with_values(template, &values);
        }

        let total = cell_total(&self.rows);
        if !self.query.trim().is_empty() {
            return texts::with_count(&texts.footer_search_results, total);
        }
        // 「共 N 项」是表情库的全量口径：折叠分类区块只是收起展示，
        // 不改变库里内置格子的数量，所以这里不用可见的 rows 计数。
        texts::with_count(&texts.footer_total, builtin_total())
    }

    /// 铺满网格容器的隐形测量层：布局回调里按实际宽修正列数。
    fn render_width_probe(&self, cx: &mut Context<Self>) -> Canvas<()> {
        let view = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                // 容器宽折算回设计 px（同 [`Self::estimate_columns`]）。
                let width = bounds.size.width.as_f32() / window.rem_size().as_f32() * 16.;
                view.update(cx, |view, cx| {
                    view.set_measured(width, cx);
                    // 首屏预热：此回调排在列表之前，list 的 prepaint 已完成、行已测量，
                    // 这批图解码与随后的行绘制（字形首次光栅化）重叠。
                    view.prewarm_first_screen(cx);
                    // 首帧布局求证：只采一次、只在自测模式，不改视口与解码逻辑。
                    if std::env::var("KWIKPASTE_SELFTEST").as_deref() == Ok("1") {
                        view.capture_layout_probe();
                    }
                })
                .ok();
            },
        )
        .absolute()
        .size_full()
    }

    /// 渲染整体列表的一行：分类标题或一排格子。
    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let padding_x = px_rems(self.content_padding_x);

        match row {
            Row::Header {
                label,
                category,
                folded,
            } => {
                let label = label.clone();
                let category = *category;
                let folded = *folded;
                let text = theme::semantic(cx).text;
                // 折叠态整行压暗并旋转示意箭头，与展开态一眼可分。
                let color = if folded { text.muted } else { text.secondary };
                div()
                    .id(("emoji-section", ix))
                    .cursor_pointer()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(space(2.))
                    .h(px_rems(ROW))
                    .px(padding_x)
                    .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
                        view.toggle_folded(category, cx);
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
                    )
                    .into_any_element()
            }
            Row::Grid { cells, .. } => {
                let cells = cells.clone();
                div()
                    .w_full()
                    .h(px_rems(ROW))
                    .flex()
                    .gap(space(1.))
                    .px(padding_x)
                    .children(
                        cells.iter().enumerate().map(|(column, cell)| {
                            cell_element(self, cell.clone(), (ix, column), cx)
                        }),
                    )
                    .into_any_element()
            }
        }
    }
}

/// 一种描边档位的格子配色：常态描边、悬浮描边与悬浮底色；`None` 表示该状态不画。
fn cell_stroke_colors(
    stroke: EmojiCellStroke,
    tokens: &theme::SemanticTokens,
) -> (Option<gpui::Hsla>, Option<gpui::Hsla>, gpui::Hsla) {
    match stroke {
        EmojiCellStroke::Off => (None, None, tokens.fill.default),
        EmojiCellStroke::Hover => (None, Some(tokens.border.default), tokens.fill.default),
        EmojiCellStroke::Always => (
            Some(tokens.border.grid_idle),
            Some(tokens.border.grid_hover),
            tokens.fill.default,
        ),
        EmojiCellStroke::Strong => (
            Some(tokens.border.grid_strong),
            Some(tokens.border.grid_hover),
            tokens.fill.default,
        ),
    }
}

/// 某个分类的标题行下标（页签锚点）；该区块为空时没有标题行，回顶部。
fn section_anchor(rows: &[Row], category: EmojiCategoryId) -> usize {
    rows.iter()
        .position(
            |row| matches!(row, Row::Header { category: row_category, .. } if *row_category == category),
        )
        .unwrap_or(0)
}

/// 重建前捕获的视口锚点：视口顶部所在的分类区块 + 区块内行号 + 行内偏移。
///
/// 分类区块是整体滚动列表里唯一连续的「内容实体」：顶部区块的任意增删行只会让下方
/// 区块的绝对行号平移，而区块内第几行仍是同一行内容。锚定到区块实体后恢复，视口内容
/// 与锚定行的相对位置不变——上方无论增行删行、折叠展开，当前视口都不移位。
/// 搜索态没有标题行、列表为空等场景下区块不可用，退化为纯像素锚定（`category: None`）。
#[derive(Clone, Copy, Debug)]
struct ScrollAnchor {
    /// 视口顶部所在分类区块；`None` 时用 `pixel` 兜底。
    category: Option<EmojiCategoryId>,
    /// 区块内行号（0 表示该区块的标题行）。
    local_ix: usize,
    /// 行内偏移（px）。
    offset_in_item: f32,
    /// 兜底：视口顶端相对内容顶端的像素距离（行集合可以只有这一档锚定）。
    pixel: f32,
}

/// 重建前从当前行集合与滚动状态捕获视口锚点：调用时机必须先于行集合重建，
/// 因为锚点描述的正是旧行的归属区块与区块内位置。
fn capture_anchor(rows: &[Row], state: &ListState) -> ScrollAnchor {
    // 兜底像素先取：视口顶端相对内容顶端的距离，重建后即便锚定区块消失也可用。
    let pixel = -state.scroll_px_offset_for_scrollbar().y.as_f32();
    if rows.is_empty() {
        return ScrollAnchor {
            category: None,
            local_ix: 0,
            offset_in_item: 0.,
            pixel,
        };
    }

    let top = state.logical_scroll_top();
    let top_ix = top.item_ix.min(rows.len().saturating_sub(1));
    if let Some(category) = rows.get(..=top_ix).and_then(|rows| {
        rows.iter()
            .rposition(|row| matches!(row, Row::Header { .. }))
            .and_then(|ix| {
                rows.get(ix).and_then(|row| match row {
                    Row::Header { category, .. } => Some((ix, *category)),
                    _ => None,
                })
            })
    }) {
        let (header_ix, anchor_category) = category;
        return ScrollAnchor {
            category: Some(anchor_category),
            // 视口顶部行相对该区块标题行的行差：同一行实体在重建前后的新标题行号上复盘。
            local_ix: top_ix - header_ix,
            offset_in_item: top.offset_in_item.as_f32(),
            pixel,
        };
    }

    ScrollAnchor {
        category: None,
        local_ix: 0,
        offset_in_item: 0.,
        pixel,
    }
}

/// 重建后按锚点恢复滚动位置：优先按「分类区块实体 + 区块内行」定位。
///
/// 重建是全量重排 + 统一行高重置（滚动位置归零），据此把锚点换算回新的绝对行号；
/// 区块上方增删的行只改标题行号，区块内行差不变，所以恢复出来的视口顶部就是
/// 重建前的同一行内容，当前视口不随上下方变化而移位。锚定区块消失或没有标题行
/// （最近使用被清空 / 搜索态）时，退化为像素锚定。
fn restore_anchor(state: &ListState, rows: &[Row], anchor: ScrollAnchor, row_px: f32) {
    let Some(category) = anchor.category else {
        scroll_to_pixel(state, rows, anchor.pixel, row_px);
        return;
    };
    let Some(header_ix) = rows.iter().position(|row| {
        matches!(row, Row::Header { category: row_category, .. } if *row_category == category)
    }) else {
        scroll_to_pixel(state, rows, anchor.pixel, row_px);
        return;
    };
    // 区块行数：从标题行到下一个标题行（含标题本身）；折叠区块只有标题一行。
    let section_rows = 1 + rows
        .get(header_ix + 1..)
        .map(|rows| {
            rows.iter()
                .take_while(|row| !matches!(row, Row::Header { .. }))
                .count()
        })
        .unwrap_or(0);
    // 区块结构变化（折叠、列数变化）时行数可能变少，行差就地钳到区块末行。
    let local_ix = anchor.local_ix.min(section_rows.saturating_sub(1));
    let offset_in_item = anchor.offset_in_item.max(0.).min(row_px);
    state.scroll_to(ListOffset {
        item_ix: header_ix + local_ix,
        offset_in_item: px(offset_in_item),
    });
}

/// 按内容像素位置恢复滚动（无区块可锚定时退到这一档）：所有行等高（标题与网格行都是
/// `ROW`），像素与行号、行内偏移同坐标系，换算精确无漂移。
fn scroll_to_pixel(state: &ListState, rows: &[Row], scroll_px: f32, row_px: f32) {
    if rows.is_empty() {
        state.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        return;
    }
    let scroll_px = scroll_px.max(0.);
    let item_ix = (scroll_px / row_px).floor().max(0.) as usize;
    let offset_in_item = scroll_px - item_ix as f32 * row_px;
    state.scroll_to(ListOffset {
        item_ix,
        offset_in_item: px(offset_in_item),
    });
}

/// 表情库全量内置格子总数：数据里的 `items` 数，与折叠、搜索状态无关；
/// 底栏「共 N 项」与内置格子的序号都用这个恒定口径。
fn builtin_total() -> usize {
    data().items.len()
}

/// 当前 `rows` 里计入的内置格子数（标题行与最近使用 / 常用不计）。
/// 折叠会把区块的格行从 `rows` 里移除，因此这个值随折叠变化；
/// 它只用于自测计数和搜索命中数，不作为底栏「共 N 项」的正常口径。
fn cell_total(rows: &[Row]) -> usize {
    rows.iter()
        .filter_map(|row| match row {
            Row::Grid { section, cells } if counted_section(*section) => Some(cells.len()),
            _ => None,
        })
        .sum()
}

/// 这个区块的格子是否计入 [`Self::cell_total`]：最近使用与常用是运行时集合，不计入。
fn counted_section(section: Option<EmojiCategoryId>) -> bool {
    !matches!(
        section,
        Some(EmojiCategoryId::Recent | EmojiCategoryId::Favorite)
    )
}

/// 第 `row` 行第 `column` 列格子在底栏的计数；坐标失效时为 `None`。
/// 内置格子直接取全量数据下标作为序号（折叠移除区块不影响序号），
/// 总数用 [`Self::builtin_total`]；最近使用 / 常用只在本区块内编号。
fn cell_position(rows: &[Row], row: usize, column: usize) -> Option<Position> {
    let (section, cells) = match rows.get(row)? {
        Row::Grid { section, cells } => (*section, cells),
        Row::Header { .. } => return None,
    };
    if column >= cells.len() {
        return None;
    }

    if let (Some(_), Some(Cell::Builtin(index))) = (section, cells.get(column)) {
        return Some(Position {
            index: *index + 1,
            count: builtin_total(),
            section: None,
        });
    }

    let mut before = 0;
    let mut count = 0;
    for (index, item) in rows.iter().enumerate() {
        let Row::Grid {
            section: item_section,
            cells: item_cells,
        } = item
        else {
            continue;
        };
        if *item_section != section {
            continue;
        }
        count += item_cells.len();
        if index < row {
            before += item_cells.len();
        }
    }
    Some(Position {
        index: before + column + 1,
        count,
        section,
    })
}

/// 格子内容：只画预烘焙图片；后台还没解码出来时留同尺寸占位，下一帧补上。
fn cell_content(view: &EmojiView, glyph: &SharedString) -> AnyElement {
    let size = px_rems(CELL * 0.86);
    match view.png.image(glyph.as_ref()) {
        Some(image) => gpui::img(gpui::ImageSource::Render(image))
            .size(size)
            .into_any_element(),
        None => div().size(size).into_any_element(),
    }
}

/// 格子的字形与展示名（tooltip、底栏共用）；数据下标越界时返回 `None`（数据只在启动时解析，正常不发生）。
///
/// 内置项取静态表；最近使用 / 常用项取 [`RuntimeCell`] 在构建 `rows` 时缓存好的
/// 字形与名称，渲染路径不再做名称反查和堆分配。
fn cell_glyph_and_name(cell: &Cell) -> Option<(SharedString, SharedString)> {
    match cell {
        Cell::Builtin(index) => data()
            .items
            .get(*index)
            .map(|item| (item.glyph.clone(), item.name.clone())),
        Cell::Recent(item) | Cell::Favorite(item) => Some((item.glyph.clone(), item.name.clone())),
    }
}

/// 格子的显示名：与 tooltip 同源，保证底栏与悬浮提示一致。
fn cell_display_name(cell: &Cell) -> SharedString {
    cell_glyph_and_name(cell)
        .map(|(_, name)| name)
        .unwrap_or_default()
}

/// 一个 emoji 格子：指针停在上面时铺底（与剪贴板卡片的当前项同一档底色），
/// 点击按宿主设置粘贴或复制。
fn cell_element(
    view: &EmojiView,
    cell: Cell,
    index: (usize, usize),
    cx: &mut Context<EmojiView>,
) -> AnyElement {
    let Some((glyph, name)) = cell_glyph_and_name(&cell) else {
        return div().into_any_element();
    };
    let tokens = theme::semantic(cx);
    let picked = glyph.clone();
    let paste_glyph = glyph.clone();
    let copy_glyph = glyph.clone();
    let favorite_glyph = glyph.clone();
    let (row, column) = index;
    let highlight = view.hovered == Some(index);
    let (idle_line, hover_line, hover_bg) = cell_stroke_colors(view.cell_stroke, tokens);
    // 每行格子数远小于 1000，行号 * 1000 + 列号保证 id 唯一。
    let cell_id = row * 1000 + column;
    let element = div()
        .id(("emoji-cell", cell_id))
        // 格子与间距恒定（不随容器宽缩放）；行右缘的取整余量留白。
        .size(px_rems(CELL))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::SM)
        .cursor_pointer()
        .child(cell_content(view, &glyph))
        // 常态描边先画，悬浮时被 hover 那层覆盖。
        .when_some(idle_line, |cell, color| cell.border_1().border_color(color))
        .when(highlight, move |cell| {
            let cell = cell.bg(hover_bg);
            match hover_line {
                Some(color) => cell.border_1().border_color(color),
                None => cell,
            }
        });
    // 所有格子（内置、最近使用、常用）统一挂名称 tooltip；悬停追踪与 tooltip 共用一个
    // on_hover（见 `TooltipExt::kp_tooltip_with_hover`），不再额外包一层 hover 容器。
    let element = element
        .on_click(cx.listener(move |view, event: &ClickEvent, _, cx| {
            // 单击 / 双击的时机与动作跟剪贴板条目共用同一份设置。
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
                view.hover_cell((row, column), *hovered, cx);
            }),
        );

    // 右键菜单：粘贴（同左键）、仅复制、切换常用。标签按常用状态动态取。
    let entity = cx.entity().downgrade();
    let menu_texts = texts::texts(cx);
    let (menu_paste, menu_copy, menu_add, menu_remove) = (
        menu_texts.menu_paste,
        menu_texts.menu_copy,
        menu_texts.menu_add_favorite,
        menu_texts.menu_remove_favorite,
    );

    context_menu(element, move |_, cx| {
        let is_favorite = menu_entity_is_favorite(&entity, cx, &favorite_glyph);
        let paste_entity = entity.clone();
        let copy_entity = entity.clone();
        let favorite_entity = entity.clone();
        let paste_glyph = paste_glyph.clone();
        let copy_glyph = copy_glyph.clone();
        let favorite_glyph = favorite_glyph.clone();

        vec![
            MenuItem::new(menu_paste.clone(), move |_, cx| {
                paste_entity
                    .update(cx, |view, cx| view.pick(paste_glyph.clone(), cx))
                    .ok();
            })
            .into(),
            MenuItem::new(menu_copy.clone(), move |_, cx| {
                copy_entity
                    .update(cx, |_, cx| {
                        cx.emit(EmojiEvent::CopyEmoji(copy_glyph.clone()))
                    })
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
                        .update(cx, |view, cx| view.toggle_favorite(&favorite_glyph, cx))
                        .ok();
                },
            )
            .into(),
        ]
    })
}

/// 菜单打开时判断字形是否已在常用列表。
fn menu_entity_is_favorite(entity: &gpui::WeakEntity<EmojiView>, cx: &App, glyph: &str) -> bool {
    entity
        .upgrade()
        .is_some_and(|entity| entity.read(cx).favorites.iter().any(|item| *item == glyph))
}

#[cfg(test)]
mod tests {
    use super::{
        CELL, CELL_GAP, CELL_STEP, Cell, EmojiView, Row, builtin_total, capture_anchor,
        cell_display_name, cell_glyph_and_name, cell_position, cell_total, restore_anchor,
        scroll_to_pixel, section_anchor,
    };
    use crate::data::{EmojiCategoryId as Id, data};
    use gpui::{ListAlignment, ListOffset, ListState, SharedString, px};

    /// 任意可用宽度下：格子与间距恒定，行内容不溢出、右缘余量不满一格。
    #[test]
    fn grid_rows_fit_available_width() {
        for available in [100., 302., 440., 519., 520., 521., 560., 764., 1200.5] {
            let columns = EmojiView::columns_for(available);
            let content = columns as f32 * CELL + (columns as f32 - 1.) * CELL_GAP;
            assert!(
                content <= available + f32::EPSILON,
                "content {content} overflows {available} with {columns} columns"
            );
            assert!(
                content > available - CELL_STEP,
                "content {content} leaves a full cell of blank space at {available}"
            );
        }
    }

    /// 底栏计数：标题行不计，内置格子按全量数据下标编号，分母是恒定全量总数；
    /// 最近使用 / 常用不计入总数，只在本区块内编号。
    #[test]
    fn footer_counts_skip_headers_and_keep_recent_and_favorites_out_of_total() {
        let rows = vec![
            Row::Header {
                label: "最近使用".into(),
                category: Id::Recent,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::Recent),
                cells: vec![Cell::Recent("😀".into()), Cell::Recent("😁".into())],
            },
            Row::Header {
                label: "笑脸与情感".into(),
                category: Id::SmileysEmotion,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(0), Cell::Builtin(1), Cell::Builtin(2)],
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(3)],
            },
        ];

        // 可见格子计数只算内置区块：最近使用的 2 个不在内。
        assert_eq!(cell_total(&rows), 4);

        // 内置格子取全量数据下标作序号（1 起），分母是恒定的全量总数、与折叠无关。
        assert_eq!(builtin_total(), data().items.len());
        assert_eq!(
            cell_position(&rows, 3, 0).map(|at| (at.index, at.count, at.section)),
            Some((1, builtin_total(), None))
        );
        assert_eq!(
            cell_position(&rows, 4, 0).map(|at| (at.index, at.count, at.section)),
            Some((4, builtin_total(), None))
        );

        // 最近使用：只在本区块内编号，并带上自身分类以便换成区块内文案。
        assert_eq!(
            cell_position(&rows, 1, 1).map(|at| (at.index, at.count, at.section)),
            Some((2, 2, Some(Id::Recent)))
        );

        // 标题行、越界的列、越界的行都没有计数。
        assert!(cell_position(&rows, 0, 0).is_none());
        assert!(cell_position(&rows, 1, 2).is_none());
        assert!(cell_position(&rows, 9, 0).is_none());
    }

    /// 折叠分类只是把该区块的格行从 rows 里移除，全量总数与内置格子的序号都不受影响。
    #[test]
    fn folding_sections_does_not_change_the_builtin_total_or_index() {
        // 展开态：笑脸在 rows 里。
        let expanded = vec![
            Row::Header {
                label: "笑脸与情感".into(),
                category: Id::SmileysEmotion,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(0), Cell::Builtin(1), Cell::Builtin(2)],
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(3)],
            },
        ];
        // 折叠态：只剩该分类的标题行，格行全部移出 rows。
        let folded = vec![Row::Header {
            label: "笑脸与情感".into(),
            category: Id::SmileysEmotion,
            folded: true,
        }];

        // 布局内的可见格数随折叠下降……
        assert_eq!(cell_total(&expanded), 4);
        assert_eq!(cell_total(&folded), 0);
        // ……但「共 N 项」和内置格子的序号走全量口径，不随折叠变化。
        assert_eq!(builtin_total(), data().items.len());
        assert_eq!(
            cell_position(&expanded, 1, 2).map(|at| (at.index, at.count, at.section)),
            Some((3, builtin_total(), None))
        );
    }

    /// 页签锚点就是该分类标题行的下标；空区块（没有标题行）回顶部。
    #[test]
    fn section_anchor_points_at_the_category_header() {
        let rows = vec![
            Row::Header {
                label: "最近使用".into(),
                category: Id::Recent,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::Recent),
                cells: vec![Cell::Recent("😀".into())],
            },
            Row::Header {
                label: "笑脸与情感".into(),
                category: Id::SmileysEmotion,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(0)],
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(1)],
            },
        ];

        assert_eq!(section_anchor(&rows, Id::Recent), 0);
        assert_eq!(section_anchor(&rows, Id::SmileysEmotion), 2);
        // 没渲染出区块（例如最近使用为空）：回顶部，而不是停在上次的滚动位置。
        assert_eq!(section_anchor(&rows, Id::Flags), 0);
    }

    /// 两套行集合：顶部「最近使用」区块在第二套里多了一行，下方笑脸区块绝对行号整体后移。
    fn anchor_rows() -> (Vec<Row>, Vec<Row>) {
        let old = vec![
            Row::Header {
                label: "最近使用".into(),
                category: Id::Recent,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::Recent),
                cells: vec![Cell::Recent("😀".into())],
            },
            Row::Header {
                label: "笑脸与情感".into(),
                category: Id::SmileysEmotion,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(0), Cell::Builtin(1), Cell::Builtin(2)],
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(3)],
            },
        ];
        let after = vec![
            Row::Header {
                label: "最近使用".into(),
                category: Id::Recent,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::Recent),
                cells: vec![Cell::Recent("😀".into())],
            },
            Row::Grid {
                section: Some(Id::Recent),
                cells: vec![Cell::Recent("😁".into())],
            },
            Row::Header {
                label: "笑脸与情感".into(),
                category: Id::SmileysEmotion,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(0), Cell::Builtin(1), Cell::Builtin(2)],
            },
            Row::Grid {
                section: Some(Id::SmileysEmotion),
                cells: vec![Cell::Builtin(3)],
            },
        ];
        (old, after)
    }

    /// 捕获阶段：视口顶在哪一行，就锚定到那一行所属的区块与其块内行差。
    #[test]
    fn capture_anchor_pins_the_visible_section_entity() {
        let (rows, _) = anchor_rows();
        let state = gpui::ListState::new(rows.len(), ListAlignment::Top, px(200.))
            .with_uniform_item_height(px(40.));
        // 视口顶在笑脸区块的第 1 个网格行（标题行是第 2 行）。
        state.scroll_to(ListOffset {
            item_ix: 3,
            offset_in_item: px(0.),
        });
        let anchor = capture_anchor(&rows, &state);
        assert_eq!(anchor.category, Some(Id::SmileysEmotion));
        assert_eq!(anchor.local_ix, 1);
        assert_eq!(anchor.offset_in_item, 0.);

        // 视口顶恰好在区块标题行上：块内行差为 0。
        state.scroll_to(ListOffset {
            item_ix: 2,
            offset_in_item: px(0.),
        });
        let anchor = capture_anchor(&rows, &state);
        assert_eq!(anchor.category, Some(Id::SmileysEmotion));
        assert_eq!(anchor.local_ix, 0);
    }

    /// 顶部区块增行后，恢复到的是「同一行内容」，而不是旧像素位置对应的行。
    #[test]
    fn restore_anchor_keeps_the_anchor_content_in_place() {
        let (old, after) = anchor_rows();
        let state = gpui::ListState::new(old.len(), ListAlignment::Top, px(200.))
            .with_uniform_item_height(px(40.));
        // 视口顶：笑脸区块第 1 个网格行（即 Builtin(0..3) 那一排）。
        state.scroll_to(ListOffset {
            item_ix: 3,
            offset_in_item: px(0.),
        });
        let anchor = capture_anchor(&old, &state);

        // 重建后行集合全量重排、滚动已归零：实体锚定要把视口顶放回「同一排内容」。
        let new_state = gpui::ListState::new(after.len(), ListAlignment::Top, px(200.));
        restore_anchor(&new_state, &after, anchor, 40.);
        let top = new_state.logical_scroll_top();
        // 旧行 3（笑脸第一排）在新集合里整体后移一行 → 新行 4，内容仍是同一排。
        assert_eq!(top.item_ix, 4);
        assert_eq!(top.offset_in_item, px(0.));
    }

    /// 锚定区块结构变化（折叠成只剩标题行）时，块内行差钳到末行，视口顶就近落在标题行；
    /// 锚定区块消失时退化为像素锚定。
    #[test]
    fn restore_anchor_falls_back_when_the_section_shrinks_or_disappears() {
        let (rows, _) = anchor_rows();
        let state = gpui::ListState::new(rows.len(), ListAlignment::Top, px(200.))
            .with_uniform_item_height(px(40.));
        // 视口顶在笑脸区块最后一个网格行：块内行差 2。
        state.scroll_to(ListOffset {
            item_ix: 4,
            offset_in_item: px(0.),
        });
        let anchor = capture_anchor(&rows, &state);
        assert_eq!(anchor.local_ix, 2);

        // 笑脸区块被折叠：只剩标题行。行差钳到 0，视口顶落在标题行。
        let folded = vec![
            Row::Header {
                label: "最近使用".into(),
                category: Id::Recent,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::Recent),
                cells: vec![Cell::Recent("😀".into())],
            },
            Row::Header {
                label: "笑脸与情感".into(),
                category: Id::SmileysEmotion,
                folded: true,
            },
        ];
        let new_state = gpui::ListState::new(folded.len(), ListAlignment::Top, px(200.));
        restore_anchor(&new_state, &folded, anchor, 40.);
        let top = new_state.logical_scroll_top();
        assert_eq!(top.item_ix, 2);
        assert_eq!(top.offset_in_item, px(0.));

        // 笑脸区块整体消失（没有任何标题行）：退化为像素锚定，新旧像素位置一致。
        let dropped = vec![
            Row::Header {
                label: "最近使用".into(),
                category: Id::Recent,
                folded: false,
            },
            Row::Grid {
                section: Some(Id::Recent),
                cells: vec![Cell::Recent("😀".into())],
            },
        ];
        let pixel_state = gpui::ListState::new(dropped.len(), ListAlignment::Top, px(200.));
        restore_anchor(&pixel_state, &dropped, anchor, 40.);
        // 旧像素位置 = 4 行 × 40；新集合末行是 1，scroll_to 钳到末行。
        assert_eq!(pixel_state.logical_scroll_top().item_ix, dropped.len());
        assert_eq!(pixel_state.logical_scroll_top().offset_in_item, px(0.));
    }

    /// 视口处于区块外的搜索态（没有标题行）：捕获退化为像素锚定，恢复按像素换算。
    #[test]
    fn capture_and_restore_fall_back_to_pixels_without_sections() {
        let rows = vec![
            Row::Grid {
                section: None,
                cells: vec![Cell::Builtin(0), Cell::Builtin(1)],
            },
            Row::Grid {
                section: None,
                cells: vec![Cell::Builtin(2), Cell::Builtin(3)],
            },
            Row::Grid {
                section: None,
                cells: vec![Cell::Builtin(4)],
            },
        ];
        let state = gpui::ListState::new(rows.len(), ListAlignment::Top, px(200.))
            .with_uniform_item_height(px(40.));
        state.scroll_to(ListOffset {
            item_ix: 1,
            offset_in_item: px(5.),
        });
        let anchor = capture_anchor(&rows, &state);
        assert_eq!(anchor.category, None);

        let new_state = gpui::ListState::new(rows.len(), ListAlignment::Top, px(200.));
        restore_anchor(&new_state, &rows, anchor, 40.);
        let top = new_state.logical_scroll_top();
        assert_eq!(top.item_ix, 1);
        assert_eq!(top.offset_in_item, px(5.));
    }

    /// 像素兜底档（无区块锚点时）：45px 位置换算回「1 行 + 5px 行内偏移」精确往返。
    #[test]
    fn scroll_to_pixel_round_trips_the_inline_offset() {
        let rows = vec![
            Row::Grid {
                section: None,
                cells: vec![Cell::Builtin(0)],
            },
            Row::Grid {
                section: None,
                cells: vec![Cell::Builtin(1)],
            },
            Row::Grid {
                section: None,
                cells: vec![Cell::Builtin(2)],
            },
        ];
        let state = gpui::ListState::new(rows.len(), ListAlignment::Top, px(200.));
        scroll_to_pixel(&state, &rows, 45., 40.);
        let top = state.logical_scroll_top();
        assert_eq!(top.item_ix, 1);
        assert_eq!(top.offset_in_item, px(5.));
    }

    // ---- 换行（最近/常用增删）与折叠场景的锚定测试辅助 ----

    /// 按真实布局规则拼一个区块：标题行 + 每 `columns` 个格子一排；空列表不产生区块，
    /// 收起时只剩标题行。
    fn test_section(category: Id, cells: Vec<Cell>, folded: bool, columns: usize) -> Vec<Row> {
        if cells.is_empty() {
            return Vec::new();
        }
        let mut rows = vec![Row::Header {
            label: "分类".into(),
            category,
            folded,
        }];
        if folded {
            return rows;
        }
        for chunk in cells.chunks(columns) {
            rows.push(Row::Grid {
                section: Some(category),
                cells: chunk.to_vec(),
            });
        }
        rows
    }

    fn test_rows(sections: Vec<Vec<Row>>) -> Vec<Row> {
        sections.into_iter().flatten().collect()
    }

    fn test_state(rows: &[Row]) -> ListState {
        ListState::new(rows.len(), ListAlignment::Top, px(200.)).with_uniform_item_height(px(40.))
    }

    /// 当前视口顶部所在的网格行（分类 + 格子），用来比对「还是同一排内容」。
    fn top_grid(rows: &[Row], state: &ListState) -> Option<(Option<Id>, Vec<Cell>)> {
        match rows.get(state.logical_scroll_top().item_ix)? {
            Row::Grid { section, cells } => Some((*section, cells.clone())),
            Row::Header { .. } => None,
        }
    }

    /// 捕获 → 重建 → 恢复后，视口顶部应仍是旧视口的同一排内容与同一行内偏移（视口不偏移）。
    fn assert_visible_row_pinned(old: &[Row], old_ix: usize, offset: f32, new: &[Row]) {
        let old_state = test_state(old);
        old_state.scroll_to(ListOffset {
            item_ix: old_ix,
            offset_in_item: px(offset),
        });
        let anchor = capture_anchor(old, &old_state);
        let restored = test_state(new);
        restore_anchor(&restored, new, anchor, 40.);
        assert_eq!(
            top_grid(new, &restored),
            top_grid(old, &old_state),
            "视口顶部应停在旧视口同一排内容（old ix {old_ix} → new ix {}）",
            restored.logical_scroll_top().item_ix
        );
        assert_eq!(restored.logical_scroll_top().offset_in_item, px(offset));
    }

    /// 最近 / 常用增删跨列换行（多一排 / 少一排）时，下方视口仍停在原内容与偏移。
    #[test]
    fn recent_and_favorite_wrap_keep_lower_viewport_pinned() {
        const COLUMNS: usize = 4;
        let recent = |count: usize| -> Vec<Cell> {
            (0..count)
                .map(|index| Cell::Recent(format!("recent-{index}").into()))
                .collect()
        };
        let favorites = |count: usize| -> Vec<Cell> {
            (0..count)
                .map(|index| Cell::Favorite(format!("favorite-{index}").into()))
                .collect()
        };
        let builtins: Vec<Cell> = (0..8).map(Cell::Builtin).collect();
        let build = |recent_count: usize, favorite_count: usize| {
            test_rows(vec![
                test_section(Id::Recent, recent(recent_count), false, COLUMNS),
                test_section(Id::Favorite, favorites(favorite_count), false, COLUMNS),
                test_section(Id::SmileysEmotion, builtins.clone(), false, COLUMNS),
            ])
        };

        // 最近 4 个占 1 排 → 第 5 个换出第 2 排：Recent h0 g1 (g2)；Favorite h3 g4；
        // Smileys h5 g6 g7。下方视口顶（原行 6 = Smileys 第 2 排）随之后移一行到 7。
        let before = build(4, 1);
        let after = build(5, 1);
        assert_visible_row_pinned(&before, 6, 12., &after);
        // 最近删除一个跨行少 1 排：反向也保持同一排内容与偏移。
        assert_visible_row_pinned(&after, 7, 12., &before);

        // 常用 4 个占 1 排 → 第 5 个换出第 2 排；下方视口不跳。
        let before = build(1, 4);
        let after = build(1, 5);
        assert_visible_row_pinned(&before, 6, 8., &after);
        // 常用删除一个跨行少 1 排：反向保持。
        assert_visible_row_pinned(&after, 7, 8., &before);
    }

    /// 视口正在最近 / 常用区块内部时，区块跨行增删仍保持行内偏移；区块缩到比原行差
    /// 更短时钳到区块末排，不会越界飘到相邻分类。
    #[test]
    fn wrap_inside_anchored_section_stays_in_section() {
        const COLUMNS: usize = 4;
        let favorites = |count: usize| -> Vec<Cell> {
            (0..count)
                .map(|index| Cell::Favorite(format!("favorite-{index}").into()))
                .collect()
        };
        let builtins: Vec<Cell> = (0..8).map(Cell::Builtin).collect();
        let build = |favorite_count: usize| {
            test_rows(vec![
                test_section(Id::Favorite, favorites(favorite_count), false, COLUMNS),
                test_section(Id::SmileysEmotion, builtins.clone(), false, COLUMNS),
            ])
        };

        // 常用 5 个（标题 + 2 排）时视口顶在第 2 排（行差 2）；删除到只剩 3 个后区块
        // 只有标题 + 1 排，行差钳到 1：仍停在常用区块内，行内偏移保留。
        let old = build(5);
        let new = build(3);
        let old_state = test_state(&old);
        old_state.scroll_to(ListOffset {
            item_ix: 2,
            offset_in_item: px(10.),
        });
        let anchor = capture_anchor(&old, &old_state);
        assert_eq!(anchor.local_ix, 2);
        let restored = test_state(&new);
        restore_anchor(&restored, &new, anchor, 40.);
        let top = restored.logical_scroll_top();
        assert_eq!(top.item_ix, 1);
        assert_eq!(top.offset_in_item, px(10.));
        assert!(matches!(
            new.get(top.item_ix),
            Some(Row::Grid {
                section: Some(Id::Favorite),
                ..
            })
        ));

        // 区块内部增行（4 → 5 个常用，换出第 2 排）时视口顶仍锚在同一排、同一偏移。
        let old = build(4);
        let new = build(5);
        assert_visible_row_pinned(&old, 1, 6., &new);
    }

    /// 折叠 / 展开视口上方区块（含跨行格排增删）时下方视口内容不动；折叠视口所在
    /// 区块时钳到该区块标题行，行内偏移不漂移。
    #[test]
    fn fold_and_unfold_keep_viewport_pinned() {
        const COLUMNS: usize = 4;
        let builtins: Vec<Cell> = (0..8).map(Cell::Builtin).collect();
        let objects: Vec<Cell> = (8..16).map(Cell::Builtin).collect();
        let build = |smileys_folded: bool| {
            test_rows(vec![
                test_section(
                    Id::Recent,
                    vec![Cell::Recent("recent-0".into())],
                    false,
                    COLUMNS,
                ),
                test_section(
                    Id::SmileysEmotion,
                    builtins.clone(),
                    smileys_folded,
                    COLUMNS,
                ),
                test_section(Id::Objects, objects.clone(), false, COLUMNS),
            ])
        };
        let expanded = build(false);
        let folded = build(true);

        // 展开：Recent h0 g1；Smileys h2 g3 g4；Objects h5 g6 g7。
        // 折叠 Smileys 后 Objects 整体上移 2 行（h3 g4 g5），视口顶仍在 Objects 第 2 排。
        assert_visible_row_pinned(&expanded, 7, 9., &folded);
        // 从折叠态展开 Smileys：Objects 回到第 2 排（行 7），内容与偏移保持。
        assert_visible_row_pinned(&folded, 5, 9., &expanded);

        // 视口正在被折叠的 Smileys 第 2 排（行 4）：收起后钳到该区块标题行（行 2），
        // 行内偏移保留，不跨到别的分类。
        let old_state = test_state(&expanded);
        old_state.scroll_to(ListOffset {
            item_ix: 4,
            offset_in_item: px(9.),
        });
        let anchor = capture_anchor(&expanded, &old_state);
        let restored = test_state(&folded);
        restore_anchor(&restored, &folded, anchor, 40.);
        let top = restored.logical_scroll_top();
        assert_eq!(top.item_ix, 2);
        assert_eq!(top.offset_in_item, px(9.));
        assert!(matches!(
            folded.get(top.item_ix),
            Some(Row::Header {
                category: Id::SmileysEmotion,
                folded: true,
                ..
            })
        ));
    }

    /// 最近使用 / 常用格子与内置格子共用同一份展示名：tooltip 与底栏取到同一个名称，
    /// 派生中文名（国旗等）能按字形反查，未知字形退回字形本身。
    #[test]
    fn recent_and_favorite_cells_resolve_tooltip_names() {
        let flag = "🇮🇹";
        let Some(expected) = data().name_of(flag) else {
            panic!("静态名称表应包含国旗");
        };
        assert_eq!(expected, "旗: 意大利");

        let builtin = match data().items.iter().position(|item| item.glyph == flag) {
            Some(index) => Cell::Builtin(index),
            None => panic!("数据应包含国旗"),
        };
        for cell in [
            Cell::Recent(flag.into()),
            Cell::Favorite(flag.into()),
            builtin,
        ] {
            let Some((glyph, name)) = cell_glyph_and_name(&cell) else {
                panic!("格子应可解析");
            };
            assert_eq!(glyph, flag);
            assert_eq!(name, expected);
            assert_eq!(cell_display_name(&cell), expected);
        }

        // 表外字形不丢 tooltip：名称退回字形本身，底栏与 tooltip 保持一致。
        let unknown = Cell::Recent("custom-glyph".into());
        assert_eq!(cell_display_name(&unknown), "custom-glyph");
        assert_eq!(
            cell_glyph_and_name(&unknown).map(|(_, name)| name),
            Some(SharedString::from("custom-glyph"))
        );
        assert!(cell_glyph_and_name(&Cell::Builtin(usize::MAX)).is_none());
    }
}
