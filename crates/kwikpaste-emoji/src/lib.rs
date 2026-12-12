//! 表情（emoji）页面：插件式 UI 模块，由 kwikpaste-app 编译期接入主面板。
//!
//! 数据（Unicode CLDR 的 emoji-test 与中文 annotations）在构建期压缩、运行时一次性解析；
//! 页面视图见 [`view`]，最近使用见 [`recent`]。

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

pub mod bench;
pub mod data;
pub mod favorites;
pub mod prewarm;
pub mod recent;
pub mod support;
pub mod texts;
pub mod view;

pub use data::{EmojiCategoryId, EmojiTab, tabs};
pub use prewarm::EmojiPrewarm;
pub use texts::{EmojiLanguage, EmojiTexts, set_texts, texts};
pub use view::{EmojiEvent, EmojiLayout, EmojiPaths, EmojiView};
