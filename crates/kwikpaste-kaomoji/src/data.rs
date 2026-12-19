//! 颜文字数据：构建期由 `build.rs` 解析 `assets/kaomoji.json` 生成静态表嵌入二进制
//! （`OUT_DIR/kaomoji-data.rs`）：文本、名称、搜索文本与所属分类。
//! 运行时直接引用静态数据，不再解析文件。

use gpui::{App, SharedString};
use kwikpaste_ui::IconName;

use crate::texts::texts;

/// 颜文字页面的分类（含「最近使用」「常用」）。
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum KaomojiCategoryId {
    Recent,
    Favorite,
    Happy,
    Sad,
    Angry,
    Surprised,
    Love,
    Cute,
    Greeting,
    Daily,
}

/// 分类在页签上的图标。
#[derive(Clone, Copy, Debug)]
pub struct KaomojiCategoryDefinition {
    pub id: KaomojiCategoryId,
    pub icon: IconName,
}

/// 页签展示顺序；「最近使用」在最前。
pub const KAOMOJI_CATEGORIES: &[KaomojiCategoryDefinition] = &[
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Recent,
        icon: IconName::Clock,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Favorite,
        icon: IconName::Star,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Happy,
        icon: IconName::Smile,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Sad,
        icon: IconName::MoodSad,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Angry,
        icon: IconName::MoodAngry,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Surprised,
        icon: IconName::MoodSurprised,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Love,
        icon: IconName::Heart,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Cute,
        icon: IconName::MoodKid,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Greeting,
        icon: IconName::HandStop,
    },
    KaomojiCategoryDefinition {
        id: KaomojiCategoryId::Daily,
        icon: IconName::MoodNeutral,
    },
];

/// 宿主分组栏的颜文字页签。
#[derive(Clone, Debug)]
pub struct KaomojiTab {
    pub category: KaomojiCategoryId,
    pub icon: IconName,
    pub label: SharedString,
}

/// 颜文字模式的分类页签：内置分类（含最近使用与常用），按 [`KAOMOJI_CATEGORIES`] 的固定顺序。
pub fn tabs(cx: &App) -> Vec<KaomojiTab> {
    let texts = texts(cx);
    KAOMOJI_CATEGORIES
        .iter()
        .map(|definition| KaomojiTab {
            category: definition.id,
            icon: definition.icon,
            label: texts.category(definition.id),
        })
        .collect()
}

/// 一条颜文字：文本、名称、搜索文本与所属分类。
///
/// 全部来自构建期静态表：文本与名称是 `SharedString::new_static`，搜索文本直接引用
/// `&'static` 数据，运行时零分配、零解析。
#[derive(Clone, Debug)]
pub struct KaomojiItem {
    pub text: SharedString,
    pub name: SharedString,
    pub search_text: &'static str,
    pub category: KaomojiCategoryId,
}

include!(concat!(env!("OUT_DIR"), "/kaomoji-data.rs"));

/// 全部颜文字的只读视图。
pub struct KaomojiData {
    pub items: &'static [KaomojiItem],
}

impl KaomojiData {
    /// 文本对应的显示名；数据里没有这条颜文字时为 `None`。
    pub fn name_of(&self, text: &str) -> Option<SharedString> {
        let index = KAOMOJI_NAMES
            .binary_search_by(|&(candidate, _)| candidate.cmp(text))
            .ok()?;
        let &(_, name) = KAOMOJI_NAMES.get(index)?;
        Some(SharedString::new_static(name))
    }
}

/// 全局颜文字数据：构建期已生成静态表，运行时直接引用。
pub fn data() -> &'static KaomojiData {
    static DATA: KaomojiData = KaomojiData {
        items: KAOMOJI_ITEMS,
    };
    &DATA
}

#[cfg(test)]
mod tests {
    use super::{KAOMOJI_CATEGORIES, KaomojiCategoryId, data};
    use std::collections::HashSet;

    #[test]
    fn loads_curated_dataset() {
        let data = data();
        assert_eq!(data.items.len(), 183);
        for category in [
            KaomojiCategoryId::Happy,
            KaomojiCategoryId::Sad,
            KaomojiCategoryId::Angry,
            KaomojiCategoryId::Surprised,
            KaomojiCategoryId::Love,
            KaomojiCategoryId::Cute,
            KaomojiCategoryId::Greeting,
            KaomojiCategoryId::Daily,
        ] {
            assert!(
                data.items
                    .iter()
                    .filter(|item| item.category == category)
                    .count()
                    >= 20,
                "分类 {category:?} 条目过少"
            );
        }
        assert!(
            data.items
                .iter()
                .any(|item| item.text == "(＾▽＾)" && item.category == KaomojiCategoryId::Happy)
        );
        assert!(
            data.items
                .iter()
                .any(|item| item.text == "¯\\_(ツ)_/¯" && item.name == "摊手")
        );
    }

    /// 文本全局唯一，且分类表与内置分类一一对应（最近 / 常用没有内置条目）。
    #[test]
    fn categories_and_texts_are_consistent() {
        let data = data();
        let mut seen: HashSet<&str> = HashSet::new();
        for item in data.items.iter() {
            assert!(seen.insert(item.text.as_ref()), "重复文本 {}", item.text);
        }
        let tab_ids: Vec<KaomojiCategoryId> = KAOMOJI_CATEGORIES
            .iter()
            .map(|definition| definition.id)
            .collect();
        assert_eq!(
            tab_ids,
            vec![
                KaomojiCategoryId::Recent,
                KaomojiCategoryId::Favorite,
                KaomojiCategoryId::Happy,
                KaomojiCategoryId::Sad,
                KaomojiCategoryId::Angry,
                KaomojiCategoryId::Surprised,
                KaomojiCategoryId::Love,
                KaomojiCategoryId::Cute,
                KaomojiCategoryId::Greeting,
                KaomojiCategoryId::Daily,
            ]
        );
        for item in data.items.iter() {
            assert!(tab_ids.contains(&item.category));
        }
    }

    /// 搜索文本包含中文名、关键词与拼音（全拼 / 分词 / 首字母）。
    #[test]
    fn search_text_has_pinyin_and_keywords() {
        let Some(happy) = data().items.iter().find(|item| item.text == "(＾▽＾)") else {
            panic!("数据里应包含开心笑条目 (＾▽＾)");
        };
        assert!(happy.search_text.contains("开心"));
        assert!(happy.search_text.contains("kaixin"));
        assert!(happy.search_text.contains("kai xin"));
        assert!(happy.search_text.contains("kx"));
        assert!(happy.search_text.contains("happy"));
    }

    #[test]
    fn names_table_covers_every_item() {
        let data = data();
        for item in data.items.iter() {
            assert_eq!(
                data.name_of(&item.text).as_deref(),
                Some(item.name.as_str()),
                "name_of 未命中 {}",
                item.text
            );
        }
        assert!(data.name_of("(^-^)").is_none());
    }
}
