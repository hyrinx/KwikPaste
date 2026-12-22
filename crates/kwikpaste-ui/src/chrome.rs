//! 剪贴板面板共用的图标按钮、快捷键角标与分隔线。

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Div, ElementId, InteractiveElement as _,
    IntoElement, ParentElement as _, Radians, Rems, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_base::animation::cubic_bezier;

use crate::{IconName, KeyHint, TooltipExt as _, theme};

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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// 无底，悬停出填充色、图标加深。
    Text,
    /// 选中：淡主色底、主色图标（固定窗口按钮）。
    Selected,
    /// 分组栏选中项：中性填充底。
    Chip,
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
    let (color, background, hover, pressed) = match look {
        Look::Text => (button.foreground, None, button.hover, button.pressed),
        Look::Selected => (
            semantic.accent.text,
            Some(button.selected),
            button.selected_hover,
            button.selected_hover,
        ),
        Look::Chip => (
            button.chip_foreground,
            Some(button.chip_background),
            button.chip_hover,
            button.pressed,
        ),
        Look::TabActive => (
            button.chip_foreground,
            None,
            button.chip_hover,
            button.pressed,
        ),
    };
    let hover_color = if look == Look::Text {
        semantic.text.primary
    } else {
        color
    };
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
        .when_some(background, |button, background| button.bg(background))
        .hover(move |style| style.bg(hover).text_color(hover_color))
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

/// 一排页签的选中态落位：切换时选中块从上一个页签滑到新页签。
///
/// 调用方每个渲染前把当前选中项交给 [`Self::set_selected`]，切换一次记一次新的滑动。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabSlide {
    /// 滑动起点页签（上一次的选中项）。
    from: usize,
    /// 当前选中页签。
    to: usize,
    /// 重播代号：每次切换递增，动画元素按它重新起跑。
    generation: u64,
}

impl TabSlide {
    pub fn new(selected: usize) -> Self {
        Self {
            from: selected,
            to: selected,
            generation: 0,
        }
    }

    /// 跟随选中项；真的换了页签才记一次滑动，重复赋值不会重播动画。
    pub fn set_selected(&mut self, selected: usize) {
        if self.to == selected {
            return;
        }
        self.from = self.to;
        self.to = selected;
        self.generation = self.generation.wrapping_add(1);
    }
}

/// 页签行：一排等宽图标按钮，选中块在页签之间滑动。
///
/// 页签是等宽等距的，落位直接由序号算出，不需要测量布局；行内不换行，放不下时由调用方裁剪。
/// 动效时长由调用方按全局档位给出，传 [`Duration::ZERO`] 时直接落位、不起动画。
pub fn tab_strip(
    id: &'static str,
    tabs: Vec<AnyElement>,
    slide: TabSlide,
    gap: Rems,
    duration: Duration,
    cx: &App,
) -> AnyElement {
    let button = &theme::components(cx).icon_button;
    let step = theme::panel::TAB_SIDE.0 + gap.0;
    let from = Rems(slide.from as f32 * step);
    let to = Rems(slide.to as f32 * step);

    let indicator = div()
        .absolute()
        .top_0()
        .flex_none()
        .size(theme::panel::TAB_SIDE)
        .rounded(theme::space(1.75))
        .bg(button.chip_background);

    let indicator = if duration.is_zero() {
        indicator.left(to).into_any_element()
    } else {
        indicator
            .with_animation(
                ElementId::NamedInteger(id.into(), slide.generation),
                Animation::new(duration).with_easing(cubic_bezier(0.33, 1., 0.68, 1.)),
                move |indicator, delta| indicator.left(Rems(from.0 + (to.0 - from.0) * delta)),
            )
            .into_any_element()
    };

    div()
        .relative()
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(gap)
        .child(indicator)
        .children(tabs)
        .into_any_element()
}
