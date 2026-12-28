//! 常用表情的持久化：`<app_data_dir>/emoji/emoji-favorites.json`。
//!
//! 由格子的右键菜单「设为常用 / 从常用移除」写入，选择器启动时读取；按添加时间倒序、
//! 去重、上限 [`MAX`]，模式与 [`crate::recent`] 一致。

use std::path::Path;

use kwikpaste_core::picker;

/// 列表上限。
pub const MAX: usize = picker::FAVORITES_MAX;

/// 读取常用表情；文件不存在返回空集，损坏只记日志并忽略。
pub fn load(path: &Path) -> Vec<String> {
    picker::load_list("emoji 常用表情", path, MAX)
}

/// 切换一个字形的常用状态：已在列表则移除，否则置顶添加。返回新列表与是否为添加。
/// 写失败只记日志，内存顺序照常生效，下次再试。
pub fn toggle(path: &Path, glyph: &str) -> (Vec<String>, bool) {
    picker::toggle_list("emoji 常用表情", path, glyph, MAX)
}

/// 按给定顺序覆写常用列表（拖动重排提交时调用）；写失败只记日志。
pub fn save(path: &Path, glyphs: &[String]) {
    picker::save_list("emoji 常用表情", path, glyphs)
}
