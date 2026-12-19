//! 常用颜文字的持久化：`<app_data_dir>/kaomoji/kaomoji-favorites.json`。
//!
//! 由条目的右键菜单「设为常用 / 从常用移除」写入，选择器启动时读取；按添加时间倒序、
//! 去重、上限 [`MAX`]，格式与 [`crate::recent`] 一致。

use std::{io, path::Path};

/// 列表上限。
pub const MAX: usize = 48;

/// 读取常用颜文字；文件不存在返回空集，损坏只记日志并忽略。
pub fn load(path: &Path) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };

    match serde_json::from_str::<Vec<String>>(&content) {
        Ok(items) => items.into_iter().take(MAX).collect(),
        Err(error) => {
            log::warn!(
                "kaomoji: 常用颜文字文件损坏，已忽略：{}（{error}）",
                path.display()
            );
            Vec::new()
        }
    }
}

/// 切换一条颜文字的常用状态：已在列表则移除，否则置顶添加。返回新列表与是否为添加。
/// 写失败只记日志，内存顺序照常生效，下次再试。
pub fn toggle(path: &Path, text: &str) -> (Vec<String>, bool) {
    let mut items = load(path);
    let added = match items.iter().position(|item| item == text) {
        Some(position) => {
            items.remove(position);
            false
        }
        None => {
            items.insert(0, text.to_string());
            items.truncate(MAX);
            true
        }
    };
    save(path, &items);
    (items, added)
}

/// 按给定顺序覆写常用列表；写失败只记日志。
pub fn save(path: &Path, items: &[String]) {
    if let Err(error) = save_file(path, items) {
        log::warn!("kaomoji: 保存常用颜文字失败：{error}");
    }
}

fn save_file(path: &Path, items: &[String]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    std::fs::write(
        path,
        serde_json::to_string(items).map_err(io::Error::other)?,
    )
}
