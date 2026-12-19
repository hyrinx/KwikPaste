//! 最近使用的颜文字：`<state_dir>/kaomoji-recent.json`，按使用时间倒序、去重、上限 [`MAX`]。

use std::{io, path::Path};

/// 列表上限。
pub const MAX: usize = 24;

/// 读取最近使用；文件不存在或损坏时返回空。
pub fn load(path: &Path) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };

    match serde_json::from_str::<Vec<String>>(&content) {
        Ok(items) => items.into_iter().take(MAX).collect(),
        Err(error) => {
            log::warn!(
                "kaomoji: 最近使用文件损坏，已忽略：{}（{error}）",
                path.display()
            );
            Vec::new()
        }
    }
}

/// 记录一次使用：置顶去重、截断并落盘；写失败只记日志，内存顺序照常生效，下次再试。
pub fn record(path: &Path, text: &str) -> Vec<String> {
    let mut items = load(path);
    items.retain(|item| item != text);
    items.insert(0, text.to_string());
    items.truncate(MAX);
    save(path, &items);
    items
}

/// 按给定顺序覆写最近使用列表；写失败只记日志。
pub fn save(path: &Path, items: &[String]) {
    if let Err(error) = save_file(path, items) {
        log::warn!("kaomoji: 保存最近使用失败：{error}");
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
