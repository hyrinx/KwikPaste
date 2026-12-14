//! 表情页跑分（`KWIKPASTE_SELFTEST=1 KwikPaste --selftest-emoji-bench`）：
//! 用真实的 [`EmojiView`] 与 `ListState`，逐帧驱动滚动并采样，量四件事：
//!
//! - 滚动帧耗时（render→paint 的 mean / p95）与逻辑顶部的跳变；
//! - 视口收敛覆盖：滚动中占位允许（异步解码在途），停手收敛后视口必须全部有图；
//! - 内容总高在滚动全程是否恒定（滚动条滑块不该忽大忽小）；
//! - 页签定位精度：定位后目标分类标题行是否顶到视口顶端（0 px 误差）；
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
    AnyElement, App, AppContext as _, Bounds, Context, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement as _, Pixels, Render, Styled as _,
    Window, WindowOptions, div, px,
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
        emoji.update(cx, |view, cx| view.set_layout(EmojiLayout::Panel, cx));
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
            down_placeholders,
            up_placeholders,
            uncovered,
            created_at,
            &fills,
            probe,
            prewarm,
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
    down_placeholders: u64,
    up_placeholders: u64,
    uncovered: usize,
    created_at: Option<Instant>,
    fills: &[crate::png_cache::ViewportFill],
    probe: crate::png_cache::LayoutProbe,
    prewarm: crate::png_cache::PrewarmDiff,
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
    let anchor_ok = !anchors.is_empty()
        && anchors.iter().all(|(id, anchor, top, y)| {
            if Some(*id) == last_category {
                let target_y = *y + (*anchor as f32 - *top as f32) * 40.;
                return (0.0..=600.0).contains(&target_y);
            }
            anchor == top && y.abs() <= 1.
        });
    let data_ok = rows > 50 && counted > 1000;
    // 收敛覆盖：滚动中占位允许，停手后台收敛后视口必须全部有图（表情及时出现）。
    let coverage_ok = uncovered == 0;
    let all = gate("frames", frames_ok)
        & gate("construct", construct_ok)
        & gate("first-frame", first_frame_ok)
        & gate("frame-budget", budget_ok)
        & gate("viewport-settled", coverage_ok)
        & gate("no-jumps", jump_ok)
        & gate("stable-content-height", height_ok)
        & gate("tab-anchors", anchor_ok)
        & gate("data-scale", data_ok);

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
