//! 最近使用的 emoji：`<state_dir>/emoji-recent.json`，按使用时间倒序、去重、上限 [`MAX`]。

use std::path::Path;

use kwikpaste_core::picker;

/// 列表上限：一屏网格放得下，也够快速找回常用表情。
pub const MAX: usize = picker::RECENT_MAX;

/// 读取最近使用；文件不存在或损坏时返回空。
pub fn load(path: &Path) -> Vec<String> {
    picker::load_list("emoji 最近使用", path, MAX)
}

/// 记录一次使用：置顶去重、截断并落盘；写失败只记日志，内存顺序照常生效，下次再试。
pub fn record(path: &Path, glyph: &str) -> Vec<String> {
    picker::record_list("emoji 最近使用", path, glyph, MAX)
}

/// 按给定顺序覆写最近使用列表（拖动重排提交时调用）；写失败只记日志。
pub fn save(path: &Path, glyphs: &[String]) {
    picker::save_list("emoji 最近使用", path, glyphs)
}
