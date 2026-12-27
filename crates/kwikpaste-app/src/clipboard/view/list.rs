//! 主窗口的剪贴板列表（附录 D §3.2 的 ListView）：`list(ListState)`、稀疏分页、置顶优先排序、页脚，
//! 以及卡片上的悬停快捷动作、数字角标、多选（见 [`ops`]、[`selecting`]、[`parts`]）。
//!
//! 落实 r2-02 的硬约束：
//! - L1 面板已设 `inactive_frame_interval: None`（平台层），这里不放常驻动画；
//! - L2 平均行高 hint 在首帧布局后、第一页测量后、结构变化后重新施加；宽度变化在布局的当帧由
//!   `ListFrame` 补上，滚动条一帧也不塌；平均行高每行只采一次样；
//! - L3 不用 scroll handler：每帧读 `logical_scroll_top()` 判断到顶，加载范围按上一帧的布局快照算；
//! - L4 在顶部刷新时整体重建后补 `scroll_to(0)`；
//! - L5 文本 `line_clamp(n).text_ellipsis()`（见 `card.rs`）；
//! - L6 图片行按载荷宽高预测显式尺寸；
//! - L7 剪贴板图片一律经 [`KpImageCache`]。

mod menu;
mod ops;
pub(super) use menu::save_image;
pub(super) use ops::error_toast;
mod parts;
pub(crate) use parts::quick_action_glyph;
mod previewing;
pub use previewing::PreviewTrigger;
mod selecting;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use chrono::{DateTime, Local};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, DispatchPhase,
    Entity, EventEmitter, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    KeyUpEvent, ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, NavigationDirection, ParentElement as _, Pixels, Point, Render, Role,
    ScrollDelta, ScrollEvent, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, canvas, div, list, point, prelude::FluentBuilder as _, px,
};
use kwikpaste_core::{
    CoreEvent,
    clipboard::{FileCategory, SnippetKind, email_icon_url, favicon_key},
    events::ItemMetaChange,
    ops::{ReorderAnchor, ReorderSection},
    settings::{MouseAction, MouseKey, PanelAction, Settings, SmoothScroll, effective_panel_keys},
};
use kwikpaste_ui::{
    ListScrollbar, TextAreaInput, close_dialog, context_menu, dismiss_menu,
    theme::{self, px_rems},
};

use super::{
    bench::Bench,
    card::{self, CardEnv, CardState, LinkHandler, SnippetEvent, SnippetHandler, Visual},
    editing::{self, EditTarget},
    effects::{Effects, RowAnimations},
    frame::{FrameTimer, FrameTiming, ListFrame, PaintedCallback, Snapshot, WidthHint},
    host::ItemHost,
    image_cache::{ImageKey, ImageState, KpImageCache, ResizeMode, path_of},
};

use crate::{
    clipboard::{
        model::{
            actions::{DeletePolicy, QuickAction, visible_actions},
            controller::{ListController, ListUpdate, Nav, NavOutcome, UpdateAction},
            filter::ListFilter,
            freshness::{Activation, Freshness},
            item::{FilesPreview, ItemKind, ListItem, SubKind},
            layout::LayoutSpec,
            list_model::{Applied, FetchRequest, ListModel},
            selection::Selection,
        },
        source::{ClipboardSource, Group, ListQuery},
    },
    platform::{
        CoreEvents, Panel, PanelEvent, drag_out::DragTracker, window_drag::WindowDragArea as _,
    },
};

/// 列表上下各多排版的距离（px）。
const OVERDRAW: f32 = 200.;
/// 平滑 reveal 的指数缓动时间常数（r2-02 §3.5：τ = 30 ms）；滚轮按设置的档位走 [`wheel_tau`]。
const TAU_S: f32 = 0.030;
/// 滚轮一行的距离（设计 px）：与 Chromium 在 Windows 上相同（100/3 px，默认每格 3 行 = 100 px）。
const WHEEL_LINE: f32 = 100. / 3.;
/// 平均行高的采样数到这个值，就用实测均值重新施加一次 hint（附录 D L2）。
const MIN_HEIGHT_SAMPLES: u64 = 8;
const MAX_HEIGHT_SAMPLES: u64 = 5000;
/// 缩略图路径缓存的上限。
const THUMBNAIL_PATHS_MAX: usize = 512;
/// 列表视图里最多保留的已缩放应用/文件图标数。
const ICON_CACHE_CAPACITY: usize = 128;
/// 面板可见期间对可见文件行做存在性巡检的间隔。
const FILE_LIVENESS_INTERVAL: Duration = Duration::from_secs(1);
/// 列表行表为空/还没测量过时，按视口能容纳的大约行数估计可见范围（与 `consume_snapshot` 同口径）。
const FILE_LIVENESS_FALLBACK_ROWS: usize = 10;

/// 巡检探针：`(记录 id, 文件行路径, 该行缓存里的 exists)`。
type FileProbe = (Arc<str>, Arc<str>, bool);

/// 一次存在性巡检的变更：`(记录 id, 路径, 新的 exists)`。
type FileExistsChange = (Arc<str>, Arc<str>, bool);

/// 收集模型上 `rows` 范围里的文件行探针。只取 files 记录；同一条记录的多行都保留。
fn collect_visible_file_probes(
    model: &ListModel,
    rows: impl IntoIterator<Item = usize>,
) -> Vec<FileProbe> {
    let mut probes = Vec::new();
    for index in rows {
        let Some(item) = model.get(index) else {
            continue;
        };
        if item.kind != ItemKind::Files {
            continue;
        }
        for row in item.file_rows() {
            probes.push((item.id.clone(), row.path.clone(), row.exists));
        }
    }
    probes
}

/// 对探针逐个 stat，只返回与缓存不一致的变更。路径已消失时 `metadata` 为 `Err`，按不存在处理。
fn file_liveness_changes(probes: &[FileProbe]) -> Vec<FileExistsChange> {
    probes
        .iter()
        .filter_map(|(id, path, cached_exists)| {
            let exists = std::path::Path::new(path.as_ref()).metadata().is_ok();
            (exists != *cached_exists).then(|| (id.clone(), path.clone(), exists))
        })
        .collect()
}

/// 一条文件记录的版式要不要跟着某个文件行的存在性翻转：
/// 单图文件（`ImagePreview`）的文件没了就降级成文件列表，文件还在而缓存说没了就升回图片预览；
/// 其余记录（多文件、目录、非图片的普通文件）版式不变。
fn file_preview_kind_after_exists(
    item: &ListItem,
    path: &str,
    exists: bool,
) -> Option<FilesPreview> {
    if item.kind != ItemKind::Files {
        return None;
    }
    let rows = item.file_rows();
    let is_single_image = rows.len() == 1
        && rows.first().is_some_and(|row| {
            &*row.path == path && row.file_category == Some(FileCategory::Image)
        });

    match item.files_preview_kind {
        Some(FilesPreview::ImagePreview) if !exists => Some(FilesPreview::List),
        Some(FilesPreview::List) if exists && is_single_image => Some(FilesPreview::ImagePreview),
        _ => None,
    }
}

/// 列表发出的事件：粘贴类是已交给宿主的通知；拆词面板与快捷键列表还没做，先只发事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListIntent {
    /// 已交给宿主粘贴（通知，自测和探针据此核对粘贴的是哪一条）。
    Paste {
        id: Arc<str>,
        plain: bool,
    },
    /// 已交给宿主粘贴一条记录里的快捷信息。
    PasteSnippet {
        id: Arc<str>,
        text: Arc<str>,
    },
    SplitWords {
        id: Arc<str>,
    },
    ShowShortcuts,
    OpenPreferences,
    /// 空状态的「清除筛选条件」：请面板清掉搜索词、筛选、分类和分组。
    ClearFilters,
    /// 已交给宿主拖出（通知，自测据此核对拖的是哪一条）。
    DragOut {
        id: Arc<str>,
    },
    /// 这个列表改了记录（收藏、置顶、备注、内容、分组、排序、删除）：双栏时另一栏据此刷新。
    Changed,
}

/// 指针相对面板显示时的状态。面板出现在静止的光标下时，光标下的卡片不算被悬停选中：
/// 不然面板一显示，当前项就被光标下那张卡片（往往是刷新前的旧第一行）抢走。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pointer {
    /// 显示之后还没收到指针移动。
    Waiting,
    /// 显示之后第一次收到的指针位置（系统在窗口出现时会补发一次移动）。
    Resting(Point<Pixels>),
    /// 指针动过了：悬停照常选中。
    Moved,
}

/// 指针离开显示时的位置超过这个距离才算动过。
const POINTER_SLOP: f32 = 2.;

/// 正在编辑的备注。
struct NoteEdit {
    id: Arc<str>,
    input: TextAreaInput,
}

/// 网站图标的加载状态：按主机名缓存，同一主机的多张链接卡片共用一次抓取。
#[derive(Clone, Debug)]
enum Favicon {
    Pending,
    Ready(Arc<str>),
    Failed,
}

/// 没有缩略图的图片记录：向数据源要缩略图的进度。
#[derive(Clone, Debug)]
enum Thumbnail {
    Pending,
    Ready(Arc<str>),
    Failed,
}

/// 平均行高估计（只用已加载行的实测高度）。
///
/// 每行只采一次：按帧采样的话，匀速滚动时高的行在视口里停留的帧数多，均值会偏高（实测 97.6 对真实 84.6）。
#[derive(Debug, Default)]
struct HeightSamples {
    sum: f64,
    count: u64,
    /// 已经采过的列表行；行表整体重建后清空。
    sampled: HashSet<usize>,
}

impl HeightSamples {
    fn add(&mut self, ix: usize, height: f32) {
        if self.count < MAX_HEIGHT_SAMPLES && height > 0. && self.sampled.insert(ix) {
            self.sum += f64::from(height);
            self.count += 1;
        }
    }

    fn mean(&self) -> Option<f32> {
        (self.count > 0).then(|| (self.sum / self.count as f64) as f32)
    }
}

/// 施加 hint 时的状态。
#[derive(Debug, Default)]
struct Hints {
    /// 最近一次施加 hint 时的列表宽度；与 [`ListFrame`] 共用：宽度在布局时变了，它当场重新施加。
    width: Rc<Cell<Option<Pixels>>>,
    measured: bool,
    dirty: bool,
    /// 最近一次施加的耗时（微秒），跑分记录。
    last_apply_us: f64,
}

/// 平滑滚动、平滑 reveal 与跑分驱动的滚动。
#[derive(Debug, Default)]
pub(super) struct Motion {
    last_frame: Option<Instant>,
    /// 上一帧的列表顶行，行动画只在位置不再变化时播。
    last_top: Option<(usize, Pixels)>,
    /// 本帧用的时间步长（秒）；空闲后的第一帧按一个 60 Hz 帧算，免得一步跳太远（r2-02 §3.5）。
    dt: f32,
    /// 正在平滑露出的列表行。
    reveal: Option<usize>,
    /// 平滑滚轮剩下的距离（px，正数向下）。
    wheel: f32,
    /// 上一次快照之后本视图主动滚过的距离（px），跑分用来区分“自己滚的”和“跳动”。
    pub(super) applied: f32,
}

/// 已经同步给 `ListState` 的行数。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Rows {
    count: usize,
}

/// 关闭面板时记下的视口锚点：再打开且筛选条件未变时，按记录 id 找回新行号恢复视口。
#[derive(Clone, Debug)]
struct OpenAnchor {
    id: Arc<str>,
    offset_in_item: Pixels,
    filter: ListFilter,
}

/// 面板内排序的临时状态；拖动期间只记录源、分区、指针和候选锚点，落地仍由 core 校验。
#[derive(Clone, Debug)]
struct ReorderDrag {
    id: Arc<str>,
    section: ReorderSection,
    /// 拖动源滚出缓存后仍能绘制 ghost；落地顺序由 core 校验。
    item: Arc<ListItem>,
    pointer: Point<Pixels>,
    anchor: Option<Arc<str>>,
    after: bool,
    active: bool,
    source_bounds: Bounds<Pixels>,
    grab_offset: Pixels,
}

/// Bounds painted during an in-panel reorder. This is deliberately separate from
/// preview anchors: preview visibility and hover timing must not affect drop geometry.
#[derive(Clone, Default)]
struct ReorderGeometry {
    root: Option<Bounds<Pixels>>,
    area: Option<Bounds<Pixels>>,
    cards: Vec<(Arc<str>, ReorderSection, Bounds<Pixels>)>,
    ghost: Option<Bounds<Pixels>>,
    indicator: Option<Bounds<Pixels>>,
    repaint_requested: bool,
}

type ReorderMeasurements = (
    bool,
    Option<Bounds<Pixels>>,
    Option<Bounds<Pixels>>,
    Option<Bounds<Pixels>>,
);

pub struct ClipboardList {
    pub(super) source: Arc<dyn ClipboardSource>,
    pub(super) model: ListModel,
    pub(super) controller: ListController,
    layout: LayoutSpec,
    pub(super) state: ListState,
    focus: FocusHandle,
    window: AnyWindowHandle,
    pub(super) images: Entity<KpImageCache>,
    icons: Entity<KpImageCache>,
    thumbnails: HashMap<Arc<str>, Thumbnail>,
    /// 链接卡片的网站图标，键为 [`favicon_key`]。
    favicons: HashMap<Arc<str>, Favicon>,
    rows: Rows,
    visible: bool,
    /// 关闭面板时留下、下次打开可用来恢复视口的锚点。
    open_anchor: Option<OpenAnchor>,
    pub(super) snapshot: Rc<RefCell<Snapshot>>,
    seen_seq: u64,
    /// 上一帧画成骨架的列表行。
    placeholders: Rc<RefCell<HashSet<usize>>>,
    heights: HeightSamples,
    hints: Hints,
    pub(super) motion: Motion,
    /// 列表行动画状态表（悬停动作、收藏弹出、图片淡入）。
    row_animations: RowAnimations,
    /// 切分类时列表内容按目标方向入场的进度。
    category_slide: kwikpaste_ui::motion::Slide,
    /// 跑分时额外留出的右边距（px），用来制造“宽度变化”（不能调 `Window::resize`）。
    pub(super) extra_right: f32,
    pub(super) bench: Option<Rc<RefCell<Bench>>>,
    timing: Option<Rc<RefCell<FrameTiming>>>,
    rem: Pixels,
    /// 本帧的本地时间。
    now: DateTime<Local>,
    /// 自测时忽略系统的“减少动画”（`KP_FORCE_MOTION=1`）。
    force_motion: bool,
    /// 快捷动作、删除保护、点击行为等用到的设置（core 设置变化时更新）。
    settings: Settings,
    /// 按设置算好的删除保护（每行都要看）。
    delete_policy: DeletePolicy,
    /// 自定义分组（空态文案取分组名）。
    groups: Vec<Group>,
    selection: Selection,
    /// 指针所在的卡片：显示快捷动作、备注原文。
    pub(super) hovered: Option<Arc<str>>,
    /// 指针所在的快捷信息（卡片 id、文字、类型）：右键菜单换成这一段的动作。
    pub(super) hovered_snippet: Option<(Arc<str>, Arc<str>, SnippetKind)>,
    /// 按住修饰键：显示数字角标。
    pub(super) key_hints: bool,
    /// 页脚上一次显示的状态文案：重新加载首页期间沿用，不闪「共 0 项」。
    footer_status: RefCell<gpui::SharedString>,
    /// 刚复制成功的快捷动作按钮，1 秒后复原。
    copied: Option<(Arc<str>, QuickAction)>,
    copied_reset: Option<Task<()>>,
    /// 批量删除后第一页落地时再补拉视图范围。
    refetch_view_after_first_page: bool,
    /// 复用后原地刷新的请求令牌和被复用的记录：落地时它若还是顶行，保留行号，不跟着它跳回顶部。
    reused_refresh: Option<(u64, Arc<str>)>,
    note: Option<NoteEdit>,
    /// 粘贴、复制交给谁做（平台层的粘贴链路，或夹具的替身）。
    host: Rc<dyn ItemHost>,
    freshness: Freshness,
    /// 数据还没追上 core 时按下的 Enter / Mod+数字，第一页落地后执行。
    pending_activation: Option<Activation>,
    activation_timeout: Option<Task<()>>,
    pointer: Pointer,
    /// 预览窗（见 `previewing`）。
    previewing: previewing::Previewing,
    /// 卡片上按下左键后拖动多远算拖出（平台层的拖出接口）。
    drag: DragTracker,
    /// 是否订阅了 core 事件（真实宿主 core）：元数据与排序变化由事件回传，操作回调不再本地补丁；
    /// 夹具与自测 core 没有事件，回调仍自己改列表。
    follows_core: bool,
    reorder: Option<ReorderDrag>,
    reorder_geometry: Rc<RefCell<ReorderGeometry>>,
    reorder_scroll_task: Option<Task<()>>,
    /// 面板可见时对可见文件行做存在性巡检的任务；面板隐藏时置空即取消。
    file_liveness_task: Option<Task<()>>,
    pending_reorder_release: Option<Point<Pixels>>,
    pending_drag_out: Option<Arc<str>>,
    /// 左键按下的卡片；拖出开始时清掉，点击时据此执行单击动作。
    armed_click: Option<Arc<str>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ListIntent> for ClipboardList {}

impl gpui::Focusable for ClipboardList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ClipboardList {
    pub fn new(
        source: Arc<dyn ClipboardSource>,
        host: Rc<dyn ItemHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let images = cx.new(|_| KpImageCache::new());
        let icons = cx.new(|_| KpImageCache::with_capacity(ICON_CACHE_CAPACITY));
        let mut subscriptions = vec![cx.observe(&images, |_, _, cx| cx.notify())];
        subscriptions.push(cx.observe(&icons, |_, _, cx| cx.notify()));
        // 面板的事件实体在面板窗口打开之前就有了，构造时直接订阅。
        if let Some(panel) = cx.try_global::<Panel>() {
            let events = panel.events().clone();
            subscriptions.push(cx.subscribe_in(
                &events,
                window,
                |list, _, event: &PanelEvent, window, cx| list.on_panel_event(*event, window, cx),
            ));
        }

        let settings = source.settings();
        let mut list = Self {
            source,
            model: ListModel::new(),
            controller: ListController::new(),
            layout: LayoutSpec::from_settings(&settings.clipboard.display),
            state: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            focus: cx.focus_handle(),
            window: window.window_handle(),
            images,
            icons,
            thumbnails: HashMap::new(),
            favicons: HashMap::new(),
            rows: Rows::default(),
            visible: false,
            open_anchor: None,
            snapshot: Rc::default(),
            seen_seq: 0,
            placeholders: Rc::default(),
            heights: HeightSamples::default(),
            hints: Hints::default(),
            motion: Motion::default(),
            row_animations: RowAnimations::default(),
            category_slide: Default::default(),
            extra_right: 0.,
            bench: None,
            timing: None,
            rem: window.rem_size(),
            now: Local::now(),
            force_motion: crate::selftest::active()
                && std::env::var_os("KP_FORCE_MOTION").is_some_and(|value| value == "1"),
            delete_policy: DeletePolicy::from_settings(&settings.clipboard.content),
            settings,
            groups: Vec::new(),
            follows_core: false,
            selection: Selection::default(),
            hovered: None,
            hovered_snippet: None,
            key_hints: false,
            footer_status: RefCell::default(),
            copied: None,
            copied_reset: None,
            refetch_view_after_first_page: false,
            reused_refresh: None,
            note: None,
            host,
            freshness: Freshness::default(),
            pending_activation: None,
            activation_timeout: None,
            pointer: Pointer::Moved,
            previewing: previewing::Previewing::default(),
            drag: DragTracker::default(),
            reorder: None,
            reorder_geometry: Rc::default(),
            reorder_scroll_task: None,
            file_liveness_task: None,
            pending_reorder_release: None,
            pending_drag_out: None,
            armed_click: None,
            _subscriptions: subscriptions,
        };
        let request = list.model.reset_and_reload();
        list.fetch(request, cx);

        list
    }

    /// 跟随 core 的记录事件刷新（新记录、清理、导入备份或切换存储位置）和设置变化。
    pub fn follow_core_events(&mut self, events: &Entity<CoreEvents>, cx: &mut Context<Self>) {
        self.follows_core = true;
        let subscription = cx.subscribe(events, |list, _, event: &CoreEvent, cx| {
            let update = match event {
                CoreEvent::SettingsUpdated { settings, .. } => {
                    list.apply_settings((**settings).clone(), cx);
                    return;
                }
                CoreEvent::ClipboardUpserted {
                    id,
                    kind,
                    deduplicated,
                    group_id,
                } => ListUpdate::Upserted {
                    id: Arc::from(id.as_str()),
                    kind: *kind,
                    deduplicated: *deduplicated,
                    group_id: group_id.as_deref().map(Arc::from),
                },
                CoreEvent::ItemMetaChanged { id, change } => ListUpdate::MetaChanged {
                    id: Arc::from(id.as_str()),
                    change: change.clone(),
                },
                CoreEvent::ReorderChanged => ListUpdate::Reordered,
                CoreEvent::ClipboardCleaned { removed } => {
                    ListUpdate::Cleaned { removed: *removed }
                }
                CoreEvent::ClipboardReloaded => ListUpdate::Reloaded,
                CoreEvent::ExtensionsChanged => {
                    // 扩展移除后，缓存的文本预览和操作必须立即消失。
                    list.close_preview(cx);
                    if let Some(request) = list.model.reload_current_range() {
                        list.fetch(request, cx);
                    }
                    return;
                }
                CoreEvent::OcrChanged => ListUpdate::ImageTextChanged,
                CoreEvent::TranslationChanged { id } => {
                    list.refresh_preview_translation(id.as_deref(), cx);
                    ListUpdate::TranslationChanged
                }
                _ => return,
            };
            list.on_update(update, cx);
        });
        self._subscriptions.push(subscription);
    }

    /// 打开跑分计时（自测）。
    pub(super) fn enable_bench(&mut self, bench: Rc<RefCell<Bench>>) {
        self.timing = Some(Rc::default());
        self.bench = Some(bench);
    }

    /// 列表所在的窗口（面板）。
    pub fn window_handle(&self) -> AnyWindowHandle {
        self.window
    }

    pub fn total(&self) -> usize {
        self.model.total()
    }

    /// 是否跟着宿主 core 的事件刷新；夹具与自测 core 为 `false`，操作回调需要自己改列表。
    pub(super) fn follows_core_events(&self) -> bool {
        self.follows_core
    }

    /// 面板显示中（收到 `Shown` 之后、`Hidden` 之前）。
    pub fn visible(&self) -> bool {
        self.visible
    }

    /// 处理 core 的列表变化（新记录、元数据、清理、整体重载）。
    pub fn on_update(&mut self, update: ListUpdate, cx: &mut Context<Self>) {
        if let ListUpdate::MetaChanged { id, change } = update {
            self.apply_meta_changed(&id, &change, cx);
            return;
        }
        let action = self
            .controller
            .on_update(&update, self.visible, self.at_top());
        log::debug!("list update {update:?} -> {action:?}");
        let reset_selection = match action {
            UpdateAction::ReloadNow { reset_selection }
            | UpdateAction::Defer { reset_selection } => reset_selection,
            UpdateAction::RefreshInPlace | UpdateAction::Ignore => false,
        };
        if reset_selection {
            // 清理、导入之后不再勾着可能已经不存在的记录。
            self.selection.reset();
        }
        if action != UpdateAction::Ignore {
            self.freshness.changed();
        }
        match action {
            UpdateAction::ReloadNow { .. } => self.reload(cx),
            UpdateAction::RefreshInPlace => {
                if let Some(request) = self.model.reload_current_range() {
                    self.reused_refresh = match &update {
                        ListUpdate::Upserted {
                            id,
                            deduplicated: true,
                            ..
                        } => Some((request.token, id.clone())),
                        _ => None,
                    };
                    self.fetch(request, cx);
                }
            }
            UpdateAction::Defer { .. } | UpdateAction::Ignore => {}
        }
        cx.notify();
    }

    /// core 发来一条记录的元数据变化：已加载的行就地补丁或移出当前视图；
    /// 置顶与正文变化需要重取当前范围。未加载的行等下次读取拿最新值。
    fn apply_meta_changed(
        &mut self,
        id: &Arc<str>,
        change: &ItemMetaChange,
        cx: &mut Context<Self>,
    ) {
        if self.model.find(id.as_ref()).is_none() {
            return;
        }
        match change {
            ItemMetaChange::Favorite(favorite) => {
                if (self.filter().favorites() && !*favorite)
                    || (self.hides_favorites() && *favorite)
                {
                    self.remove_item(id, cx);
                } else {
                    self.patch_item(id, |item| item.is_favorite = *favorite, cx);
                }
            }
            ItemMetaChange::Pinned(_) => self.refresh_current_range(cx),
            ItemMetaChange::Note {
                note,
                auto_favorited,
            } => {
                if *auto_favorited && self.hides_favorites() {
                    self.remove_item(id, cx);
                    return;
                }
                let note: Option<Arc<str>> = note.as_deref().map(Arc::from);
                let auto_favorited = *auto_favorited;
                self.patch_item(
                    id,
                    |item| {
                        item.note = note;
                        item.is_favorite |= auto_favorited;
                    },
                    cx,
                );
            }
            ItemMetaChange::Group(group_id) => {
                let viewing = self.filter().group_id.clone();
                if viewing.is_some() && viewing.as_deref() != group_id.as_deref() {
                    self.remove_item(id, cx);
                } else {
                    let group_id = group_id.as_deref().map(Arc::from);
                    self.patch_item(id, |item| item.group_id = group_id, cx);
                }
            }
            ItemMetaChange::Content => self.refresh_current_range(cx),
        }
    }

    /// 重取当前可见范围；响应到达前保留旧行，视口锚点按顶行保留。
    pub(super) fn refresh_current_range(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.model.reload_current_range() {
            self.fetch(request, cx);
        }
    }

    /// 面板事件。显示时和退出编辑态时把焦点放回列表：钩子转来的按键（Windows）和 key 窗口收到的
    /// 按键（macOS）都按焦点所在的 key context 匹配，列表的绑定才会生效。
    fn on_panel_event(&mut self, event: PanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            PanelEvent::Shown => {
                self.visible = true;
                self.category_slide = Default::default();
                self.row_animations.highlight = None;
                let anchor = self.open_anchor.take();
                // 清掉显式选中：没有显式选中时当前项是第一个可见行。
                self.controller.on_shown();
                self.pointer = Pointer::Waiting;
                self.motion.reveal = None;
                self.motion.wheel = 0.;
                self.motion.last_frame = None;
                let restored = self.restore_open_anchor(anchor);
                if restored.is_none() {
                    self.controller.set_first_visible(0);
                    self.state.scroll_to(ListOffset {
                        item_ix: 0,
                        offset_in_item: px(0.),
                    });
                }
                // 恢复视口时不在顶部，挂起的第一页刷新留给回到顶部的那一帧；缺首行数据立即重载。
                let at_top = restored.is_none();
                let deferred = at_top && self.controller.take_reload_at_top(true);
                if self.model.total() > 0 && self.model.get(0).is_none() {
                    // 深滚动可淘汰包括置顶行在内的第一页，Enter 必须等它重新加载。
                    self.freshness.changed();
                    self.reload(cx);
                } else if deferred {
                    self.reload(cx);
                }
                window.focus(&self.focus, cx);
                self.start_file_liveness_patrol(cx);
                cx.notify();
            }
            PanelEvent::EditingEnded => {
                if self.note.is_none() {
                    window.focus(&self.focus, cx);
                }
            }
            // 备注框要的编辑态：拿到前台后聚焦输入框；没拿到也聚焦，Esc 仍能关掉备注框。
            PanelEvent::EditingStarted | PanelEvent::EditingRefused => {
                if editing::target(cx) == Some(EditTarget::Note)
                    && let Some(note) = &self.note
                {
                    note.input.focus(window, cx);
                }
            }
            PanelEvent::PopupDismissed => {
                dismiss_menu(window, cx);
            }
            PanelEvent::Hidden => {
                self.visible = false;
                self.file_liveness_task = None;
                self.category_slide = Default::default();
                self.cancel_reorder(cx);
                self.motion.reveal = None;
                self.motion.wheel = 0.;
                self.hovered = None;
                // 面板已经隐藏，还挂着的 Enter 不再执行，开着的右键菜单、预览收起。
                self.pending_activation = None;
                self.activation_timeout = None;
                dismiss_menu(window, cx);
                self.close_preview(cx);
                // 隐藏时退出多选，收起备注框（当作取消）。
                self.selection.exit();
                if self.note.is_some() {
                    close_dialog(window, cx);
                    self.finish_note(false, window, cx);
                }
                // 隐藏即释放（附录 B §5.3）：缩略图位图全部还给图集，行缓存只留第一页和锚点所在页。
                self.images
                    .update(cx, |images, cx| images.clear(Some(window), cx));
                let anchor_index = self.capture_open_anchor();
                self.model.release_rows_keeping(anchor_index);
                // 缩略图路径只是字符串，留着；封顶 512 条。
                if self.thumbnails.len() > THUMBNAIL_PATHS_MAX {
                    self.thumbnails.clear();
                }
            }
        }
    }

    /// 关闭面板时记下顶行记录、行内偏移和筛选指纹；关闭「打开时回到列表顶部」才需要恢复视口。
    fn capture_open_anchor(&mut self) -> Option<usize> {
        self.open_anchor = None;
        if self.settings.clipboard.window.scroll_to_top_on_open {
            return None;
        }
        let top = self.state.logical_scroll_top();
        let id = self.model.get(top.item_ix)?.id.clone();
        let filter = self.controller.filter().clone();
        self.open_anchor = Some(OpenAnchor {
            id,
            offset_in_item: top.offset_in_item,
            filter,
        });
        Some(top.item_ix)
    }

    /// 按打开面板时留下的锚点恢复视口：筛选条件一致且记录仍在缓存中才恢复，返回新行号。
    fn restore_open_anchor(&mut self, anchor: Option<OpenAnchor>) -> Option<usize> {
        if self.settings.clipboard.window.scroll_to_top_on_open {
            return None;
        }
        let anchor = anchor?;
        if anchor.filter != *self.controller.filter() {
            return None;
        }
        let index = self.model.index_of(&anchor.id)?;
        self.state.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: anchor.offset_in_item,
        });
        self.controller.set_first_visible(index);
        Some(index)
    }

    // ---------------------------------------------------------------- 数据

    pub(super) fn fetch(&mut self, request: FetchRequest, cx: &mut Context<Self>) {
        if request.replace {
            self.freshness.first_page_sent(request.token);
        }
        let future = self.source.list(ListQuery {
            offset: request.range.start,
            limit: request.range.len(),
            ..self.view_query()
        });

        cx.spawn(async move |this, cx| {
            let result = future.await;
            this.update(cx, |list, cx| list.on_fetched(request, result, cx))
                .ok();
        })
        .detach();
    }

    fn on_fetched(
        &mut self,
        request: FetchRequest,
        result: anyhow::Result<crate::clipboard::model::list_model::Page>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(page) => {
                // 排序刷新时按顶行 id 保留视口锚点：置顶切换、视口外的复用和后台识别都不能让
                // 正在浏览的卡片跳动。被复用的正是顶行时保留行号，不跟着它跳回顶部。
                let top = self.state.logical_scroll_top();
                let top_id = self.model.get(top.item_ix).map(|item| item.id.clone());
                let reused_top = self.reused_refresh.as_ref().is_some_and(|(token, id)| {
                    *token == request.token && top_id.as_ref() == Some(id)
                });
                let anchor = (request.replace && !self.at_top() && !reused_top)
                    .then_some(top_id)
                    .flatten();
                if let Some(applied) = self.model.apply(&request, page) {
                    self.sync_rows(Some(&applied));
                    if let Some(index) = anchor.and_then(|id| self.model.index_of(&id)) {
                        self.state.scroll_to(ListOffset {
                            item_ix: index,
                            offset_in_item: top.offset_in_item,
                        });
                        self.controller.set_first_visible(index);
                    }
                    if request.replace
                        && request.range.start == 0
                        && std::mem::take(&mut self.refetch_view_after_first_page)
                        && let Some(request) = self.model.refetch_view()
                    {
                        self.fetch(request, cx);
                    }
                    if request.replace {
                        self.freshness.first_page_done(request.token);
                    }
                    self.run_pending_activation(cx);
                }
            }
            Err(err) => {
                log::warn!("list page {:?} could not be loaded: {err:#}", request.range);
                if self.model.fail(&request) {
                    self.sync_rows(None);
                }
                if request.replace {
                    self.freshness.first_page_done(request.token);
                    self.run_pending_activation(cx);
                }
            }
        }
        cx.notify();
    }

    /// 把模型的行数变化同步给 `ListState`。
    fn sync_rows(&mut self, applied: Option<&Applied>) {
        let target = Rows {
            count: self.model.total(),
        };
        let rebuild = applied.is_none_or(|applied| {
            applied.replaced
                && applied.range.start == 0
                && (self.at_top() || self.rows == Rows::default())
        });

        if rebuild {
            // 第一页整体替换且在顶部：重建行表、回到顶部（L4），下一帧按估计行高重新施加 hint。
            self.state.reset(target.count);
            self.state.scroll_to(ListOffset {
                item_ix: 0,
                offset_in_item: px(0.),
            });
            self.motion.reveal = None;
            self.rows = target;
            self.hints.dirty = true;
            self.heights.sampled.clear();
            // 回到了顶部：当前项立刻是新的第一行，不等下一帧的布局快照。
            self.controller.set_first_visible(0);
            return;
        }

        if target.count != self.rows.count {
            if target.count > self.rows.count {
                self.state.splice(
                    self.rows.count..self.rows.count,
                    target.count - self.rows.count,
                );
            } else {
                self.state.splice(target.count..self.rows.count, 0);
            }
            self.rows.count = target.count;
            self.hints.dirty = true;
        }

        if let Some(applied) = applied {
            let start = applied.range.start;
            let end = applied.range.end.min(self.rows.count);
            if start < end {
                self.state.remeasure_items(start..end);
            }
        }
    }

    /// 有新内容时在顶部重拉第一页。
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        let request = self.model.reload();
        self.fetch(request, cx);
    }

    /// 查询条件变了：清空行表、回到顶部、显示加载态后拉第一页。
    fn reload_from_scratch(&mut self, cx: &mut Context<Self>) {
        self.row_animations.highlight = None;
        self.state.reset(0);
        self.state.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        self.rows = Rows::default();
        self.controller.set_first_visible(0);
        *self.snapshot.borrow_mut() = Snapshot::default();
        self.motion.reveal = None;
        self.motion.wheel = 0.;
        self.hints.dirty = true;
        self.heights.sampled.clear();
        let request = self.model.reset_and_reload();
        self.fetch(request, cx);
        cx.notify();
    }

    /// 删除一条后同步（单条删除、在收藏里取消收藏、移出当前分组）。
    pub(super) fn remove_item(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        self.controller.select_after_delete(&self.model, id);
        self.selection.forget(id);
        if self.hovered.as_deref() == Some(id) {
            self.hovered = None;
        }
        let Some(removed) = self.model.remove_by_id(id) else {
            return false;
        };

        if removed.index < self.rows.count {
            self.state.splice(removed.index..removed.index + 1, 0);
            self.rows.count -= 1;
        }
        self.controller.set_first_visible(
            self.state
                .logical_scroll_top()
                .item_ix
                .min(self.rows.count.saturating_sub(1)),
        );
        if let Some(request) = removed.refetch {
            self.fetch(request, cx);
        }
        cx.notify();
        true
    }

    /// 本地合并一条记录的改动，并让它重新测量（收藏、便签等）。
    pub(super) fn patch_item(
        &mut self,
        id: &str,
        patch: impl FnOnce(&mut ListItem),
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let index = self.model.patch_by_id(id, patch)?;
        self.state.remeasure_items(index..index + 1);
        cx.notify();
        Some(index)
    }

    // ---------------------------------------------------------------- 每帧

    /// 系统“减少动画”。自测可以用 `KP_FORCE_MOTION=1` 忽略它，在关了动画的机器上也能量平滑滚动。
    fn reduce_motion(&self, cx: &App) -> bool {
        !self.force_motion && cx.reduce_motion()
    }

    /// 没有正在进行的平滑滚动或露出。
    pub(super) fn motion_idle(&self) -> bool {
        self.motion.reveal.is_none() && self.motion.wheel == 0.
    }

    pub(super) fn at_top(&self) -> bool {
        let top = self.state.logical_scroll_top();
        top.item_ix == 0 && top.offset_in_item <= px(0.5)
    }

    /// 读上一帧的快照：记录平均行高、第一个可见行，按可见范围补数据。
    fn consume_snapshot(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.borrow().clone();
        let fresh = snapshot.seq != self.seen_seq;
        self.seen_seq = snapshot.seq;

        if fresh {
            let placeholders = self.placeholders.borrow();
            for row in &snapshot.rows {
                if !placeholders.contains(&row.ix) {
                    self.heights.add(row.ix, row.height);
                }
            }
            // 跑分已经在本帧开头读过上一段主动滚动的距离。
            self.motion.applied = 0.;
        }

        let top = self.state.logical_scroll_top().item_ix;
        let (first, last) = match (snapshot.rows.first(), snapshot.rows.last()) {
            (Some(_), Some(last)) => (top, last.ix.max(top)),
            _ => (top, top + 10),
        };
        self.controller.set_first_visible(first);

        if self.model.loaded_initial() && self.rows.count > 0 {
            let visible = first..last + 1;
            if let Some(request) = self.model.load_range(visible) {
                self.fetch(request, cx);
            }
        }
    }

    /// L2：首帧布局后、第一页测量后、宽度或行表变化后，按平均行高给未测量的行施加 hint。
    fn apply_hints(&mut self) {
        let width = self.state.viewport_bounds().size.width;
        if width <= px(0.) || self.rows.count == 0 {
            return;
        }

        let measured = self.heights.count >= MIN_HEIGHT_SAMPLES;
        let due = self.hints.dirty
            || self.hints.width.get() != Some(width)
            || (measured && !self.hints.measured);
        if !due {
            return;
        }

        let estimate = self.height_estimate();
        let started = Instant::now();
        // ListState 是 Rc 句柄，对克隆调用 builder 改的是同一份状态。
        let _ = self.state.clone().with_uniform_item_height(px(estimate));
        self.hints.width.set(Some(width));
        self.hints.measured = measured;
        self.hints.dirty = false;
        self.hints.last_apply_us = started.elapsed().as_secs_f64() * 1e6;
        log::debug!(
            "list hints applied: {estimate:.1}px for {} rows (width {width:?}) in {:.0} us",
            self.rows.count,
            self.hints.last_apply_us
        );
    }

    /// 未测量行的估计高度：实测均值（样本够了之后），否则是骨架行高。
    fn height_estimate(&self) -> f32 {
        self.heights
            .mean()
            .filter(|_| self.heights.count >= MIN_HEIGHT_SAMPLES)
            .unwrap_or_else(|| {
                px_rems(self.layout.placeholder_height())
                    .to_pixels(self.rem)
                    .as_f32()
            })
    }

    /// 平滑滚轮、平滑 reveal、跑分驱动：按剩余距离 ×(1−e^{−dt/τ}) 逐帧滚动。
    fn run_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let dt = self
            .motion
            .last_frame
            .map(|last| (now - last).as_secs_f32())
            .unwrap_or(1. / 60.);
        self.motion.last_frame = Some(now);
        self.motion.dt = dt.clamp(0.001, 1. / 60.);
        let fraction = 1. - (-self.motion.dt / TAU_S).exp();

        if let Some(bench) = self.bench.clone()
            && let Some(step) = bench.borrow_mut().drive_step(now)
        {
            self.state.scroll_by(px(step));
            self.motion.applied += step;
            window.request_animation_frame();
        }

        if self.motion.wheel.abs() > 0.5 {
            let tau = wheel_tau(self.settings.clipboard.window.smooth_scroll).unwrap_or(TAU_S);
            let step = eased_step(self.motion.wheel, 1. - (-self.motion.dt / tau).exp());
            self.state.scroll_by(px(step));
            self.motion.applied += step;
            self.motion.wheel -= step;
            window.request_animation_frame();
        } else {
            self.motion.wheel = 0.;
        }

        if let Some(ix) = self.motion.reveal {
            let remaining = self.reveal_distance(ix);
            if remaining.abs() < 0.5 || self.reduce_motion(cx) {
                if remaining.abs() >= 0.5 {
                    self.state.scroll_by(px(remaining));
                    self.motion.applied += remaining;
                }
                self.motion.reveal = None;
            } else {
                let step = eased_step(remaining, fraction);
                self.state.scroll_by(px(step));
                self.motion.applied += step;
                window.request_animation_frame();
            }
        }
    }

    /// 让第 `ix` 行完整露出还要滚多少 px：在同一棵 sum tree 上试算后还原（r2-02 §3.5）。
    fn reveal_distance(&self, ix: usize) -> f32 {
        if self.state.viewport_bounds().size.height <= px(0.) {
            return 0.;
        }

        let saved = self.state.logical_scroll_top();
        let current = -self.state.scroll_px_offset_for_scrollbar().y.as_f32();
        self.state.scroll_to_reveal_item(ix);
        let target = -self.state.scroll_px_offset_for_scrollbar().y.as_f32();
        self.state.scroll_to(saved);

        target - current
    }

    /// 到顶的那一帧消费挂起的刷新（L3）。
    fn consume_reload_at_top(&mut self, cx: &mut Context<Self>) {
        if self.visible && self.controller.take_reload_at_top(self.at_top()) {
            log::debug!("deferred list reload consumed at the top");
            self.reload(cx);
        }
    }

    // ---------------------------------------------------------------- 键盘与指针

    pub(super) fn navigate(&mut self, nav: Nav, cx: &mut Context<Self>) {
        let (outcome, request) = self.controller.navigate(nav, &mut self.model);
        if let Some(request) = request {
            self.fetch(request, cx);
        }
        if let NavOutcome::Moved { index } = outcome {
            self.motion.reveal = Some(index);
        }
        if matches!(outcome, NavOutcome::Moved { .. }) {
            self.preview_follow_active(cx);
        }
        cx.notify();
    }

    /// 把一条记录滚进视口（截图摆场景用）。
    pub(super) fn reveal_item(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.model.index_of(id) {
            self.motion.reveal = Some(index);
            cx.notify();
        }
    }

    /// 停止自测中的平滑定位并恢复捕获前的滚动位置。
    pub(super) fn stop_reveal(&mut self, cx: &mut Context<Self>) {
        self.motion.reveal = None;
        cx.notify();
    }

    /// ↑ / ↓（主窗口的按键转来）。
    pub fn select_previous(&mut self, cx: &mut Context<Self>) {
        self.navigate(Nav::Up, cx);
    }

    pub fn select_next(&mut self, cx: &mut Context<Self>) {
        self.navigate(Nav::Down, cx);
    }

    /// 指针进出卡片：进入时它成为当前项，并显示快捷动作。
    fn hover_card(&mut self, id: &Arc<str>, hovered: bool, cx: &mut Context<Self>) {
        if self.reorder.as_ref().is_some_and(|drag| drag.active) {
            return;
        }
        if hovered {
            if self.pointer == Pointer::Moved {
                self.controller.hover(id);
            }
            self.hovered = Some(id.clone());
        } else if self.hovered.as_ref() == Some(id) {
            self.hovered = None;
        }
        self.preview_hover(id, hovered, cx);
        cx.notify();
    }

    /// 交互自测使用的合成悬停，不读取系统指针位置；仍走正式的悬停预览计时器。
    pub(crate) fn selftest_hover(&mut self, id: &Arc<str>, cx: &mut Context<Self>) {
        // 合成事件没有经过 `pointer_moved`，因此不能依赖真实指针把状态推进到
        // `Moved`；否则预览用例会偶发地在 `preview_hover` 的门槛处直接返回。
        self.pointer = Pointer::Moved;
        self.hover_card(id, true, cx);
    }

    /// 交互自测读取已经绘制卡片的中心点，随后仍通过 GPUI 鼠标事件驱动真实拖动路径。
    pub(crate) fn selftest_card_center(&self, id: &str) -> Option<Point<Pixels>> {
        self.previewing
            .anchors
            .borrow()
            .iter()
            .find(|(anchor, _)| &**anchor == id)
            .map(|(_, bounds)| {
                point(
                    bounds.origin.x + bounds.size.width / 2.,
                    bounds.origin.y + bounds.size.height / 2.,
                )
            })
    }

    /// Read the actual painted reorder overlay for GPUI selftests.
    pub(crate) fn selftest_reorder_measurements(&self) -> Option<ReorderMeasurements> {
        let drag = self.reorder.as_ref()?;
        let geometry = self.reorder_geometry.borrow();
        let source = geometry
            .cards
            .iter()
            .find(|(id, _, _)| id.as_ref() == drag.id.as_ref())
            .map(|(_, _, bounds)| *bounds)
            .or(Some(drag.source_bounds));
        Some((drag.active, source, geometry.ghost, geometry.indicator))
    }

    pub(crate) fn selftest_reorder_active(&self) -> bool {
        self.reorder.as_ref().is_some_and(|drag| drag.active)
    }

    pub(crate) fn selftest_reorder_card_bounds(&self, id: &str) -> Option<Bounds<Pixels>> {
        self.reorder_geometry
            .borrow()
            .cards
            .iter()
            .find(|(candidate, _, _)| candidate.as_ref() == id)
            .map(|(_, _, bounds)| *bounds)
    }

    pub(crate) fn selftest_reorder_indicator_matches_gap(&self) -> Option<bool> {
        let drag = self.reorder.as_ref()?.clone();
        let anchor = drag.anchor?;
        let mut cards: Vec<_> = self
            .reorder_geometry
            .borrow()
            .cards
            .iter()
            .filter(|(_, section, _)| *section == drag.section)
            .cloned()
            .collect();
        cards.sort_by_key(|entry| entry.2.origin.y);
        let index = cards.iter().position(|(id, _, _)| id == &anchor)?;
        let anchor_bounds = cards.get(index)?.2;
        let expected = if drag.after {
            cards
                .get(index + 1)
                .map(|(_, _, next)| (anchor_bounds.bottom() + next.origin.y) / 2.)
                .unwrap_or(anchor_bounds.bottom())
        } else {
            cards
                .get(index.checked_sub(1).unwrap_or(usize::MAX))
                .map(|(_, _, previous)| (previous.bottom() + anchor_bounds.origin.y) / 2.)
                .unwrap_or(anchor_bounds.origin.y)
        };
        let indicator = self.reorder_geometry.borrow().indicator?;
        Some((indicator.origin.y - expected).abs() <= px(2.))
    }

    /// 指针移动：显示后第一次移动只记下位置（可能是系统补发的），离开它超过 [`POINTER_SLOP`]
    /// 才算动过，这时光标下的卡片成为当前项。
    fn pointer_moved(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.previewing.pointer = Some(position);
        match self.pointer {
            Pointer::Moved => {}
            Pointer::Waiting => self.pointer = Pointer::Resting(position),
            Pointer::Resting(rest) => {
                let dx = (position.x - rest.x).as_f32();
                let dy = (position.y - rest.y).as_f32();
                if dx.hypot(dy) <= POINTER_SLOP {
                    return;
                }
                self.pointer = Pointer::Moved;
                if let Some(id) = self.hovered.clone() {
                    self.controller.hover(&id);
                    self.preview_hover(&id, true, cx);
                    cx.notify();
                }
            }
        }
    }

    fn update_reorder_target(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, section)) = self
            .reorder
            .as_ref()
            .map(|drag| (drag.id.clone(), drag.section))
        else {
            return;
        };
        if let Some(drag) = self.reorder.as_mut() {
            drag.pointer = position;
        }
        if position.x < px(0.)
            || position.y < px(0.)
            || position.x > window.bounds().size.width
            || position.y > window.bounds().size.height
        {
            self.reorder = None;
            self.armed_click = None;
            self.drag.release();
            self.drag_out(id, window, cx);
            return;
        }
        let geometry = self.reorder_geometry.borrow();
        let mut cards: Vec<_> = geometry
            .cards
            .iter()
            .filter(|(_, card_section, bounds)| {
                *card_section == section
                    && geometry.area.is_some_and(|area| {
                        bounds.bottom() > area.top() && bounds.top() < area.bottom()
                    })
            })
            .filter(|(card_id, _, _)| card_id.as_ref() != id.as_ref())
            .cloned()
            .collect();
        cards.sort_by_key(|left| left.2.origin.y);
        if let Some(drag) = self.reorder.as_mut() {
            if let Some((anchor, _, _bounds)) = cards
                .iter()
                .find(|(_, _, bounds)| position.y < bounds.origin.y + bounds.size.height / 2.)
            {
                drag.anchor = Some(anchor.clone());
                drag.after = false;
            } else if let Some((anchor, _, _)) = cards.last() {
                drag.anchor = Some(anchor.clone());
                drag.after = true;
            } else {
                drag.anchor = None;
                drag.after = false;
            }
        }
        cx.notify();
    }

    /// 面板可见时启动文件存在性巡检：以 `FILE_LIVENESS_INTERVAL` 为间隔统计可见范围内
    /// 文件行的真实存在性，与缓存不符就局部更新对应卡片。
    /// 任务挂在视图实体上、不绑窗口：面板每次隐藏都会换一个窗口，绑窗口的上下文会让任务在
    /// 第一次 `update_in` 时拿不到窗口而静默退出，看起来就是“巡检没生效”。
    /// 相同任务已挂着时直接复用；面板隐藏时由 `PanelEvent::Hidden` 取消。
    fn start_file_liveness_patrol(&mut self, cx: &mut Context<Self>) {
        if self.file_liveness_task.is_some() {
            return;
        }

        let entity = cx.entity().downgrade();
        self.file_liveness_task = Some(cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor().timer(FILE_LIVENESS_INTERVAL).await;

                // 先从 UI 侧取一趟可见文件行；面板已隐藏或实体已销毁就退出循环。
                let probes = entity
                    .update(cx, |list, _| {
                        if !list.visible {
                            return None;
                        }
                        Some(list.collect_file_liveness_probes())
                    })
                    .unwrap_or(None);
                let Some(probes) = probes else {
                    break;
                };
                if probes.is_empty() {
                    continue;
                }

                // stat 放在后台线程池，避免阻塞 UI 渲染。
                let changes = cx
                    .background_executor()
                    .spawn(async move { file_liveness_changes(&probes) })
                    .await;
                if changes.is_empty() {
                    continue;
                }

                entity
                    .update(cx, |list, cx| {
                        for (id, path, exists) in changes {
                            list.apply_file_exists(&id, &path, exists, cx);
                        }
                    })
                    .ok();
            }
        }));
    }

    /// 当前可见范围（模型下标，半开）：以行表里实际画出来的行为准（含 OVERDRAW 的预排版行）；
    /// 行表还没测量/为空时退回从视口逻辑顶部起算的大致行数，避免首帧前巡检不到任何东西。
    fn visible_rows(&self) -> std::ops::Range<usize> {
        let snapshot = self.snapshot.borrow();
        if let (Some(first), Some(last)) = (snapshot.rows.first(), snapshot.rows.last()) {
            return first.ix..last.ix + 1;
        }
        drop(snapshot);
        let top = self.state.logical_scroll_top().item_ix;
        top..(top + FILE_LIVENESS_FALLBACK_ROWS).min(self.rows.count)
    }

    /// 收集当前可见范围内全部文件行的探针 `(id, path, 缓存里的 exists)`。
    fn collect_file_liveness_probes(&self) -> Vec<(Arc<str>, Arc<str>, bool)> {
        collect_visible_file_probes(&self.model, self.visible_rows())
    }

    /// 把一次 stat 的结论回写文件行：仍按 id + path 定位，避免行序/翻页造成的漂移；
    /// 路径已不在缓存（比如面板隐藏后行被释放）时静默跳过。
    /// 结论与缓存一致时不动模型，省掉一次无意义的行高重测。
    ///
    /// 单图文件记录（`ImagePreview`）的版式由 `files_preview_kind` 决定，光改 `row.exists`
    /// 不够：卡片还会走 `image_body`，继续显示图片缓存里的旧位图。这里按文件是否还在
    /// 把版式在 `ImagePreview` / `List` 之间切换；降级时顺手丢掉该路径的缓存位图。
    fn apply_file_exists(&mut self, id: &str, path: &str, exists: bool, cx: &mut Context<Self>) {
        let Some(item) = self.model.find(id).cloned() else {
            return;
        };
        let changed = item
            .file_rows()
            .iter()
            .any(|row| &*row.path == path && row.exists != exists);
        if !changed {
            return;
        }
        let target_kind = file_preview_kind_after_exists(&item, path, exists);
        self.patch_item(
            id,
            |item| {
                let Some(rows) = item.file_entries.as_mut() else {
                    return;
                };
                let Some(row) = rows.iter_mut().find(|row| &*row.path == path) else {
                    return;
                };
                row.exists = exists;
                if target_kind.is_some() {
                    item.files_preview_kind = target_kind;
                }
            },
            cx,
        );

        if target_kind == Some(FilesPreview::List) {
            let path = std::path::Path::new(path).to_path_buf();
            self.window
                .update(cx, |_, window, cx| {
                    self.images
                        .update(cx, |images, cx| images.forget_path(&path, window, cx));
                })
                .ok();
        }
    }

    fn start_reorder_autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.reorder_scroll_task.is_some() {
            return;
        }
        let entity = cx.entity().downgrade();
        self.reorder_scroll_task = Some(cx.spawn_in(window, async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_running = entity
                    .update_in(cx, |list, window, cx| {
                        let Some(drag) = list.reorder.as_ref() else {
                            return false;
                        };
                        if !drag.active {
                            return drag.active;
                        }
                        let Some(area) = list.reorder_geometry.borrow().area else {
                            return true;
                        };
                        let edge = px(40.);
                        let depth = if drag.pointer.y < area.origin.y + edge {
                            (area.origin.y + edge - drag.pointer.y)
                                .as_f32()
                                .min(edge.as_f32())
                        } else if drag.pointer.y > area.origin.y + area.size.height - edge {
                            (drag.pointer.y - (area.origin.y + area.size.height - edge))
                                .as_f32()
                                .min(edge.as_f32())
                        } else {
                            0.
                        };
                        if depth > 0. {
                            let direction = if drag.pointer.y < area.origin.y + edge {
                                -1.
                            } else {
                                1.
                            };
                            let step = direction * 12. * (depth / edge.as_f32()).max(0.2);
                            list.reorder_geometry.borrow_mut().repaint_requested = false;
                            list.state.scroll_by(px(step));
                            // 这里不在绘制阶段，不能 request_animation_frame（会 panic）；
                            // update_reorder_target 里的 notify 会重绘。
                            list.update_reorder_target(drag.pointer, window, cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_running {
                    break;
                }
            }
        }));
    }

    fn reorder_area_contains(&self, position: Point<Pixels>) -> bool {
        self.reorder_geometry
            .borrow()
            .area
            .is_some_and(|area| area.contains(&position))
    }

    fn cancel_reorder(&mut self, cx: &mut Context<Self>) {
        if self.reorder.take().is_some() {
            self.reorder_scroll_task = None;
            self.drag.release();
            self.armed_click = None;
            self.reorder_geometry.borrow_mut().ghost = None;
            self.reorder_geometry.borrow_mut().indicator = None;
            cx.notify();
        }
    }

    pub(super) fn dismiss_reorder(&mut self, cx: &mut Context<Self>) -> bool {
        if self.reorder.is_some() {
            self.cancel_reorder(cx);
            true
        } else {
            false
        }
    }

    fn commit_reorder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.reorder.take() else {
            return;
        };
        self.reorder_scroll_task = None;
        self.drag.release();
        self.armed_click = None;
        let Some(anchor) = drag.anchor else {
            cx.notify();
            return;
        };
        let original = self.model.index_of(&drag.id);
        let changed = self.model.reorder_local(
            &drag.id,
            &anchor,
            drag.section == ReorderSection::Favorite,
            drag.after,
        );
        if !changed && original.is_some() {
            cx.notify();
            return;
        }
        if let (Some(before), Some(after)) = (original, self.model.index_of(&drag.id)) {
            self.state
                .remeasure_items(before.min(after)..before.max(after) + 1);
        }
        let anchor = if drag.after {
            ReorderAnchor::After(anchor.to_string())
        } else {
            ReorderAnchor::Before(anchor.to_string())
        };
        let selected_id = drag.id.clone();
        let future = self.source.reorder(drag.section, drag.id.clone(), anchor);
        cx.spawn_in(window, async move |list, cx| {
            let result = future.await;
            list.update_in(cx, |list, window, cx| {
                if let Err(err) = result {
                    Self::toast_error("commands:labels.reorder", &err, window, cx);
                    if let Some(request) = list.model.reload_current_range() {
                        list.fetch(request, cx);
                    }
                } else {
                    list.controller.select(&selected_id);
                    if !list.follows_core_events() {
                        list.refresh_current_range(cx);
                    }
                    cx.emit(ListIntent::Changed);
                }
                if original.is_some() {
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// 按下卡片：多选时左键勾选、Shift 连选，并记下拖出的起点（按住
    /// 已勾选的卡片拖动时整组拖出）；否则按住 Ctrl/Cmd 或 Shift 的左键直接进入多选（见
    /// [`Self::begin_selection`]），普通左键选中、记下拖出的起点并预备单击动作（见
    /// [`Self::click_card`]），中键按中键设置执行。
    fn press_card(
        &mut self,
        item: Arc<ListItem>,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        if self.selection.active() {
            if event.button == MouseButton::Left {
                self.controller.select(&item.id);
                if event.modifiers.shift {
                    self.check_range(item, window, cx);
                    return;
                }
                // 已勾选的卡片松开时才取消勾选：按住拖动是把整组拖出去。
                if self.selection.is_checked(&item.id) {
                    self.armed_click = Some(item.id.clone());
                } else {
                    self.toggle_checked(&item, cx);
                }
                self.drag.press(item.id.to_string(), event.position);
            }
            return;
        }

        let id = item.id.clone();
        match event.button {
            MouseButton::Left if event.modifiers.secondary(cx) || event.modifiers.shift => {
                self.begin_selection(item, event.modifiers.shift, window, cx);
            }
            MouseButton::Left => {
                self.controller.select(&id);
                self.drag.press(id.to_string(), event.position);
                let section = if item.is_pinned {
                    Some(ReorderSection::Pinned)
                } else if item.is_favorite
                    && self.controller.filter().range
                        == crate::clipboard::model::filter::Range::Favorite
                {
                    Some(ReorderSection::Favorite)
                } else {
                    None
                };
                let bounds = self
                    .reorder_geometry
                    .borrow()
                    .cards
                    .iter()
                    .find(|(candidate, _, _)| candidate.as_ref() == id.as_ref())
                    .map(|(_, _, bounds)| *bounds);
                self.reorder = (!self.controller.filter().searching())
                    .then_some(section)
                    .flatten()
                    .map(|section| ReorderDrag {
                        id: id.clone(),
                        section,
                        item: item.clone(),
                        pointer: event.position,
                        anchor: None,
                        after: false,
                        active: false,
                        source_bounds: bounds.unwrap_or_else(|| Bounds {
                            origin: event.position,
                            size: gpui::size(px(0.), px(0.)),
                        }),
                        grab_offset: bounds
                            .map(|bounds| event.position.y - bounds.origin.y)
                            .unwrap_or(px(0.)),
                    });
                if self.reorder.is_some() {
                    self.reorder_geometry.borrow_mut().repaint_requested = false;
                }
                self.armed_click = Some(id);
            }
            button @ (MouseButton::Middle
            | MouseButton::Navigate(NavigationDirection::Back)
            | MouseButton::Navigate(NavigationDirection::Forward)) => {
                let key = match button {
                    MouseButton::Middle => MouseKey::Middle,
                    MouseButton::Navigate(NavigationDirection::Back) => MouseKey::Side1,
                    MouseButton::Navigate(NavigationDirection::Forward) => MouseKey::Side2,
                    _ => unreachable!(),
                };
                if let Some(action) = self
                    .settings
                    .clipboard
                    .content
                    .mouse_bindings
                    .action_for(key)
                {
                    self.controller.select(&id);
                    match action {
                        MouseAction::Paste => self.paste_item(id, false, cx),
                        MouseAction::Copy => self.copy(id, false, None, window, cx),
                        // 查看与唤起窗口不在按下阶段执行；查看走双击，唤起由全局钩子处理。
                        MouseAction::View | MouseAction::OpenClipboard => {}
                    }
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// 点击卡片（左键在同一张卡片上按下又松开）：“单击粘贴 / 复制”在没有拖出时执行，“双击粘贴 /
    /// 复制”在第二次点击时执行；多选时只取消按下时就已勾选的那张。
    /// 单击动作不放在按下时：那样拖出图片会先粘贴一次、投放时再贴一次。
    fn click_card(
        &mut self,
        item: Arc<ListItem>,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reorder.as_ref().is_some_and(|drag| drag.active) {
            return;
        }
        let armed = self.armed_click.take().is_some_and(|id| id == item.id);
        if self.selection.active() {
            if armed {
                self.toggle_checked(&item, cx);
            }
            return;
        }

        let id = item.id.clone();
        let bindings = &self.settings.clipboard.content.mouse_bindings;
        let action = if click_count >= 2 {
            bindings.action_for(MouseKey::LeftDoubleClick)
        } else if armed {
            bindings.action_for(MouseKey::LeftClick)
        } else {
            None
        };
        match action {
            Some(MouseAction::Paste) => self.paste_item(id, false, cx),
            Some(MouseAction::Copy) => self.copy(id, false, None, window, cx),
            Some(MouseAction::View) => self.view_item(&item, window, cx),
            Some(MouseAction::OpenClipboard) | None => {}
        }
    }

    pub(super) fn on_wheel_lines(&mut self, lines: f32, cx: &mut Context<Self>) {
        self.close_pointer_preview(cx);
        let distance = -lines * px_rems(WHEEL_LINE).to_pixels(self.rem).as_f32();
        if wheel_tau(self.settings.clipboard.window.smooth_scroll).is_none()
            || self.reduce_motion(cx)
        {
            self.state.scroll_by(px(distance));
        } else {
            self.motion.wheel += distance;
        }
        cx.notify();
    }

    // ---------------------------------------------------------------- 渲染

    /// 一张卡片的图片区状态：已有路径就交给 KpImageCache；图片记录没有缩略图时先向数据源要。
    fn visual(
        &mut self,
        item: &ListItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Visual> {
        let target = card::image_target(item, &self.layout)?;
        let path = match (&target.path, &target.file_name) {
            (Some(path), _) => path.clone(),
            (None, Some(file_name)) => match self.thumbnails.get(file_name).cloned() {
                Some(Thumbnail::Ready(path)) => path,
                Some(Thumbnail::Failed) => return Some(Visual::Failed),
                Some(Thumbnail::Pending) => return Some(Visual::Loading),
                None => {
                    self.request_thumbnail(file_name.clone(), cx);
                    return Some(Visual::Loading);
                }
            },
            (None, None) => return Some(Visual::Failed),
        };

        let scale = window.scale_factor();
        let to_physical = |value: f32| {
            (px_rems(value).to_pixels(self.rem).as_f32() * scale)
                .round()
                .max(1.) as u32
        };
        let key = ImageKey {
            path: path_of(&path),
            modified: target.modified,
            width: to_physical(target.display.width),
            height: to_physical(target.display.height),
            resize: ResizeMode::Exact,
        };

        Some(
            match self
                .images
                .update(cx, |images, cx| images.request(key, window, cx))
            {
                ImageState::Ready(image) => Visual::Ready(image),
                ImageState::Loading => Visual::Loading,
                ImageState::Failed => Visual::Failed,
            },
        )
    }

    /// 链接卡片的网站图标 / 邮箱卡片的服务商图标：按主机缓存，没有时后台向数据源要（首次联网抓取），
    /// 有缓存路径后交给独立的图标缓存按 16 px 加载。
    fn favicon_visual(
        &mut self,
        item: &ListItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Visual> {
        let url: Arc<str> = match item.sub_kind {
            Some(SubKind::Cloud) => Arc::from(kwikpaste_core::clipboard::extract_cloud_drive_url(
                item.summary.as_deref()?,
            )?),
            Some(SubKind::Url) => item.summary.clone()?,
            Some(SubKind::Email) => Arc::from(email_icon_url(item.summary.as_deref()?)?),
            _ => return None,
        };
        let key = favicon_key(&url)?;
        match self.favicons.get(key.as_str()).cloned() {
            Some(Favicon::Ready(path)) => Some(self.icon(&path, 16., window, cx)),
            Some(Favicon::Pending) => Some(Visual::Loading),
            Some(Favicon::Failed) => Some(Visual::Failed),
            None => {
                self.favicons
                    .insert(Arc::from(key.as_str()), Favicon::Pending);
                let key: Arc<str> = Arc::from(key.as_str());
                let future = self.source.favicon(url);
                cx.spawn(async move |this, cx| {
                    let result = future.await;
                    this.update(cx, |list, cx| {
                        let state = match result {
                            Ok(Some(path)) => {
                                Favicon::Ready(Arc::from(path.to_string_lossy().as_ref()))
                            }
                            Ok(None) => Favicon::Failed,
                            Err(err) => {
                                log::warn!("favicon for {key} failed: {err:#}");
                                Favicon::Failed
                            }
                        };
                        list.favicons.insert(key, state);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                Some(Visual::Loading)
            }
        }
    }

    /// 请求一枚按窗口物理尺寸等比缩放的图标；图标缓存独立于隐藏时清空的缩略图缓存。
    /// 来源应用图标是多尺寸 ICO，在当前帧同步取帧解码；文件行图标是 256px PNG，走缓存的后台解码。
    fn icon(
        &mut self,
        path: &str,
        logical_size: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Visual {
        let physical = (px_rems(logical_size).to_pixels(self.rem).as_f32() * window.scale_factor())
            .ceil()
            .max(1.) as u32;
        let key = ImageKey {
            modified: None,
            path: path_of(path),
            width: physical,
            height: physical,
            resize: ResizeMode::Contain,
        };
        if let Some(state) = self.icons.read(cx).peek(&key) {
            return match state {
                ImageState::Ready(image) => Visual::Ready(image),
                ImageState::Loading => Visual::Loading,
                ImageState::Failed => Visual::Failed,
            };
        }

        // 只有来源应用图标（app-icons 下的 ICO）走同步取帧；文件类型图标是 PNG，交给图片缓存后台解码。
        let path_obj = std::path::Path::new(path);
        let is_app_icon = path_obj
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ico"));
        if !is_app_icon {
            return match self
                .icons
                .update(cx, |icons, cx| icons.request(key, window, cx))
            {
                ImageState::Ready(image) => Visual::Ready(image),
                ImageState::Loading => Visual::Loading,
                ImageState::Failed => Visual::Failed,
            };
        }

        let decoded = kwikpaste_core::clipboard::icon::ico_frame_bgra(path_obj, physical).and_then(
            |(width, height, pixels)| super::image_cache::render_image_bgra(width, height, pixels),
        );
        match decoded {
            Ok(image) => {
                self.icons.update(cx, |icons, cx| {
                    icons.insert_ready(key, image.clone(), window, cx)
                });
                Visual::Ready(image)
            }
            Err(err) => {
                log::warn!("app icon {path} could not be decoded: {err:#}");
                self.icons.update(cx, |icons, _| icons.insert_failed(key));
                Visual::Failed
            }
        }
    }

    /// 卡片要的来源应用图标和文件行图标（顺序与 `ListItem::file_rows()` 相同）。
    fn card_icons(
        &mut self,
        item: &ListItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<Visual>, Vec<Option<Visual>>) {
        let app_size = if self.layout.header_row { 14. } else { 16. };
        let app_icon = item
            .source_app_id
            .as_ref()
            .and(item.source_app_icon_path.as_deref())
            .map(|path| self.icon(path, app_size, window, cx));

        let file_icons = if item.kind == ItemKind::Files
            && item.files_preview_kind != Some(FilesPreview::ImagePreview)
        {
            item.file_rows()
                .iter()
                .map(|row| {
                    row.icon_path
                        .as_deref()
                        .map(|path| self.icon(path, 20., window, cx))
                })
                .collect()
        } else {
            Vec::new()
        };

        (app_icon, file_icons)
    }

    fn request_thumbnail(&mut self, file_name: Arc<str>, cx: &mut Context<Self>) {
        self.thumbnails
            .insert(file_name.clone(), Thumbnail::Pending);
        let future = self.source.thumbnail(file_name.clone());

        cx.spawn(async move |this, cx| {
            let result = future.await;
            this.update(cx, |list, cx| {
                let thumbnail = match result {
                    Ok(path) => Thumbnail::Ready(Arc::from(path.to_string_lossy().as_ref())),
                    Err(err) => {
                        log::warn!("thumbnail for {file_name} is unavailable: {err:#}");
                        Thumbnail::Failed
                    }
                };
                list.thumbnails.insert(file_name, thumbnail);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn render_row(
        &mut self,
        index: usize,
        env: &CardEnv<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(item) = self.model.get(index).cloned() else {
            return card::placeholder(env);
        };
        let image = self.visual(&item, window, cx);
        let (app_icon, file_icons) = self.card_icons(&item, window, cx);
        let active = self.controller.is_active(index, &item.id);
        let selecting = self.selection.active();
        let hovered = self.hovered.as_ref() == Some(&item.id);
        let can_delete = self.can_delete(item.is_favorite, item.is_pinned);
        let hint = self
            .key_hints
            .then(|| self.controller.hint_key(index, selecting))
            .flatten()
            .and_then(|digit| {
                effective_panel_keys(&self.settings.shortcuts, PanelAction::PasteNth)
                    .into_iter()
                    .find(|key| key.ends_with(digit))
            })
            .map(|key| {
                crate::clipboard::model::shortcut::display_keystroke(
                    key.strip_prefix("secondary-").unwrap_or(&key),
                )
                .into()
            });
        let copied = self.copied.as_ref().is_some_and(|(id, _)| *id == item.id);
        let effects = self.row_animations.sample(
            &item.id,
            hovered,
            item.is_favorite,
            copied,
            image.as_ref(),
            app_icon.as_ref(),
            window,
        );
        let actions = ((hovered || effects.actions > 0.) && !selecting)
            .then(|| visible_actions(&self.settings.clipboard.content.item_actions, &item))
            .filter(|actions| !actions.is_empty())
            .map(|actions| self.quick_actions(&item, actions, can_delete, effects, cx));
        let checkbox = selecting.then(|| self.checkbox(&item, can_delete));
        let on_snippet = (!selecting && !item.quick_snippets.is_empty()).then(|| {
            let entity = cx.entity().downgrade();
            let target = item.clone();
            let handler: SnippetHandler = Rc::new(move |event, window, cx| {
                entity
                    .update(cx, |list, cx| match event {
                        SnippetEvent::Pick(text) => {
                            list.pick_snippet(target.clone(), text, window, cx)
                        }
                        SnippetEvent::Open(text, kind) => {
                            list.open_snippet(&target.id, &text, kind, cx)
                        }
                        SnippetEvent::Hover {
                            text,
                            kind,
                            hovered,
                        } => list.hover_snippet(&target.id, text, kind, hovered),
                    })
                    .ok();
            });
            handler
        });
        // 链接卡片的正文始终可点；邮箱卡片仍只在按住修饰键时可点。
        let on_link = (!selecting
            && (self.key_hints || matches!(item.sub_kind, Some(SubKind::Cloud | SubKind::Url))))
        .then(|| {
            let entity = cx.entity().downgrade();
            let target = item.clone();
            let handler: LinkHandler = Rc::new(move |window, cx| {
                entity
                    .update(cx, |list, cx| list.open_link(&target, window, cx))
                    .ok();
            });
            handler
        });
        let favicon = self.favicon_visual(&item, window, cx);
        let after_highlight = index
            .checked_sub(1)
            .and_then(|previous| {
                let prior = self.model.get(previous)?;
                Some(card::is_highlighted(
                    self.controller.is_active(previous, &prior.id),
                    self.hovered.as_ref() == Some(&prior.id),
                    selecting && self.selection.is_checked(&prior.id),
                ))
            })
            .unwrap_or(false);
        let state = CardState {
            active,
            hovered,
            effects,
            image,
            app_icon,
            favicon,
            file_icons,
            show_original: hovered && self.settings.clipboard.content.show_original_preview,
            hint,
            checked: selecting && self.selection.is_checked(&item.id),
            favorite: (item.is_favorite || effects.favorite > 0.) && !self.filter().favorites(),
            after_highlight,
            actions,
            checkbox,
            on_snippet,
            on_link,
            position: index + 1,
            set_size: self.model.total(),
            dragged: self
                .reorder
                .as_ref()
                .is_some_and(|drag| drag.active && drag.id == item.id),
            lifted: false,
        };
        let id = item.id.clone();
        let pressed = item.clone();
        let clicked = item.clone();
        let bindings = &self.settings.clipboard.content.mouse_bindings;
        let extra_buttons = bindings.action_for(MouseKey::Middle).is_some()
            || bindings.action_for(MouseKey::Side1).is_some()
            || bindings.action_for(MouseKey::Side2).is_some();
        let extra_buttons = extra_buttons || selecting;
        let anchor = self
            .wants_anchor(&item.id, active)
            .then(|| previewing::anchor_canvas(item.id.clone(), self.previewing.anchors.clone()));

        let reorder_geometry = self.reorder_geometry.clone();
        let reorder_id = item.id.clone();
        let reorder_section = item
            .is_pinned
            .then_some(ReorderSection::Pinned)
            .or_else(|| {
                (item.is_favorite
                    && !item.is_pinned
                    && self.controller.filter().range
                        == crate::clipboard::model::filter::Range::Favorite)
                    .then_some(ReorderSection::Favorite)
            });
        let reorder_canvas = reorder_section.map(|section| {
            canvas(
                move |bounds, window, _| {
                    let mut geometry = reorder_geometry.borrow_mut();
                    geometry
                        .cards
                        .retain(|(id, _, _)| id.as_ref() != reorder_id.as_ref());
                    geometry.cards.push((reorder_id.clone(), section, bounds));
                    if !geometry.repaint_requested {
                        geometry.repaint_requested = true;
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        });

        card::card(env, &item, index, state)
            .children(anchor)
            .children(reorder_canvas)
            .on_hover(cx.listener(move |list, hovered: &bool, _, cx| {
                list.hover_card(&id, *hovered, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let pressed = pressed.clone();
                    move |list, event: &MouseDownEvent, window, cx| {
                        list.press_card(pressed.clone(), event, window, cx);
                    }
                }),
            )
            .when(extra_buttons, |card| {
                card.on_mouse_down(
                    MouseButton::Middle,
                    cx.listener({
                        let pressed = pressed.clone();
                        move |list, event: &MouseDownEvent, window, cx| {
                            list.press_card(pressed.clone(), event, window, cx);
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Navigate(NavigationDirection::Back),
                    cx.listener({
                        let pressed = pressed.clone();
                        move |list, event: &MouseDownEvent, window, cx| {
                            list.press_card(pressed.clone(), event, window, cx);
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Navigate(NavigationDirection::Forward),
                    cx.listener({
                        let pressed = pressed.clone();
                        move |list, event: &MouseDownEvent, window, cx| {
                            list.press_card(pressed.clone(), event, window, cx);
                        }
                    }),
                )
            })
            .on_click(cx.listener(move |list, event: &ClickEvent, window, cx| {
                list.click_card(clicked.clone(), event.click_count(), window, cx);
            }))
            .into_any_element()
    }

    fn render_list_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = theme::semantic(cx);
        let layout = self.layout;
        let env = CardEnv {
            tokens,
            components: theme::components(cx),
            snippet_colors: self
                .settings
                .clipboard
                .display
                .quick_snippet_colors
                .then(|| theme::components(cx).snippet),
            layout: &layout,
            now: self.now,
            reduce_motion: self.reduce_motion(cx),
            translations: self.settings.extensions.translate.show_on_cards,
            category_tags: self.settings.clipboard.category_tags.clone(),
        };
        let index = ix;
        let placeholder = self.model.get(index).is_none();
        if placeholder {
            self.placeholders.borrow_mut().insert(ix);
        }
        let element = self.render_row(index, &env, window, cx);

        if let Some(timing) = &self.timing {
            let mut timing = timing.borrow_mut();
            timing.items_rendered += 1;
            timing.placeholders_rendered += u32::from(placeholder);
        }
        element
    }

    /// 当前项滑动到悬停的卡片：底色在列表下面绘制，命中、快捷键和预览
    /// 始终以实际选中项为准。
    fn moving_highlight(&mut self, window: &Window, now: Instant) -> Option<gpui::Div> {
        let previous = self.row_animations.highlight.take();
        let hovered = self.hovered.as_ref()?;
        let index = self.controller.active_index(&self.model);
        let item = self.model.get(index)?;
        if hovered != &item.id || self.pointer != Pointer::Moved {
            return None;
        }
        let viewport = self.state.viewport_bounds();
        let bounds = self.state.bounds_for_item(index)?;
        let inset = px_rems(self.layout.item_padding_x).to_pixels(window.rem_size());
        let gap = px_rems(self.layout.item_gap).to_pixels(window.rem_size());
        let target = Bounds::from_corners(
            point(inset, bounds.top() - viewport.top() + gap),
            point(
                viewport.size.width - inset,
                bounds.bottom() - viewport.top(),
            ),
        );
        let glide = kwikpaste_ui::motion::Glide::follow(
            previous,
            index,
            target,
            gpui::Axis::Vertical,
            theme::motion::MICRO,
            now,
        );
        self.row_animations.highlight = Some(glide);
        let current = glide.position(now);
        if current == target {
            return None;
        }
        self.row_animations.moving = true;
        window.request_animation_frame();
        Some(
            div()
                .absolute()
                .left(current.left())
                .top(current.top())
                .w(current.size.width)
                .h(current.size.height)
                .when(!self.layout.seamless, |bg| bg.rounded(theme::radius::LG)),
        )
    }
}

/// 滚轮平滑滚动各档的缓动时间常数（秒），约 3τ 走完一格；关闭时为 `None`，每格直接跳到位。
fn wheel_tau(speed: SmoothScroll) -> Option<f32> {
    match speed {
        SmoothScroll::Off => None,
        SmoothScroll::Fast => Some(0.030),
        SmoothScroll::Standard => Some(0.070),
        SmoothScroll::Slow => Some(0.120),
    }
}

/// 指数缓动的一步；不足 1 px 时直接走完，免得尾巴拖很久。
fn eased_step(remaining: f32, fraction: f32) -> f32 {
    let step = remaining * fraction;
    if step.abs() < 1. {
        remaining.signum() * remaining.abs().min(1.)
    } else {
        step
    }
}

impl Render for ClipboardList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_start = Instant::now();
        if self.rem != window.rem_size() {
            // 文字大小（含系统文本缩放）变了：缓存的行高与均值全部作废。
            self.rem = window.rem_size();
            self.state.remeasure();
            self.heights = HeightSamples::default();
            self.hints.dirty = true;
        }
        // 时间标签每帧按当前本地时间算（附录 D §8 第 4 条）；一帧只取一次时钟。
        self.now = Local::now();
        if let Some(timing) = &self.timing {
            *timing.borrow_mut() = FrameTiming {
                render_start: Some(render_start),
                ..FrameTiming::default()
            };
        }
        if let Some(bench) = self.bench.clone() {
            Bench::before_frame(&bench, self, render_start, window, cx);
        }

        self.consume_snapshot(cx);
        if let Some(id) = self.pending_drag_out.take() {
            self.drag_out(id, window, cx);
        }
        if let Some(position) = self.pending_reorder_release.take()
            && self.reorder.as_ref().is_some_and(|drag| drag.active)
        {
            if self.reorder_area_contains(position) {
                self.commit_reorder(window, cx);
            } else {
                self.cancel_reorder(cx);
            }
        }
        self.placeholders.borrow_mut().clear();
        // 卡片位置每帧重记，滚出视口的卡片不留旧位置。
        self.previewing.anchors.borrow_mut().clear();
        let painted_reorder_geometry = self.reorder_geometry.borrow().clone();
        {
            let mut geometry = self.reorder_geometry.borrow_mut();
            geometry.cards.clear();
            geometry.ghost = None;
            geometry.indicator = None;
        }
        self.apply_hints();
        self.run_motion(window, cx);
        let top = self.state.logical_scroll_top();
        self.controller.set_first_visible(top.item_ix);
        // 触控板、滚动条直接修改 ListState，不经过平滑滚轮。
        let position = (top.item_ix, top.offset_in_item);
        let stationary = self
            .motion
            .last_top
            .replace(position)
            .is_none_or(|last| last == position);
        let animate_rows = stationary
            && self.motion_idle()
            && self.visible
            && !self.reduce_motion(cx)
            && !self.selection.active()
            && !self.reorder.as_ref().is_some_and(|drag| drag.active);
        self.row_animations.begin(render_start, animate_rows);
        self.consume_reload_at_top(cx);
        let highlight = if animate_rows && !window.last_input_was_keyboard() {
            self.moving_highlight(window, render_start)
        } else {
            self.row_animations.highlight = None;
            None
        };

        let tokens = theme::semantic(cx);
        let layout = self.layout;
        let env = CardEnv {
            tokens,
            components: theme::components(cx),
            snippet_colors: self
                .settings
                .clipboard
                .display
                .quick_snippet_colors
                .then(|| theme::components(cx).snippet),
            layout: &layout,
            now: self.now,
            reduce_motion: self.reduce_motion(cx),
            translations: self.settings.extensions.translate.show_on_cards,
            category_tags: self.settings.clipboard.category_tags.clone(),
        };

        let empty = self.model.loaded_initial() && self.model.total() == 0;
        let empty_progress = kwikpaste_ui::motion::toggle(
            "clipboard-empty-state",
            empty,
            theme::motion::ENTER,
            window,
            cx,
        );
        let content: AnyElement = if empty {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .window_drag_area()
                .opacity(empty_progress)
                .child(self.render_empty(cx))
                .into_any_element()
        } else {
            let list_element = list(
                self.state.clone(),
                cx.processor(|list, ix, window, cx| list.render_list_item(ix, window, cx)),
            )
            .size_full()
            .into_any_element();
            let entity = cx.entity().downgrade();
            let wheel = canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                        if phase != DispatchPhase::Capture
                            || !bounds.contains(&event.position)
                            || kwikpaste_ui::has_dialog(window, cx)
                            || kwikpaste_ui::menu_open(window)
                        {
                            return;
                        }
                        let Some(entity) = entity.upgrade() else {
                            return;
                        };
                        // 按住 Mod 滚轮（含触控板）停在图片卡片上：缩放预览里的图，不滚动列表。
                        if event.modifiers.secondary(cx)
                            && entity.update(cx, |list, cx| list.wheel_zoom_card(event.delta, cx))
                        {
                            cx.stop_propagation();
                            return;
                        }
                        // 只接管鼠标滚轮的“行”增量；触控板的像素增量（自带惯性）交给列表自己处理。
                        let ScrollDelta::Lines(lines) = event.delta else {
                            return;
                        };
                        entity.update(cx, |list, cx| list.on_wheel_lines(lines.y, cx));
                        cx.stop_propagation();
                    });
                },
            )
            // 不写 top_0 / left_0 时拿到的 bounds 不对，捕获会一直失败（r2-02 §3.6）。
            .absolute()
            .top_0()
            .left_0()
            .size_full();

            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .pr(px(self.extra_right))
                .when_some(highlight, |list, bg| {
                    list.child(bg.bg(theme::components(cx).card_row.active))
                })
                .child(ListFrame::new(
                    list_element,
                    self.state.clone(),
                    self.snapshot.clone(),
                    self.timing.clone(),
                    (self.rows.count > 0).then(|| WidthHint {
                        width: self.hints.width.clone(),
                        estimate: px(self.height_estimate()),
                    }),
                ))
                .child(wheel)
                .child(ListScrollbar::new("clipboard-list-scrollbar", &self.state))
                .into_any_element()
        };

        let reorder_overlay: Vec<AnyElement> = self
            .reorder
            .clone()
            .filter(|drag| drag.active)
            .and_then(|drag| {
                let item = drag.item.clone();
                let (root, area, (source, mut section_cards, mut all_section_cards)) = {
                    let geometry = &painted_reorder_geometry;
                    let root = geometry.root?;
                    let area = geometry.area?;
                    let source = geometry
                        .cards
                        .iter()
                        .find(|(id, _, _)| id.as_ref() == drag.id.as_ref())
                        .map(|(_, _, bounds)| *bounds)
                        .unwrap_or(drag.source_bounds);
                    let cards: Vec<_> = geometry
                        .cards
                        .iter()
                        .filter(|(_, section, _)| *section == drag.section)
                        .filter(|(id, _, _)| id.as_ref() != drag.id.as_ref())
                        .cloned()
                        .collect();
                    let all_cards: Vec<_> = geometry
                        .cards
                        .iter()
                        .filter(|(_, section, _)| *section == drag.section)
                        .cloned()
                        .collect();
                    (root, area, (source, cards, all_cards))
                };
                section_cards.sort_by_key(|left| left.2.origin.y);
                all_section_cards.sort_by_key(|left| left.2.origin.y);
                let ghost_top = (drag.pointer.y - drag.grab_offset)
                    .max(area.origin.y)
                    .min((area.bottom() - source.size.height).max(area.origin.y));
                let local_x = source.origin.x - root.origin.x;
                let local_y = ghost_top - root.origin.y;
                let image = self.visual(&item, window, cx);
                let (app_icon, file_icons) = self.card_icons(&item, window, cx);
                let favicon = self.favicon_visual(&item, window, cx);
                let ghost = card::card(
                    &env,
                    &item,
                    self.model.index_of(&item.id).unwrap_or_default(),
                    CardState {
                        active: false,
                        hovered: false,
                        effects: Effects::settled(false, false, false),
                        image,
                        app_icon,
                        favicon,
                        file_icons,
                        show_original: false,
                        hint: None,
                        checked: false,
                        favorite: false,
                        after_highlight: false,
                        actions: None,
                        checkbox: None,
                        on_snippet: None,
                        on_link: None,
                        position: 1,
                        set_size: 1,
                        dragged: false,
                        lifted: true,
                    },
                )
                .absolute()
                .left(local_x)
                .top(local_y)
                .w(source.size.width)
                .h(source.size.height)
                .opacity(theme::components(cx).reorder.ghost_opacity)
                .into_any_element();
                /*
                 * The source is excluded above. Walking the painted bounds gives
                 * the same slot in card and seamless styles, including variable
                 * image/text heights.
                 */
                let anchor_index = drag
                    .anchor
                    .as_ref()
                    .and_then(|anchor| section_cards.iter().position(|(id, _, _)| id == anchor));
                let indicator_y = anchor_index
                    .and_then(|index| {
                        let anchor_id = section_cards.get(index)?.0.clone();
                        let all_index = all_section_cards
                            .iter()
                            .position(|(id, _, _)| id == &anchor_id)?;
                        let anchor_bounds = all_section_cards.get(all_index)?.2;
                        if drag.after {
                            Some(
                                all_section_cards
                                    .get(all_index + 1)
                                    .map(|(_, _, next)| {
                                        (anchor_bounds.bottom() + next.origin.y) / 2.
                                    })
                                    .unwrap_or(anchor_bounds.bottom()),
                            )
                        } else {
                            Some(
                                all_section_cards
                                    .get(all_index.checked_sub(1).unwrap_or(usize::MAX))
                                    .map(|(_, _, previous)| {
                                        (previous.bottom() + anchor_bounds.origin.y) / 2.
                                    })
                                    .unwrap_or(anchor_bounds.origin.y),
                            )
                        }
                    })
                    .unwrap_or(ghost_top);
                let indicator_card = anchor_index
                    .and_then(|index| {
                        section_cards.get(index).and_then(|(id, _, _)| {
                            all_section_cards
                                .iter()
                                .find(|(candidate, _, _)| candidate == id)
                                .map(|(_, _, bounds)| *bounds)
                        })
                    })
                    .or_else(|| section_cards.last().map(|(_, _, bounds)| *bounds))
                    .unwrap_or(source);
                let left_inset = px_rems(
                    self.layout.item_padding_x
                        + self.layout.card_padding_x
                        + if self.layout.header_row {
                            0.
                        } else {
                            16. + self.layout.body_gap
                        },
                )
                .to_pixels(self.rem);
                let right_inset = px_rems(self.layout.item_padding_x + self.layout.card_padding_x)
                    .to_pixels(self.rem);
                let indicator_left = indicator_card.origin.x + left_inset;
                let indicator_width =
                    (indicator_card.size.width - left_inset - right_inset).max(px(0.));
                let indicator_y = indicator_y.max(area.top()).min(area.bottom() - px(2.));
                let indicator_local_y = indicator_y - root.origin.y;
                let indicator = div()
                    .absolute()
                    .left(indicator_left - root.origin.x)
                    .top(indicator_local_y)
                    .w(indicator_width)
                    .h(px(2.))
                    .bg(tokens.accent.solid)
                    .into_any_element();
                let mut geometry = self.reorder_geometry.borrow_mut();
                geometry.ghost = Some(Bounds {
                    origin: point(source.origin.x, ghost_top),
                    size: source.size,
                });
                geometry.indicator = Some(Bounds {
                    origin: point(indicator_left, indicator_y),
                    size: gpui::size(indicator_width, px(2.)),
                });
                Some(vec![ghost, indicator])
            })
            .unwrap_or_default();

        let geometry = self.reorder_geometry.clone();
        let event_entity = cx.entity().downgrade();
        let root_bounds = canvas(
            move |bounds, _, _| {
                geometry.borrow_mut().root = Some(bounds);
            },
            move |_, _, window, _| {
                let move_entity = event_entity.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    if let Some(entity) = move_entity.upgrade() {
                        entity.update(cx, |list, cx| {
                            let Some(drag) = list.reorder.as_ref() else {
                                return;
                            };
                            let outside = event.position.x < px(0.)
                                || event.position.y < px(0.)
                                || event.position.x > window.bounds().size.width
                                || event.position.y > window.bounds().size.height;
                            let crossed = list.drag.crossed_threshold(event, window);
                            if event.pressed_button != Some(MouseButton::Left) {
                                list.reorder = None;
                                list.armed_click = None;
                                list.drag.release();
                                list.reorder_scroll_task = None;
                                cx.notify();
                            } else if (drag.active || crossed) && outside {
                                let id = drag.id.clone();
                                list.reorder = None;
                                list.armed_click = None;
                                list.drag.release();
                                list.reorder_scroll_task = None;
                                list.pending_drag_out = Some(id);
                                cx.notify();
                            }
                        });
                    }
                });
                let up_entity = event_entity.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _window, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    if let Some(entity) = up_entity.upgrade() {
                        entity.update(cx, |list, cx| {
                            if list.reorder.as_ref().is_some_and(|drag| drag.active) {
                                list.pending_reorder_release = Some(event.position);
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let area_geometry = self.reorder_geometry.clone();
        let area_bounds = canvas(
            move |bounds, _, _| {
                area_geometry.borrow_mut().area = Some(bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let (slide_opacity, slide_offset) = self.category_slide.sample(window, cx);
        let content = div()
            .relative()
            .left(px(slide_offset))
            .when(slide_opacity < 1., |el| el.opacity(slide_opacity))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(content);
        let list_area = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(content)
            .child(area_bounds);

        let root = div()
            .id("clipboard-list")
            .role(Role::ListBox)
            .aria_label(crate::i18n::t("clipboard:accessibility.list"))
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|list, event: &MouseMoveEvent, window, cx| {
                if let Some(reorder) = list.reorder.as_ref()
                    && (reorder.active || list.drag.crossed_threshold(event, window))
                {
                    if let Some(reorder) = list.reorder.as_mut() {
                        reorder.active = true;
                    }
                    list.armed_click = None;
                    list.close_preview(cx);
                    list.start_reorder_autoscroll(window, cx);
                    list.update_reorder_target(event.position, window, cx);
                    return;
                }
                list.pointer_moved(event.position, cx);
                // 在卡片上按住左键拖过系统阈值：拖出这条记录。
                if let Some(id) = list.drag.moved(event, window) {
                    list.armed_click = None;
                    list.drag_out(Arc::from(id), window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|list, event: &MouseUpEvent, window, cx| {
                    if list.reorder.as_ref().is_some_and(|drag| drag.active) {
                        if list.reorder_area_contains(event.position) {
                            list.commit_reorder(window, cx);
                        } else {
                            list.cancel_reorder(cx);
                        }
                    } else {
                        list.reorder = None;
                        list.drag.release();
                    }
                }),
            )
            // 按住空格预览当前项；「查看」仍是默认 Shift+空格时也在这里处理（钩子转来的空格按下、松开）。
            .on_key_down(cx.listener(|list, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && list.reorder.is_some() {
                    list.cancel_reorder(cx);
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key != "space" {
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                if !modifiers.modified() {
                    list.preview_space(true, cx);
                    cx.stop_propagation();
                } else if modifiers == gpui::Modifiers::shift()
                    && effective_panel_keys(&list.settings.shortcuts, PanelAction::ViewImage)
                        .iter()
                        .any(|key| key == "shift-space")
                {
                    if let Some(item) = list.active_item() {
                        list.view_item(&item, window, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(|list, event: &KeyUpEvent, _, cx| {
                if event.keystroke.key == "space" {
                    list.preview_space(false, cx);
                    cx.stop_propagation();
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .text_color(tokens.text.primary)
            .child(root_bounds)
            .child(list_area)
            .children(reorder_overlay)
            .child(self.render_footer(cx));
        let entity = cx.entity().downgrade();
        let root = context_menu(root, move |_, cx| {
            entity
                .update(cx, |list, cx| list.context_menu_entries(cx))
                .unwrap_or_default()
        });

        match &self.timing {
            Some(timing) => {
                let bench = self.bench.clone();
                let on_painted: Option<PaintedCallback> = bench.map(|bench| {
                    let callback: PaintedCallback = Box::new(move |timing| {
                        bench.borrow_mut().after_paint(timing);
                    });
                    callback
                });
                FrameTimer::new(root, timing.clone(), on_painted).into_any_element()
            }
            None => root,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        FileProbe, collect_visible_file_probes, file_liveness_changes,
        file_preview_kind_after_exists,
    };
    use crate::clipboard::model::{
        item::{FilesPreview, ListItem},
        list_model::{ListModel, Page},
    };

    fn file_item(id: &str, rows: &[(&str, bool)]) -> ListItem {
        let entries: Vec<_> = rows
            .iter()
            .map(|(path, exists)| {
                serde_json::json!({
                    "path": path,
                    "name": path,
                    "exists": exists,
                })
            })
            .collect();
        let value = serde_json::json!({
            "id": id,
            "kind": "files",
            "isFavorite": false,
            "isPinned": false,
            "isSensitive": false,
            "platform": "windows",
            "createdAt": "2026-01-01T00:00:00Z",
            "filesPreviewKind": "list",
            "fileEntries": entries,
        });
        serde_json::from_value(value).expect("valid file item")
    }

    fn text_item(id: &str) -> ListItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "kind": "text",
            "isFavorite": false,
            "isPinned": false,
            "isSensitive": false,
            "platform": "windows",
            "createdAt": "2026-01-01T00:00:00Z",
        }))
        .expect("valid text item")
    }

    fn model_with(items: Vec<ListItem>) -> ListModel {
        let mut model = ListModel::new();
        let request = model.reset_and_reload();
        let total = items.len();
        let page = Page {
            items: items.into_iter().map(std::sync::Arc::new).collect(),
            total,
        };
        model.apply(&request, page).expect("current token");
        model
    }

    /// 每条用例独立的临时目录，避免并行测试互相踩文件。
    fn temp_dir(name: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "kwikpaste-file-liveness-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn probes_cover_only_files_items_in_range() {
        let model = model_with(vec![
            text_item("t0"),
            file_item("f1", &[("C://a.txt", true), ("C://b.txt", false)]),
            text_item("t2"),
            file_item("f3", &[("C://c.txt", true)]),
        ]);

        let probes = collect_visible_file_probes(&model, 1..3);
        assert_eq!(
            probes
                .iter()
                .map(|(id, path, exists)| (id.as_ref(), path.as_ref(), *exists))
                .collect::<Vec<_>>(),
            vec![("f1", "C://a.txt", true), ("f1", "C://b.txt", false)]
        );

        assert!(collect_visible_file_probes(&model, 5..9).is_empty());
    }

    #[test]
    fn changes_only_report_rows_whose_exists_flipped() {
        let dir = temp_dir("changes");
        let present = dir.join("present.txt");
        let missing = dir.join("missing.txt");
        std::fs::write(&present, "x").expect("write file");

        let probes: Vec<FileProbe> = vec![
            ("f1".into(), present.to_string_lossy().as_ref().into(), true),
            ("f1".into(), missing.to_string_lossy().as_ref().into(), true),
            ("f2".into(), present.to_string_lossy().as_ref().into(), true),
            (
                "f2".into(),
                missing.to_string_lossy().as_ref().into(),
                false,
            ),
        ];
        let changes = file_liveness_changes(&probes);
        let mut changes: Vec<_> = changes
            .iter()
            .map(|(id, path, exists)| (id.as_ref(), path.as_ref(), *exists))
            .collect();
        changes.sort();
        assert_eq!(
            changes,
            vec![("f1", missing.to_string_lossy().as_ref(), false)]
        );

        // 删除后同一份探针要报出 true -> false。
        std::fs::remove_file(&present).expect("remove file");
        let probes: Vec<FileProbe> =
            vec![("f2".into(), present.to_string_lossy().as_ref().into(), true)];
        let changes = file_liveness_changes(&probes);
        assert_eq!(changes.len(), 1);
        assert!(!changes[0].2);

        std::fs::remove_dir_all(&dir).ok();
    }

    fn single_image_item(id: &str, path: &str, exists: bool, kind: FilesPreview) -> ListItem {
        let value = serde_json::json!({
            "id": id,
            "kind": "files",
            "isFavorite": false,
            "isPinned": false,
            "isSensitive": false,
            "platform": "windows",
            "createdAt": "2026-01-01T00:00:00Z",
            "filesPreviewKind": if kind == FilesPreview::ImagePreview { "imagePreview" } else { "list" },
            "fileEntries": [{
                "path": path,
                "name": path,
                "exists": exists,
                "fileCategory": "image",
            }],
        });
        serde_json::from_value(value).expect("valid single image item")
    }

    #[test]
    fn single_image_preview_demotes_when_file_missing() {
        let item = single_image_item("p1", "C:/pics/a.png", false, FilesPreview::ImagePreview);
        // 文件没了：图片卡片降级为文件列表，文件名才能画删除线。
        assert_eq!(
            file_preview_kind_after_exists(&item, "C:/pics/a.png", false),
            Some(FilesPreview::List)
        );
        // 多文件 / 普通记录没有版式可切。
        let multi = file_item("m1", &[("C:/a.png", false), ("C:/b.txt", true)]);
        assert_eq!(
            file_preview_kind_after_exists(&multi, "C:/a.png", false),
            None
        );
        let text = text_item("t1");
        assert_eq!(
            file_preview_kind_after_exists(&text, "C:/a.png", false),
            None
        );
    }

    #[test]
    fn single_image_preview_promotes_when_file_returns() {
        let item = single_image_item("p2", "C:/pics/a.png", true, FilesPreview::List);
        assert_eq!(
            file_preview_kind_after_exists(&item, "C:/pics/a.png", true),
            Some(FilesPreview::ImagePreview)
        );
        // 普通（非图片）单文件不会升级成图片预览。
        let doc = file_item("d1", &[("C:/docs/a.pdf", true)]);
        assert_eq!(
            file_preview_kind_after_exists(&doc, "C:/docs/a.pdf", true),
            None
        );
    }
}
