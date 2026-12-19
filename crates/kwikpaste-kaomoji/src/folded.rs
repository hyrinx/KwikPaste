//! 分类区块的折叠状态：`<state_dir>/kaomoji-folded.json`，内容为被收起的分类 id 数组。
//!
//! 与 [`crate::recent`] 同一套持久化惯例：文件损坏不阻塞加载，落盘失败只记日志。

use std::{collections::HashSet, io, path::Path};

use crate::data::{KAOMOJI_CATEGORIES, KaomojiCategoryId};

/// 读取折叠状态；文件不存在或内容损坏时返回空集。
pub fn load(path: &Path) -> HashSet<KaomojiCategoryId> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return HashSet::new();
    };

    match serde_json::from_str::<Vec<&str>>(&content) {
        Ok(keys) => keys.into_iter().filter_map(id_from_key).collect(),
        Err(error) => {
            log::warn!(
                "kaomoji: 分类折叠状态文件损坏，已忽略：{}（{error}）",
                path.display()
            );
            HashSet::new()
        }
    }
}

/// 覆写折叠状态并落盘；写失败只记日志，内存状态照常生效，下次折叠时再试。
pub fn save(path: &Path, folded: &HashSet<KaomojiCategoryId>) {
    let keys: Vec<&str> = KAOMOJI_CATEGORIES
        .iter()
        .filter(|definition| folded.contains(&definition.id))
        .map(|definition| key_of(definition.id))
        .collect();
    let Ok(json) = serde_json::to_string(&keys) else {
        return;
    };
    if let Err(error) = save_file(path, &json) {
        log::warn!("kaomoji: 保存分类折叠状态失败：{error}");
    }
}

fn save_file(path: &Path, json: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, json)
}

/// 分类 id 的持久化键：用稳定字符串而不是枚举序数，将来调整分类顺序不会弄脏旧文件。
fn key_of(id: KaomojiCategoryId) -> &'static str {
    match id {
        KaomojiCategoryId::Recent => "Recent",
        KaomojiCategoryId::Favorite => "Favorite",
        KaomojiCategoryId::Happy => "Happy",
        KaomojiCategoryId::Sad => "Sad",
        KaomojiCategoryId::Angry => "Angry",
        KaomojiCategoryId::Surprised => "Surprised",
        KaomojiCategoryId::Love => "Love",
        KaomojiCategoryId::Cute => "Cute",
        KaomojiCategoryId::Greeting => "Greeting",
        KaomojiCategoryId::Daily => "Daily",
    }
}

fn id_from_key(key: &str) -> Option<KaomojiCategoryId> {
    match key {
        "Recent" => Some(KaomojiCategoryId::Recent),
        "Favorite" => Some(KaomojiCategoryId::Favorite),
        "Happy" => Some(KaomojiCategoryId::Happy),
        "Sad" => Some(KaomojiCategoryId::Sad),
        "Angry" => Some(KaomojiCategoryId::Angry),
        "Surprised" => Some(KaomojiCategoryId::Surprised),
        "Love" => Some(KaomojiCategoryId::Love),
        "Cute" => Some(KaomojiCategoryId::Cute),
        "Greeting" => Some(KaomojiCategoryId::Greeting),
        "Daily" => Some(KaomojiCategoryId::Daily),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_survives_key_round_trip() {
        let keys: Vec<&str> = KAOMOJI_CATEGORIES
            .iter()
            .map(|definition| key_of(definition.id))
            .collect();
        assert_eq!(keys.len(), KAOMOJI_CATEGORIES.len());
        for key in keys {
            assert!(id_from_key(key).is_some(), "key `{key}` 找不到对应分类");
        }
        assert_eq!(id_from_key("不存在的分类"), None);
    }
}
