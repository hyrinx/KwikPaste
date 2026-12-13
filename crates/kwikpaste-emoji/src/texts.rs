//! 表情页面的用户可见文案：crate 自持双语表，应用在 i18n 初始化与切换语言时经
//! [`set_texts`] 注入 [`EmojiTexts::for_language`] 的结果，crate 自身不依赖应用的翻译设施。

use gpui::{App, Global, SharedString};

use crate::data::EmojiCategoryId;

/// 表情 crate 的界面语言，与主应用保持一致：zh-CN 默认、en-US。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmojiLanguage {
    ZhCn,
    EnUs,
}

impl EmojiLanguage {
    /// 按语言 tag 解析；未知 tag 回退中文（默认语言）。
    pub fn from_tag(tag: &str) -> Self {
        if tag == "en-US" {
            Self::EnUs
        } else {
            Self::ZhCn
        }
    }
}

/// 表情页面的全部文案。
#[derive(Clone, Debug)]
pub struct EmojiTexts {
    /// 分组栏入口按钮的名称。
    pub entry: SharedString,
    pub search_placeholder: SharedString,
    pub empty: SharedString,
    pub recent: SharedString,
    pub favorite: SharedString,
    /// 格子右键菜单：粘贴 / 仅复制 / 设为常用 / 从常用移除。
    pub menu_paste: SharedString,
    pub menu_copy: SharedString,
    pub menu_add_favorite: SharedString,
    pub menu_remove_favorite: SharedString,
    /// 表情页底栏右侧按钮：设置窗口。
    pub footer_settings: SharedString,
    /// 底栏搜索态的左侧计数。
    pub footer_search_results: SharedString,
    /// 底栏还没悬停过任何格子时的左侧计数：计入总数的内置项数。
    pub footer_total: SharedString,
    /// 底栏悬停某格时的左侧文案：它在可见格子里的序号 / 总数 · 表情名。
    pub footer_position: SharedString,
    /// 底栏悬停「最近使用」「常用」格时的左侧文案：这两个区块不计入总数，按自身区块计数。
    pub footer_aux: SharedString,
    pub smileys: SharedString,
    pub people: SharedString,
    pub animals: SharedString,
    pub food: SharedString,
    pub travel: SharedString,
    pub activities: SharedString,
    pub objects: SharedString,
    pub symbols: SharedString,
    pub flags: SharedString,
}

impl Global for EmojiTexts {}

impl EmojiTexts {
    /// 侧栏分类名；「最近使用」「常用」没有内置数据分类，一并列在这里。
    pub fn category(&self, id: EmojiCategoryId) -> SharedString {
        match id {
            EmojiCategoryId::Recent => self.recent.clone(),
            EmojiCategoryId::Favorite => self.favorite.clone(),
            EmojiCategoryId::SmileysEmotion => self.smileys.clone(),
            EmojiCategoryId::PeopleBody => self.people.clone(),
            EmojiCategoryId::AnimalsNature => self.animals.clone(),
            EmojiCategoryId::FoodDrink => self.food.clone(),
            EmojiCategoryId::TravelPlaces => self.travel.clone(),
            EmojiCategoryId::Activities => self.activities.clone(),
            EmojiCategoryId::Objects => self.objects.clone(),
            EmojiCategoryId::Symbols => self.symbols.clone(),
            EmojiCategoryId::Flags => self.flags.clone(),
        }
    }

    /// 按语言取整套文案。
    pub fn for_language(language: EmojiLanguage) -> Self {
        fn text(value: &'static str) -> SharedString {
            SharedString::from(value)
        }

        let (entry, search_placeholder, empty) = match language {
            EmojiLanguage::ZhCn => ("表情", "搜索表情", "这里空空如也"),
            EmojiLanguage::EnUs => ("Emoji", "Search emoji", "Nothing here yet"),
        };
        let (recent, favorite) = match language {
            EmojiLanguage::ZhCn => ("最近使用", "常用"),
            EmojiLanguage::EnUs => ("Recent", "Favorites"),
        };
        let (menu_paste, menu_copy, menu_add_favorite, menu_remove_favorite) = match language {
            EmojiLanguage::ZhCn => ("粘贴", "仅复制", "设为常用", "从常用移除"),
            EmojiLanguage::EnUs => (
                "Paste",
                "Copy only",
                "Add to favorites",
                "Remove from favorites",
            ),
        };
        let (footer_settings, footer_search_results, footer_total, footer_position, footer_aux) =
            match language {
                EmojiLanguage::ZhCn => (
                    "设置",
                    "共 {count} 个结果",
                    "共 {count} 项",
                    "第 {index} / {count} 项 · {name}",
                    "{category} · 第 {index} / {count} 个 · {name}",
                ),
                EmojiLanguage::EnUs => (
                    "Settings",
                    "{count} results",
                    "{count} items",
                    "{index} / {count} · {name}",
                    "{category} · {index} / {count} · {name}",
                ),
            };
        let (smileys, people, animals, food, travel, activities, objects, symbols, flags) =
            match language {
                EmojiLanguage::ZhCn => (
                    "笑脸与情感",
                    "人物与身体",
                    "动物与自然",
                    "食物与饮料",
                    "旅行与地点",
                    "活动",
                    "物品",
                    "符号",
                    "旗帜",
                ),
                EmojiLanguage::EnUs => (
                    "Smileys & Emotion",
                    "People & Body",
                    "Animals & Nature",
                    "Food & Drink",
                    "Travel & Places",
                    "Activities",
                    "Objects",
                    "Symbols",
                    "Flags",
                ),
            };

        Self {
            entry: text(entry),
            search_placeholder: text(search_placeholder),
            empty: text(empty),
            recent: text(recent),
            favorite: text(favorite),
            menu_paste: text(menu_paste),
            menu_copy: text(menu_copy),
            menu_add_favorite: text(menu_add_favorite),
            menu_remove_favorite: text(menu_remove_favorite),
            footer_settings: text(footer_settings),
            footer_search_results: text(footer_search_results),
            footer_total: text(footer_total),
            footer_position: text(footer_position),
            footer_aux: text(footer_aux),
            smileys: text(smileys),
            people: text(people),
            animals: text(animals),
            food: text(food),
            travel: text(travel),
            activities: text(activities),
            objects: text(objects),
            symbols: text(symbols),
            flags: text(flags),
        }
    }
}

/// 把模板里的 `{count}` 占位替换成实际数量（底栏计数与多选计数共用）。
pub fn with_count(template: &str, count: usize) -> SharedString {
    SharedString::from(template.replace("{count}", &count.to_string()))
}

/// 把模板里的多个 `{key}` 占位替换成实际值（底栏的序号、总数与名称共用）。
pub fn with_values(template: &str, values: &[(&str, &str)]) -> SharedString {
    let mut text = template.to_string();
    for (key, value) in values {
        text = text.replace(&format!("{{{key}}}"), value);
    }
    SharedString::from(text)
}

/// 注入文案（应用在 i18n 初始化与切换语言时调用）。
pub fn set_texts(cx: &mut App, texts: EmojiTexts) {
    cx.set_global(texts);
}

/// 当前文案；应用尚未注入时回退中文。
pub fn texts(cx: &App) -> EmojiTexts {
    cx.try_global::<EmojiTexts>()
        .cloned()
        .unwrap_or_else(|| EmojiTexts::for_language(EmojiLanguage::ZhCn))
}

#[cfg(test)]
mod tests {
    use super::{EmojiLanguage, EmojiTexts};
    use crate::data::EmojiCategoryId;

    /// 所有分类在两种语言下都有文案。
    #[test]
    fn both_languages_cover_every_category() {
        let categories = [
            EmojiCategoryId::Recent,
            EmojiCategoryId::SmileysEmotion,
            EmojiCategoryId::PeopleBody,
            EmojiCategoryId::AnimalsNature,
            EmojiCategoryId::FoodDrink,
            EmojiCategoryId::TravelPlaces,
            EmojiCategoryId::Activities,
            EmojiCategoryId::Objects,
            EmojiCategoryId::Symbols,
            EmojiCategoryId::Flags,
        ];
        for language in [EmojiLanguage::ZhCn, EmojiLanguage::EnUs] {
            let texts = EmojiTexts::for_language(language);
            for id in categories {
                assert!(!texts.category(id).is_empty());
            }
            assert!(!texts.entry.is_empty());
            assert!(!texts.search_placeholder.is_empty());
            assert!(!texts.footer_settings.is_empty());
            assert!(!texts.footer_search_results.is_empty());
            assert!(!texts.footer_total.is_empty());
            assert!(!texts.footer_position.is_empty());
            assert!(!texts.footer_aux.is_empty());
        }
    }

    /// 两种语言的文案确实不同，防止复制粘贴出同一份。
    #[test]
    fn languages_differ() {
        let zh = EmojiTexts::for_language(EmojiLanguage::ZhCn);
        let en = EmojiTexts::for_language(EmojiLanguage::EnUs);
        assert_ne!(zh.entry, en.entry);
        assert_ne!(zh.search_placeholder, en.search_placeholder);
        assert_ne!(
            zh.category(EmojiCategoryId::SmileysEmotion),
            en.category(EmojiCategoryId::SmileysEmotion)
        );
    }
}
