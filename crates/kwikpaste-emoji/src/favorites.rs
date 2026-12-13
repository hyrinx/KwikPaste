//! 常用表情的持久化：`<app_data_dir>/emoji/emoji-favorites.json`。
//!
//! 由格子的右键菜单「设为常用 / 从常用移除」写入，选择器启动时读取；按添加时间倒序、
//! 去重、上限 [`MAX`]，模式与 [`crate::recent`] 一致。

use std::{io, path::Path};

/// 列表上限。
pub const MAX: usize = 48;

/// 读取常用表情；文件不存在返回空集，损坏只记日志并忽略。
pub fn load(path: &Path) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };

    match serde_json::from_str::<Vec<String>>(&content) {
        Ok(glyphs) => glyphs.into_iter().take(MAX).collect(),
        Err(error) => {
            log::warn!(
                "emoji: 常用表情文件损坏，已忽略：{}（{error}）",
                path.display()
            );
            Vec::new()
        }
    }
}

/// 切换一个字形的常用状态：已在列表则移除，否则置顶添加。返回新列表与是否为添加。
/// 写失败只记日志，内存顺序照常生效，下次再试。
pub fn toggle(path: &Path, glyph: &str) -> (Vec<String>, bool) {
    let mut glyphs = load(path);
    let added = match glyphs.iter().position(|item| item == glyph) {
        Some(position) => {
            glyphs.remove(position);
            false
        }
        None => {
            glyphs.insert(0, glyph.to_string());
            glyphs.truncate(MAX);
            true
        }
    };
    save(path, &glyphs);
    (glyphs, added)
}

/// 按给定顺序覆写常用列表（拖动重排提交时调用）；写失败只记日志。
pub fn save(path: &Path, glyphs: &[String]) {
    if let Err(error) = save_file(path, glyphs) {
        log::warn!("emoji: 保存常用表情失败：{error}");
    }
}

fn save_file(path: &Path, glyphs: &[String]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    std::fs::write(
        path,
        serde_json::to_string(glyphs).map_err(io::Error::other)?,
    )
}
