//! 表情页跑分（`KWIKPASTE_SELFTEST=1 KwikPaste --selftest-emoji-bench`）：
//! 用真实的 [`EmojiView`] 与 `ListState` 跑三段式窗口（顶部分类页签栏 + 中间视口 +
//! 底部底栏），按六个阶段依次驱动并采样：
//!
//! 1. `01-first-screen`：窗口出现到首屏图片全显、构造与首帧预算；
//! 2. `02-jump-bottom`：首屏直接一步跳到底部；
//! 3. `03-jump-large-span`：从顶部大跨度跳到靠后分类（非页签点击）；
//! 4. `04-scroll`：逐帧下滚（冷）与上滚（热），量帧耗时、跳动与内容总高；
//! 5. `05-category-tabs`：宿主分组栏与 Rail 页签点击两条路径的定位精度；
//! 6. `06-fold-expand`：分类标题行的折叠与展开。
//!
//! 每阶段以 `emoji bench PHASE <slug>: begin/end` 打点，便于拆分日志归因：
//! - 滚动帧耗时（render→paint 的 mean / p95）与逻辑顶部的跳变；
//! - 视口收敛覆盖：滚动中占位允许（异步解码在途），停手收敛后视口必须全部有图；
//! - 内容总高在滚动全程是否恒定（滚动条滑块不该忽大忽小）；
//! - 页签定位精度：宿主分组栏与 Rail 页签点击后，目标分类标题行是否顶到视口顶端（0 px 误差）；
//! - 数据规模下限（行数、计入底栏总数的格子数）。
//!
//! 结果写进日志，每条门槛一行 `emoji bench GATE …`；未过退出码 3。
//!
//! 性能结论只取 release 数据：debug 未优化，冷字形光栅化慢数倍且波动大。
//! 首帧与下滚含字形图集首次填充的固有成本；回程热滚才代表日常流畅度。

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Context, Element,
    ElementId, Entity, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    ParentElement as _, Pixels, Render, Styled as _, Window, WindowOptions, div, px,
};

use crate::{
    EmojiCategoryId, EmojiLayout, EmojiPaths, EmojiView,
    data::EMOJI_CATEGORIES,
    texts::{self, EmojiTexts},
    view::BenchGeom,
};

/// 构造预算（微秒）：构造表情视图 + 设置布局的同步工作，必须留在一帧内。
/// 字形支持检测曾在这段里同步扫描全库约 100ms，这条门禁专防它回归。
const CONSTRUCT_BUDGET_US: f64 = 16_000.;
/// 首帧预算（微秒）：到首帧 paint 结束。可见格子的彩色字形首次进图集是固有成本，
/// release 实测约 170ms、随机器负载波动；这里只拦量级回归（例如同步扫描回到主线程）。
/// 真正的同步阻塞由上面的构造门禁守住。
const FIRST_FRAME_BUDGET_US: f64 = 250_000.;
/// 冷滚动帧预算：首次经过的格子要光栅化字形进图集，release p95 实测约 33ms；只拦量级回归。
const COLD_SCROLL_BUDGET_US: f64 = 60_000.;
/// 分类标题展开/折叠预算（微秒）：点击标题到视口内新出现的格子全部有图。
const TOGGLE_BUDGET_US: f64 = 160_000.;
/// 切换帧预算（微秒）：点击标题触发的那一帧 render→paint，需守住 60fps。
const TOGGLE_FRAME_BUDGET_US: f64 = 16_000.;

/// 每帧 render→paint 的跨度（微秒），由 [`TimingFrame`] 在 paint 末尾写入。
#[derive(Clone, Copy, Debug, Default)]
struct FrameTiming {
    /// 表情视图构造开始时刻，用于量构造与首帧总耗时。
    created_at: Option<Instant>,
    render_start: Option<Instant>,
    span_us: f64,
    /// 构造视图 + 设置布局的跨度（微秒）。
    construct_us: f64,
    /// 首帧从构造到 paint 结束的跨度（微秒）。
    first_frame_us: f64,
    /// 已完成的 paint 次数与最近一次 paint 结束时刻（折叠测试用来抓切换帧）。
    paint_count: u64,
    last_paint_at: Option<Instant>,
}

/// 包住跑分视图，paint 结束时记下这一帧的 render→paint 总耗时。
struct TimingFrame {
    child: AnyElement,
    timing: Rc<RefCell<FrameTiming>>,
}

impl IntoElement for TimingFrame {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for TimingFrame {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        let Ok(mut timing) = self.timing.try_borrow_mut() else {
            return;
        };
        if let Some(started) = timing.render_start {
            timing.span_us = started.elapsed().as_secs_f64() * 1e6;
        }
        if timing.first_frame_us == 0.
            && let Some(created) = timing.created_at
        {
            timing.first_frame_us = created.elapsed().as_secs_f64() * 1e6;
        }
        timing.paint_count += 1;
        timing.last_paint_at = Some(Instant::now());
    }
}

/// 跑分视图：持有真实表情视图与帧计时器。驱动逻辑在 [`start`] 的异步任务里。
struct BenchView {
    emoji: gpui::Entity<EmojiView>,
    timing: Rc<RefCell<FrameTiming>>,
}

impl Render for BenchView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Ok(mut timing) = self.timing.try_borrow_mut() {
            timing.render_start = Some(Instant::now());
        }
        TimingFrame {
            // EmojiView 根节点是 flex_1 + flex_col：必须有 flex 父容器才能分到高度。
            // 只有 size_full 时它的高度塌成 0，列表视口为空，窗口只剩底栏（假性"通过"门禁）。
            child: div()
                .flex()
                .flex_col()
                .size_full()
                .child(self.emoji.clone())
                .into_any_element(),
            timing: self.timing.clone(),
        }
    }
}

/// 一个滚动阶段的采样。
#[derive(Default)]
struct Phase {
    spans: Vec<f64>,
    jumps: u32,
    max_jump: f32,
    heights: Vec<f32>,
    previous: Option<f32>,
    /// 每帧期望的位移步长（下滚 +46 / 上滚 -46）；超过 2 倍视作跳动。
    step: f32,
}

impl Phase {
    fn with_step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }

    fn sample(&mut self, span_us: f64, geom: BenchGeom) {
        if span_us > 0. {
            self.spans.push(span_us);
        }
        if self.spans.len() > 10 {
            self.heights.push(geom.content_height);
        }
        let now = geom.top_ix as f32 * 40. + geom.top_offset;
        if let Some(previous) = self.previous {
            let delta = now - previous;
            // 稳定滚动时每帧位移约等于步长；出现远超步长的位移才是跳动。
            let expected = self.step.abs();
            if expected > 0. && (delta - expected).abs() > expected * 2. {
                self.jumps += 1;
            }
            self.max_jump = self.max_jump.max(delta.abs());
        }
        self.previous = Some(now);
    }

    fn mean_p95(&self) -> (f64, f64) {
        if self.spans.is_empty() {
            return (0., 0.);
        }
        let mean = self.spans.iter().sum::<f64>() / self.spans.len() as f64;
        let mut sorted = self.spans.clone();
        sorted.sort_by(f64::total_cmp);
        let index = (sorted.len() - 1) * 95 / 100;
        (mean, sorted.get(index).copied().unwrap_or(0.))
    }

    fn height_range(&self) -> (f32, f32) {
        let mut iter = self.heights.iter().copied();
        let first = iter.next().unwrap_or(0.);
        iter.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v)))
    }
}

/// 跑分驱动的一次视口切换动作。
#[derive(Clone, Copy, Debug)]
enum BenchAction {
    Fold(EmojiCategoryId),
    Expand(EmojiCategoryId),
    JumpBottom,
    JumpTop,
    JumpLargeSpan(EmojiCategoryId),
}

impl BenchAction {
    fn category(self) -> Option<EmojiCategoryId> {
        match self {
            Self::Fold(category) | Self::Expand(category) | Self::JumpLargeSpan(category) => {
                Some(category)
            }
            _ => None,
        }
    }

    fn is_toggle(self) -> bool {
        matches!(self, Self::Fold(_) | Self::Expand(_))
    }

    fn phase(self) -> String {
        match self {
            Self::Fold(category) => format!("fold-{category:?}"),
            Self::Expand(category) => format!("expand-{category:?}"),
            Self::JumpBottom => "jump-bottom".into(),
            Self::JumpTop => "jump-top".into(),
            Self::JumpLargeSpan(category) => format!("jump-large-span-{category:?}"),
        }
    }
}

/// 一次视口切换（折叠 / 展开 / 跳到首尾）的采样。
#[derive(Clone, Debug)]
struct TransitionSample {
    action: BenchAction,
    /// 动作调用（切换折叠态/落盘或滚动定位）的同步耗时。
    call_us: f64,
    /// 折叠态落盘耗时（仅折叠/展开）。
    save_us: f64,
    /// 动作后实际发生的渲染帧数（到收敛为止）。
    paints_after: u64,
    /// 采集起始处列表的顶部行与当前视口几何（诊断 stale viewport 用）。
    top_before: usize,
    top_after: usize,
    /// 切换帧 render→paint 耗时。
    frame_us: f64,
    /// 动作发出到切换帧 paint 结束的时间。
    first_paint_ms: f64,
    /// 切换帧画成占位的格子数。
    frame_placeholders: u64,
    /// 动作发出到新视口开始解码（sync 建立新代）的时间。
    fill_start_ms: f64,
    /// 开始解码到最终视口全部有图的时间。
    decode_ms: f64,
    /// 动作发出到最终视口全部有图的总时间（空白时长）。
    total_ms: f64,
    cells: usize,
    cached: usize,
    /// 每次 `sync` 开新代时实际新登记的解码张数（按时间顺序）。
    misses: Vec<usize>,
    /// 两次解码代之间的间隔（毫秒）：>0 说明中间有视口微调/重绘空档。
    gap_ms: f64,
    /// 解码代数量。
    gens: usize,
    /// 动作后没有自行触发下一帧，需要额外 notify 才开始解码（缺重绘）。
    needs_repaint: bool,
    filled: bool,
    uncovered: usize,
    top_ok: bool,
    rows_before: usize,
    rows_after: usize,
    height_before: f32,
    height_after: f32,
    retained_before: usize,
    retained_after: usize,
    visible_after: usize,
    /// 收敛后内存里留存的字形（诊断用）。
    retained_glyphs: Vec<String>,
}

/// 从 PNG 缓存 key（逐码点十六进制、下划线连接）还原字形。
fn glyph_from_key(key: &str) -> String {
    key.split('_')
        .filter_map(|part| u32::from_str_radix(part, 16).ok())
        .filter_map(char::from_u32)
        .collect()
}

/// 收敛后内存里留存的字形列表。
fn retained_glyphs(emoji: &EmojiView) -> Vec<String> {
    emoji
        .bench_retained_keys()
        .into_iter()
        .map(|key| glyph_from_key(&key))
        .collect()
}

/// 阶段打点：日志里的 `PHASE <slug>` 用来把一次跑分拆成可归因的阶段产物。
fn phase_log(slug: &str, event: &str) {
    log::info!("emoji bench PHASE {slug}: {event}");
}

/// 轮询等待条件成立；超时返回 false。
async fn wait_until(
    cx: &mut AsyncApp,
    timeout: Duration,
    mut check: impl FnMut(&mut AsyncApp) -> bool,
) -> bool {
    let started = Instant::now();
    loop {
        if check(cx) {
            return true;
        }
        if started.elapsed() >= timeout {
            return false;
        }
        cx.background_executor()
            .timer(Duration::from_millis(2))
            .await;
    }
}

/// 执行一次视口切换并量各段耗时：点击/定位、切换帧、占位格、开始解码、全显、留存集合。
async fn measure_transition(
    cx: &mut AsyncApp,
    window: &AnyWindowHandle,
    view: &Entity<BenchView>,
    action: BenchAction,
) -> TransitionSample {
    let (
        fills_base,
        paint_base,
        rows_before,
        height_before,
        retained_before,
        folds_before,
        top_before,
    ) = window
        .update(cx, |_, _, cx| {
            let bench = view.read(cx);
            let emoji = bench.emoji.read(cx);
            let paint = bench.timing.try_borrow().map_or(0, |t| t.paint_count);
            let geom = emoji.bench_geom();
            (
                emoji.png_fills().len(),
                paint,
                emoji.bench_counts().0,
                geom.content_height,
                emoji.bench_retained_keys().len(),
                emoji.png_fills().len(),
                geom.top_ix,
            )
        })
        .unwrap_or((0, 0, 0, 0., 0, 0, 0));
    let _ = folds_before;

    let t0 = Instant::now();
    let _ = window.update(cx, |_, _, cx| {
        let emoji = view.read(cx).emoji.clone();
        emoji.update(cx, |v, cx| match action {
            BenchAction::Fold(category) | BenchAction::Expand(category) => {
                v.bench_toggle_folded(category, cx);
            }
            BenchAction::JumpBottom => v.bench_scroll_to_bottom(cx),
            BenchAction::JumpTop => v.bench_scroll_to_top(cx),
            BenchAction::JumpLargeSpan(category) => v.bench_scroll_to_category(category, cx),
        });
    });
    let call_us = t0.elapsed().as_secs_f64() * 1e6;
    let save_us = if action.is_toggle() {
        window
            .update(cx, |_, _, cx| {
                view.read(cx).emoji.read(cx).bench_last_save_us()
            })
            .unwrap_or(0.)
    } else {
        0.
    };

    let painted = wait_until(cx, Duration::from_millis(600), |cx| {
        window
            .update(cx, |_, _, cx| {
                view.read(cx)
                    .timing
                    .try_borrow()
                    .is_ok_and(|t| t.paint_count > paint_base)
            })
            .unwrap_or(false)
    })
    .await;
    let (frame_us, first_paint_ms, frame_placeholders) = if painted {
        window
            .update(cx, |_, _, cx| {
                let bench = view.read(cx);
                let timing = bench.timing.try_borrow().ok();
                let frame_us = timing.as_ref().map_or(0., |t| t.span_us);
                let first_paint = timing
                    .as_ref()
                    .and_then(|t| t.last_paint_at)
                    .map_or(0., |at| at.duration_since(t0).as_secs_f64() * 1000.);
                let placeholders = bench.emoji.read(cx).bench_frame_placeholders();
                (frame_us, first_paint, placeholders)
            })
            .unwrap_or((0., 0., 0))
    } else {
        (0., 0., 0)
    };

    let mut needs_repaint = false;
    let mut started = window
        .update(cx, |_, _, cx| {
            view.read(cx).emoji.read(cx).png_fills().len() > fills_base
        })
        .unwrap_or(false);
    if !started {
        started = wait_until(cx, Duration::from_millis(200), |cx| {
            window
                .update(cx, |_, _, cx| {
                    view.read(cx).emoji.read(cx).png_fills().len() > fills_base
                })
                .unwrap_or(false)
        })
        .await;
    }
    if !started {
        needs_repaint = true;
        let _ = window.update(cx, |_, _, cx| {
            let emoji = view.read(cx).emoji.clone();
            emoji.update(cx, |_, cx| cx.notify());
        });
        started = wait_until(cx, Duration::from_millis(1500), |cx| {
            window
                .update(cx, |_, _, cx| {
                    view.read(cx).emoji.read(cx).png_fills().len() > fills_base
                })
                .unwrap_or(false)
        })
        .await;
    }

    let mut filled = false;
    if started {
        let covered = wait_until(cx, Duration::from_millis(2000), |cx| {
            window
                .update(cx, |_, _, cx| {
                    let emoji = view.read(cx).emoji.read(cx);
                    emoji.png_viewport_uncovered() == 0
                        && emoji
                            .png_fills()
                            .iter()
                            .skip(fills_base)
                            .any(|fill| fill.filled.is_some())
                })
                .unwrap_or(false)
        })
        .await;
        if covered {
            // 折叠/展开后列表可能再微调一次视口：连续 30ms 视口覆盖且无新代次才算收敛。
            let deadline = Instant::now() + Duration::from_millis(500);
            let mut last_len = window
                .update(cx, |_, _, cx| {
                    view.read(cx).emoji.read(cx).png_fills().len()
                })
                .unwrap_or(0);
            let mut stable = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(10))
                    .await;
                let (uncovered, len) = window
                    .update(cx, |_, _, cx| {
                        let emoji = view.read(cx).emoji.read(cx);
                        (emoji.png_viewport_uncovered(), emoji.png_fills().len())
                    })
                    .unwrap_or((usize::MAX, 0));
                if uncovered == 0 && len == last_len {
                    stable += 1;
                    if stable >= 3 {
                        filled = true;
                        break;
                    }
                } else {
                    stable = 0;
                    last_len = len;
                }
                if Instant::now() >= deadline {
                    filled = uncovered == 0;
                    break;
                }
            }
        }
    }

    let (
        fill_start_ms,
        decode_ms,
        total_ms,
        cells,
        cached,
        uncovered,
        top_ok,
        rows_after,
        height_after,
        retained_after,
        visible_after,
        retained_glyphs,
        misses,
        gap_ms,
        gens,
        top_after,
    ) = window
        .update(cx, |_, _, cx| {
            let bench = view.read(cx);
            let emoji = bench.emoji.read(cx);
            let geom = emoji.bench_geom();
            let top_after = geom.top_ix;
            let rows_after = emoji.bench_counts().0;
            // Rail 布局的视口比 Panel 矮：末类无法顶到视口，按真实视口高判定其标题是否可见。
            let viewport_h = emoji.png_probe().viewport_h.max(1.);
            let top_ok = match action {
                BenchAction::Fold(category) | BenchAction::Expand(category) => {
                    let anchor = emoji.bench_anchor(category);
                    let last = EMOJI_CATEGORIES.last().map(|item| item.id) == Some(category);
                    if last {
                        let target_y = geom.top_row_y + (anchor as f32 - geom.top_ix as f32) * 40.;
                        (0.0..=viewport_h).contains(&target_y)
                    } else {
                        geom.top_ix == anchor && geom.top_offset.abs() <= 1.
                    }
                }
                BenchAction::JumpBottom => geom.top_ix >= rows_after.saturating_sub(20),
                BenchAction::JumpTop => geom.top_ix == 0 && geom.top_offset.abs() <= 1.,
                BenchAction::JumpLargeSpan(category) => {
                    geom.top_ix == emoji.bench_anchor(category) && geom.top_offset.abs() <= 1.
                }
            };
            let uncovered = emoji.png_viewport_uncovered();
            let fills = emoji.png_fills();
            let new_fills = fills.get(fills_base..).unwrap_or(&[]);
            let started_at = new_fills.iter().map(|fill| fill.started).min();
            let filled_at = new_fills.iter().filter_map(|fill| fill.filled).max();
            let latest = fills.last().copied();
            let miss_total: Vec<usize> = new_fills
                .iter()
                .map(|fill| fill.miss)
                .filter(|miss| *miss > 0)
                .collect();
            let first_gen = new_fills
                .iter()
                .find_map(|fill| fill.filled)
                .map_or(0., |done| done.duration_since(t0).as_secs_f64() * 1000.);
            let last_filled = new_fills
                .iter()
                .filter_map(|fill| fill.filled)
                .max()
                .map_or(0., |done| done.duration_since(t0).as_secs_f64() * 1000.);
            let gap_ms = (last_filled - first_gen).max(0.);
            let glyphs = retained_glyphs(emoji);
            let retained_after = glyphs.len();
            let visible_after = emoji.bench_visible_keys().len();
            let (fill_start_ms, decode_ms, total_ms) = match (started_at, filled_at) {
                (Some(start), Some(done)) => (
                    start.duration_since(t0).as_secs_f64() * 1000.,
                    done.duration_since(start).as_secs_f64() * 1000.,
                    done.duration_since(t0).as_secs_f64() * 1000.,
                ),
                _ => (0., 0., 0.),
            };
            (
                fill_start_ms,
                decode_ms,
                total_ms,
                latest.map_or(0, |fill| fill.cells),
                latest.map_or(0, |fill| fill.cached),
                uncovered,
                top_ok,
                rows_after,
                geom.content_height,
                retained_after,
                visible_after,
                glyphs,
                miss_total.clone(),
                gap_ms,
                miss_total.len(),
                top_after,
            )
        })
        .unwrap_or((
            0.,
            0.,
            0.,
            0,
            0,
            usize::MAX,
            false,
            rows_before,
            height_before,
            retained_before,
            0,
            Vec::new(),
            Vec::new(),
            0.,
            0,
            top_before,
        ));

    let paints_after = window
        .update(cx, |_, _, cx| {
            view.read(cx)
                .timing
                .try_borrow()
                .map_or(0, |t| t.paint_count.saturating_sub(paint_base))
        })
        .unwrap_or(0);

    TransitionSample {
        action,
        call_us,
        save_us,
        paints_after,
        top_before,
        top_after,
        frame_us,
        first_paint_ms,
        frame_placeholders,
        fill_start_ms,
        decode_ms,
        total_ms,
        cells,
        cached,
        misses,
        gap_ms,
        gens,
        needs_repaint,
        filled,
        uncovered,
        top_ok,
        rows_before,
        rows_after,
        height_before,
        height_after,
        retained_before,
        retained_after,
        visible_after,
        retained_glyphs,
    }
}

/// 启动表情页跑分：独立自测窗口 + 真实视图，异步逐帧驱动。
pub fn start(cx: &mut App) {
    // 启动数据解析已在 main 里预热；跑分路径没有面板，这里显式确保就绪。
    crate::data::data();

    let root = std::env::temp_dir().join("kwikpaste-emoji-bench");
    let options = WindowOptions {
        window_bounds: Some(gpui::WindowBounds::centered(
            gpui::size(px(820.), px(620.)),
            cx,
        )),
        focus: false,
        ..Default::default()
    };

    let result = kwikpaste_ui::open_window(options, cx, |window, cx| {
        if !cx.has_global::<EmojiTexts>() {
            texts::set_texts(
                cx,
                EmojiTexts::for_language(crate::texts::EmojiLanguage::ZhCn),
            );
        }
        let timing = Rc::new(RefCell::new(FrameTiming {
            created_at: Some(Instant::now()),
            ..Default::default()
        }));
        let emoji = cx.new(|cx| {
            EmojiView::new(
                EmojiPaths {
                    recent: root.join("emoji-recent.json"),
                    favorites: root.join("emoji-favorites.json"),
                    folded: root.join("emoji-folded.json"),
                },
                window,
                cx,
            )
        });
        emoji.update(cx, |view, cx| {
            // 三段式窗口：Rail 自带顶部分类页签栏，body 是中间视口，render_footer 是底栏。
            view.set_layout(EmojiLayout::Rail, cx);
            view.bench_reset_folded(cx);
        });
        if let Ok(mut timing_ref) = timing.try_borrow_mut()
            && let Some(created) = timing_ref.created_at
        {
            timing_ref.construct_us = created.elapsed().as_secs_f64() * 1e6;
        }
        cx.new(|_| BenchView { emoji, timing })
    });

    let (window, view) = match result {
        Ok(pair) => pair,
        Err(error) => {
            log::error!("emoji bench window failed to open: {error:#}");
            std::process::exit(1);
        }
    };

    cx.spawn(async move |cx| {
        // 01 首屏：窗口出现 → 首帧 → 第一批图片全显。
        phase_log("01-first-screen", "begin");
        // 等首帧把行构建出来。
        cx.background_executor()
            .timer(Duration::from_millis(600))
            .await;

        // created_at 把首屏（gen0）的终点换算成「窗口出现→全显」；完整的视口计时在
        // 滚动与页签定位结束后统一取快照（见下方 png stats 读取处）。
        let (rows, counted, construct_us, first_frame_us, created_at) = window
            .update(cx, |_, _, cx| {
                let bench = view.read(cx);
                let (rows, counted) = bench.emoji.read(cx).bench_counts();
                let timing = bench.timing.try_borrow();
                (
                    rows,
                    counted,
                    timing.as_ref().map_or(0., |t| t.construct_us),
                    timing.as_ref().map_or(0., |t| t.first_frame_us),
                    timing.as_ref().ok().and_then(|t| t.created_at),
                )
            })
            .unwrap_or((0, 0, 0., 0., None));
        // 首屏收敛后再记录内存留存集合，随后量「首屏一步跳到底」。
        let _ = wait_until(cx, Duration::from_millis(500), |cx| {
            window
                .update(cx, |_, _, cx| {
                    let emoji = view.read(cx).emoji.read(cx);
                    emoji.png_viewport_uncovered() == 0
                        && emoji
                            .png_fills()
                            .last()
                            .is_some_and(|fill| fill.filled.is_some())
                })
                .unwrap_or(false)
        })
        .await;
        let first_glyphs = window
            .update(cx, |_, _, cx| retained_glyphs(view.read(cx).emoji.read(cx)))
            .unwrap_or_default();
        log::info!(
            "emoji bench RETAINED phase=first-screen count={} glyphs={}",
            first_glyphs.len(),
            first_glyphs.join(" ")
        );
        phase_log("01-first-screen", "end");

        // 02 首屏直接一步跳到底。
        phase_log("02-jump-bottom", "begin");
        let jump_bottom = measure_transition(cx, &window, &view, BenchAction::JumpBottom).await;
        phase_log("02-jump-bottom", "end");
        cx.background_executor()
            .timer(Duration::from_millis(60))
            .await;

        // 03 回到顶部后大跨度跳跃：走列表定位而非页签点击，测纯视口切换成本。
        let _jump_top = measure_transition(cx, &window, &view, BenchAction::JumpTop).await;
        cx.background_executor()
            .timer(Duration::from_millis(60))
            .await;
        phase_log("03-jump-large-span", "begin");
        let large_span_category = EMOJI_CATEGORIES
            .get(EMOJI_CATEGORIES.len().saturating_sub(3))
            .map(|definition| definition.id)
            .unwrap_or(EmojiCategoryId::Objects);
        let jump_large_span = measure_transition(
            cx,
            &window,
            &view,
            BenchAction::JumpLargeSpan(large_span_category),
        )
        .await;
        phase_log("03-jump-large-span", "end");
        let _ = window.update(cx, |_, _, cx| {
            let emoji = view.read(cx).emoji.clone();
            emoji.update(cx, |v, cx| {
                v.bench_scroll_to_top(cx);
            });
        });
        // 页签滑动动画的尾帧不串到滚动采样里。
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;

        // 04 逐帧滚动：下滚冷字形、上滚热字形。
        phase_log("04-scroll", "begin");
        let mut down = Phase::default().with_step(46.);
        let mut up = Phase::default().with_step(-46.);

        // 下滚：每帧 +46 px，采样 80 帧。
        for _ in 0..80 {
            let _ = window.update(cx, |_, _, cx| {
                let emoji = view.read(cx).emoji.clone();
                emoji.update(cx, |v, cx| {
                    v.bench_scroll_by(46.);
                    cx.notify();
                });
            });
            cx.background_executor()
                .timer(Duration::from_millis(24))
                .await;
            let sample = window
                .update(cx, |_, _, cx| {
                    let bench = view.read(cx);
                    (
                        bench.timing.try_borrow().map_or(0., |t| t.span_us),
                        bench.emoji.read(cx).bench_geom(),
                    )
                })
                .unwrap_or((0., BenchGeom::default()));
            down.sample(sample.0, sample.1);
        }
        let down_placeholders = window
            .update(cx, |_, _, cx| {
                view.read(cx).emoji.read(cx).png_placeholders()
            })
            .unwrap_or(u64::MAX);

        // 上滚回顶：每帧 -46 px，采样 80 帧。
        for _ in 0..80 {
            let _ = window.update(cx, |_, _, cx| {
                let emoji = view.read(cx).emoji.clone();
                emoji.update(cx, |v, cx| {
                    v.bench_scroll_by(-46.);
                    cx.notify();
                });
            });
            cx.background_executor()
                .timer(Duration::from_millis(24))
                .await;
            let sample = window
                .update(cx, |_, _, cx| {
                    let bench = view.read(cx);
                    (
                        bench.timing.try_borrow().map_or(0., |t| t.span_us),
                        bench.emoji.read(cx).bench_geom(),
                    )
                })
                .unwrap_or((0., BenchGeom::default()));
            up.sample(sample.0, sample.1);
        }
        let up_placeholders = window
            .update(cx, |_, _, cx| {
                view.read(cx).emoji.read(cx).png_placeholders()
            })
            .unwrap_or(u64::MAX);

        // 收敛覆盖：滚动中占位允许（异步解码在途），停手等后台任务跑完后，
        // 视口内必须全部有图——「用户看到时都有内容」的门禁线。
        cx.background_executor()
            .timer(Duration::from_millis(400))
            .await;
        let uncovered = window
            .update(cx, |_, _, cx| {
                view.read(cx).emoji.read(cx).png_viewport_uncovered()
            })
            .unwrap_or(usize::MAX);
        let scroll_glyphs = window
            .update(cx, |_, _, cx| retained_glyphs(view.read(cx).emoji.read(cx)))
            .unwrap_or_default();
        log::info!(
            "emoji bench RETAINED phase=after-scroll count={} glyphs={}",
            scroll_glyphs.len(),
            scroll_glyphs.join(" ")
        );
        phase_log("04-scroll", "end");

        // 05 分类按钮定位：宿主分组栏入口与 Rail 页签点击入口各跑一遍。
        phase_log("05-category-tabs", "begin");
        // 页签定位：切到每个分类，等若干帧后读顶部行是否等于锚点、标题行是否顶到视口。
        let mut anchors: Vec<(EmojiCategoryId, usize, usize, f32)> = Vec::new();
        for definition in EMOJI_CATEGORIES {
            let id = definition.id;
            let _ = window.update(cx, |_, _, cx| {
                let emoji = view.read(cx).emoji.clone();
                emoji.update(cx, |v, cx| {
                    v.select_category(id, cx);
                    cx.notify();
                });
            });
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let sample = window
                .update(cx, |_, _, cx| {
                    let bench = view.read(cx);
                    let emoji = bench.emoji.read(cx);
                    (emoji.bench_anchor(id), emoji.bench_geom())
                })
                .unwrap_or((0, BenchGeom::default()));
            anchors.push((id, sample.0, sample.1.top_ix, sample.1.top_row_y));
        }

        // Rail 页签点击定位：走真实点击入口，验证点击后目标标题同样顶到视口。
        let mut click_anchors: Vec<(EmojiCategoryId, usize, usize, f32)> = Vec::new();
        for definition in EMOJI_CATEGORIES {
            let id = definition.id;
            let _ = window.update(cx, |_, _, cx| {
                let emoji = view.read(cx).emoji.clone();
                emoji.update(cx, |v, cx| {
                    v.bench_click_category_tab(id, cx);
                });
            });
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            let sample = window
                .update(cx, |_, _, cx| {
                    let bench = view.read(cx);
                    let emoji = bench.emoji.read(cx);
                    (emoji.bench_anchor(id), emoji.bench_geom())
                })
                .unwrap_or((0, BenchGeom::default()));
            click_anchors.push((id, sample.0, sample.1.top_ix, sample.1.top_row_y));
        }
        phase_log("05-category-tabs", "end");
        // 最后一次页签滑动的动画尾帧不进入折叠切换的帧预算。
        cx.background_executor()
            .timer(Duration::from_millis(200))
            .await;

        // 06 分类标题行的折叠与展开。
        phase_log("06-fold-expand", "begin");
        // 分类标题折叠 / 展开：逐分类先定位到标题行，再收起、展开，量各段耗时。
        let mut toggles: Vec<TransitionSample> = Vec::new();
        for definition in EMOJI_CATEGORIES {
            let id = definition.id;
            let has_section = window
                .update(cx, |_, _, cx| {
                    view.read(cx)
                        .emoji
                        .read(cx)
                        .bench_section_folded(id)
                        .is_some()
                })
                .unwrap_or(false);
            if !has_section {
                continue;
            }
            let _ = window.update(cx, |_, _, cx| {
                let emoji = view.read(cx).emoji.clone();
                emoji.update(cx, |v, cx| {
                    v.bench_scroll_to_category(id, cx);
                });
            });
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            toggles.push(measure_transition(cx, &window, &view, BenchAction::Fold(id)).await);
            toggles.push(measure_transition(cx, &window, &view, BenchAction::Expand(id)).await);
        }
        phase_log("06-fold-expand", "end");

        if let Ok(stats) = window.update(cx, |_, _, cx| view.read(cx).emoji.read(cx).png_stats()) {
            log::info!(
                "emoji bench: png decoded={} failed={} pending={} wanted={} hit={} miss={}",
                stats.0,
                stats.1,
                stats.2,
                stats.3,
                stats.4,
                stats.5
            );
        }

        // 视口全显计时快照：此刻滚动与页签定位都已结束，历代视口均已收敛。
        let fills = window
            .update(cx, |_, _, cx| {
                view.read(cx).emoji.read(cx).png_fills().to_vec()
            })
            .unwrap_or_default();

        // 首帧布局求证：paint 回调采样的权威 bounds 与行/格子统计。
        let probe = window
            .update(cx, |_, _, cx| view.read(cx).emoji.read(cx).png_probe())
            .unwrap_or_default();

        // 首屏预热集合与首代视口的差集：多解（解完被 evict）与漏解（等第二批）。
        let prewarm = window
            .update(cx, |_, _, cx| {
                view.read(cx).emoji.read(cx).png_prewarm_diff()
            })
            .unwrap_or_default();

        // KP_BENCH_KEEP 只做人工核对渲染，不当性能结论；此时跳过门禁退出，窗口留在屏幕上。
        let keep_open = std::env::var_os("KP_BENCH_KEEP").is_some();
        report(
            rows,
            counted,
            construct_us,
            first_frame_us,
            &down,
            &up,
            &anchors,
            &click_anchors,
            down_placeholders,
            up_placeholders,
            uncovered,
            created_at,
            &fills,
            probe,
            prewarm,
            &jump_bottom,
            &jump_large_span,
            &toggles,
            keep_open,
        );
        if keep_open {
            log::info!("emoji bench window kept open (KP_BENCH_KEEP)");
        } else {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();

    log::info!("emoji bench started");
}

#[allow(clippy::too_many_arguments)]
fn report(
    rows: usize,
    counted: usize,
    construct_us: f64,
    first_frame_us: f64,
    down: &Phase,
    up: &Phase,
    anchors: &[(EmojiCategoryId, usize, usize, f32)],
    click_anchors: &[(EmojiCategoryId, usize, usize, f32)],
    down_placeholders: u64,
    up_placeholders: u64,
    uncovered: usize,
    created_at: Option<Instant>,
    fills: &[crate::png_cache::ViewportFill],
    probe: crate::png_cache::LayoutProbe,
    prewarm: crate::png_cache::PrewarmDiff,
    jump_bottom: &TransitionSample,
    jump_large_span: &TransitionSample,
    toggles: &[TransitionSample],
    keep_open: bool,
) {
    let (down_mean, down_p95) = down.mean_p95();
    let (up_mean, up_p95) = up.mean_p95();
    let (down_lo, down_hi) = down.height_range();
    let (up_lo, up_hi) = up.height_range();

    log::info!(
        "emoji bench: construct {:.3}ms (budget {:.3}ms), first frame {:.3}ms (budget {:.3}ms)",
        construct_us / 1000.,
        CONSTRUCT_BUDGET_US / 1000.,
        first_frame_us / 1000.,
        FIRST_FRAME_BUDGET_US / 1000.
    );
    log::info!(
        "emoji bench: rows={rows} counted={counted} down frames={} mean={:.3}ms p95={:.3}ms jumps={} max_jump={:.2}px",
        down.spans.len(),
        down_mean / 1000.,
        down_p95 / 1000.,
        down.jumps,
        down.max_jump
    );
    log::info!(
        "emoji bench: up frames={} mean={:.3}ms p95={:.3}ms jumps={} max_jump={:.2}px",
        up.spans.len(),
        up_mean / 1000.,
        up_p95 / 1000.,
        up.jumps,
        up.max_jump
    );
    log::info!(
        "emoji bench: content height down [{down_lo:.0}, {down_hi:.0}] up [{up_lo:.0}, {up_hi:.0}]"
    );
    log::info!(
        "emoji bench: viewport placeholders down={} up={} (allowed during scroll)",
        down_placeholders,
        up_placeholders
    );
    log::info!(
        "emoji bench: viewport uncovered after settle={} (must be 0)",
        uncovered
    );
    for (id, anchor, top, y) in anchors {
        log::info!("emoji bench: anchor {id:?} target={anchor} top={top} y={y:.1}");
    }
    for (id, anchor, top, y) in click_anchors {
        log::info!("emoji bench: click-anchor {id:?} target={anchor} top={top} y={y:.1}");
    }

    // 首帧布局求证：sampled=0 表示 paint 回调没跑到打点；measured 是这一帧真正渲染的
    // 行（预热取数来源），visible 是与视口相交的行。
    log::info!(
        "emoji bench PROBE sampled={} viewport={:.0}x{:.0} rows[measured={} unmeasured={} visible={}] keys[measured={} visible={}]",
        probe.sampled as u8,
        probe.viewport_w,
        probe.viewport_h,
        probe.measured_rows,
        probe.unmeasured_rows,
        probe.visible_rows,
        probe.measured_keys,
        probe.visible_keys
    );

    // 预热精度：extra 是解了却不在首代视口的图（解完必然被 evict），missing 是视口要
    // 却没预热的图（只能等 sync 第二批）。两者都为 0 才叫「解的就是要渲染的」。
    log::info!(
        "emoji bench PREWARM recorded={} keys={} matched={} extra={} missing={}",
        prewarm.recorded as u8,
        prewarm.prewarmed,
        prewarm.matched,
        prewarm.extra,
        prewarm.missing
    );

    // 首屏总览：构造、首帧、首屏图片全显、预热精度。
    if let (Some(created), Some(done)) = (created_at, fills.first().and_then(|fill| fill.filled)) {
        log::info!(
            "emoji bench FIRSTSCREEN: construct={:.3}ms first-frame={:.3}ms fill={:.3}ms cells={} cached={} prewarm={} matched={} extra={} missing={}",
            construct_us / 1000.,
            first_frame_us / 1000.,
            done.duration_since(created).as_secs_f64() * 1000.,
            fills.first().map_or(0, |fill| fill.cells),
            fills.first().map_or(0, |fill| fill.cached),
            prewarm.prewarmed,
            prewarm.matched,
            prewarm.extra,
            prewarm.missing
        );
    }

    // 首屏一步跳到底：单帧耗时、占位、开始解码、全显与留存集合。
    log::info!(
        "emoji bench JUMP bottom: call={:.3}ms frame={:.3}ms placeholders={} first-paint={:.3}ms fill-start={:.3}ms decode={:.3}ms total={:.3}ms cells={} cached={} repaint={} filled={} uncovered={} top_ok={} rows={}->{} height={:.0}->{:.0} retained={}->{} visible={}",
        jump_bottom.call_us / 1000.,
        jump_bottom.frame_us / 1000.,
        jump_bottom.frame_placeholders,
        jump_bottom.first_paint_ms,
        jump_bottom.fill_start_ms,
        jump_bottom.decode_ms,
        jump_bottom.total_ms,
        jump_bottom.cells,
        jump_bottom.cached,
        jump_bottom.needs_repaint,
        jump_bottom.filled,
        jump_bottom.uncovered,
        jump_bottom.top_ok,
        jump_bottom.rows_before,
        jump_bottom.rows_after,
        jump_bottom.height_before,
        jump_bottom.height_after,
        jump_bottom.retained_before,
        jump_bottom.retained_after,
        jump_bottom.visible_after
    );
    log::info!(
        "emoji bench JUMP bottom detail: top={}->{} paints=+{} misses={:?} gens={} gap={:.1}ms decode={:.1}ms total={:.1}ms",
        jump_bottom.top_before,
        jump_bottom.top_after,
        jump_bottom.paints_after,
        jump_bottom.misses,
        jump_bottom.gens,
        jump_bottom.gap_ms,
        jump_bottom.decode_ms,
        jump_bottom.total_ms
    );
    log::info!(
        "emoji bench RETAINED phase=jump-bottom count={} glyphs={}",
        jump_bottom.retained_glyphs.len(),
        jump_bottom.retained_glyphs.join(" ")
    );

    // 从顶部大跨度跳跃：与首屏跳底对照，量非末端的长距离视口切换。
    log::info!(
        "emoji bench JUMP large-span {:?}: call={:.3}ms frame={:.3}ms placeholders={} first-paint={:.3}ms fill-start={:.3}ms decode={:.3}ms total={:.3}ms cells={} cached={} repaint={} filled={} uncovered={} top_ok={} rows={}->{} height={:.0}->{:.0} retained={}->{} visible={}",
        jump_large_span.action.category(),
        jump_large_span.call_us / 1000.,
        jump_large_span.frame_us / 1000.,
        jump_large_span.frame_placeholders,
        jump_large_span.first_paint_ms,
        jump_large_span.fill_start_ms,
        jump_large_span.decode_ms,
        jump_large_span.total_ms,
        jump_large_span.cells,
        jump_large_span.cached,
        jump_large_span.needs_repaint,
        jump_large_span.filled,
        jump_large_span.uncovered,
        jump_large_span.top_ok,
        jump_large_span.rows_before,
        jump_large_span.rows_after,
        jump_large_span.height_before,
        jump_large_span.height_after,
        jump_large_span.retained_before,
        jump_large_span.retained_after,
        jump_large_span.visible_after
    );
    log::info!(
        "emoji bench JUMP large-span detail: top={}->{} paints=+{} misses={:?} gens={} gap={:.1}ms decode={:.1}ms total={:.1}ms",
        jump_large_span.top_before,
        jump_large_span.top_after,
        jump_large_span.paints_after,
        jump_large_span.misses,
        jump_large_span.gens,
        jump_large_span.gap_ms,
        jump_large_span.decode_ms,
        jump_large_span.total_ms
    );

    // 分类标题折叠 / 展开：逐条明细、留存集合与分段汇总。
    for sample in toggles {
        log::info!(
            "emoji bench FOLD {} {:?}: call={:.3}ms save={:.3}ms frame={:.3}ms placeholders={} first-paint={:.3}ms fill-start={:.3}ms decode={:.3}ms total={:.3}ms cells={} cached={} repaint={} filled={} uncovered={} top_ok={} rows={}->{} height={:.0}->{:.0} retained={}->{} visible={}",
            if matches!(sample.action, BenchAction::Expand(_)) {
                "expand"
            } else {
                "fold"
            },
            sample.action.category(),
            sample.call_us / 1000.,
            sample.save_us / 1000.,
            sample.frame_us / 1000.,
            sample.frame_placeholders,
            sample.first_paint_ms,
            sample.fill_start_ms,
            sample.decode_ms,
            sample.total_ms,
            sample.cells,
            sample.cached,
            sample.needs_repaint,
            sample.filled,
            sample.uncovered,
            sample.top_ok,
            sample.rows_before,
            sample.rows_after,
            sample.height_before,
            sample.height_after,
            sample.retained_before,
            sample.retained_after,
            sample.visible_after
        );
        log::info!(
            "emoji bench RETAINED phase={} count={} glyphs={}",
            sample.action.phase(),
            sample.retained_glyphs.len(),
            sample.retained_glyphs.join(" ")
        );
        log::info!(
            "emoji bench FOLD detail {}: top={}->{} paints=+{} misses={:?} gens={} gap={:.1}ms decode={:.1}ms total={:.1}ms first-paint={:.1}ms fill-start={:.1}ms",
            sample.action.phase(),
            sample.top_before,
            sample.top_after,
            sample.paints_after,
            sample.misses,
            sample.gens,
            sample.gap_ms,
            sample.decode_ms,
            sample.total_ms,
            sample.first_paint_ms,
            sample.fill_start_ms
        );
    }
    for expand in [false, true] {
        let group: Vec<&TransitionSample> = toggles
            .iter()
            .filter(|sample| matches!(sample.action, BenchAction::Expand(_)) == expand)
            .collect();
        if group.is_empty() {
            continue;
        }
        let mean = |pick: fn(&TransitionSample) -> f64| {
            group.iter().map(|s| pick(s)).sum::<f64>() / group.len() as f64
        };
        let max = |pick: fn(&TransitionSample) -> f64| {
            group
                .iter()
                .map(|s| pick(s))
                .fold(f64::NEG_INFINITY, f64::max)
        };
        let placeholders: u64 = group.iter().map(|s| s.frame_placeholders).sum();
        let repaint = group.iter().filter(|s| s.needs_repaint).count();
        log::info!(
            "emoji bench FOLD summary {}: n={} call mean={:.3}ms save mean={:.3}ms frame mean={:.3}ms max={:.3}ms placeholders={} total mean={:.3}ms max={:.3}ms decode max={:.3}ms fill-start max={:.3}ms repaint={}",
            if expand { "expand" } else { "fold" },
            group.len(),
            mean(|s| s.call_us) / 1000.,
            mean(|s| s.save_us) / 1000.,
            mean(|s| s.frame_us) / 1000.,
            max(|s| s.frame_us) / 1000.,
            placeholders,
            mean(|s| s.total_ms),
            max(|s| s.total_ms),
            max(|s| s.decode_ms),
            max(|s| s.fill_start_ms),
            repaint
        );
    }
    let mut toggle_frames: Vec<f64> = toggles.iter().map(|sample| sample.frame_us).collect();
    toggle_frames.sort_by(f64::total_cmp);
    let toggle_frame_p95 = toggle_frames
        .get(toggle_frames.len().saturating_sub(1) * 95 / 100)
        .copied()
        .unwrap_or(0.);
    let toggle_frame_max = toggle_frames.last().copied().unwrap_or(0.);
    log::info!(
        "emoji bench FOLD frame p95={:.3}ms max={:.3}ms",
        toggle_frame_p95 / 1000.,
        toggle_frame_max / 1000.
    );

    // 视口全显计时：首屏单列（窗口出现→gen0 图片全显），随后逐代明细与汇总。
    // 填充耗时 = filled - started（视口出现到图片补齐）；首屏总时长 = filled - created_at。
    if let (Some(created), Some(first)) = (created_at, fills.first().and_then(|fill| fill.filled)) {
        log::info!(
            "emoji bench FILL first-screen: {:.3}ms from window (cells={}, cached={})",
            first.duration_since(created).as_secs_f64() * 1000.,
            fills.first().map_or(0, |fill| fill.cells),
            fills.first().map_or(0, |fill| fill.cached)
        );
    }
    let mut filled_ms: Vec<f64> = Vec::new();
    for fill in fills {
        let Some(done) = fill.filled else {
            log::info!(
                "emoji bench FILL gen={} never-filled (cells={}, cached={})",
                fill.generation,
                fill.cells,
                fill.cached
            );
            continue;
        };
        let ms = done.duration_since(fill.started).as_secs_f64() * 1000.;
        filled_ms.push(ms);
        log::info!(
            "emoji bench FILL gen={}: {:.3}ms (cells={}, cached={})",
            fill.generation,
            ms,
            fill.cells,
            fill.cached
        );
    }
    if !filled_ms.is_empty() {
        let mean = filled_ms.iter().sum::<f64>() / filled_ms.len() as f64;
        let min = filled_ms.iter().copied().fold(f64::INFINITY, f64::min);
        let max = filled_ms.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        log::info!(
            "emoji bench FILL summary: {} viewports filled, min={:.3}ms mean={:.3}ms max={:.3}ms",
            filled_ms.len(),
            min,
            mean,
            max
        );
    }

    let gate = |name: &str, ok: bool| {
        log::info!(
            "emoji bench GATE {name}: {}",
            if ok { "PASS" } else { "FAIL" }
        );
        ok
    };
    let frames_ok = !down.spans.is_empty() && !up.spans.is_empty();
    // 构造预算：字形支持检测曾同步扫描全库约 100ms，改到启动后台后这里必须落在一帧内。
    let construct_ok = construct_us > 0. && construct_us <= CONSTRUCT_BUDGET_US;
    // 首帧预算：字形首次进图集是固有成本，只拦量级回归（同步扫描回主线程会远超此值）。
    let first_frame_ok = first_frame_us > 0. && first_frame_us <= FIRST_FRAME_BUDGET_US;
    // 帧预算分两段：下滚是冷滚动（首次光栅化），只拦量级回归；上滚是热滚（字形已在图集），
    // 必须守住 60fps——这才是「日常流畅不卡顿」的回归线。
    let budget_ok = down_p95 <= COLD_SCROLL_BUDGET_US && up_p95 <= 16_000.;
    let jump_ok = down.jumps == 0 && up.jumps == 0;
    // 总高全程恒定：行高提示在首次布局与宽度变化后都保留（gpui-pre 补丁 0003），
    // 冷滚动的下滚段不再有「逐行测量、总高从视口涨到全量」的收敛期。
    let height_ok = (down_hi - down_lo).max(up_hi - up_lo) <= 1.;
    // 最后一个分类没有足够内容可滚到视口顶端，会被夹在底部：只要求目标标题行仍在视口内。
    // 其余分类必须精确顶到视口（0px 误差）。
    let last_category = EMOJI_CATEGORIES.last().map(|item| item.id);
    // Rail 页签栏与底栏占用高度，末类改按探针量到的真实视口高判定。
    let viewport_h = probe.viewport_h.max(1.);
    let anchors_ok = |items: &[(EmojiCategoryId, usize, usize, f32)]| {
        !items.is_empty()
            && items.iter().all(|(id, anchor, top, y)| {
                if Some(*id) == last_category {
                    let target_y = *y + (*anchor as f32 - *top as f32) * 40.;
                    return (0.0..=viewport_h).contains(&target_y);
                }
                anchor == top && y.abs() <= 1.
            })
    };
    let anchor_ok = anchors_ok(anchors);
    let click_anchor_ok = anchors_ok(click_anchors);
    let data_ok = rows > 50 && counted > 1000;
    // 收敛覆盖：滚动中占位允许，停手后台收敛后视口必须全部有图（表情及时出现）。
    let coverage_ok = uncovered == 0;
    let toggle_settled = !toggles.is_empty()
        && toggles
            .iter()
            .all(|sample| sample.filled && sample.uncovered == 0);
    let toggle_frame_ok = toggle_frame_p95 > 0. && toggle_frame_p95 <= TOGGLE_FRAME_BUDGET_US;
    let toggle_repaint_ok =
        !toggles.is_empty() && toggles.iter().all(|sample| !sample.needs_repaint);
    let toggle_anchor_ok = !toggles.is_empty() && toggles.iter().all(|sample| sample.top_ok);
    let toggle_budget_ok = !toggles.is_empty()
        && toggles
            .iter()
            .all(|sample| sample.total_ms > 0. && sample.total_ms <= TOGGLE_BUDGET_US / 1000.);
    let jump_settled = jump_bottom.filled && jump_bottom.uncovered == 0 && jump_bottom.top_ok;
    let jump_frame_ok = jump_bottom.frame_us > 0. && jump_bottom.frame_us <= TOGGLE_FRAME_BUDGET_US;
    let jump_repaint_ok = !jump_bottom.needs_repaint;
    let jump_budget_ok =
        jump_bottom.total_ms > 0. && jump_bottom.total_ms <= TOGGLE_BUDGET_US / 1000.;
    let large_span_settled =
        jump_large_span.filled && jump_large_span.uncovered == 0 && jump_large_span.top_ok;
    let large_span_frame_ok =
        jump_large_span.frame_us > 0. && jump_large_span.frame_us <= TOGGLE_FRAME_BUDGET_US;
    let large_span_repaint_ok = !jump_large_span.needs_repaint;
    let large_span_budget_ok =
        jump_large_span.total_ms > 0. && jump_large_span.total_ms <= TOGGLE_BUDGET_US / 1000.;
    let all = gate("frames", frames_ok)
        & gate("construct", construct_ok)
        & gate("first-frame", first_frame_ok)
        & gate("frame-budget", budget_ok)
        & gate("viewport-settled", coverage_ok)
        & gate("no-jumps", jump_ok)
        & gate("stable-content-height", height_ok)
        & gate("tab-anchors", anchor_ok)
        & gate("tab-click-anchors", click_anchor_ok)
        & gate("data-scale", data_ok)
        & gate("toggle-settled", toggle_settled)
        & gate("toggle-frame", toggle_frame_ok)
        & gate("toggle-repaint", toggle_repaint_ok)
        & gate("toggle-anchors", toggle_anchor_ok)
        & gate("toggle-budget", toggle_budget_ok)
        & gate("jump-bottom-settled", jump_settled)
        & gate("jump-bottom-frame", jump_frame_ok)
        & gate("jump-bottom-repaint", jump_repaint_ok)
        & gate("jump-bottom-budget", jump_budget_ok)
        & gate("jump-large-span-settled", large_span_settled)
        & gate("jump-large-span-frame", large_span_frame_ok)
        & gate("jump-large-span-repaint", large_span_repaint_ok)
        & gate("jump-large-span-budget", large_span_budget_ok);

    if all {
        log::info!("emoji bench all gates passed");
    } else if keep_open {
        log::warn!("emoji bench failed a gate (kept open for visual check)");
    } else {
        log::error!("emoji bench failed a gate");
        std::process::exit(3);
    }
}

#[cfg(test)]
mod tests {
    use super::{BenchGeom, Phase};

    fn geom(top_ix: usize, content_height: f32) -> BenchGeom {
        BenchGeom {
            top_ix,
            top_offset: 0.,
            content_height,
            top_row_y: 0.,
        }
    }

    /// 滚动阶段统计：帧耗时取均值 / p95；每帧位移等于步长不算跳动，远超步长才算。
    #[test]
    fn phase_samples_frame_time_jumps_and_height_range() {
        let mut phase = Phase::default().with_step(40.);
        for i in 0..12 {
            phase.sample(1000. + i as f64 * 100., geom(i, 1000.));
        }
        let (mean, p95) = phase.mean_p95();
        // 12 个样本 1000..2100：均值 1550，p95 落在索引 10 = 2000。
        assert!((mean - 1550.).abs() < 1e-6);
        assert_eq!(p95, 2000.);
        assert_eq!(phase.jumps, 0);
        assert_eq!(phase.height_range(), (1000., 1000.));

        // 远大于步长的反向位移算一次跳动。
        phase.sample(2000., geom(0, 1000.));
        assert_eq!(phase.jumps, 1);
    }

    /// 内容总高变化会被 `height_range` 抓到（滚动条抖动的判定依据）。
    #[test]
    fn phase_detects_unstable_content_height() {
        let mut phase = Phase::default().with_step(40.);
        for i in 0..12 {
            phase.sample(1000., geom(0, if i == 11 { 1004. } else { 1000. }));
        }
        assert_eq!(phase.height_range(), (1000., 1004.));
    }
}
