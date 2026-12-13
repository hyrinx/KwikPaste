//! 表情页跑分（`KWIKPASTE_SELFTEST=1 KwikPaste --selftest-emoji-bench`）：
//! 用真实的 [`EmojiView`] 与 `ListState`，逐帧驱动滚动并采样，量四件事：
//!
//! - 滚动帧耗时（render→paint 的 mean / p95）与逻辑顶部的跳变；
//! - 内容总高在滚动全程是否恒定（滚动条滑块不该忽大忽小）；
//! - 页签定位精度：定位后目标分类标题行是否顶到视口顶端（0 px 误差）；
//! - 数据规模下限（行数、计入底栏总数的格子数）。
//!
//! 结果写进日志，每条门槛一行 `emoji bench GATE …`；未过退出码 3。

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

/// 每帧 render→paint 的跨度（微秒），由 [`TimingFrame`] 在 paint 末尾写入。
#[derive(Clone, Copy, Debug, Default)]
struct FrameTiming {
    render_start: Option<Instant>,
    span_us: f64,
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
        let mut timing = self.timing.borrow_mut();
        if let Some(started) = timing.render_start {
            timing.span_us = started.elapsed().as_secs_f64() * 1e6;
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
        self.timing.borrow_mut().render_start = Some(Instant::now());
        TimingFrame {
            child: div()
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
        cx.new(|_| BenchView {
            emoji,
            timing: Rc::new(RefCell::new(FrameTiming::default())),
        })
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

        let (rows, counted) = window
            .update(cx, |_, _, cx| view.read(cx).emoji.read(cx).bench_counts())
            .unwrap_or((0, 0));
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
                        bench.timing.borrow().span_us,
                        bench.emoji.read(cx).bench_geom(),
                    )
                })
                .unwrap_or((0., BenchGeom::default()));
            down.sample(sample.0, sample.1);
        }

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
                        bench.timing.borrow().span_us,
                        bench.emoji.read(cx).bench_geom(),
                    )
                })
                .unwrap_or((0., BenchGeom::default()));
            up.sample(sample.0, sample.1);
        }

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

        report(rows, counted, &down, &up, &anchors);
        cx.update(|cx| cx.quit());
    })
    .detach();

    log::info!("emoji bench started");
}

fn report(
    rows: usize,
    counted: usize,
    down: &Phase,
    up: &Phase,
    anchors: &[(EmojiCategoryId, usize, usize, f32)],
) {
    let (down_mean, down_p95) = down.mean_p95();
    let (up_mean, up_p95) = up.mean_p95();
    let (down_lo, down_hi) = down.height_range();
    let (up_lo, up_hi) = up.height_range();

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
    for (id, anchor, top, y) in anchors {
        log::info!("emoji bench: anchor {id:?} target={anchor} top={top} y={y:.1}");
    }

    let gate = |name: &str, ok: bool| {
        log::info!(
            "emoji bench GATE {name}: {}",
            if ok { "PASS" } else { "FAIL" }
        );
        ok
    };
    let frames_ok = !down.spans.is_empty() && !up.spans.is_empty();
    // 帧预算：预热层已移除（与剪贴板页面一致，字形按需进图集），下滚段就是真实的冷滚动，
    // p95 必须留在 60fps 帧预算内——这是「低占用且流畅」的回归线。
    let budget_ok = down_p95 <= 16_000. && up_p95 <= 16_000.;
    let jump_ok = down.jumps == 0 && up.jumps == 0;
    // 总高全程恒定：行高提示在首次布局与宽度变化后都保留（gpui-pre 补丁 0003），
    // 冷滚动的下滚段不再有「逐行测量、总高从视口涨到全量」的收敛期。
    let height_ok = (down_hi - down_lo).max(up_hi - up_lo) <= 1.;
    let anchor_ok = !anchors.is_empty()
        && anchors
            .iter()
            .all(|(_, anchor, top, y)| anchor == top && y.abs() <= 1.);
    let data_ok = rows > 50 && counted > 1000;
    let all = gate("frames", frames_ok)
        & gate("frame-budget", budget_ok)
        & gate("no-jumps", jump_ok)
        & gate("stable-content-height", height_ok)
        & gate("tab-anchors", anchor_ok)
        & gate("data-scale", data_ok);

    if all {
        log::info!("emoji bench all gates passed");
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
