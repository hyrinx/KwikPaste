//! 表情（emoji）页面：插件式 UI 模块，由 kwikpaste-app 编译期接入主面板。
//!
//! 数据（Unicode CLDR 的 emoji-test 与中文 annotations）在构建期压缩、运行时一次性解析；
//! 页面视图见 [`view`]，最近使用见 [`recent`]。

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

pub mod bench;
pub mod data;
pub mod favorites;
pub mod folded;
pub mod png_cache;
pub mod recent;
pub mod texts;
pub mod view;

use std::time::Duration;

use kwikpaste_core::settings::SmoothScroll;

pub use data::{EmojiCategoryId, EmojiTab, tabs};
pub use texts::{EmojiLanguage, EmojiTexts, set_texts, texts};
pub use view::{EmojiEvent, EmojiLayout, EmojiPaths, EmojiView};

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

/// 启动时后台预热数据解析，进入表情页时首帧不必等解压。重复调用安全。
pub fn warm() {
    std::thread::spawn(crate::data::data);
}
