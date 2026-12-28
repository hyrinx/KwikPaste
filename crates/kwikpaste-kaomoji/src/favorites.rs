//! 常用颜文字的持久化：`<app_data_dir>/kaomoji/kaomoji-favorites.json`。
//!
//! 由条目的右键菜单「设为常用 / 从常用移除」写入，选择器启动时读取；按添加时间倒序、
//! 去重、上限 [`MAX`]，格式与 [`crate::recent`] 一致。

use std::path::Path;

use kwikpaste_core::picker;

/// 列表上限。
pub const MAX: usize = picker::FAVORITES_MAX;

/// 读取常用颜文字；文件不存在返回空集，损坏只记日志并忽略。
pub fn load(path: &Path) -> Vec<String> {
    picker::load_list("kaomoji 常用颜文字", path, MAX)
}

/// 切换一条颜文字的常用状态：已在列表则移除，否则置顶添加。返回新列表与是否为添加。
/// 写失败只记日志，内存顺序照常生效，下次再试。
pub fn toggle(path: &Path, text: &str) -> (Vec<String>, bool) {
    picker::toggle_list("kaomoji 常用颜文字", path, text, MAX)
}

/// 按给定顺序覆写常用列表；写失败只记日志。
pub fn save(path: &Path, items: &[String]) {
    picker::save_list("kaomoji 常用颜文字", path, items)
}
