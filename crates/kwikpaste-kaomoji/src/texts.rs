//! 颜文字页面的用户可见文案：crate 自持双语表，应用在 i18n 初始化与切换语言时经
//! [`set_texts`] 注入 [`KaomojiTexts::for_language`] 的结果，crate 自身不依赖应用的翻译设施。

use gpui::{App, Global, SharedString};

use crate::data::KaomojiCategoryId;

/// 颜文字 crate 的界面语言，与主应用保持一致：zh-CN 默认、en-US。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KaomojiLanguage {
    ZhCn,
    EnUs,
}

impl KaomojiLanguage {
    /// 按语言 tag 解析；未知 tag 回退中文（默认语言）。
    pub fn from_tag(tag: &str) -> Self {
        if tag == "en-US" {
            Self::EnUs
        } else {
            Self::ZhCn
        }
    }
}

/// 颜文字页面的全部文案。
#[derive(Clone, Debug)]
pub struct KaomojiTexts {
    /// 分组栏入口按钮的名称。
    pub entry: SharedString,
    pub search_placeholder: SharedString,
    pub empty: SharedString,
    pub recent: SharedString,
    pub favorite: SharedString,
    /// 右键菜单：粘贴 / 仅复制 / 设为常用 / 从常用移除。
    pub menu_paste: SharedString,
    pub menu_copy: SharedString,
    pub menu_add_favorite: SharedString,
    pub menu_remove_favorite: SharedString,
    /// 底栏右侧按钮：设置窗口。
    pub footer_settings: SharedString,
    /// 底栏搜索态的左侧计数。
    pub footer_search_results: SharedString,
    /// 底栏还没悬停过任何条目时的左侧计数：计入内置总数。
    pub footer_total: SharedString,
    /// 底栏悬停某条时的左侧文案：分类 · 名称。
    pub footer_item: SharedString,
    pub happy: SharedString,
    pub sad: SharedString,
    pub angry: SharedString,
    pub surprised: SharedString,
    pub love: SharedString,
    pub cute: SharedString,
    pub greeting: SharedString,
    pub daily: SharedString,
}

impl Global for KaomojiTexts {}

impl KaomojiTexts {
    /// 分类名；「最近使用」「常用」没有内置数据分类，一并列在这里。
    pub fn category(&self, id: KaomojiCategoryId) -> SharedString {
        match id {
            KaomojiCategoryId::Recent => self.recent.clone(),
            KaomojiCategoryId::Favorite => self.favorite.clone(),
            KaomojiCategoryId::Happy => self.happy.clone(),
            KaomojiCategoryId::Sad => self.sad.clone(),
            KaomojiCategoryId::Angry => self.angry.clone(),
            KaomojiCategoryId::Surprised => self.surprised.clone(),
            KaomojiCategoryId::Love => self.love.clone(),
            KaomojiCategoryId::Cute => self.cute.clone(),
            KaomojiCategoryId::Greeting => self.greeting.clone(),
            KaomojiCategoryId::Daily => self.daily.clone(),
        }
    }

    /// 按语言取整套文案。
    pub fn for_language(language: KaomojiLanguage) -> Self {
        fn text(value: &'static str) -> SharedString {
            SharedString::from(value)
        }

        let (entry, search_placeholder, empty) = match language {
            KaomojiLanguage::ZhCn => ("颜文字", "搜索颜文字", "这里空空如也"),
            KaomojiLanguage::EnUs => ("Kaomoji", "Search kaomoji", "Nothing here yet"),
        };
        let (recent, favorite) = match language {
            KaomojiLanguage::ZhCn => ("最近使用", "常用"),
            KaomojiLanguage::EnUs => ("Recent", "Favorites"),
        };
        let (menu_paste, menu_copy, menu_add_favorite, menu_remove_favorite) = match language {
            KaomojiLanguage::ZhCn => ("粘贴", "仅复制", "设为常用", "从常用移除"),
            KaomojiLanguage::EnUs => (
                "Paste",
                "Copy only",
                "Add to favorites",
                "Remove from favorites",
            ),
        };
        let (footer_settings, footer_search_results, footer_total, footer_item) = match language {
            KaomojiLanguage::ZhCn => (
                "设置",
                "共 {count} 个结果",
                "共 {count} 条颜文字",
                "{category} · {name}",
            ),
            KaomojiLanguage::EnUs => (
                "Settings",
                "{count} results",
                "{count} kaomoji",
                "{category} · {name}",
            ),
        };
        let (happy, sad, angry, surprised, love, cute, greeting, daily) = match language {
            KaomojiLanguage::ZhCn => (
                "开心", "难过", "生气", "惊讶", "喜爱", "卖萌", "招呼", "日常",
            ),
            KaomojiLanguage::EnUs => (
                "Happy",
                "Sad",
                "Angry",
                "Surprised",
                "Love",
                "Cute",
                "Greeting",
                "Daily",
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
            footer_item: text(footer_item),
            happy: text(happy),
            sad: text(sad),
            angry: text(angry),
            surprised: text(surprised),
            love: text(love),
            cute: text(cute),
            greeting: text(greeting),
            daily: text(daily),
        }
    }
}

/// 把模板里的 `{count}` 占位替换成实际数量。
pub fn with_count(template: &str, count: usize) -> SharedString {
    SharedString::from(template.replace("{count}", &count.to_string()))
}

/// 把模板里的多个 `{key}` 占位替换成实际值。
pub fn with_values(template: &str, values: &[(&str, &str)]) -> SharedString {
    let mut text = template.to_string();
    for (key, value) in values {
        text = text.replace(&format!("{{{key}}}"), value);
    }
    SharedString::from(text)
}

/// 注入文案（应用在 i18n 初始化与切换语言时调用）。
pub fn set_texts(cx: &mut App, texts: KaomojiTexts) {
    cx.set_global(texts);
}

/// 当前文案；应用尚未注入时回退中文。
pub fn texts(cx: &App) -> KaomojiTexts {
    cx.try_global::<KaomojiTexts>()
        .cloned()
        .unwrap_or_else(|| KaomojiTexts::for_language(KaomojiLanguage::ZhCn))
}

#[cfg(test)]
mod tests {
    use super::{KaomojiLanguage, KaomojiTexts};
    use crate::data::KaomojiCategoryId;

    #[test]
    fn both_languages_cover_every_category() {
        let categories = [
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
        ];
        for language in [KaomojiLanguage::ZhCn, KaomojiLanguage::EnUs] {
            let texts = KaomojiTexts::for_language(language);
            for id in categories {
                assert!(!texts.category(id).is_empty());
            }
            assert!(!texts.entry.is_empty());
            assert!(!texts.search_placeholder.is_empty());
            assert!(!texts.empty.is_empty());
            assert!(!texts.footer_settings.is_empty());
            assert!(!texts.footer_search_results.is_empty());
            assert!(!texts.footer_total.is_empty());
            assert!(!texts.footer_item.is_empty());
        }
    }

    #[test]
    fn languages_differ() {
        let zh = KaomojiTexts::for_language(KaomojiLanguage::ZhCn);
        let en = KaomojiTexts::for_language(KaomojiLanguage::EnUs);
        assert_ne!(zh.entry, en.entry);
        assert_ne!(zh.search_placeholder, en.search_placeholder);
        assert_ne!(
            zh.category(KaomojiCategoryId::Happy),
            en.category(KaomojiCategoryId::Happy)
        );
    }
}
