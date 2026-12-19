//! 颜文字页面：插件式 UI 模块，由 kwikpaste-app 编译期接入主面板。
//!
//! 数据（分类、文本、名称与搜索关键词）在构建期解析为静态表，运行时直接引用；
//! 页面视图见 [`view`]，最近使用见 [`recent`]。

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

pub mod data;
pub mod favorites;
pub mod folded;
pub mod recent;
pub mod texts;
pub mod view;

use std::time::Duration;

use kwikpaste_core::settings::SmoothScroll;

pub use data::{KaomojiCategoryId, KaomojiTab, tabs};
pub use texts::{KaomojiLanguage, KaomojiTexts, set_texts, texts};
pub use view::{KaomojiEvent, KaomojiLayout, KaomojiPaths, KaomojiView};

/// 分类页签切换的基准时长：与 `theme::motion::SWITCH` 同值，档位在此基础上缩放。
const TAB_SWITCH: Duration = Duration::from_millis(180);

/// 页签切换动效时长：跟随全局平滑滚动档位，关闭时为零（直接落位）。
pub fn tab_slide_duration(speed: SmoothScroll) -> Duration {
    match speed {
        SmoothScroll::Off => Duration::ZERO,
        SmoothScroll::Fast => TAB_SWITCH.mul_f32(0.78),
        SmoothScroll::Standard => TAB_SWITCH,
        SmoothScroll::Slow => TAB_SWITCH.mul_f32(1.45),
    }
}
