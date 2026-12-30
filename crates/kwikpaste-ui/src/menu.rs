//! 下拉菜单与右键菜单（antd `Dropdown`）。弹层画在窗口内（gpui-component 的 PopupMenu），
//! 不开原生菜单，不抢前台。打开时菜单拿焦点，钩子转来的 ↑/↓/←/→/Enter/Esc 由它处理。

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use chrono::{Datelike as _, Days, Months, NaiveDate, Weekday};
use gpui::{
    Anchor, AnyElement, App, Bounds, Context, DismissEvent, DispatchPhase, Div, ElementId, Entity,
    Focusable as _, ImageSource, InteractiveElement, Interactivity, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Rems, RenderImage, RenderOnce,
    SharedString, Stateful, StatefulInteractiveElement, StyleRefinement, Styled, Window, canvas,
    div, img, point, prelude::FluentBuilder as _, px,
};
use gpui_base::Selectable;
use gpui_component::{
    menu::{ContextMenuExt as _, DropdownMenu, PopupMenu, PopupMenuItem},
    popover::Popover,
};

use crate::{
    icon::{Icon, IconName},
    styled::KpStyled as _,
    theme::{self, TextSize, space},
};

type ClickHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// gpui-component 菜单的 key context。
const POPUP_MENU_CONTEXT: &str = "PopupMenu";

/// 菜单项前面的图标。
#[derive(Clone, Debug)]
pub enum MenuIcon {
    Name(IconName),
    /// 资源路径（见 [`crate::Assets`]），例如分组图标。
    Path(SharedString),
}

impl MenuIcon {
    fn kit_icon(self) -> gpui_component::Icon {
        match self {
            Self::Name(name) => name.kit_icon(),
            Self::Path(path) => gpui_component::Icon::empty().path(path),
        }
    }
}

/// 一个菜单项。
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    icon: Option<MenuIcon>,
    /// 名称前面的位图（应用图标）。与 `icon` 不同，它画在名称一侧，左侧的勾选标记照常显示。
    image: Option<Arc<RenderImage>>,
    /// 位图还没有（解码中或应用没有图标）时占住同一格的图标，让一列名称左边对齐。
    image_placeholder: Option<IconName>,
    shortcut: Option<SharedString>,
    danger: bool,
    warning: bool,
    checked: bool,
    disabled: bool,
    on_click: ClickHandler,
}

impl MenuItem {
    pub fn new(
        label: impl Into<SharedString>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon: None,
            image: None,
            image_placeholder: None,
            shortcut: None,
            danger: false,
            warning: false,
            checked: false,
            disabled: false,
            on_click: Rc::new(on_click),
        }
    }

    /// 菜单项右侧的快捷键提示。
    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(MenuIcon::Name(icon));
        self
    }

    pub fn icon_path(mut self, path: impl Into<SharedString>) -> Self {
        self.icon = Some(MenuIcon::Path(path.into()));
        self
    }

    pub fn image(mut self, image: Option<Arc<RenderImage>>) -> Self {
        self.image = image;
        self
    }

    pub fn image_placeholder(mut self, icon: IconName) -> Self {
        self.image_placeholder = Some(icon);
        self
    }

    /// 危险操作：文字和图标为错误色（antd `danger: true`）。
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// 警告状态：文字和图标为警告色（例如已被占用）。
    pub fn warning(mut self) -> Self {
        self.warning = true;
        self
    }

    /// 选中项（antd `selectedKeys`）。
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

/// 子菜单：悬停或 → 展开。
#[derive(Clone)]
pub struct Submenu {
    label: SharedString,
    icon: Option<MenuIcon>,
    entries: Vec<MenuEntry>,
}

impl Submenu {
    pub fn new(label: impl Into<SharedString>, entries: Vec<MenuEntry>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            entries,
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(MenuIcon::Name(icon));
        self
    }
}

type DatesHandler = Rc<dyn Fn(&[NaiveDate], &mut Window, &mut App)>;
type MonthLabel = Rc<dyn Fn(i32, u32) -> SharedString>;
type CalendarCells = Rc<RefCell<Vec<(NaiveDate, Bounds<Pixels>)>>>;

/// 紧凑月历：点选或按住拖动框选多个日期（今天以后不可选），每次选择变化后通知 `on_select`。
#[derive(Clone)]
pub struct MenuCalendar {
    selected: Rc<RefCell<Vec<NaiveDate>>>,
    today: NaiveDate,
    first_day_of_week: Weekday,
    /// 星期标签，按周一到周日排；实际列顺序由 `first_day_of_week` 决定。
    weekdays: [SharedString; 7],
    month_label: MonthLabel,
    prev_label: SharedString,
    next_label: SharedString,
    label: SharedString,
    on_select: DatesHandler,
    view_month: Rc<Cell<Option<(i32, u32)>>>,
    /// 框选拖动状态；`None` 表示没有在拖。
    drag: Rc<RefCell<Option<CalendarDrag>>>,
    /// 所选日期格在窗口里的边界，框选命中测试用。
    cell_bounds: CalendarCells,
    /// 月历内容区边界；框选监听只响应该区域内的按下。
    grid_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

/// 一次月历框选拖动：起点、当前点和把哪些日期并入/移出选择。
#[derive(Clone, Copy)]
struct CalendarDrag {
    start: Point<Pixels>,
    current: Point<Pixels>,
    mode: DragMode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragMode {
    Add,
    Remove,
}

impl CalendarDrag {
    fn moved(&self) -> bool {
        (self.current.x - self.start.x).abs() > CALENDAR_DRAG_THRESHOLD
            || (self.current.y - self.start.y).abs() > CALENDAR_DRAG_THRESHOLD
    }

    fn rect(self) -> Bounds<Pixels> {
        let origin = point(
            self.start.x.min(self.current.x),
            self.start.y.min(self.current.y),
        );
        let size = gpui::size(
            (self.current.x - self.start.x).abs(),
            (self.current.y - self.start.y).abs(),
        );
        Bounds::new(origin, size)
    }
}

impl MenuCalendar {
    pub fn new(
        selected: impl Into<Vec<NaiveDate>>,
        today: NaiveDate,
        on_select: impl Fn(&[NaiveDate], &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            selected: Rc::new(RefCell::new(selected.into())),
            today,
            first_day_of_week: Weekday::Mon,
            weekdays: ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(Into::into),
            month_label: Rc::new(|year, month| SharedString::from(format!("{year}-{month:02}"))),
            prev_label: SharedString::from("Previous month"),
            next_label: SharedString::from("Next month"),
            label: SharedString::from("Calendar"),
            on_select: Rc::new(on_select),
            view_month: Rc::new(Cell::new(None)),
            drag: Rc::new(RefCell::new(None)),
            cell_bounds: Rc::new(RefCell::new(Vec::new())),
            grid_bounds: Rc::new(RefCell::new(None)),
        }
    }

    pub fn first_day_of_week(mut self, day: Weekday) -> Self {
        self.first_day_of_week = day;
        self
    }

    pub fn weekdays<S: Into<SharedString>>(mut self, labels: [S; 7]) -> Self {
        self.weekdays = labels.map(Into::into);
        self
    }

    pub fn month_label(mut self, label: impl Fn(i32, u32) -> SharedString + 'static) -> Self {
        self.month_label = Rc::new(label);
        self
    }

    pub fn prev_label(mut self, label: impl Into<SharedString>) -> Self {
        self.prev_label = label.into();
        self
    }

    pub fn next_label(mut self, label: impl Into<SharedString>) -> Self {
        self.next_label = label.into();
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }
}

/// 菜单里的一行。
#[derive(Clone)]
pub enum MenuEntry {
    Item(MenuItem),
    Submenu(Submenu),
    Separator,
}

impl From<MenuItem> for MenuEntry {
    fn from(item: MenuItem) -> Self {
        Self::Item(item)
    }
}

impl From<Submenu> for MenuEntry {
    fn from(submenu: Submenu) -> Self {
        Self::Submenu(submenu)
    }
}

/// 子菜单的最宽宽度：最多窗口的一半。筛选菜单靠右，子菜单向左展开，只有这么多地方。
const SUBMENU_MAX_WIDTH: Rems = space(60.);
/// 子菜单一行里名字以外的宽度：菜单内边距、行内边距、勾选标记、应用图标和间距。
const SUBMENU_ROW_CHROME: Rems = space(16.);
/// 日历每格的边长（设计 px 28）。月历是 7 列，加面板左右内边距即弹层宽度。
const CALENDAR_CELL: Rems = space(7.);
/// 框选超过这个像素距离才算拖动（否则当作点选）。
const CALENDAR_DRAG_THRESHOLD: Pixels = px(4.);

/// `label_max_width`：名字的最宽宽度，超出截断。gpui-component 包在外面的行没有 `min_w_0`，
/// 只能从名字这一层限宽。`scrollable` 为 false 时菜单不限高、不出现滚动条，全部条目直接展开。
fn build_menu(
    menu: PopupMenu,
    entries: Vec<MenuEntry>,
    label_max_width: Option<Pixels>,
    scrollable: bool,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let menu = menu.scrollable(scrollable);
    entries.into_iter().fold(menu, |menu, entry| match entry {
        MenuEntry::Separator => menu.separator(),
        MenuEntry::Submenu(submenu) => {
            let entries = submenu.entries;
            menu.submenu_with_icon(
                submenu.icon.map(|icon| {
                    icon.kit_icon()
                        .text_color(theme::semantic(cx).text.secondary)
                }),
                submenu.label,
                window,
                cx,
                // 来源应用这类子菜单可能很长、名字很宽：限宽、按需限高滚动，否则会超出面板被裁掉。
                move |menu, window, cx| {
                    let rem = window.rem_size();
                    let max_width = SUBMENU_MAX_WIDTH
                        .to_pixels(rem)
                        .min(window.bounds().size.width / 2.);
                    let label_max_width = max_width - SUBMENU_ROW_CHROME.to_pixels(rem);
                    build_menu(
                        menu.scrollable(scrollable),
                        entries.clone(),
                        Some(label_max_width),
                        scrollable,
                        window,
                        cx,
                    )
                },
            )
        }
        MenuEntry::Item(item) => menu.item(menu_item(item, label_max_width, cx)),
    })
}

/// 时间筛选弹层的内容：紧凑月历（可点选或框选多个日期；今天以后不可选）。
///
/// 由 `PopoverPanel` 锚定在窗口底部居中渲染，不放进 `PopupMenu`。
pub fn calendar_popover_content(
    calendar: &MenuCalendar,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    menu_calendar_panel(calendar, window, cx)
}

/// 注册月历框选监听（canvas paint 阶段调用，弹层每帧重渲染时重新注册）：
/// 在月历内按下开始框选，按住移动时把矩形覆盖到的日期按基调并入或移出选择，松手收尾。
/// 基调由起点处日期的选中状态决定；监听挂在窗口上，指针拖出弹层也能继续框选。
fn register_calendar_drag_listeners(source: &MenuCalendar, window: &mut Window, _cx: &mut App) {
    let down_source = source.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _cx| {
        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
            return;
        }
        if !down_source
            .grid_bounds
            .borrow()
            .is_some_and(|bounds| bounds.contains(&event.position))
        {
            return;
        }
        let mode = down_source
            .cell_bounds
            .borrow()
            .iter()
            .find(|(_, bounds)| bounds.contains(&event.position))
            .map_or(DragMode::Add, |(day, _)| {
                if down_source.selected.borrow().contains(day) {
                    DragMode::Remove
                } else {
                    DragMode::Add
                }
            });
        *down_source.drag.borrow_mut() = Some(CalendarDrag {
            start: event.position,
            current: event.position,
            mode,
        });
    });

    let move_source = source.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _cx| {
        if phase != DispatchPhase::Capture || !event.dragging() {
            return;
        }
        let Some(mut drag) = *move_source.drag.borrow() else {
            return;
        };
        drag.current = event.position;
        let moved = drag.moved();
        *move_source.drag.borrow_mut() = Some(drag);
        if !moved {
            return;
        }
        let rect = drag.rect();
        let mut selected = move_source.selected.borrow_mut();
        let remove = matches!(drag.mode, DragMode::Remove);
        for (day, bounds) in move_source.cell_bounds.borrow().iter() {
            if !rect.intersects(bounds) || *day > move_source.today {
                continue;
            }
            if remove {
                selected.retain(|seen| seen != day);
            } else if !selected.contains(day) {
                selected.push(*day);
                selected.sort();
            }
        }
    });

    let up_source = source.clone();
    window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let Some(drag) = *up_source.drag.borrow() else {
            return;
        };
        let moved = drag.moved();
        *up_source.drag.borrow_mut() = None;
        if !moved {
            return;
        }
        let dates = up_source.selected.borrow().clone();
        (up_source.on_select)(&dates, window, cx);
        window.refresh();
    });

    // 框选期间每次鼠标移动后通知重绘，让框选矩形实时显示。
    let repaint_source = source.clone();
    window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
        if phase == DispatchPhase::Capture && repaint_source.drag.borrow().is_some() {
            window.refresh();
        }
    });
}

fn menu_calendar_panel(source: &MenuCalendar, window: &mut Window, cx: &mut App) -> AnyElement {
    let tokens = theme::semantic(cx);
    let menu = theme::components(cx).menu_item;
    let selected = source.selected.borrow().clone();
    let today = source.today;
    let first_day_of_week = source.first_day_of_week;
    let weekdays = &source.weekdays;
    let month_label = &source.month_label;
    let prev_label = &source.prev_label;
    let next_label = &source.next_label;
    let today_month = (today.year(), today.month());
    // 弹层内容每次重渲染都会重建闭包，翻月状态要留在本次打开期间，否则点一下就会跳回本月。
    let view_month = source.view_month.clone();
    let (year, month) = view_month.get().unwrap_or_else(|| {
        selected
            .last()
            .map(|day| (day.year(), day.month()))
            .unwrap_or(today_month)
    });
    let can_next = (year, month) < today_month;

    let nav_button = |icon: IconName, label: &SharedString, enabled: bool, delta: i64| {
        let view_month = view_month.clone();
        let hover_bg = tokens.fill.hover;
        let mut button = div()
            .id(if delta < 0 {
                "menu-calendar-prev"
            } else {
                "menu-calendar-next"
            })
            .flex()
            .size(space(6.))
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(theme::radius::SM);
        if enabled {
            button = button
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .text_color(tokens.text.secondary)
                .hover(move |style| style.bg(hover_bg))
                .on_click(move |_, window, _| {
                    if let Some(next) = shift_month((year, month), delta) {
                        view_month.set(Some(next));
                        window.refresh();
                    }
                });
        } else {
            button = button.text_color(tokens.text.faint);
        }
        button
            .child(Icon::new(icon).size(space(3.5)))
            .into_any_element()
    };

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(space(1.))
        .child(nav_button(IconName::ChevronLeft, prev_label, true, -1))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .justify_center()
                .kp_text(TextSize::Xs)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(tokens.text.primary)
                .child(month_label(year, month)),
        )
        .child(nav_button(IconName::ChevronRight, next_label, can_next, 1));

    let weekday_start = first_day_of_week.num_days_from_monday() as usize;
    let weekday_row = div().flex().children(
        weekdays
            .iter()
            .cycle()
            .skip(weekday_start)
            .take(7)
            .map(|weekday| {
                div()
                    .flex()
                    .size(CALENDAR_CELL)
                    .items_center()
                    .justify_center()
                    .kp_text(TextSize::Xs)
                    .text_color(tokens.text.muted)
                    .child(weekday.clone())
            }),
    );

    let drag_rect = source
        .drag
        .borrow()
        .filter(|drag| drag.moved())
        .map(CalendarDrag::rect);
    let cell_bounds = source.cell_bounds.clone();
    let selected_list = source.selected.clone();
    let on_select = source.on_select.clone();
    let drag_state = source.drag.clone();
    let weeks = month_cells(year, month, first_day_of_week)
        .into_iter()
        .map(|week| {
            div().flex().children(week.into_iter().map(|cell| {
                let Some(day) = cell else {
                    return div().size(CALENDAR_CELL).into_any_element();
                };
                let selected_day = selected.contains(&day);
                let future = day > today;
                let is_today = day == today;
                let key = i64::from(day.year()) * 10_000
                    + i64::from(day.month()) * 100
                    + i64::from(day.day());

                let mut cell = div()
                    .id(ElementId::NamedInteger(
                        "menu-calendar-day".into(),
                        key as u64,
                    ))
                    .role(gpui::Role::Button)
                    .aria_label(SharedString::from(day.format("%Y-%m-%d").to_string()))
                    .aria_selected(selected_day)
                    .flex()
                    .size(CALENDAR_CELL)
                    .items_center()
                    .justify_center()
                    .rounded(theme::radius::SM)
                    .kp_text(TextSize::Xs)
                    .child(SharedString::from(day.day().to_string()));

                if selected_day {
                    let hover_bg = tokens.accent.hover;
                    cell = cell
                        .cursor_pointer()
                        .bg(tokens.accent.solid)
                        .text_color(tokens.text.on_accent)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .hover(move |style| style.bg(hover_bg));
                } else if future {
                    cell = cell.text_color(tokens.text.faint);
                } else {
                    let hover_bg = tokens.fill.hover;
                    cell = cell
                        .cursor_pointer()
                        .text_color(if is_today {
                            tokens.accent.text
                        } else {
                            menu.foreground
                        })
                        .when(is_today, |cell| {
                            cell.font_weight(gpui::FontWeight::SEMIBOLD)
                        })
                        .hover(move |style| style.bg(hover_bg));
                }

                if !future {
                    let selected_list = selected_list.clone();
                    let on_select = on_select.clone();
                    let drag_state = drag_state.clone();
                    cell = cell.on_click(move |_, window, cx| {
                        if drag_state.borrow().is_some_and(|drag| drag.moved()) {
                            return;
                        }
                        let mut dates = selected_list.borrow_mut();
                        if let Some(index) = dates.iter().position(|it| *it == day) {
                            dates.remove(index);
                        } else {
                            dates.push(day);
                            dates.sort();
                        }
                        on_select(&dates, window, cx);
                    });
                }

                let slot = cell_bounds.clone();
                cell.child(
                    canvas(
                        move |_, _, _| {},
                        move |bounds, _, _, _| {
                            let mut list = slot.borrow_mut();
                            list.retain(|(seen, _)| *seen != day);
                            list.push((day, bounds));
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .into_any_element()
            }))
        });

    let drag_overlay = drag_rect.map(|rect| {
        let mut quad = gpui::fill(rect, theme::selection_tint(tokens.accent.solid))
            .corner_radii(theme::radius::SM.to_pixels(window.rem_size()));
        quad.border_widths = gpui::Edges::all(px(1.));
        quad.border_color = tokens.accent.solid;
        quad
    });
    let grid_bounds = source.grid_bounds.clone();
    let source_for_canvas = source.clone();
    let grid = div()
        .id("menu-calendar-grid")
        .relative()
        .flex()
        .flex_col()
        .gap(space(0.5))
        .child(weekday_row)
        .child(div().flex().flex_col().children(weeks))
        .child(
            canvas(
                move |bounds, _, _| {
                    *grid_bounds.borrow_mut() = Some(bounds);
                },
                move |_, _, window, cx| {
                    register_calendar_drag_listeners(&source_for_canvas, window, cx);
                    if let Some(quad) = drag_overlay {
                        window.paint_quad(quad);
                    }
                },
            )
            .absolute()
            .size_full(),
        );

    div()
        .id("menu-calendar-panel")
        .relative()
        .flex()
        .flex_col()
        .gap(space(2.))
        .p(space(3.))
        .rounded(theme::radius::LG)
        .bg(tokens.surface.overlay)
        .text_color(menu.foreground)
        .shadow(tokens.shadow.float())
        .child(header)
        .child(grid)
        .into_any_element()
}

/// 月份平移，返回（年, 月）；超出日期范围时为 `None`。
fn shift_month((year, month): (i32, u32), delta: i64) -> Option<(i32, u32)> {
    let index = i64::from(year)
        .checked_mul(12)?
        .checked_add(i64::from(month) - 1)?
        .checked_add(delta)?;
    let year = i32::try_from(index.div_euclid(12)).ok()?;
    let month = u32::try_from(index.rem_euclid(12) + 1).ok()?;
    NaiveDate::from_ymd_opt(year, month, 1)?;
    Some((year, month))
}

/// 某月在周视图里的格子：每行 7 格，不属于本月的格子为 `None`；只生成有日子的周。
fn month_cells(year: i32, month: u32, first_day_of_week: Weekday) -> Vec<[Option<NaiveDate>; 7]> {
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return Vec::new();
    };
    let Some(next) = first.checked_add_months(Months::new(1)) else {
        return Vec::new();
    };
    let days = (next - first).num_days();
    if days <= 0 {
        return Vec::new();
    }
    let offset = (first.weekday().num_days_from_monday() as i64
        - first_day_of_week.num_days_from_monday() as i64)
        .rem_euclid(7);
    let weeks = ((offset + days + 6) / 7) as usize;
    let mut rows = vec![[None; 7]; weeks];
    for day in 0..days {
        let slot = (offset + day) as usize;
        if let Some(cell) = rows
            .get_mut(slot / 7)
            .and_then(|row| row.get_mut(slot % 7))
        {
            *cell = first.checked_add_days(Days::new(day as u64));
        }
    }
    rows
}

/// 选中、危险和禁用状态同时作用于文字和图标。自绘内容需显式跟随父菜单的禁用状态。
fn menu_item(item: MenuItem, label_max_width: Option<Pixels>, cx: &App) -> PopupMenuItem {
    let tokens = theme::semantic(cx);
    let menu = theme::components(cx).menu_item;
    let label = item.label;
    let image = item.image;
    let image_placeholder = item.image_placeholder;
    let shortcut = item.shortcut;
    let checked = item.checked;
    let color = if item.disabled {
        menu.disabled
    } else if item.danger {
        menu.danger
    } else if item.warning {
        tokens.status.warning.text
    } else if checked {
        tokens.accent.text
    } else {
        menu.foreground
    };
    let icon_color = if item.disabled || item.danger || item.warning || checked {
        color
    } else {
        tokens.text.secondary
    };
    let handler = item.on_click;

    PopupMenuItem::element(move |_, cx| {
        let tokens = theme::semantic(cx);

        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap(space(3.))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(space(2.))
                    .map(|row| match (image.clone(), image_placeholder) {
                        (Some(image), _) => {
                            row.child(img(ImageSource::Render(image)).size(space(4.)).flex_none())
                        }
                        (None, Some(icon)) => row.child(
                            crate::Icon::new(icon)
                                .size(space(4.))
                                .color(tokens.text.muted),
                        ),
                        (None, None) => row,
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when_some(label_max_width, |label, width| label.max_w(width))
                            .kp_text(TextSize::Sm)
                            .text_color(color)
                            .child(label.clone()),
                    ),
            )
            .when_some(shortcut.clone(), |row, shortcut| {
                row.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .kp_text(TextSize::Xs)
                        .text_color(if item.disabled {
                            menu.disabled
                        } else {
                            tokens.text.muted
                        })
                        .child(shortcut),
                )
            })
    })
    .checked(item.checked)
    .disabled(item.disabled)
    .on_click(move |_, window, cx| handler(window, cx))
    .when_some(item.icon, |entry, icon| {
        entry.icon(icon.kit_icon().text_color(icon_color))
    })
}

/// 给元素挂右键菜单。`build` 在每次打开时调用；返回空列表时不弹出。
///
/// 菜单在帧外构建时就拿走焦点：gpui-component 要到画菜单那一帧的 prepaint 里才聚焦菜单，
/// 那时先画的元素（例如列表）已按旧焦点向无障碍树报过焦点，同一帧两个节点报焦点在 debug 下会 panic。
pub fn context_menu<E>(
    element: E,
    build: impl Fn(&mut Window, &mut App) -> Vec<MenuEntry> + 'static,
) -> AnyElement
where
    E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
{
    element
        .context_menu(move |menu, window, cx| {
            let entries = build(window, cx);
            let menu = build_menu(menu, entries, None, false, window, cx);
            if !menu.is_empty() {
                window.focus(&menu.focus_handle(cx), cx);
            }
            menu
        })
        .into_any_element()
}

/// 焦点在打开的菜单里时关掉它（连同父菜单），例如窗口隐藏时。没有打开的菜单时什么也不做。
pub fn dismiss_menu(window: &mut Window, cx: &mut App) {
    if menu_open(window) {
        window.dispatch_action(Box::new(gpui_base::actions::Cancel), cx);
    }
}

/// 焦点是否在打开的菜单里。
pub fn menu_open(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|context| context.contains(POPUP_MENU_CONTEXT))
}

/// 菜单的触发元素：一个可自由排版的容器，点击（或右键）时打开菜单。
pub struct MenuTrigger {
    base: Stateful<Div>,
    id: ElementId,
    selected: bool,
}

impl MenuTrigger {
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: div().id(id.clone()),
            id,
            selected: false,
        }
    }

    /// 点击打开 `build` 给出的菜单（antd `Dropdown trigger={["click"]}`），菜单左上角对齐触发元素左下角。
    pub fn dropdown(
        self,
        build: impl Fn(&mut Window, &mut App) -> Vec<MenuEntry> + 'static,
    ) -> AnyElement {
        self.dropdown_menu(move |menu, window, cx| {
            let entries = build(window, cx);
            build_menu(menu, entries, None, true, window, cx)
        })
        .into_any_element()
    }

    /// 右键打开 `build` 给出的菜单，菜单左下角对齐触发元素左上角：开在它上方，不压住被右键的元素，
    /// 放不下时贴着窗口边缘。触发元素在父元素里最多占满一行。
    ///
    /// 与 [`context_menu`] 不同，菜单按触发元素定位，不按指针位置；`build` 在每次打开时调用。
    pub fn right_click_menu(
        self,
        build: impl Fn(&mut Window, &mut App) -> Vec<MenuEntry> + 'static,
    ) -> AnyElement {
        let id = Arc::new(self.id.clone());
        let menu_id = ElementId::NamedChild(id.clone(), "menu".into());

        Popover::new(ElementId::NamedChild(id, "popover".into()))
            .appearance(false)
            .overlay_closable(false)
            .mouse_button(MouseButton::Right)
            .anchor(Anchor::BottomLeft)
            .trigger_style(StyleRefinement::default().max_w_full().min_w_0())
            .trigger(self)
            .content(move |_, window, cx| {
                // 打开期间内容每帧都会调用，菜单只建一次；关上后这一格随之回收，下次打开重建。
                let slot =
                    window.use_keyed_state(menu_id.clone(), cx, |_, _| None::<Entity<PopupMenu>>);
                if let Some(menu) = slot.read(cx).clone() {
                    return menu;
                }

                let entries = build(window, cx);
                let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
                    build_menu(menu, entries, None, false, window, cx)
                });
                window.focus(&menu.focus_handle(cx), cx);
                let popover = cx.entity().downgrade();
                window
                    .subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
                        popover
                            .update(cx, |state, cx| state.dismiss(window, cx))
                            .ok();
                    })
                    .detach();
                slot.update(cx, |slot, _| *slot = Some(menu.clone()));
                menu
            })
            .into_any_element()
    }
}

impl Styled for MenuTrigger {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for MenuTrigger {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for MenuTrigger {}

impl ParentElement for MenuTrigger {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Selectable for MenuTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }

    /// 打开菜单不改触发元素的外观：选中态由调用方按业务含义设置。
    fn open(self, _: bool) -> Self {
        self
    }
}

impl IntoElement for MenuTrigger {
    type Element = Stateful<Div>;

    fn into_element(self) -> Self::Element {
        self.base.cursor_pointer()
    }
}

impl DropdownMenu for MenuTrigger {}

/// 受控弹层：`open` 由调用方持有，点击外部或 Esc 时通过 `on_close` 通知调用方把自己置回关闭。
///
/// 内容由 `build` 返回，按触发元素左下角对齐展开；与 [`MenuTrigger::dropdown`] 不同，
/// 弹层内容不依赖菜单项模型，适合网格、面板这类自定义内容。
/// 弹层开合与内容构建的回调签名。
type PopoverCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type PopoverContent = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

#[derive(IntoElement)]
pub struct PopoverPanel {
    id: ElementId,
    open: bool,
    on_close: PopoverCallback,
    on_open: Option<PopoverCallback>,
    trigger: Option<PopoverTrigger>,
    content: Option<PopoverContent>,
    anchor: Anchor,
}

/// `Popover::trigger` 要求触发元素实现 `Selectable`；这里给任意元素补一个不改变外观的实现。
struct PopoverTrigger {
    element: AnyElement,
    selected: bool,
}

impl Selectable for PopoverTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }

    fn open(self, _: bool) -> Self {
        self
    }
}

impl IntoElement for PopoverTrigger {
    type Element = AnyElement;

    fn into_element(self) -> Self::Element {
        self.element
    }
}

impl PopoverPanel {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            open: false,
            on_close: Rc::new(|_, _| {}),
            on_open: None,
            trigger: None,
            content: None,
            anchor: Anchor::TopLeft,
        }
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Rc::new(handler);
        self
    }

    /// 弹层自己请求打开（点击触发区域）时回调；受控调用方据此把 `open` 置回 true。
    pub fn on_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    pub fn trigger(mut self, trigger: impl IntoElement) -> Self {
        self.trigger = Some(PopoverTrigger {
            element: trigger.into_any_element(),
            selected: false,
        });
        self
    }

    pub fn content(
        mut self,
        build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.content = Some(Rc::new(build));
        self
    }

    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }
}

impl RenderOnce for PopoverPanel {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let on_close = self.on_close;
        let on_open = self.on_open;
        let content = self.content;
        Popover::new(ElementId::NamedChild(Arc::new(self.id), "popover".into()))
            .appearance(false)
            .overlay_closable(true)
            .anchor(self.anchor)
            .open(self.open)
            .on_open_change(move |open, window, cx| {
                if *open {
                    if let Some(on_open) = &on_open {
                        on_open(window, cx);
                    }
                } else {
                    on_close(window, cx);
                }
            })
            .when_some(self.trigger, |popover, trigger| popover.trigger(trigger))
            .content(move |_, window, cx| {
                content
                    .as_ref()
                    .map(|build| build(window, cx))
                    .unwrap_or_else(|| div().into_any_element())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dates(rows: &[[Option<NaiveDate>; 7]]) -> Vec<Vec<u32>> {
        rows.iter()
            .map(|week| {
                week.iter()
                    .map(|cell| cell.map_or(0, |day| day.day()))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn month_grid_starts_on_the_configured_weekday() {
        // 2026-12-01 是周二。
        let monday = dates(&month_cells(2026, 12, Weekday::Mon));
        assert_eq!(monday[0], [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(monday[4], [28, 29, 30, 31, 0, 0, 0]);
        assert_eq!(monday.len(), 5);

        let sunday = dates(&month_cells(2026, 12, Weekday::Sun));
        assert_eq!(sunday[0], [0, 0, 1, 2, 3, 4, 5]);
        assert_eq!(sunday.len(), 5);
    }

    #[test]
    fn month_grid_grows_a_sixth_row_only_when_needed() {
        // 2026-08-01 是周六，按周一开头共 6 周。
        let rows = month_cells(2026, 8, Weekday::Mon);
        assert_eq!(rows.len(), 6);
        assert_eq!(dates(&rows)[0], [0, 0, 0, 0, 0, 1, 2]);
        assert_eq!(dates(&rows)[5], [31, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn shifting_months_crosses_year_boundaries() {
        assert_eq!(shift_month((2026, 12), 1), Some((2027, 1)));
        assert_eq!(shift_month((2026, 1), -1), Some((2025, 12)));
        assert_eq!(shift_month((2026, 6), -6), Some((2025, 12)));
        assert_eq!(shift_month((2026, 6), 6), Some((2026, 12)));
    }
}
