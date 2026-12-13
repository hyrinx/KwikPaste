//! 最近使用的 emoji：`<state_dir>/emoji-recent.json`，按使用时间倒序、去重、上限 [`MAX`]。

use std::{io, path::Path};

/// 列表上限：一屏网格放得下，也够快速找回常用表情。
pub const MAX: usize = 24;

/// 读取最近使用；文件不存在或损坏时返回空。
pub fn load(path: &Path) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };

    match serde_json::from_str::<Vec<String>>(&content) {
        Ok(glyphs) => glyphs.into_iter().take(MAX).collect(),
        Err(error) => {
            log::warn!(
                "emoji: 最近使用文件损坏，已忽略：{}（{error}）",
                path.display()
            );
            Vec::new()
        }
    }
}

/// 记录一次使用：置顶去重、截断并落盘；写失败只记日志，内存顺序照常生效，下次再试。
pub fn record(path: &Path, glyph: &str) -> Vec<String> {
    let mut glyphs = load(path);
    glyphs.retain(|item| item != glyph);
    glyphs.insert(0, glyph.to_string());
    glyphs.truncate(MAX);
    save(path, &glyphs);
    glyphs
}

/// 按给定顺序覆写最近使用列表（拖动重排提交时调用）；写失败只记日志。
pub fn save(path: &Path, glyphs: &[String]) {
    if let Err(error) = save_file(path, glyphs) {
        log::warn!("emoji: 保存最近使用失败：{error}");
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
