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

pub use data::{KaomojiCategoryId, KaomojiTab, tabs};
pub use texts::{KaomojiLanguage, KaomojiTexts, set_texts, texts};
pub use view::{KaomojiEvent, KaomojiLayout, KaomojiPaths, KaomojiView};
