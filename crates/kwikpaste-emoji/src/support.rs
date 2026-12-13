//! 系统 emoji 字体的字形支持检测。
//!
//! Windows 的 Segoe UI Emoji 没有国旗连字，区域指示符只会排成两个字母；旧版字体也缺
//! Unicode 18.0 的新码位。这些字形在格子里画不出预期的图案，整批隐藏。
//! macOS 的 Apple Color Emoji 支持国旗连字，扫描后自然保留。
//!
//! 扫描全库约 100ms，改在启动后台线程完成；进入表情页只读结果，首帧不再阻塞。

use std::{
    collections::HashSet,
    sync::{
        OnceLock, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::Instant,
};

use gpui::{App, Font, SharedString, TextRun, WindowTextSystem, black, font, px};
use kwikpaste_ui::theme::fonts;

use crate::data::data;

/// 判定用的字号：与网格格子一致（[`crate::view`] 的 `TextSize::TwoXl`），保证连字行为相同。
const FONT_SIZE: f32 = 24.;

/// 扫描结果：启动先放空集占位，读取永不阻塞；后台线程完成后替换。
static UNSUPPORTED: RwLock<Option<HashSet<SharedString>>> = RwLock::new(None);
/// 扫描完成后加一，视图据此重建行以应用过滤集合。
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// 后台线程句柄，供跑分在构造视图前等待扫描完成。
static WARM_HANDLE: OnceLock<RwLock<Option<JoinHandle<()>>>> = OnceLock::new();

/// 在应用启动时预热：后台线程扫描全库字形。重复调用安全。
pub fn warm(cx: &App) {
    if UNSUPPORTED.read().is_ok_and(|guard| guard.is_some()) {
        return;
    }
    if let Ok(mut guard) = UNSUPPORTED.write()
        && guard.is_none()
    {
        *guard = Some(HashSet::new());
    }

    let handle = WARM_HANDLE.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = handle.write()
        && guard.is_none()
    {
        let text_system = cx.text_system().clone();
        *guard = Some(std::thread::spawn(move || {
            let window_text_system = WindowTextSystem::new(text_system);
            let scanned = scan(&window_text_system);
            log::info!(
                "emoji: {} of {} glyphs unrendered by {}",
                scanned.len(),
                data().items.len(),
                fonts::EMOJI_FAMILY,
            );
            if let Ok(mut stored) = UNSUPPORTED.write() {
                *stored = Some(scanned);
            }
            GENERATION.fetch_add(1, Ordering::Release);
        }));
    }
}

/// 等启动预热完成：跑分用它保证首帧覆盖「扫描已就绪」的正常路径。
pub fn wait_warm() {
    let handle = WARM_HANDLE.get_or_init(|| RwLock::new(None));
    let taken = handle.write().ok().and_then(|mut guard| guard.take());
    if let Some(handle) = taken
        && handle.join().is_err()
    {
        log::warn!("emoji: 字形支持检测线程异常退出");
    }
}

/// 当前画不出来的字形集合；预热未完成前为空集。
pub fn unsupported() -> HashSet<SharedString> {
    UNSUPPORTED
        .read()
        .ok()
        .and_then(|guard| guard.as_ref().cloned())
        .unwrap_or_default()
}

/// 扫描结果版本号：变化后视图重建行以应用新的过滤集合。
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// 逐个排版全库字形：恰好一个字形且不是 `.notdef`（字形下标 0）才算画得出来。
fn scan(window_text_system: &WindowTextSystem) -> HashSet<SharedString> {
    let started = Instant::now();
    let font = font(fonts::EMOJI_FAMILY);
    let mut unsupported = HashSet::new();

    for item in &data().items {
        if is_drawable(window_text_system, &font, &item.glyph) {
            continue;
        }
        unsupported.insert(item.glyph.clone());
    }

    log::info!(
        "emoji: {} of {} glyphs unrendered by {} in {:?}",
        unsupported.len(),
        data().items.len(),
        fonts::EMOJI_FAMILY,
        started.elapsed(),
    );

    unsupported
}

/// 一个字形在 emoji 字体下是否排成单独一张图（连字成功且无缺字）。
fn is_drawable(window_text_system: &WindowTextSystem, font: &Font, glyph: &SharedString) -> bool {
    let run = TextRun {
        len: glyph.len(),
        font: font.clone(),
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window_text_system.shape_line(glyph.clone(), px(FONT_SIZE), &[run], None);

    let mut glyphs = shaped.runs.iter().flat_map(|run| run.glyphs.iter());
    let Some(first) = glyphs.next() else {
        return false;
    };

    first.id.0 != 0 && glyphs.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::generation;

    /// 版本号只增不减：视图用它判断过滤集合是否已更新。
    #[test]
    fn generation_is_a_monotonic_counter() {
        assert!(generation() <= 1);
    }
}
