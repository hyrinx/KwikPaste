//! 偏好设置里可拖动排序的行（采集顺序、快捷动作管理）。

use gpui::{Bounds, ElementId, InteractiveElement as _, Pixels, StyleRefinement, Styled as _, div};
use kwikpaste_ui::{
    KpStyled as _,
    theme::{self, SemanticTokens, TextSize, space},
};

/// 可排序行的共同外观：把手在左侧，整行都能拖。
pub(super) fn row(id: impl Into<ElementId>, tokens: &SemanticTokens) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(space(2.))
        .px(space(3.))
        .py(space(1.5))
        .rounded(theme::radius::SM)
        .hover(|style| style.bg(tokens.fill.subtle))
        .cursor(gpui::CursorStyle::OpenHand)
}

/// 拖动排序时跟随指针的预览卡片：还原整行的样子而不是缩成一个小标签。宽度与高度直接取源行
/// 的布局尺寸，主色描边加浮层阴影让它明显「浮」在列表上方。
pub(super) fn drag_card(tokens: &SemanticTokens, bounds: Bounds<Pixels>) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(space(2.))
        .w(bounds.size.width)
        .h(bounds.size.height)
        .px(space(3.))
        .rounded(theme::radius::MD)
        .border_1()
        .border_color(tokens.accent.solid)
        .bg(tokens.surface.raised)
        .shadow(tokens.shadow.overlay.to_vec())
        .kp_text(TextSize::Sm)
        .text_color(tokens.text.primary)
}

/// 拖到这一行上方时的落点提示：主色浅底。不改边框宽度，拖动途中行高不跳。
pub(super) fn drop_target(style: StyleRefinement, tokens: &SemanticTokens) -> StyleRefinement {
    style
        .bg(tokens.accent.subtle)
        .border_color(tokens.accent.solid)
}
