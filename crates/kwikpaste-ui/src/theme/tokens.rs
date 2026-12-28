//! 主题度量：字号、圆角、控件高度、间距与动画。
//!
//! 数值作为无色的公共度量；颜色必须通过语义或组件 token 读取。

use gpui::{Rems, rems};
/// 标准语义字号：字号 / 行高（rem）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextSize {
    /// `text-xs`：12 / 16 px。
    Xs,
    /// `text-sm`：14 / 20 px，正文。
    Sm,
    /// `text-base`：16 / 24 px。
    Base,
    /// `text-lg`：18 / 28 px。
    Lg,
    /// `text-2xl`：24 / 32 px，数据概览等处的大数字。
    TwoXl,
}

impl TextSize {
    pub const ALL: [Self; 5] = [Self::Xs, Self::Sm, Self::Base, Self::Lg, Self::TwoXl];

    pub fn font_size(self) -> Rems {
        match self {
            Self::Xs => rems(0.75),
            Self::Sm => rems(0.875),
            Self::Base => rems(1.),
            Self::Lg => rems(1.125),
            Self::TwoXl => rems(1.5),
        }
    }

    pub fn line_height(self) -> Rems {
        match self {
            Self::Xs => rems(1.),
            Self::Sm => rems(1.25),
            Self::Base => rems(1.5),
            Self::Lg => rems(1.75),
            Self::TwoXl => rems(2.),
        }
    }

    /// UnoCSS 类名，展示用。
    pub fn class_name(self) -> &'static str {
        match self {
            Self::Xs => "text-xs",
            Self::Sm => "text-sm",
            Self::Base => "text-base",
            Self::Lg => "text-lg",
            Self::TwoXl => "text-2xl",
        }
    }
}

const fn rem_of(px: f32) -> Rems {
    Rems(px / 16.)
}

/// 圆角（像素值来自既有界面契约）。
pub mod radius {
    use super::rem_of;
    use crate::theme::palette;
    use gpui::Rems;

    pub const XS: Rems = rem_of(palette::RADIUS_XS);
    pub const SM: Rems = rem_of(palette::RADIUS_SM);
    pub const MD: Rems = rem_of(palette::RADIUS);
    pub const LG: Rems = rem_of(palette::RADIUS_LG);
}

/// 控件高度：数值来自既有 antd `controlHeight*` 的 16 / 24 / 32 / 40 px 档位。
pub mod control_height {
    use super::rem_of;
    use gpui::Rems;
    pub const XS: Rems = rem_of(16.);
    pub const SM: Rems = rem_of(24.);
    pub const MD: Rems = rem_of(32.);
    pub const LG: Rems = rem_of(40.);
}

/// UnoCSS wind4 间距：`n` 个 0.25 rem。
pub const fn space(n: f32) -> Rems {
    Rems(n * 0.25)
}

/// 把任意像素设计值换成 rem；用于尺寸而不是间距刻度。
pub const fn px_rems(px: f32) -> Rems {
    Rems((px / 4.) * 0.25)
}

/// 主面板的公共度量：剪贴板、表情、颜文字共用，避免切换时高度与间距跳变。
pub mod panel {
    use super::{rem_of, space};
    use gpui::Rems;

    /// 面板左右内边距（12 px）。
    pub const PADDING_X: Rems = space(3.);
    /// 分组栏按钮间距（4 px），分隔线两侧也用它。
    pub const BAR_GAP: Rems = space(1.);
    /// 页签间距（4 px），与分组栏按钮间距一致。
    pub const TAB_GAP: Rems = BAR_GAP;
    /// 页签按钮边长（24 px），选中指示块与滚动定位都按它计算。
    pub const TAB_SIDE: Rems = rem_of(24.);
    /// 头部上下内边距（10 px）：24 px 搜索框加上下各 10 px，总高 44 px。
    pub const HEADER_PADDING_Y: Rems = rem_of(10.);
    /// 底栏高度（36 px）。
    pub const FOOTER_HEIGHT: Rems = rem_of(36.);
}

/// CSS cubic-bezier 的四个控制点。
pub type CubicBezier = [f32; 4];

/// 动画时长与缓动：四档语义时长配合两条标准缓动曲线，视图层不写内联时长或自定义曲线。
pub mod motion {
    use super::CubicBezier;
    use std::time::Duration;

    /// 指针反馈、颜色过渡与指示器位移。
    pub const MICRO: Duration = Duration::from_millis(100);
    /// 提示退场，始终快于入场。
    pub const EXIT: Duration = Duration::from_millis(120);
    /// 列表、内容、浮层入场与状态切换。
    pub const ENTER: Duration = Duration::from_millis(180);
    /// 侧栏等大块几何的可逆开合。
    pub const SURFACE: Duration = Duration::from_millis(240);
    /// toast 停留时长（不是动画时长）。
    pub const TOAST: Duration = Duration::from_secs(3);

    /// 呼吸动画的统一周期（循环播放）。
    pub const PULSE_PERIOD: Duration = Duration::from_secs(2);
    /// 循环动画的帧率上限。
    pub const PULSE_MAX_FPS: f32 = 10.;
    /// 骨架屏呼吸的最低不透明度（峰值 1）。
    pub const PULSE_SKELETON_MIN: f32 = 0.5;
    /// 检查中进度条呼吸的最低不透明度（峰值 1）。
    pub const PULSE_CHECKING_MIN: f32 = 0.35;

    /// 所有入场、颜色过渡与指示器。
    pub const EASE_OUT: CubicBezier = [0.22, 1., 0.36, 1.];
    /// 可逆的几何开合。
    pub const EASE_IN_OUT: CubicBezier = [0.65, 0., 0.35, 1.];

    pub fn duration(duration: Duration, reduce_motion: bool) -> Duration {
        if reduce_motion {
            Duration::ZERO
        } else {
            duration
        }
    }
}
