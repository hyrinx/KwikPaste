//! Emoji 数据：构建期由 `build.rs` 合并 CLDR 的 `annotations` / `annotationsDerived`
//! 中文注释并解析 `emoji-test.txt`（Unicode 18.0），生成静态表嵌入二进制
//! （`OUT_DIR/emoji-data.rs`）：中文名、英文名、关键词、拼音搜索文本与肤色变体。
//! 运行时直接引用静态数据，不再解压或解析文本。

use gpui::{App, SharedString};
use kwikpaste_ui::IconName;

use crate::texts::texts;

/// emoji 页面侧栏的分类（含「最近使用」「常用」，不含 Component）。
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum EmojiCategoryId {
    Recent,
    Favorite,
    SmileysEmotion,
    PeopleBody,
    AnimalsNature,
    FoodDrink,
    TravelPlaces,
    Activities,
    Objects,
    Symbols,
    Flags,
}

/// 分类在侧栏的图标。
#[derive(Clone, Copy, Debug)]
pub struct EmojiCategoryDefinition {
    pub id: EmojiCategoryId,
    pub icon: IconName,
}

/// 侧栏展示顺序；「最近使用」在最前。
pub const EMOJI_CATEGORIES: &[EmojiCategoryDefinition] = &[
    EmojiCategoryDefinition {
        id: EmojiCategoryId::Recent,
        icon: IconName::Clock,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::Favorite,
        icon: IconName::Star,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::SmileysEmotion,
        icon: IconName::Smile,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::PeopleBody,
        icon: IconName::Person,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::AnimalsNature,
        icon: IconName::Paw,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::FoodDrink,
        icon: IconName::Apple,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::TravelPlaces,
        icon: IconName::Plane,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::Activities,
        icon: IconName::Ball,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::Objects,
        icon: IconName::Bulb,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::Symbols,
        icon: IconName::Abc,
    },
    EmojiCategoryDefinition {
        id: EmojiCategoryId::Flags,
        icon: IconName::Flag,
    },
];

/// 宿主分组栏的表情页签。
#[derive(Clone, Debug)]
pub struct EmojiTab {
    pub category: EmojiCategoryId,
    pub icon: IconName,
    pub label: SharedString,
}

/// 表情模式的分类页签：内置分类（含最近使用），按 [`EMOJI_CATEGORIES`] 的固定顺序。
pub fn tabs(cx: &App) -> Vec<EmojiTab> {
    let texts = texts(cx);
    EMOJI_CATEGORIES
        .iter()
        .map(|definition| EmojiTab {
            category: definition.id,
            icon: definition.icon,
            label: texts.category(definition.id),
        })
        .collect()
}

/// 一个 emoji：字形、名称、搜索文本、所属分类与肤色变体。
///
/// 全部来自构建期静态表：字形与名称是 `SharedString::new_static`，搜索文本与肤色变体
/// 直接引用 `&'static` 数据，运行时零分配、零解析。
#[derive(Clone, Debug)]
pub struct EmojiItem {
    pub glyph: SharedString,
    pub name: SharedString,
    pub search_text: &'static str,
    pub category: EmojiCategoryId,
    pub skin_variants: &'static [&'static str],
}

include!(concat!(env!("OUT_DIR"), "/emoji-data.rs"));

/// 全部 emoji 的只读视图。
pub struct EmojiData {
    pub items: &'static [EmojiItem],
}

impl EmojiData {
    /// 字形对应的显示名；数据里没有这个字形时为 `None`。
    pub fn name_of(&self, glyph: &str) -> Option<SharedString> {
        let index = EMOJI_NAMES
            .binary_search_by(|&(candidate, _)| candidate.cmp(glyph))
            .ok()?;
        let &(_, name) = EMOJI_NAMES.get(index)?;
        Some(SharedString::new_static(name))
    }
}

/// 全局 emoji 数据：构建期已生成静态表，运行时直接引用。
pub fn data() -> &'static EmojiData {
    static DATA: EmojiData = EmojiData { items: EMOJI_ITEMS };
    &DATA
}

#[cfg(test)]
mod tests {
    use super::{EmojiCategoryId, data};
    use std::collections::HashSet;

    /// 同一个字形在同一分类里不重复（重复会让拖动重排的锚点定位错乱）。
    #[test]
    fn no_duplicate_glyph_within_a_category() {
        let mut seen: HashSet<(EmojiCategoryId, String)> = HashSet::new();
        for item in data().items.iter() {
            assert!(
                seen.insert((item.category, item.glyph.to_string())),
                "duplicate glyph {} in {:?}",
                item.glyph,
                item.category
            );
        }
    }

    #[test]
    fn loads_complete_unicode_emoji_groups() {
        let data = data();
        assert_eq!(data.items.len(), 1_920);
        assert!(
            data.items
                .iter()
                .filter(|item| item.category == EmojiCategoryId::Flags)
                .count()
                > 250
        );
        assert!(
            data.items
                .iter()
                .any(|item| item.glyph == "😀" && item.category == EmojiCategoryId::SmileysEmotion)
        );
        assert!(data.items.iter().any(|item| item.glyph == "👨‍👩‍👧‍👦"));
        assert!(
            data.items
                .iter()
                .any(|item| item.glyph == "👋" && item.skin_variants.len() == 5)
        );
        assert!(!data.items.iter().any(|item| item.glyph == "👋🏻"));
        // 旗帜收录，但标签序列的旗帜（英格兰等）在 Windows 只有黑旗，不收录。
        assert!(
            data.items
                .iter()
                .any(|item| item.glyph == "🇨🇳" && item.category == EmojiCategoryId::Flags)
        );
        assert!(!data.items.iter().any(|item| {
            item.glyph
                .chars()
                .any(|c| matches!(c as u32, 0xE0020..=0xE007F))
        }));
        // 搜索文本含中文名与英文名（小写）。
        assert!(
            data.items
                .iter()
                .any(|item| item.search_text.contains("grinning") && item.glyph == "😀")
        );
        // 搜索文本含中文关键词的拼音：挥手「挥手」→ 全拼/分词/首字母。
        assert!(
            data.items.iter().any(|item| {
                item.glyph == "👋"
                    && item.search_text.contains("huishou")
                    && item.search_text.contains("hui shou")
                    && item.search_text.contains("hs")
            }),
            "挥手 emoji 的搜索文本必须含拼音"
        );
    }

    /// CLDR 把组合/派生的中文注释放在 annotationsDerived/，合并后不能再回退英文短名。
    #[test]
    fn derived_annotations_cover_combined_emoji() {
        let data = data();
        let name = |glyph: &str| {
            data.items
                .iter()
                .find(|item| item.glyph == glyph)
                .map(|item| item.name.to_string())
        };

        // 国旗（区域指示符对）
        assert_eq!(name("\u{1f1ee}\u{1f1f9}").as_deref(), Some("旗: 意大利"));
        // ZWJ 家庭
        assert_eq!(
            name("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}").as_deref(),
            Some("家庭: 男人女人女孩男孩")
        );
        // 带 VS16 + ZWJ 的彩虹旗
        assert_eq!(
            name("\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}").as_deref(),
            Some("彩虹旗")
        );
        // keycap 序列（# 带 VS16 + 组合用围合符）
        assert_eq!(name("\u{23}\u{fe0f}\u{20e3}").as_deref(), Some("按键: #"));
        // ZWJ 亲吻
        assert_eq!(
            name("\u{1f469}\u{200d}\u{2764}\u{fe0f}\u{200d}\u{1f48b}\u{200d}\u{1f468}").as_deref(),
            Some("亲吻: 女人男人")
        );
        // 拼音索引也必须基于合并后的注释：意大利 → yidali。
        assert!(
            data.items.iter().any(|item| {
                item.glyph == "\u{1f1ee}\u{1f1f9}" && item.search_text.contains("yidali")
            }),
            "派生中文名「旗: 意大利」的拼音应进入搜索文本"
        );
    }

    /// 字形→名称的静态表与全量条目一一对应，排序后二分查找能命中每个字形。
    #[test]
    fn names_table_covers_every_item() {
        let data = data();
        for item in data.items.iter() {
            assert_eq!(
                data.name_of(&item.glyph).as_deref(),
                Some(item.name.as_str()),
                "name_of 未命中字形 {}",
                item.glyph
            );
        }
        assert!(data.name_of("\u{1f600}").is_some());
        assert!(data.name_of("kwikpaste-not-a-glyph").is_none());
    }
}
