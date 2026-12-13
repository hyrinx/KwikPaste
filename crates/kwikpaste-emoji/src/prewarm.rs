//! 表情字形预热：启动后分帧把全库 emoji 按网格同款字号渲染一遍。
//!
//! 首次滚动表情页卡顿的根因是每个字形第一次光栅化（DirectWrite 彩色字形 + 图集填充）
//! 集中在滚动逐屏发生；预热把这笔开销摊到启动后的前一两秒，之后滚动直接命中字形缓存。

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div};
use kwikpaste_ui::{KpStyled as _, theme::TextSize};

use crate::data::data;

/// 每帧预热的字形数量：全库约 3900 个，两秒左右滚完，单帧光栅化开销不致掉帧；
/// 少量字形始终落在窗口内，保证每个都真正走完光栅化。
const CHUNK: usize = 32;

/// 预热视图：近乎透明、不拦截输入，宿主在根上挂载，渲染完全库即摘除。
pub struct EmojiPrewarm {
    /// 下一个待渲染的字形下标；渲染帧推进，窗口不可见时暂停，可见后续跑。
    cursor: usize,
}

impl Default for EmojiPrewarm {
    fn default() -> Self {
        Self::new()
    }
}

impl EmojiPrewarm {
    /// 从全库第一个字形开始预热。
    pub fn new() -> Self {
        Self { cursor: 0 }
    }

    /// 是否已渲染完全部字形（宿主据此摘除预热层）。
    pub fn done(&self) -> bool {
        self.cursor >= data().items.len()
    }
}

impl Render for EmojiPrewarm {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let items = &data().items;
        let mut layer = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_wrap()
            .content_start()
            // 接近全透明：字形仍走完整的光栅化与缓存路径，但视觉不可见。
            .opacity(0.01);
        let start = self.cursor;
        if start < items.len() {
            let end = (start + CHUNK).min(items.len());
            for item in items.iter().skip(start).take(end - start) {
                layer = layer.child(
                    // 与网格格子同款字号与字体：命中的是同一份字形缓存。
                    div()
                        .flex_none()
                        .kp_text(TextSize::TwoXl)
                        .kp_emoji()
                        .child(item.glyph.clone()),
                );
            }
            self.cursor = end;
            // 未滚完时请求下一帧继续推进（同平滑滚动的每帧驱动）。
            window.request_animation_frame();
        }
        layer
    }
}
