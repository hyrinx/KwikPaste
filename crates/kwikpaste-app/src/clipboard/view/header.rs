//! 主窗口头部：logo、占满剩余宽度的搜索框、固定窗口。
//! 偏好设置入口在页脚。
//!
//! 搜索框走平台层的编辑态：在输入框上按下鼠标请求 `BeginEditing(Mouse)`，`EditingStarted` 之后
//! 才真正能打字（Windows 上面板此时才是前台窗口）。输入 200 ms 防抖、去掉首尾空白后交给列表；
//! 输入法组字期间不触发（[`kwikpaste_ui::TextInput::on_event_in`]）。
//!
//! 搜索框右端的漏斗打开筛选菜单（时间、来源应用、类型），选中的条件以标签排在搜索图标后面，
//! 点 × 或在空输入框里按 Backspace 移除。点漏斗和标签不进入编辑态（见 [`Header::press_search`]）。

use std::{cell::RefCell, f32::consts::FRAC_PI_4, rc::Rc, sync::Arc, time::Duration};

use chrono::{Datelike as _, Local, NaiveDate, Weekday};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, DispatchPhase, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, TextRun, WeakEntity, Window,
    canvas, div, point, prelude::FluentBuilder as _, px, radians,
};
use kwikpaste_core::settings::PanelAction;
use kwikpaste_ui::{
    Glyph, Icon, IconButtonLook as Look, IconName, Input, KpStyled as _, MenuCalendar, MenuEntry,
    MenuItem, MenuTrigger, PopoverPanel, Submenu, TextInput, TextInputEvent,
    calendar_popover_content, icon_button, motion,
    theme::{self, TextSize, space},
};

use super::{
    SEARCH_CONTEXT,
    card::tag_emoji,
    image_cache::{ImageKey, ImageState, KpImageCache, ResizeMode, path_of},
};
use crate::{
    clipboard::model::filter::{FilterType, Period, SearchFilters, SourceApp},
    i18n::{self, t, t_args},
    platform::{EditTrigger, window_drag::WindowDragArea as _},
};

/// 搜索框里最多直接显示几个筛选标签，其余合成一个 `+N`；宽度不够时显示得更少（见 [`Header::fit_chips`]）。
const VISIBLE_CHIPS: usize = 2;
/// 标签文字的最大宽度（space 单位）。
const CHIP_LABEL_MAX: f32 = 18.;
/// 框选超过这个像素距离才算拖动（否则当作点选）。
const TYPE_DRAG_THRESHOLD: Pixels = px(4.);

/// 一次框选的基调：由起点处类型的选中状态决定，拖动过程只按基调增或删、不反转。
enum DragMode {
    Add,
    Remove,
}

/// 类型弹窗里的框选拖动：起点、当前点、是否已超出点选阈值，以及本次框选的基调。
struct TypeDrag {
    start: Point<Pixels>,
    current: Point<Pixels>,
    moved: bool,
    mode: DragMode,
}

impl TypeDrag {
    /// 当前框选矩形（起点与当前点规整成左上 / 右下）。
    fn rect(&self) -> Bounds<Pixels> {
        Bounds::from_corners(
            point(
                self.start.x.min(self.current.x),
                self.start.y.min(self.current.y),
            ),
            point(
                self.start.x.max(self.current.x),
                self.start.y.max(self.current.y),
            ),
        )
    }
}

/// 弹窗里每个类型块的最新绘制边界，由 canvas paint 回调写入，框选命中测试用。
type TileBounds = Rc<RefCell<Vec<(FilterType, Bounds<Pixels>)>>>;
/// 弹窗内容区自身的边界，框选矩形相对它定位。
type PanelBounds = Rc<RefCell<Option<Bounds<Pixels>>>>;
/// 放不下整个标签时，截断后的文字至少要有这么宽，否则合进 `+N`（space 单位）。
const CHIP_LABEL_MIN: f32 = 6.;
/// 标签里文字以外的宽度：左内边距 2、间距 0.5、× 4、右内边距 0.5（space 单位，同 [`Header::render_chip`]）。
const CHIP_CHROME: f32 = 7.;
/// 搜索框里给输入文字留的最小宽度，输入后出现的清空按钮也在这里面（space 单位）。
const MIN_TYPING: f32 = 12.;
/// 菜单里应用图标的边长（设计 px）。
const APP_ICON: f32 = 16.;

/// 防抖 200 ms。
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);

/// 搜索框当前服务的页面：占位文案与后缀控件随它切换。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchMode {
    /// 剪贴板列表（默认）：占位文案搜剪贴板，带筛选菜单。
    #[default]
    Clipboard,
    /// 表情选择器：筛表情。
    Emoji,
    /// 颜文字页面：筛颜文字。
    Kaomoji,
}

/// 头部发给主窗口的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderEvent {
    /// 防抖后的搜索词（已去掉首尾空白）。
    Keyword(Arc<str>),
    /// 在输入框上按下了鼠标，要进入编辑态。
    RequestEditing(EditTrigger),
    TogglePin,
    /// 点击左上角布局按钮：在单栏 / 双栏之间切换。
    ToggleLayout,
    /// 筛选条件变了。
    Filters(SearchFilters),
}

/// 搜索框里的一个筛选标签。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Chip {
    Period(Period),
    App(SourceApp),
    Type(FilterType),
}

impl Chip {
    fn label(&self) -> SharedString {
        match self {
            Self::Period(period) => period_label(period),
            Self::App(app) => SharedString::from(app.name.to_string()),
            Self::Type(kind) => type_label(*kind),
        }
    }

    fn remove_from(&self, filters: &mut SearchFilters) {
        match self {
            Self::Period(_) => filters.period = Period::default(),
            Self::App(app) => filters.toggle_app(app.clone()),
            Self::Type(kind) => filters.toggle_type(*kind),
        }
    }
}

/// 注册类型弹窗的框选监听（canvas paint 阶段调用，弹窗每帧重渲染时重新注册）：
/// 在弹窗内按下开始框选，按住移动时把矩形覆盖到的类型按基调并入或移出选择，松手收尾。
/// 基调由起点处类型的选中状态决定；监听挂在窗口上，所以指针拖出弹窗、甚至拖到列表上也能继续框选。
fn register_type_drag_listeners(
    header: &WeakEntity<Header>,
    tile_bounds: TileBounds,
    panel_bounds: PanelBounds,
    window: &mut Window,
) {
    let down_header = header.clone();
    let down_bounds = panel_bounds.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let in_panel = down_bounds
            .borrow()
            .is_some_and(|bounds| bounds.contains(&event.position));
        if !in_panel {
            return;
        }
        let Some(header) = down_header.upgrade() else {
            return;
        };
        header.update(cx, |header, cx| {
            // 基调看起点处的类型：已选中则本次框选=取消，未选中（或起点不在块上）则并入。
            let mode = header
                .type_tile_bounds
                .borrow()
                .iter()
                .find(|(_, bounds)| bounds.contains(&event.position))
                .map_or(DragMode::Add, |(kind, _)| {
                    if header.filters.types.contains(kind) {
                        DragMode::Remove
                    } else {
                        DragMode::Add
                    }
                });
            header.type_drag = Some(TypeDrag {
                start: event.position,
                current: event.position,
                moved: false,
                mode,
            });
            header.suppress_tile_click = false;
            cx.notify();
        });
    });

    let move_header = header.clone();
    let move_bounds = tile_bounds.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase != DispatchPhase::Capture || !event.dragging() {
            return;
        }
        let Some(header) = move_header.upgrade() else {
            return;
        };
        header.update(cx, |header, cx| {
            let Some(drag) = header.type_drag.as_mut() else {
                return;
            };
            drag.current = event.position;
            if !drag.moved
                && ((drag.current.x - drag.start.x).abs() > TYPE_DRAG_THRESHOLD
                    || (drag.current.y - drag.start.y).abs() > TYPE_DRAG_THRESHOLD)
            {
                drag.moved = true;
            }
            if drag.moved {
                let rect = drag.rect();
                // 只按基调增或删、不反转：松手时统一交给列表查询一次。
                let remove = matches!(drag.mode, DragMode::Remove);
                for (kind, bounds) in move_bounds.borrow().iter() {
                    if !rect.intersects(bounds) {
                        continue;
                    }
                    if remove {
                        header.filters.types.retain(|seen| seen != kind);
                    } else if !header.filters.types.contains(kind) {
                        header.filters.types.push(*kind);
                    }
                }
                cx.notify();
            }
        });
    });

    let up_header = header.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let Some(header) = up_header.upgrade() else {
            return;
        };
        header.update(cx, |header, cx| header.finish_type_drag(cx));
    });
}

/// 标签按时间、应用、类型的顺序排列。
fn chips(filters: &SearchFilters) -> Vec<Chip> {
    (!filters.period.is_empty())
        .then(|| Chip::Period(filters.period.clone()))
        .into_iter()
        .chain(filters.apps.iter().cloned().map(Chip::App))
        .chain(filters.types.iter().copied().map(Chip::Type))
        .collect()
}

/// 指定的某天按偏好页概览的日期写法：今年的只写月日。
fn period_label(period: &Period) -> SharedString {
    let days = period.days();
    match days {
        [day] => {
            let format = if day.year() == Local::now().date_naive().year() {
                "%m/%d"
            } else {
                "%Y-%m-%d"
            };
            day.format(format).to_string().into()
        }
        [first, .., last] => format!("{}–{}", first.format("%m/%d"), last.format("%m/%d")).into(),
        [] => SharedString::default(),
    }
}

/// 类型标签里的文字，与卡片分类标签同源（`clipboard:types.*`）。
fn type_label(kind: FilterType) -> SharedString {
    t(&format!("clipboard:types.{}", type_key(kind)))
}

/// [`FilterType`] 在 `clipboard:types` 文案里的键：链接与网盘各有独立文案。
fn type_key(kind: FilterType) -> &'static str {
    match kind {
        FilterType::Link => "url",
        FilterType::Cloud => "cloud",
        FilterType::Email => "email",
        FilterType::Color => "color",
        FilterType::Path => "path",
        FilterType::Image => "image",
        FilterType::Video => "video",
        FilterType::Audio => "audio",
        FilterType::Document => "document",
        FilterType::Archive => "archive",
        FilterType::Code => "code",
        FilterType::Executable => "executable",
        FilterType::Font => "font",
        FilterType::Design => "design",
        FilterType::Files => "files",
        FilterType::Directory => "directory",
    }
}

/// 类型的分类标签颜色（前景、淡色底）：用户自定义色优先，否则取主题默认。
fn type_palette(
    cx: &App,
    kind: FilterType,
    settings: &kwikpaste_core::settings::CategoryTags,
) -> (gpui::Hsla, gpui::Hsla) {
    let components = theme::components(cx);
    let default = match kind {
        FilterType::Link => components.kind_tag.link,
        FilterType::Cloud => components.kind_tag.cloud,
        FilterType::Email => components.kind_tag.email,
        FilterType::Color => components.kind_tag.color,
        FilterType::Path => components.kind_tag.path,
        FilterType::Image => components.kind_tag.image,
        FilterType::Video => components.kind_tag.video,
        FilterType::Audio => components.kind_tag.audio,
        FilterType::Document => components.kind_tag.document,
        FilterType::Archive => components.kind_tag.archive,
        FilterType::Code => components.kind_tag.code,
        FilterType::Executable => components.kind_tag.executable,
        FilterType::Font => components.kind_tag.font,
        FilterType::Design => components.kind_tag.design,
        FilterType::Files => components.kind_tag.files,
        FilterType::Directory => components.kind_tag.directory,
    };
    if let Some(custom) = settings.color(kind).and_then(theme::css_color) {
        return (custom.opacity(0.12), custom);
    }
    (default.background, default.foreground)
}

/// 菜单项：点击时按 `change` 改筛选条件。勾选项不带图标，左侧才显示勾选标记。
fn filter_item(
    header: &WeakEntity<Header>,
    label: SharedString,
    checked: bool,
    change: impl Fn(&mut SearchFilters) + 'static,
) -> MenuItem {
    let header = header.clone();

    MenuItem::new(label, move |_, cx| {
        header
            .update(cx, |header, cx| header.change_filters(&change, cx))
            .ok();
    })
    .checked(checked)
}

/// 筛选菜单：时间（单选）、来源应用和类型（多选）三个子菜单，加清除筛选。
fn filter_menu(header: &WeakEntity<Header>, window: &mut Window, cx: &mut App) -> Vec<MenuEntry> {
    let Some(entity) = header.upgrade() else {
        return Vec::new();
    };
    let (filters, apps, icons) = {
        let header = entity.read(cx);
        (
            header.filters.clone(),
            header.apps.clone(),
            header.icons.clone(),
        )
    };

    let apps: Vec<MenuEntry> = if apps.is_empty() {
        vec![
            MenuItem::new(t("clipboard:filter.noApps"), |_, _| {})
                .disabled(true)
                .into(),
        ]
    } else {
        apps.into_iter()
            .map(|app| {
                let image = app.icon_path.as_deref().and_then(|path| {
                    let key = Header::icon_key(path, window);
                    match icons.update(cx, |icons, cx| icons.request(key, window, cx)) {
                        ImageState::Ready(image) => Some(image),
                        ImageState::Loading | ImageState::Failed => None,
                    }
                });
                let checked = filters.apps.iter().any(|it| it.ids == app.ids);
                let label = SharedString::from(app.name.to_string());

                filter_item(header, label, checked, move |filters| {
                    filters.toggle_app(app.clone())
                })
                .image(image)
                .image_placeholder(IconName::AppWindow)
                .into()
            })
            .collect()
    };
    let clear = filter_item(header, t("clipboard:filter.clear"), false, |filters| {
        *filters = SearchFilters::default()
    })
    .icon(IconName::FilterX)
    .disabled(filters.is_empty());

    // 一级项直接写出当前选了什么：不用逐个展开子菜单才知道哪里生效。
    let with_value = |key: &str, value: Option<SharedString>| -> SharedString {
        match value {
            Some(value) => format!("{} · {value}", t(key)).into(),
            None => t(key),
        }
    };
    let count = |count: usize| (count > 0).then(|| SharedString::from(count.to_string()));
    let open_panel = {
        let header = header.clone();
        MenuItem::new(
            with_value("clipboard:filter.type", count(filters.types.len())),
            move |_, cx| {
                header
                    .update(cx, |header, cx| header.set_type_panel_open(true, cx))
                    .ok();
            },
        )
        .icon(IconName::Shapes)
        .into()
    };

    vec![
        {
            let header = header.clone();
            MenuItem::new(
                with_value(
                    "clipboard:filter.time",
                    (!filters.period.is_empty()).then(|| period_label(&filters.period)),
                ),
                move |_, cx| {
                    header
                        .update(cx, |header, cx| header.set_time_panel_open(true, cx))
                        .ok();
                },
            )
            .icon(IconName::Clock)
            .into()
        },
        Submenu::new(
            with_value("clipboard:filter.apps", count(filters.apps.len())),
            apps,
        )
        .icon(IconName::AppWindow)
        .into(),
        open_panel,
        MenuEntry::Separator,
        clear.into(),
    ]
}

pub struct Header {
    input: TextInput,
    filters: SearchFilters,
    /// 筛选菜单里可选的来源应用（历史记录里出现过的）。
    apps: Vec<SourceApp>,
    /// 筛选菜单里的应用图标；面板隐藏时释放。
    icons: Entity<KpImageCache>,
    /// 按住修饰键：图标换成快捷键角标。
    hints: bool,
    /// 窗口已固定。
    pinned: bool,
    /// 当前是否双栏布局（决定左上角布局按钮的图标）。
    split: bool,
    /// 搜索框处于编辑态。
    editing: bool,
    /// 搜索框当前服务的页面：占位文案切换，非剪贴板页面不显示筛选菜单。
    mode: SearchMode,
    /// 已经写进输入框的占位文案对应的模式，渲染时据此同步。
    placeholder_mode: SearchMode,
    /// 这次在搜索框上按下的鼠标要进入编辑态；按在漏斗或标签上时由它们清掉（见 [`Self::press_search`]）。
    edit_press: bool,
    /// 搜索框上一帧的宽度，决定能放下几个筛选标签。
    search_width: Pixels,
    /// 类型筛选弹窗是否打开。
    type_panel_open: bool,
    /// 时间筛选弹窗（日历 + 最近天数滑杆）是否打开。
    time_panel_open: bool,
    /// 时间弹窗本次打开期间的月历配置（保留翻月状态）；关闭时清空。
    time_calendar: Option<MenuCalendar>,
    /// 弹窗里的框选拖动；`None` 表示没有在拖。
    type_drag: Option<TypeDrag>,
    /// 拖动结束的那次点击要忽略（拖完松手落在某块上会触发 click，不能反过来取消它）。
    suppress_tile_click: bool,
    /// 弹窗内各类型块的绘制边界（见 [`TileBounds`]）。
    type_tile_bounds: TileBounds,
    /// 弹窗内容区边界（见 [`PanelBounds`]）。
    type_panel_bounds: PanelBounds,
    language: i18n::Language,
    /// 还没发出的搜索词；防抖到点或 [`Self::take_pending_keyword`] 取走。
    pending_keyword: Option<Arc<str>>,
    debounce: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<HeaderEvent> for Header {}

impl Header {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = TextInput::new(t("clipboard:header.searchPlaceholder"), window, cx);
        let changes = input.on_event_in(window, cx, |header, event, _, cx| {
            if let TextInputEvent::Change(value) = event {
                header.debounce_keyword(value, cx);
            }
        });

        let subscriptions = vec![changes];
        Self {
            input,
            filters: SearchFilters::default(),
            apps: Vec::new(),
            icons: cx.new(|_| KpImageCache::with_capacity(32)),
            hints: false,
            pinned: false,
            split: false,
            editing: false,
            mode: SearchMode::Clipboard,
            placeholder_mode: SearchMode::Clipboard,
            language: i18n::language(),
            pending_keyword: None,
            debounce: None,
            edit_press: false,
            search_width: px(0.),
            type_panel_open: false,
            time_panel_open: false,
            time_calendar: None,
            type_drag: None,
            suppress_tile_click: false,
            type_tile_bounds: Rc::new(RefCell::new(Vec::new())),
            type_panel_bounds: Rc::new(RefCell::new(None)),
            _subscriptions: subscriptions,
        }
    }

    /// 在搜索框上按下鼠标：等这次按下派发完再决定是否请求编辑态。漏斗和标签在同一次捕获阶段里
    /// 随后清掉标记，按在它们上面就不进入编辑态（编辑态会把焦点抢回输入框，刚打开的菜单随之关闭）。
    /// 不能用遮挡命中区域代替：下拉菜单的点击监听在漏斗外层，遮挡会把它也挡住。
    fn press_search(&mut self, cx: &mut Context<Self>) {
        if self.editing {
            return;
        }

        self.edit_press = true;
        let header = cx.entity().downgrade();
        cx.defer(move |cx| {
            header
                .update(cx, |header, cx| {
                    if std::mem::take(&mut header.edit_press) {
                        cx.emit(HeaderEvent::RequestEditing(EditTrigger::Mouse));
                    }
                })
                .ok();
        });
    }

    pub fn input(&self) -> &TextInput {
        &self.input
    }

    pub fn set_hints(&mut self, hints: bool, cx: &mut Context<Self>) {
        if self.hints != hints {
            self.hints = hints;
            cx.notify();
        }
    }

    pub fn set_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {
        self.pinned = pinned;
        cx.notify();
    }

    /// 同步双栏状态，决定左上角布局按钮用 close 还是 open 图标。
    pub fn set_split(&mut self, split: bool, cx: &mut Context<Self>) {
        if self.split != split {
            self.split = split;
            cx.notify();
        }
    }

    pub fn editing(&self) -> bool {
        self.editing
    }

    pub fn set_editing(&mut self, editing: bool, cx: &mut Context<Self>) {
        self.editing = editing;
        cx.notify();
    }

    /// 清空搜索框和筛选标签，取消还没发出的防抖。由调用方同步列表的筛选条件。
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_keyword = None;
        self.debounce = None;
        self.type_panel_open = false;
        self.time_panel_open = false;
        self.time_calendar = None;
        self.filters = SearchFilters::default();
        self.input.set_value("", window, cx);
        cx.notify();
    }

    /// 切换搜索框服务的页面：占位文案与后缀控件（筛选菜单）跟随用途，占位文案在下一帧渲染时同步。
    pub fn set_mode(&mut self, mode: SearchMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.type_panel_open = false;
        self.time_panel_open = false;
        self.time_calendar = None;
        cx.notify();
    }

    /// 类型筛选弹窗是否张着。
    pub fn type_panel_open(&self) -> bool {
        self.type_panel_open
    }

    /// 打开或关闭类型筛选弹窗。
    pub fn set_type_panel_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if open {
            self.time_panel_open = false;
        }
        if self.type_panel_open != open {
            self.type_panel_open = open;
            if !open {
                self.type_drag = None;
                self.suppress_tile_click = false;
                self.type_tile_bounds.borrow_mut().clear();
                self.type_panel_bounds.borrow_mut().take();
            }
            cx.notify();
        }
    }

    /// 时间筛选弹窗是否张着。
    pub fn time_panel_open(&self) -> bool {
        self.time_panel_open
    }

    /// 打开或关闭时间筛选弹窗；打开时收起类型弹窗，反之亦然。
    pub fn set_time_panel_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if open && !self.time_panel_open {
            self.time_calendar = None;
        }
        if open {
            self.type_panel_open = false;
        }
        if self.time_panel_open != open {
            self.time_panel_open = open;
            if !open {
                self.time_calendar = None;
            }
            cx.notify();
        }
    }

    /// 时间筛选弹窗：锚定在面板窗口底部居中（与类型弹窗一致）。
    pub fn render_time_popover(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let header = cx.entity().downgrade();
        let close_header = header.clone();
        PopoverPanel::new("clipboard-time-popover")
            .open(self.time_panel_open)
            .anchor(gpui::Anchor::BottomCenter)
            .on_close(move |_, cx| {
                close_header
                    .update(cx, |header, cx| header.set_time_panel_open(false, cx))
                    .ok();
            })
            .trigger(div().size_full())
            .content(move |window, cx| {
                header
                    .update(cx, |header, cx| header.render_time_panel(window, cx))
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .into_any_element()
    }

    /// 时间筛选弹窗的内容：紧凑月历可点选或框选多个日期（今天以后不可选）。
    fn render_time_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let selected_days: Vec<NaiveDate> = self.filters.period.days().to_vec();
        let pick_header = cx.entity().downgrade();
        let pick_days = move |days: &[NaiveDate], _: &mut gpui::Window, cx: &mut gpui::App| {
            pick_header
                .update(cx, |header, cx| {
                    header.change_filters(|filters| filters.set_days(days.iter().copied()), cx);
                })
                .ok();
        };
        let language = i18n::language();
        let weekdays = match language {
            i18n::Language::ZhCN => ["一", "二", "三", "四", "五", "六", "日"],
            i18n::Language::EnUS => ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"],
        };
        let first_day_of_week = match language {
            i18n::Language::ZhCN => Weekday::Mon,
            i18n::Language::EnUS => Weekday::Sun,
        };
        let month_label = move |year: i32, month: u32| -> SharedString {
            match i18n::language() {
                i18n::Language::ZhCN => format!("{year}年{month}月").into(),
                i18n::Language::EnUS => {
                    const MONTHS: [&str; 12] = [
                        "January",
                        "February",
                        "March",
                        "April",
                        "May",
                        "June",
                        "July",
                        "August",
                        "September",
                        "October",
                        "November",
                        "December",
                    ];
                    let name = MONTHS
                        .get(month.saturating_sub(1) as usize)
                        .copied()
                        .unwrap_or("");
                    format!("{name} {year}").into()
                }
            }
        };
        let default_calendar =
            || MenuCalendar::new(selected_days.clone(), Local::now().date_naive(), pick_days);
        let calendar = self
            .time_calendar
            .take()
            .unwrap_or_else(default_calendar)
            .first_day_of_week(first_day_of_week)
            .weekdays(weekdays)
            .month_label(month_label)
            .prev_label(t("clipboard:filter.calendar.prev"))
            .next_label(t("clipboard:filter.calendar.next"))
            .label(t("clipboard:filter.calendar.label"));
        let content = calendar_popover_content(&calendar, window, cx);
        self.time_calendar = Some(calendar);
        content
    }

    /// 搜索框占位文案：表情 / 颜文字页面分别筛对应条目（文案在各自 crate），列表页搜剪贴板。
    fn placeholder(&self, cx: &App) -> SharedString {
        match self.mode {
            SearchMode::Clipboard => t("clipboard:header.searchPlaceholder"),
            SearchMode::Emoji => kwikpaste_emoji::texts(cx).search_placeholder,
            SearchMode::Kaomoji => kwikpaste_kaomoji::texts(cx).search_placeholder,
        }
    }

    /// 筛选菜单里可选的来源应用。
    pub fn set_apps(&mut self, apps: Vec<SourceApp>, cx: &mut Context<Self>) {
        self.apps = apps;
        cx.notify();
    }

    /// 面板隐藏时释放菜单里的应用图标。
    pub fn release_icons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.icons
            .update(cx, |icons, cx| icons.clear(Some(window), cx));
    }

    /// 改筛选条件并通知面板。
    pub fn change_filters(
        &mut self,
        change: impl FnOnce(&mut SearchFilters),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.filters);
        cx.emit(HeaderEvent::Filters(self.filters.clone()));
        cx.notify();
    }

    /// 空输入框里的 Backspace：移除最后一个标签。没有标签时返回 `false`，按键照常交给输入框。
    fn pop_chip(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(last) = chips(&self.filters).pop() else {
            return false;
        };

        self.change_filters(|filters| last.remove_from(filters), cx);
        true
    }

    fn icon_key(path: &str, window: &Window) -> ImageKey {
        let side = (space(APP_ICON / 4.).to_pixels(window.rem_size()).as_f32()
            * window.scale_factor())
        .ceil()
        .max(1.) as u32;

        ImageKey {
            modified: None,
            path: path_of(path),
            width: side,
            height: side,
            resize: ResizeMode::Contain,
        }
    }

    /// 指针移到漏斗上时先解码应用图标，菜单打开时多半已经就绪。
    fn load_icons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for app in &self.apps {
            let Some(path) = app.icon_path.as_deref() else {
                continue;
            };
            let key = Self::icon_key(path, window);
            self.icons
                .update(cx, |icons, cx| icons.request(key, window, cx));
        }
    }

    /// 编辑态开始后聚焦输入框并全选。
    pub fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.focus(window, cx);
        self.input.select_all(window, cx);
    }

    /// 自测用：当作用户输入了 `value`（与真实输入一样经过防抖）。
    pub fn type_text(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.set_value(value.to_owned(), window, cx);
        self.debounce_keyword(SharedString::from(value.to_owned()), cx);
    }

    /// 搜索框上一帧的宽度里可给标签用的总宽度：扣掉前缀图标、输入文字和后缀漏斗的最小占位。
    fn search_room(&self, window: &Window) -> Pixels {
        let rem = window.rem_size();
        self.search_width
            - px(24.)
            - TextSize::Sm.font_size().to_pixels(rem)
            - space(6. + MIN_TYPING).to_pixels(rem)
    }

    /// 从 `room` 里按搜索框上一帧的宽度挑出要直接显示的标签和各自文字的最大宽度：放得下的完整
    /// 显示，第一个放不下的截断文字凑进剩余空间，其余合成 `+N`。返回（可见标签，剩余空间），
    /// 剩余空间由调用方接着排下一组标签（类型标签见 [`Self::render_type_chips`]）。
    fn fit_chips(
        &self,
        all: Vec<Chip>,
        mut room: Pixels,
        window: &Window,
    ) -> (Vec<(Chip, Pixels)>, Pixels) {
        let rem = window.rem_size();
        let units = |n: f32| space(n).to_pixels(rem);
        let count = all.len();
        let mut visible = Vec::new();

        for (index, chip) in all.into_iter().take(VISIBLE_CHIPS).enumerate() {
            let rest = count - index - 1;
            let more = if rest > 0 {
                units(1. + 4.) + chip_text_width(&format!("+{rest}"), window)
            } else {
                px(0.)
            };
            let chrome = units(1. + CHIP_CHROME);
            let label = chip_text_width(&chip.label(), window).min(units(CHIP_LABEL_MAX));
            if chrome + label + more <= room {
                room -= chrome + label;
                visible.push((chip, units(CHIP_LABEL_MAX)));
                continue;
            }
            let truncated = room - chrome - more;
            if truncated >= units(CHIP_LABEL_MIN) {
                visible.push((chip, truncated));
            }
            break;
        }
        (visible, room)
    }

    /// 搜索图标后面的筛选标签（时间、来源应用、类型），按此顺序排在同一行：放得下的带 ×
    /// （见 [`Self::fit_chips`]）。时间 / 应用放不下合成 `+N`，点它打开筛选菜单；
    /// 类型放不下合成自己的 `+N`，点它打开类型弹窗。
    fn render_chips(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all: Vec<Chip> = chips(&self.filters)
            .into_iter()
            .filter(|chip| !matches!(chip, Chip::Type(_)))
            .collect();
        let count = all.len();
        let (visible, room) = self.fit_chips(all, self.search_room(window), window);
        let hidden = count - visible.len();
        let mut elements: Vec<AnyElement> = visible
            .into_iter()
            .enumerate()
            .map(|(index, (chip, label_width))| self.render_chip(index, chip, label_width, cx))
            .collect();
        if hidden > 0 {
            let header = cx.entity().downgrade();
            elements.push(
                MenuTrigger::new("clipboard-search-filter-more")
                    .capture_any_mouse_down(cx.listener(keep_editing_off))
                    .child(
                        chip_body(cx).px(space(2.)).cursor_pointer().child(
                            div()
                                .kp_text(TextSize::Xs)
                                .child(SharedString::from(format!("+{hidden}"))),
                        ),
                    )
                    .dropdown(move |window, cx| filter_menu(&header, window, cx)),
            );
        }
        elements.extend(self.render_type_chips(room, window, cx));

        elements
    }

    fn render_chip(
        &self,
        index: usize,
        chip: Chip,
        label_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = chip.label();
        let remove = t_args("clipboard:filter.remove", &[("name", &label)]);
        let hover = theme::components(cx).icon_button.selected_hover;

        chip_body(cx)
            .id(("clipboard-search-filter-chip", index))
            .capture_any_mouse_down(cx.listener(keep_editing_off))
            .pl(space(2.))
            .pr(space(0.5))
            .child(
                div()
                    .kp_text(TextSize::Xs)
                    .max_w(label_width)
                    .truncate()
                    .child(label),
            )
            .child(
                div()
                    .id(("clipboard-search-filter-remove", index))
                    .role(gpui::Role::Button)
                    .aria_label(remove)
                    .flex()
                    .flex_none()
                    .size(space(4.))
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .child(Icon::new(IconName::Close).size(space(3.)))
                    .on_click(cx.listener(move |header, _, _, cx| {
                        header.change_filters(|filters| chip.remove_from(filters), cx);
                    })),
            )
            .into_any_element()
    }

    /// 搜索框右端的筛选区：只有漏斗按钮（时间 / 应用 / 类型的菜单入口都在里面）。
    /// 已选标签统一排在搜索框左侧，见 [`Self::render_chips`]。
    fn render_filter_area(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let header = cx.entity().downgrade();
        let look = if self.filters.is_empty() {
            Look::Text
        } else {
            Look::Selected(1.)
        };

        let filter_trigger = MenuTrigger::new("clipboard-search-filter")
            .capture_any_mouse_down(cx.listener(keep_editing_off))
            .on_mouse_move(cx.listener(|header, _: &MouseMoveEvent, window, cx| {
                header.load_icons(window, cx);
            }))
            .child(icon_button(
                cx,
                "clipboard-search-filter-button",
                Glyph::Icon(IconName::ListFilter),
                t("clipboard:filter.title"),
                None,
                look,
            ))
            .dropdown(move |window, cx| filter_menu(&header, window, cx));

        filter_trigger.into_any_element()
    }

    /// 类型筛选弹窗：锚定在面板窗口底部居中（挂载点在面板根部的零高度横条上，
    /// 见 `panel.rs`）。弹窗只由筛选菜单里的「类型」项和搜索框里的 `+N` 打开。
    pub fn render_type_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.type_panel_open;
        let header = cx.entity().downgrade();
        let close_header = header.clone();
        PopoverPanel::new("clipboard-type-popover")
            .open(open)
            .anchor(gpui::Anchor::BottomCenter)
            .on_close(move |_, cx| {
                close_header
                    .update(cx, |header, cx| header.set_type_panel_open(false, cx))
                    .ok();
            })
            .trigger(div().size_full())
            .content(move |_, cx| {
                header
                    .update(cx, |header, cx| {
                        header.render_type_panel(cx).into_any_element()
                    })
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .into_any_element()
    }

    /// 搜索框左侧的类型标签（排在时间 / 应用之后）：放不下的类型合成 `+N`
    /// （点击打开类型弹窗），每个带 × 可单独取消。`room` 是时间 / 应用标签排完后剩下的空间。
    fn render_type_chips(
        &self,
        room: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let selected = &self.filters.types;
        if selected.is_empty() {
            return Vec::new();
        }
        let rem = window.rem_size();
        let units = |n: f32| space(n).to_pixels(rem);
        let mut room = room;
        let count = selected.len();
        let mut elements: Vec<AnyElement> = Vec::new();
        let mut hidden = 0usize;
        for (index, &kind) in selected.iter().enumerate() {
            let rest = count - index - 1;
            let more = if rest > 0 {
                units(1. + 4.) + chip_text_width(&format!("+{rest}"), window)
            } else {
                px(0.)
            };
            let chrome = units(1. + CHIP_CHROME);
            let label = chip_text_width(&type_label(kind), window).min(units(CHIP_LABEL_MAX));
            if elements.len() < VISIBLE_CHIPS && chrome + label + more <= room {
                room -= chrome + label;
                elements.push(self.render_type_chip(index, kind, label, cx));
                continue;
            }
            hidden = rest + 1;
            break;
        }
        if hidden > 0 {
            let header = cx.entity().downgrade();
            elements.push(
                div()
                    .id("clipboard-search-type-more")
                    .capture_any_mouse_down(cx.listener(keep_editing_off))
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        header
                            .update(cx, |header, cx| header.set_type_panel_open(true, cx))
                            .ok();
                    })
                    .child(
                        chip_body(cx).px(space(2.)).child(
                            div()
                                .kp_text(TextSize::Xs)
                                .child(SharedString::from(format!("+{hidden}"))),
                        ),
                    )
                    .into_any_element(),
            );
        }
        elements
    }

    /// 一个类型标签：用该类型的分类标签颜色（淡色底 + 彩色文字），带 × 可取消。
    fn render_type_chip(
        &self,
        index: usize,
        kind: FilterType,
        label_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let category_tags = crate::core_host::core(cx)
            .map(|core| core.settings().clipboard.category_tags)
            .unwrap_or_default();
        let (background, foreground) = type_palette(cx, kind, &category_tags);
        let plain = category_tags.is_plain(kind);
        let label = type_label(kind);
        let remove = t_args("clipboard:filter.remove", &[("name", &label)]);

        div()
            .id(SharedString::from(format!(
                "clipboard-search-type-chip-{index}"
            )))
            .capture_any_mouse_down(cx.listener(keep_editing_off))
            .flex()
            .flex_none()
            .h(space(5.))
            .items_center()
            .gap(space(0.5))
            .pl(space(1.5))
            .pr(space(0.5))
            .rounded(theme::radius::SM)
            .when(plain, |chip| chip.bg(theme::semantic(cx).fill.subtle))
            .when(!plain, |chip| chip.bg(background))
            .text_color(foreground)
            .child(
                div()
                    .kp_text(TextSize::Xs)
                    .max_w(label_width)
                    .truncate()
                    .child(label.clone()),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "clipboard-search-type-remove-{index}"
                    )))
                    .role(gpui::Role::Button)
                    .aria_label(remove)
                    .flex()
                    .flex_none()
                    .size(space(4.))
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .hover(|style| style.bg(background.opacity(0.25)))
                    .child(Icon::new(IconName::Close).size(space(3.)))
                    .on_click(cx.listener(move |header, _, _, cx| {
                        header.change_filters(|filters| filters.toggle_type(kind), cx);
                    })),
            )
            .into_any_element()
    }

    /// 类型筛选弹窗的内容：16 个类型排成 4 列网格，每项用分类标签的淡色底与文字色；
    /// 点一项立即切换并生效（不关弹窗），再次点击取消；按住拖动可以框选，
    /// 覆盖到的类型按起点处的选中状态并入或移出选择。
    fn render_type_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let category_tags = crate::core_host::core(cx)
            .map(|core| core.settings().clipboard.category_tags)
            .unwrap_or_default();
        let accent = tokens.accent.solid;
        let tile_bounds = self.type_tile_bounds.clone();

        let tiles = FilterType::ALL.iter().map(|&kind| {
            let (background, foreground) = type_palette(cx, kind, &category_tags);
            let plain = category_tags.is_plain(kind);
            let selected = self.filters.types.contains(&kind);
            let emoji = tag_emoji(kind).unwrap_or("");
            let label = type_label(kind);
            let slot = tile_bounds.clone();

            div()
                .id(SharedString::from(format!(
                    "clipboard-type-tile-{}",
                    kind.as_str()
                )))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .aria_selected(selected)
                .flex()
                .items_center()
                .justify_center()
                .gap(space(1.))
                .h(space(9.))
                .px(space(1.))
                .rounded(theme::radius::MD)
                .cursor_pointer()
                .kp_text(TextSize::Xs)
                .text_color(foreground)
                .bg(if plain {
                    tokens.fill.subtle
                } else {
                    background
                })
                .when(selected, |tile| {
                    tile.font_weight(gpui::FontWeight::SEMIBOLD)
                })
                // 边框常驻（未选中时透明占位），避免选中后布局尺寸变化导致弹窗抖动。
                .border_1()
                .border_color(if selected {
                    foreground
                } else {
                    foreground.opacity(0.)
                })
                .hover(|style| style.bg(background.opacity(0.2)))
                .on_click(cx.listener(move |header, _, _, cx| {
                    // 框选拖动松手的那次 click 已经在拖动里处理过，不能当作取消。
                    if header.suppress_tile_click {
                        header.suppress_tile_click = false;
                        return;
                    }
                    header.change_filters(|filters| filters.toggle_type(kind), cx);
                }))
                // 无布局影响的画布：paint 时把块的窗口坐标记下来，框选命中测试用。
                .child(
                    canvas(
                        move |_, _, _| {},
                        move |bounds, _, _, _| {
                            let mut slot = slot.borrow_mut();
                            slot.retain(|(seen, _)| *seen != kind);
                            slot.push((kind, bounds));
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .child(div().flex_none().child(SharedString::from(emoji)))
                .child(div().min_w_0().truncate().child(label))
        });

        let drag = self.type_drag.as_ref().filter(|drag| drag.moved);
        let band = drag.map(|drag| drag.rect());

        div()
            .id("clipboard-type-panel")
            .relative()
            .flex()
            .flex_col()
            .gap(space(2.))
            .p(space(2.))
            .rounded(theme::radius::LG)
            .bg(tokens.surface.overlay)
            .text_color(tokens.text.primary)
            .shadow(tokens.shadow.float())
            .child(div().grid().grid_cols(4).gap(space(1.5)).children(tiles))
            // 记录内容区边界（框选矩形相对它定位）并注册全局拖动监听、绘制框选矩形。
            // canvas 在 paint 阶段执行：`Window::on_mouse_event` 只能在 paint 里注册。
            .child(
                canvas(
                    {
                        let slot = self.type_panel_bounds.clone();
                        move |bounds, _, _| {
                            *slot.borrow_mut() = Some(bounds);
                        }
                    },
                    {
                        let header = cx.entity().downgrade();
                        let tile_bounds = self.type_tile_bounds.clone();
                        let panel_bounds = self.type_panel_bounds.clone();
                        move |_, _, window, _cx| {
                            register_type_drag_listeners(
                                &header,
                                tile_bounds,
                                panel_bounds,
                                window,
                            );
                            if let Some(rect) = band {
                                let mut quad = gpui::fill(rect, accent.opacity(0.12))
                                    .corner_radii(theme::radius::SM.to_pixels(window.rem_size()));
                                quad.border_widths = gpui::Edges::all(px(1.));
                                quad.border_color = accent;
                                window.paint_quad(quad);
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
    }

    /// 框选拖动收尾：把最终选择交给列表查询一次（拖动过程中只改本地状态，不逐次重查）。
    fn finish_type_drag(&mut self, cx: &mut Context<Self>) {
        if let Some(drag) = self.type_drag.take() {
            self.suppress_tile_click = drag.moved;
            if drag.moved {
                cx.emit(HeaderEvent::Filters(self.filters.clone()));
            }
            cx.notify();
        }
    }

    fn debounce_keyword(&mut self, value: SharedString, cx: &mut Context<Self>) {
        let keyword: Arc<str> = Arc::from(value.trim());
        // 只记长度：搜索词是用户内容，不进日志。
        log::debug!("search input changed ({} chars)", keyword.chars().count());
        self.pending_keyword = Some(keyword);
        self.debounce = Some(cx.spawn(async move |header, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            header
                .update(cx, |header, cx| {
                    if let Some(keyword) = header.pending_keyword.take() {
                        cx.emit(HeaderEvent::Keyword(keyword));
                    }
                })
                .ok();
        }));
    }

    /// 取走还没发出的搜索词并取消防抖，由调用方当场应用：防抖期间按 Enter 不能按搜索前的结果执行。
    /// 事件要等这次更新结束才送达，所以直接返回而不是 emit。
    pub fn take_pending_keyword(&mut self) -> Option<Arc<str>> {
        self.debounce = None;
        self.pending_keyword.take()
    }
}

/// 按在漏斗或标签上：这次按下不进入编辑态。
fn keep_editing_off(
    header: &mut Header,
    _: &MouseDownEvent,
    _: &mut Window,
    _: &mut Context<Header>,
) {
    header.edit_press = false;
}

/// 标签文字（`text-xs`、继承的界面字体）排出来的宽度。
fn chip_text_width(text: &str, window: &Window) -> Pixels {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        ..TextRun::default()
    };

    window
        .text_system()
        .layout_line(
            text,
            TextSize::Xs.font_size().to_pixels(window.rem_size()),
            &[run],
            None,
        )
        .width
}

/// 记下搜索框这一帧的宽度；变了就在这一帧画完后重新渲染头部（绘制期间的 notify 不会排下一帧）。
fn measure_search_width(measured: Pixels, header: WeakEntity<Header>) -> AnyElement {
    canvas(
        move |bounds, window, cx| {
            let width = bounds.size.width;
            if width == measured {
                return;
            }
            window.defer(cx, move |_, cx| {
                header
                    .update(cx, |header, cx| {
                        header.search_width = width;
                        cx.notify();
                    })
                    .ok();
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// 筛选标签的胶囊：淡主色底、主色文字（同固定窗口按钮的选中态）。
fn chip_body(cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .h(space(5.))
        .items_center()
        .gap(space(0.5))
        .rounded_full()
        .bg(theme::components(cx).icon_button.selected)
        .text_color(theme::semantic(cx).accent.text)
}

impl Render for Header {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.language != i18n::language() || self.placeholder_mode != self.mode {
            self.language = i18n::language();
            self.placeholder_mode = self.mode;
            let placeholder = self.placeholder(cx);
            self.input.set_placeholder(placeholder, window, cx);
        }
        let chips = self.render_chips(window, cx);
        let filter_area = self.render_filter_area(window, cx);
        let search_width = measure_search_width(self.search_width, cx.entity().downgrade());
        let pin = motion::toggle(
            "clipboard-header-pin",
            self.pinned,
            theme::motion::MICRO,
            window,
            cx,
        );
        let focus = motion::toggle(
            "clipboard-search",
            self.input.is_focused(window, cx),
            theme::motion::MICRO,
            window,
            cx,
        );
        let shortcuts = self
            .hints
            .then(|| crate::core_host::core(cx).map(|core| core.settings().shortcuts))
            .flatten()
            .unwrap_or_default();
        let hint = |action| {
            self.hints
                .then(|| crate::clipboard::model::shortcut::panel_hint(&shortcuts, action))
                .flatten()
                .map(SharedString::from)
        };
        let pin_label = if self.pinned {
            t("clipboard:header.unpin")
        } else {
            t("clipboard:header.pin")
        };

        div()
            .flex()
            .flex_none()
            .w_full()
            .items_center()
            .gap(space(2.))
            .px(theme::panel::PADDING_X)
            .py(theme::panel::HEADER_PADDING_Y)
            .child(
                icon_button(
                    cx,
                    "clipboard-header-layout",
                    Glyph::Icon(if self.split {
                        IconName::PanelLeftOpen
                    } else {
                        IconName::PanelLeftClose
                    }),
                    t(if self.split {
                        "clipboard:header.layoutSingle"
                    } else {
                        "clipboard:header.layoutSplit"
                    }),
                    None,
                    Look::Text,
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(HeaderEvent::ToggleLayout))),
            )
            // 留一段空白拖动窗口，搜索框左缘大致对齐分组栏第一条分隔线。
            .child(
                div()
                    .flex_shrink(1.)
                    .w(space(6.))
                    .min_w(space(2.))
                    .self_stretch()
                    .window_drag_area(),
            )
            .child(
                div()
                    .id("clipboard-search")
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .key_context(SEARCH_CONTEXT)
                    .capture_any_mouse_down(cx.listener(|header, event: &MouseDownEvent, _, cx| {
                        if event.button == MouseButton::Left {
                            header.press_search(cx);
                        }
                    }))
                    .capture_key_down(cx.listener(|header, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "backspace"
                            && header.input.value(cx).is_empty()
                            && header.pop_chip(cx)
                        {
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        Input::search(&self.input)
                            .small()
                            .search_focus(focus)
                            .hint_key(hint(PanelAction::FocusSearch))
                            .accessibility_label(t("clipboard:header.searchPlaceholder"))
                            // 表情 / 颜文字页面的筛选菜单（时间 / 应用 / 类型）不适用，只留输入框。
                            .when(self.mode == SearchMode::Clipboard, |input| {
                                input.chips(chips).suffix(filter_area)
                            }),
                    )
                    .child(search_width),
            )
            // 固定后图标转正（-45°），和卡片上的置顶图钉一个朝向。
            .child(
                icon_button(
                    cx,
                    "clipboard-header-pin",
                    Glyph::Rotated(IconName::PinWindow, radians(-FRAC_PI_4 * pin)),
                    pin_label,
                    hint(PanelAction::PinWindow),
                    Look::Selected(pin),
                )
                .on_click(cx.listener(|_, _, _, cx| cx.emit(HeaderEvent::TogglePin))),
            )
    }
}
