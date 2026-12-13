//! 分类区块的折叠状态：`<state_dir>/emoji-folded.json`，内容为被收起的分类 id 数组。
//!
//! 与 [`crate::recent`] 同一套持久化惯例：文件损坏不阻塞加载，落盘失败只记日志。

use std::{collections::HashSet, io, path::Path};

use crate::data::{EMOJI_CATEGORIES, EmojiCategoryId};

/// 读取折叠状态；文件不存在或内容损坏时返回空集。
pub fn load(path: &Path) -> HashSet<EmojiCategoryId> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return HashSet::new();
    };

    match serde_json::from_str::<Vec<&str>>(&content) {
        Ok(keys) => keys.into_iter().filter_map(id_from_key).collect(),
        Err(error) => {
            log::warn!(
                "emoji: 分类折叠状态文件损坏，已忽略：{}（{error}）",
                path.display()
            );
            HashSet::new()
        }
    }
}

/// 覆写折叠状态并落盘；写失败只记日志，内存状态照常生效，下次折叠时再试。
pub fn save(path: &Path, folded: &HashSet<EmojiCategoryId>) {
    let keys: Vec<&str> = EMOJI_CATEGORIES
        .iter()
        .filter(|definition| folded.contains(&definition.id))
        .map(|definition| key_of(definition.id))
        .collect();
    let Ok(json) = serde_json::to_string(&keys) else {
        return;
    };
    if let Err(error) = save_file(path, &json) {
        log::warn!("emoji: 保存分类折叠状态失败：{error}");
    }
}

fn save_file(path: &Path, json: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, json)
}

/// 分类 id 的持久化键：用稳定字符串而不是枚举序数，将来调整分类顺序不会弄脏旧文件。
fn key_of(id: EmojiCategoryId) -> &'static str {
    match id {
        EmojiCategoryId::Recent => "Recent",
        EmojiCategoryId::Favorite => "Favorite",
        EmojiCategoryId::SmileysEmotion => "SmileysEmotion",
        EmojiCategoryId::PeopleBody => "PeopleBody",
        EmojiCategoryId::AnimalsNature => "AnimalsNature",
        EmojiCategoryId::FoodDrink => "FoodDrink",
        EmojiCategoryId::TravelPlaces => "TravelPlaces",
        EmojiCategoryId::Activities => "Activities",
        EmojiCategoryId::Objects => "Objects",
        EmojiCategoryId::Symbols => "Symbols",
        EmojiCategoryId::Flags => "Flags",
    }
}

fn id_from_key(key: &str) -> Option<EmojiCategoryId> {
    match key {
        "Recent" => Some(EmojiCategoryId::Recent),
        "Favorite" => Some(EmojiCategoryId::Favorite),
        "SmileysEmotion" => Some(EmojiCategoryId::SmileysEmotion),
        "PeopleBody" => Some(EmojiCategoryId::PeopleBody),
        "AnimalsNature" => Some(EmojiCategoryId::AnimalsNature),
        "FoodDrink" => Some(EmojiCategoryId::FoodDrink),
        "TravelPlaces" => Some(EmojiCategoryId::TravelPlaces),
        "Activities" => Some(EmojiCategoryId::Activities),
        "Objects" => Some(EmojiCategoryId::Objects),
        "Symbols" => Some(EmojiCategoryId::Symbols),
        "Flags" => Some(EmojiCategoryId::Flags),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 键表与枚举一一对应：save 写出的每个 key 都能被 load 读回，避免两套转换错位。
    #[test]
    fn every_category_survives_key_round_trip() {
        let folded: HashSet<EmojiCategoryId> = EMOJI_CATEGORIES
            .iter()
            .map(|definition| definition.id)
            .collect();
        let keys: Vec<&str> = EMOJI_CATEGORIES
            .iter()
            .map(|definition| key_of(definition.id))
            .collect();
        assert_eq!(keys.len(), folded.len());
        for key in keys {
            assert!(
                id_from_key(key).is_some(),
                "key `{key}` 找不到对应分类"
            );
        }

        // 未知 / 损坏内容里的杂散 key 被忽略而不是报错。
        assert_eq!(id_from_key("不存在的分类"), None);
    }
}