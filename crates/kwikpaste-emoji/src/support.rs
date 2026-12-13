//! 系统 emoji 字体的字形支持检测。
//!
//! Windows 的 Segoe UI Emoji 没有国旗连字，区域指示符只会排成两个字母；旧版字体也缺
//! Unicode 18.0 的新码位。这些字形在格子里画不出预期的图案，整批隐藏。
//! macOS 的 Apple Color Emoji 支持国旗连字，扫描后自然保留。

use std::{collections::HashSet, sync::OnceLock, time::Instant};

use gpui::{Font, SharedString, TextRun, Window, black, font, px};
use kwikpaste_ui::theme::fonts;

use crate::data::data;

/// 判定用的字号：与网格格子一致（[`crate::view`] 的 `TextSize::TwoXl`），保证连字行为相同。
const FONT_SIZE: f32 = 24.;

/// 系统 emoji 字体画不出来的字形：进程内只扫描一次。
static UNSUPPORTED: OnceLock<HashSet<SharedString>> = OnceLock::new();

/// 系统 emoji 字体画不出来的字形集合；首次调用时扫描全库并记日志。
pub fn unsupported(window: &Window) -> &'static HashSet<SharedString> {
    UNSUPPORTED.get_or_init(|| scan(window))
}

/// 逐个排版全库字形：恰好一个字形且不是 `.notdef`（字形下标 0）才算画得出来。
fn scan(window: &Window) -> HashSet<SharedString> {
    let started = Instant::now();
    let font = font(fonts::EMOJI_FAMILY);
    let mut unsupported = HashSet::new();

    for item in &data().items {
        if is_drawable(window, &font, &item.glyph) {
            continue;
        }
        unsupported.insert(item.glyph.clone());
    }

    log::info!(
        "emoji: {} of {} glyphs unrendered by {} in {:?}",
        unsupported.len(),
        data().items.len(),
        fonts::EMOJI_FAMILY,
        started.elapsed()
    );

    unsupported
}

/// 一个字形在 emoji 字体下是否排成单独一张图（连字成功且无缺字）。
fn is_drawable(window: &Window, font: &Font, glyph: &SharedString) -> bool {
    let run = TextRun {
        len: glyph.len(),
        font: font.clone(),
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(glyph.clone(), px(FONT_SIZE), &[run], None);

    let mut glyphs = shaped.runs.iter().flat_map(|run| run.glyphs.iter());
    let Some(first) = glyphs.next() else {
        return false;
    };

    first.id.0 != 0 && glyphs.next().is_none()
}
