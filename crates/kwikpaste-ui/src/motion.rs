//! 非循环的状态过渡。只在绘制期间取样，结束后不再请求帧。

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Animation, App, Axis, Bounds, Div, ElementId, Hsla, ParentElement as _, Pixels, Rgba,
    Styled as _, Window, canvas, div, point, pulsating_between,
};
use gpui_base::animation::cubic_bezier;

use crate::theme::motion;

/// 分类切换时内容按目标相对方向从左右滑入并淡入。
#[derive(Default, Clone, Copy)]
pub struct Slide(Option<(Instant, f32)>);

impl Slide {
    /// `direction` 为 +1 表示目标在右侧，从右侧进入；-1 表示目标在左侧；0 不触发。
    pub fn start(cx: &App, direction: f32) -> Self {
        let direction = direction.signum();
        Self((!cx.reduce_motion() && direction != 0.).then(|| (Instant::now(), direction)))
    }

    /// 返回 (绘制透明度, 水平偏移 px)。
    pub fn sample(self, window: &Window, cx: &App) -> (f32, f32) {
        let Some((start, direction)) = self.0.filter(|_| !cx.reduce_motion()) else {
            return (1., 0.);
        };
        let (opacity, offset) = slide_sample(start.elapsed(), direction);
        if opacity < 1. {
            window.request_animation_frame();
        }
        (opacity, offset)
    }
}

/// 分类入场的最大水平位移（px）。
const SLIDE_DISTANCE: f32 = 14.;

/// 同一帧只读一次时钟，未开始和已结束直接取端点。
fn slide_sample(elapsed: Duration, direction: f32) -> (f32, f32) {
    let progress = if elapsed.is_zero() {
        0.
    } else if elapsed >= motion::ENTER {
        1.
    } else {
        ease_out(elapsed.as_secs_f32() / motion::ENTER.as_secs_f32())
    };
    (
        0.25 + 0.75 * progress,
        direction * SLIDE_DISTANCE * (1. - progress),
    )
}

/// 同一行或同一列只移动同一块底色。目标改变时从当前画面接续，不给经过的项排队。
#[derive(Clone, Copy)]
pub struct Glide {
    index: usize,
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
    start: Instant,
    duration: Duration,
}

impl Glide {
    /// 读取这一帧的实际矩形，达到终点后返回精确布局值。
    pub fn position(self, now: Instant) -> Bounds<Pixels> {
        let elapsed = now.saturating_duration_since(self.start);
        if self.from == self.to || elapsed >= self.duration {
            return self.to;
        }
        let t = ease_out(elapsed.as_secs_f32() / self.duration.as_secs_f32());
        let mix = |a: Pixels, b: Pixels| a + (b - a) * t;
        Bounds::from_corners(
            point(
                mix(self.from.left(), self.to.left()),
                mix(self.from.top(), self.to.top()),
            ),
            point(
                mix(self.from.right(), self.to.right()),
                mix(self.from.bottom(), self.to.bottom()),
            ),
        )
    }

    /// 布局换行或同一项改变尺寸时立即对齐；跨多项从当前位置接续并缩短行程。
    /// `duration` 传零时立即落位，不请求帧。
    pub fn follow(
        previous: Option<Self>,
        index: usize,
        target: Bounds<Pixels>,
        axis: Axis,
        duration: Duration,
        now: Instant,
    ) -> Self {
        let mut next = Self {
            index,
            from: target,
            to: target,
            start: now,
            duration,
        };
        let Some(last) = previous else { return next };
        if last.index == index && last.to == target {
            return last;
        }
        let aligned = match axis {
            Axis::Horizontal => last.to.top() == target.top(),
            Axis::Vertical => last.to.left() == target.left(),
        };
        if aligned && last.index != index {
            next.from = last.position(now);
            // 跨多项行程更长，至少给到退场时长才看得出滑动；中断仍缩短行程，避免一直追着指针。
            if last.index.abs_diff(index) > 1 {
                next.duration = motion::EXIT;
            } else if next.from != last.to {
                next.duration = duration * 2 / 3;
            }
        }
        next
    }
}

/// 分类滚动定位补间：按主题档位限时，使用 `EASE_OUT` 快起缓停，落位无回弹。
#[derive(Clone, Copy, Default)]
pub struct ScrollGlide {
    from: f32,
    to: f32,
    last: f32,
    start: Option<Instant>,
    duration: Duration,
}

impl ScrollGlide {
    /// 从 `from` 滑到 `to`；距离不足或时长为零时直接落位，不请求动画帧。
    pub fn start(from: f32, to: f32, duration: Duration) -> Self {
        let active = duration > Duration::ZERO && (to - from).abs() > 0.5;
        Self {
            from,
            to,
            last: from,
            start: active.then(Instant::now),
            duration,
        }
    }

    /// 是否仍在补间。
    pub fn active(&self) -> bool {
        self.start.is_some()
    }

    /// 返回本帧应推进的像素增量；补间结束的最后一帧会补齐到精确终点。
    /// `actual` 是视口当前的像素滚动位置，与上一帧补间位置偏离过大时视为用户接管并取消。
    pub fn step(&mut self, now: Instant, actual: f32) -> Option<f32> {
        let start = self.start?;
        if (actual - self.last).abs() > 4. {
            self.cancel();
            return None;
        }

        let elapsed = now.saturating_duration_since(start);
        if elapsed >= self.duration {
            self.cancel();
            let delta = self.to - actual;
            return (delta.abs() > 0.5).then_some(delta);
        }

        let t = ease_out(elapsed.as_secs_f32() / self.duration.as_secs_f32());
        let current = self.from + (self.to - self.from) * t;
        self.last = current;
        let delta = current - actual;
        (delta.abs() > 0.5).then_some(delta)
    }

    /// 取消补间，让位给用户滚动或搜索态。
    pub fn cancel(&mut self) {
        self.start = None;
    }
}

/// 指示器切换时长：关闭动画时直接落位，开启时使用微动画时长。
pub fn indicator_duration(animated: bool) -> Duration {
    if animated {
        motion::MICRO
    } else {
        Duration::ZERO
    }
}

/// 横排控件共用的底层指示器。只在同一行内滑动，滚动、换行和窗口变宽不触发位移。
/// 绝对定位的画布不参与子项排版、命中测试和键盘顺序；传 [`Duration::ZERO`] 时直接落位。
pub fn indicator_with_duration(
    id: impl Into<ElementId>,
    duration: Duration,
    locate: impl Fn(&[Bounds<Pixels>], &mut Window, &mut App) -> Option<usize> + 'static,
    paint: impl Fn(Bounds<Pixels>, &mut Window, &App) + 'static,
) -> Div {
    indicator_with_revision(id, duration, Axis::Horizontal, 0, locate, paint)
}

/// 指示块在元素路径里保存的上一帧位置与结构签名。
type IndicatorState = Option<(u64, Glide)>;

/// 按本帧的目标矩形推进滑动状态；目标缺失时清空历史，再次出现直接落位。
#[allow(clippy::too_many_arguments)]
fn advance_indicator(
    id: &ElementId,
    duration: Duration,
    axis: Axis,
    revision: u64,
    target: Option<(usize, Bounds<Pixels>)>,
    fill: &Cell<Option<Bounds<Pixels>>>,
    window: &mut Window,
    cx: &App,
) {
    let Some((index, target)) = target else {
        window.with_global_id(id.clone(), |id, window| {
            window.with_element_state(id, |_: Option<IndicatorState>, _| ((), None));
        });
        return;
    };

    let now = Instant::now();
    let direct = cx.reduce_motion() || window.last_input_was_keyboard() || duration.is_zero();
    window.with_global_id(id.clone(), |id, window| {
        window.with_element_state(id, |previous: Option<IndicatorState>, window| {
            let previous = previous
                .flatten()
                .and_then(|(saved, glide)| (saved == revision && !direct).then_some(glide));
            let state = Glide::follow(previous, index, target, axis, duration, now);
            let current = state.position(now);
            if !direct && current != target {
                window.request_animation_frame();
            }
            fill.set(Some(current));
            ((), Some((revision, state)))
        })
    });
}

/// 完整版本：指定滑动方向与结构签名 `revision`。
///
/// `revision` 对应选项序列的结构（增删、重排）；签名改变时丢弃上一次位置直接落位，
/// 不让指示块从旧位置滑向已经换掉的选项。选中目标消失时也会清空历史，再次出现直接落位。
pub fn indicator_with_revision(
    id: impl Into<ElementId>,
    duration: Duration,
    axis: Axis,
    revision: u64,
    locate: impl Fn(&[Bounds<Pixels>], &mut Window, &mut App) -> Option<usize> + 'static,
    paint: impl Fn(Bounds<Pixels>, &mut Window, &App) + 'static,
) -> Div {
    let id = id.into();
    let fill = Rc::new(Cell::new(None));
    let painted = fill.clone();
    let layer = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            if let Some(current) = painted.get() {
                paint(current + bounds.origin, window, cx);
            }
        },
    )
    .absolute()
    .inset_0();

    div()
        .relative()
        .child(layer)
        .on_children_prepainted(move |children, window, cx| {
            fill.set(None);
            let Some((layer, options)) = children.split_first() else {
                return;
            };
            let target = locate(options, window, cx).and_then(|index| {
                options
                    .get(index)
                    .map(|bounds| (index, *bounds - layer.origin))
            });
            advance_indicator(&id, duration, axis, revision, target, &fill, window, cx);
        })
}

/// 带 `track_scroll` 的滚动容器专用指示器：从 `ScrollHandle` 读取子项坐标。
///
/// GPUI 在滚动分支不填充 `on_children_prepainted` 的参数，因此该场景不能走
/// [`indicator_with_revision`]。画布自身是滚动容器的第 0 个子项，用它与目标项的
/// 布局坐标相减即可得到同一坐标系下的相对位置。
pub fn indicator_with_scroll_bounds(
    id: impl Into<ElementId>,
    duration: Duration,
    axis: Axis,
    revision: u64,
    scroll: gpui::ScrollHandle,
    selected: Option<usize>,
    paint: impl Fn(Bounds<Pixels>, &mut Window, &App) + 'static,
) -> Div {
    let id = id.into();
    let painted = Rc::new(Cell::new(None));
    let fill = Rc::clone(&painted);
    let layer = canvas(
        move |_, window, cx| {
            fill.set(None);
            let target = scroll
                .bounds_for_item(0)
                .zip(selected.and_then(|index| scroll.bounds_for_item(index + 1)))
                .map(|(layer_bounds, item_bounds)| {
                    (selected.unwrap_or(0), item_bounds - layer_bounds.origin)
                });
            advance_indicator(&id, duration, axis, revision, target, &fill, window, cx);
        },
        move |bounds, _, window, cx| {
            if let Some(current) = painted.get() {
                paint(current + bounds.origin, window, cx);
            }
        },
    )
    .absolute()
    .inset_0();

    div().relative().child(layer)
}

/// 分类滚动定位时长：一屏内用入场档，跨屏用表面档。
pub fn scroll_glide_duration(distance: f32, viewport: f32) -> Duration {
    if distance > viewport.max(0.) {
        motion::SURFACE
    } else {
        motion::ENTER
    }
}

/// 以主题的 CSS 缓动曲线将归一化时间映射到绘制进度。
pub fn ease_out(t: f32) -> f32 {
    let [x1, y1, x2, y2] = motion::EASE_OUT;
    cubic_bezier(x1, y1, x2, y2)(t)
}

/// 可逆几何开合用的对称缓动曲线。
pub fn ease_in_out(t: f32) -> f32 {
    let [x1, y1, x2, y2] = motion::EASE_IN_OUT;
    cubic_bezier(x1, y1, x2, y2)(t)
}

/// 按主题 `EASE_OUT` 曲线构造单次动画；曲线控制点只在这里解构，调用方只给时长。
pub fn ease_out_animation(duration: Duration) -> Animation {
    let [x1, y1, x2, y2] = motion::EASE_OUT;
    Animation::new(duration).with_easing(cubic_bezier(x1, y1, x2, y2))
}

/// 循环呼吸动画：按统一周期在 `min_opacity..=1` 之间往复，帧率受限。
pub fn pulse_animation(min_opacity: f32) -> Animation {
    Animation::new(motion::PULSE_PERIOD)
        .repeat()
        .with_easing(pulsating_between(min_opacity, 1.))
        .with_max_fps(motion::PULSE_MAX_FPS)
}

/// 直接插值 sRGB 通道，避免中性色与彩色之间沿色相环绕行。
pub fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    if t <= 0. {
        return from;
    }
    if t >= 1. {
        return to;
    }
    let a = Rgba::from(from);
    let b = Rgba::from(to);
    a.blend(b.alpha(t)).alpha(a.a + (b.a - a.a) * t).into()
}

#[derive(Clone, Copy)]
pub struct Transition {
    target: f32,
    from: f32,
    easing: fn(f32) -> f32,
    start: Option<Instant>,
}

pub struct Sample {
    /// 缓动后的当前值，0 表示关闭，1 表示开启。
    pub value: f32,
    /// 本次过渡的线性时间，静止时为 1。
    pub phase: f32,
}

impl Transition {
    /// 首次出现直接取最终状态，不给已选中的按钮或重新进入视口的行补播动画。
    pub fn new(target: bool) -> Self {
        Self::value(f32::from(target), ease_out)
    }

    /// 以任意目标值建立并静止在 `target`；`easing` 决定推进曲线。
    pub fn value(target: f32, easing: fn(f32) -> f32) -> Self {
        Self {
            target,
            from: target,
            easing,
            start: None,
        }
    }

    fn phase(&self, now: Instant, duration: Duration) -> f32 {
        self.start.map_or(1., |start| {
            if duration.is_zero() {
                return 1.;
            }
            (now.saturating_duration_since(start).as_secs_f32() / duration.as_secs_f32()).min(1.)
        })
    }

    /// 本次过渡经缓动后的进度：起点为 0、落位为 1，静止时为 1。
    pub fn eased_progress(&self, now: Instant, duration: Duration) -> f32 {
        (self.easing)(self.phase(now, duration))
    }

    /// 采样布尔目标，见 [`toggle`]。
    pub fn sample(&mut self, target: bool, now: Instant, duration: Duration) -> Sample {
        self.sample_value(f32::from(target), now, duration)
    }

    /// 采样任意目标值，反向时先取旧曲线在同一时刻的值，连点不会跳回端点。
    pub fn sample_value(&mut self, target: f32, now: Instant, duration: Duration) -> Sample {
        let phase = self.phase(now, duration);
        let end = self.target;
        let value = if phase >= 1. {
            self.start = None;
            end
        } else {
            self.from + (end - self.from) * (self.easing)(phase)
        };
        if target == self.target {
            return Sample { value, phase };
        }
        self.target = target;
        self.from = value;
        self.start = (value != target && !duration.is_zero()).then_some(now);
        if self.start.is_none() {
            return Sample {
                value: target,
                phase: 1.,
            };
        }
        Sample { value, phase: 0. }
    }
}

/// 独立控件按 GPUI 元素路径保存过渡，移除控件或启用“减少动画”后不保留进度。
pub fn toggle(
    id: impl Into<ElementId>,
    active: bool,
    duration: Duration,
    window: &mut Window,
    cx: &App,
) -> f32 {
    if cx.reduce_motion() {
        return f32::from(active);
    }
    window.with_global_id(id.into(), |id, window| {
        window.with_element_state(id, |state: Option<Transition>, window| {
            let mut state = state.unwrap_or_else(|| Transition::new(active));
            let sample = state.sample(active, Instant::now(), duration);
            if sample.phase < 1. {
                window.request_animation_frame();
            }
            (sample.value, state)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_slide_enters_from_the_target_side_and_settles() {
        assert_eq!(slide_sample(Duration::ZERO, 1.), (0.25, SLIDE_DISTANCE));
        assert_eq!(slide_sample(Duration::ZERO, -1.), (0.25, -SLIDE_DISTANCE));
        let mid = slide_sample(motion::ENTER / 2, 1.);
        assert!(mid.0 > 0.25 && mid.0 < 1.);
        assert!(mid.1 > 0. && mid.1 < SLIDE_DISTANCE);
        assert_eq!(slide_sample(motion::ENTER, 1.), (1., 0.));
    }

    #[test]
    fn highlight_retargets_from_current_bounds_and_slides_across_rows() {
        let row = |y: f32, h: f32| {
            Bounds::from_corners(
                point(gpui::px(0.), gpui::px(y)),
                point(gpui::px(320.), gpui::px(y + h)),
            )
        };
        let (first, next) = (row(0., 60.), row(66., 98.));
        let start = Instant::now();
        let a = Glide::follow(None, 0, first, Axis::Vertical, motion::MICRO, start);
        let b = Glide::follow(Some(a), 1, next, Axis::Vertical, motion::MICRO, start);
        assert_eq!(b.position(start), first);
        let mid = start + motion::MICRO / 3;
        let pos = b.position(mid);
        assert!(pos.top() > first.top() && pos.top() < next.top());
        assert!(pos.size.height > first.size.height && pos.size.height < next.size.height);
        let back = Glide::follow(Some(b), 0, first, Axis::Vertical, motion::MICRO, mid);
        assert_eq!(back.position(mid), pos);
        assert_eq!(back.position(start + motion::MICRO), first);
        let far = row(310., 32.);
        let jumped = Glide::follow(Some(b), 4, far, Axis::Vertical, motion::MICRO, mid);
        assert_eq!(jumped.position(mid), pos);
        assert!(jumped.position(mid + motion::MICRO / 3).top() > pos.top());
        assert!(jumped.position(mid + motion::EXIT / 2).top() < far.top());
        assert_eq!(jumped.position(mid + motion::EXIT), far);
        assert_eq!(
            Glide::follow(Some(a), 1, next, Axis::Horizontal, motion::MICRO, mid).position(mid),
            next
        );
        assert_eq!(
            Glide::follow(Some(a), 0, next, Axis::Vertical, motion::MICRO, mid).position(mid),
            next
        );
    }

    #[test]
    fn initial_state_is_settled_and_interruption_is_continuous() {
        let start = Instant::now();
        let duration = motion::MICRO;
        let mut state = Transition::new(true);
        assert_eq!(state.sample(true, start, duration).phase, 1.);
        assert_eq!(state.sample(false, start, duration).value, 1.);
        let midway = start + duration / 2;
        let value = state.sample(false, midway, duration).value;
        assert!(value > 0. && value < 0.5);
        assert_eq!(state.sample(true, midway, duration).value, value);
        let done = state.sample(true, midway + duration, duration);
        assert_eq!((done.value, done.phase), (1., 1.));
        assert!(state.start.is_none());
    }

    #[test]
    fn scroll_glide_settles_exactly_and_yields_to_manual_scroll() {
        let duration = motion::EXIT;
        let mut glide = ScrollGlide::start(0., 1000., duration);
        let start = Instant::now();
        assert!(glide.active());

        let mut at = 0.;
        let mid_delta = glide.step(start + duration / 2, at).unwrap();
        at += mid_delta;
        assert!(at > 500. && at < 1000.);
        assert!(glide.active());

        let end_delta = glide.step(start + duration, at).unwrap();
        at += end_delta;
        assert!((at - 1000.).abs() < 0.01);
        assert!(!glide.active());
        assert_eq!(glide.step(start + duration, at), None);

        let mut manual = ScrollGlide::start(0., 1000., duration);
        assert_eq!(manual.step(start, 40.), None);
        assert!(!manual.active());
        assert!(!ScrollGlide::start(0., 0., duration).active());
    }

    #[test]
    fn scroll_glide_duration_is_bucketed_by_viewport() {
        assert_eq!(scroll_glide_duration(180., 400.), motion::ENTER);
        assert_eq!(scroll_glide_duration(400., 400.), motion::ENTER);
        assert_eq!(scroll_glide_duration(401., 400.), motion::SURFACE);
        assert_eq!(scroll_glide_duration(100., 0.), motion::SURFACE);
    }
}
