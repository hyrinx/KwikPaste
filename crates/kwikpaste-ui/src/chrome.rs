//! 剪贴板面板共用的图标按钮、快捷键角标与分隔线。

use std::time::Duration;

use gpui::{
    AnyElement, App, Corners, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Radians, Rems, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, fill, prelude::FluentBuilder as _,
};

use crate::{IconName, KeyHint, TooltipExt as _, motion, theme};

/// 按钮里的图标：内置图标（可旋转）或资源路径（自定义分组图标）。
#[derive(Clone)]
pub enum Glyph {
    Icon(IconName),
    Rotated(IconName, Radians),
    Path(SharedString),
}

impl Glyph {
    /// 未指定颜色时继承按钮的文字色，内置图标和自定义 SVG 同步响应悬停与按下。
    fn icon(&self, size: Rems) -> gpui_component::Icon {
        match self {
            Self::Icon(name) => name.kit_icon(),
            Self::Rotated(name, angle) => name.kit_icon().rotate(*angle),
            Self::Path(path) => gpui_component::Icon::empty().path(path.clone()),
        }
        .size(size)
    }

    pub fn render(&self, size: Rems, color: gpui::Hsla) -> AnyElement {
        self.icon(size).text_color(color).into_any_element()
    }
}

/// 面板图标按钮的外观。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    /// 无底，悬停出填充色、图标加深。
    Text,
    /// 淡主色底、主色图标。参数是从未选中到选中的绘制进度。
    Selected(f32),
    /// 分组栏选中项：中性填充底，进度同上。
    Chip(f32),
    /// [`tab_strip`] 里被选中的页签：底色由滑动的指示块画，按钮自己只把图标加深。
    TabActive,
}

/// 图标按钮：`hint` 是按住修饰键时显示的角标（`None` 时不显示）。调用方挂点击。
pub fn icon_button(
    cx: &App,
    id: impl Into<ElementId>,
    glyph: Glyph,
    label: SharedString,
    hint: Option<SharedString>,
    look: Look,
) -> Stateful<Div> {
    let semantic = theme::semantic(cx);
    let button = &theme::components(cx).icon_button;
    let (progress, selected_color, fill, hover, pressed) = match look {
        Look::Text => (
            0.,
            button.foreground,
            button.hover,
            button.hover,
            button.pressed,
        ),
        Look::Selected(progress) => (
            progress,
            semantic.accent.text,
            button.selected,
            button.selected_hover,
            button.selected_hover,
        ),
        Look::Chip(progress) => (
            progress,
            button.chip_foreground,
            button.chip_background,
            button.chip_hover,
            button.pressed,
        ),
        Look::TabActive => (
            0.,
            button.chip_foreground,
            button.chip_hover,
            button.chip_hover,
            button.pressed,
        ),
    };
    let color = if matches!(look, Look::TabActive) {
        button.chip_foreground
    } else {
        crate::motion::mix(button.foreground, selected_color, progress)
    };
    let hover_color = crate::motion::mix(semantic.text.primary, selected_color, progress);
    let hover = crate::motion::mix(button.hover, hover, progress);
    let pressed = crate::motion::mix(button.pressed, pressed, progress);
    let shared_hover = matches!(look, Look::Chip(_)) && !cx.reduce_motion();
    let hinted = hint.is_some();
    let keyshortcuts = hint.clone();

    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .when_some(keyshortcuts, |button, key| button.aria_keyshortcuts(key))
        .relative()
        .flex()
        .flex_none()
        .size(theme::control_height::SM)
        .items_center()
        .justify_center()
        .rounded(theme::radius::LG)
        .text_color(color)
        .cursor_pointer()
        .when(progress > 0., |button| button.bg(fill.opacity(progress)))
        .hover(move |style| {
            let style = style.text_color(hover_color);
            if shared_hover && progress == 0. {
                style
            } else {
                style.bg(hover)
            }
        })
        .active(move |style| style.bg(pressed).text_color(hover_color))
        .child(
            div()
                .flex()
                .when(hinted, |icon| icon.opacity(0.))
                .child(glyph.icon(theme::TextSize::Base.font_size())),
        )
        .when_some(hint, |button, key| {
            button.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(KeyHint::new(key)),
            )
        })
        .kp_tooltip(label)
}

/// 分组栏里分隔范围、分类、自定义分组三段的竖线。
pub fn separator(cx: &App) -> Div {
    div()
        .flex_none()
        .mx(theme::panel::BAR_GAP)
        .h(theme::space(4.))
        .w(gpui::px(1.))
        .bg(theme::semantic(cx).border.divider)
}

/// 三页共用的底栏容器：36 px 高、左右 12 px 留白、内容两端分布。
pub fn panel_footer() -> Div {
    div()
        .flex()
        .flex_none()
        .h(theme::panel::FOOTER_HEIGHT)
        .items_center()
        .justify_between()
        .gap(theme::space(2.))
        .px(theme::panel::PADDING_X)
}

/// 页签行：一排等宽图标按钮，选中块在页签之间滑动。
///
/// `selected` 是当前选中页签，`None` 时不画选中块。相邻页签之间从当前位置连续滑动，
/// 跳过多项、换行或布局变化直接落位。行内不换行，放不下时由调用方裁剪。
/// 时长由调用方给出，传 [`Duration::ZERO`] 或启用减少动画时直接落位。
pub fn tab_strip(
    id: &'static str,
    tabs: Vec<AnyElement>,
    selected: Option<usize>,
    gap: Rems,
    duration: Duration,
    cx: &App,
) -> AnyElement {
    let background = theme::components(cx).icon_button.chip_background;

    motion::indicator_with_duration(
        id,
        duration,
        move |_, _, _| selected,
        move |bounds, window, _| {
            let radius = theme::space(1.75).to_pixels(window.rem_size());
            window.paint_quad(fill(bounds, background).corner_radii(Corners::all(radius)));
        },
    )
    .flex()
    .flex_none()
    .flex_row()
    .items_center()
    .gap(gap)
    .children(tabs)
    .into_any_element()
}
