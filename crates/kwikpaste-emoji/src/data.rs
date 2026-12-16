//! Emoji 数据：解析构建期压缩的 `emoji-test.txt`（Unicode 18.0）与 `annotations-zh.xml`
//! （CLDR 中文注释）；另解析构建期生成的 `emoji-pinyin.txt`
//! 拼音索引（中文关键词 → 全拼/分词/首字母），支持拼音搜索。解压或解析失败降级为空集
//! 并写日志，不 panic（release `panic = "abort"`）。

use std::{collections::HashMap, sync::OnceLock};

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

/// 一个 emoji：字形、名称、搜索文本、所属分类与肤色变体。字形与名称用 `SharedString`：
/// 网格每帧渲染上百个格子，引用计数克隆避免堆分配。
#[derive(Clone, Debug)]
pub struct EmojiItem {
    pub glyph: SharedString,
    pub name: SharedString,
    pub search_text: String,
    pub category: EmojiCategoryId,
    pub skin_variants: Vec<String>,
}

/// 解析后的全部 emoji。解析失败时 `items` 为空。
pub struct EmojiData {
    pub items: Vec<EmojiItem>,
    /// 字形 → 名称：「最近使用」「常用」的格子只存字形，按它反查展示名。
    names: HashMap<String, SharedString>,
}

impl EmojiData {
    /// 字形对应的显示名；数据里没有这个字形时为 `None`。
    pub fn name_of(&self, glyph: &str) -> Option<SharedString> {
        self.names.get(glyph).cloned()
    }
}

/// 全局 emoji 数据，首次访问时解压并解析。
pub fn data() -> &'static EmojiData {
    static DATA: OnceLock<EmojiData> = OnceLock::new();
    DATA.get_or_init(|| match unpack_sources() {
        Ok((source, annotations, pinyin)) => parse_emoji_data(&source, &annotations, &pinyin),
        Err(error) => {
            log::error!("emoji: 解压内嵌 emoji 数据失败，表情页将为空：{error:#}");
            EmojiData {
                items: Vec::new(),
                names: HashMap::new(),
            }
        }
    })
}

/// 自定义导入项与内置项合并后的搜索索引里用的 key：去掉 VS16，让 `✈️` 与 annotations 的 `✈` 对上。
pub fn annotation_key(value: &str) -> String {
    value.chars().filter(|c| *c != '\u{fe0f}').collect()
}

fn unpack_sources() -> std::io::Result<(String, String, String)> {
    fn unpack(packed: &[u8]) -> std::io::Result<String> {
        let bytes = zstd::stream::decode_all(packed)?;
        String::from_utf8(bytes)
            .map_err(|error| std::io::Error::other(format!("内嵌 emoji 数据不是 UTF-8：{error}")))
    }

    let source = unpack(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/emoji-test.txt.zst"
    )))?;
    let annotations = unpack(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/annotations-zh.xml.zst"
    )))?;
    let pinyin = unpack(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/emoji-pinyin.txt.zst"
    )))?;
    Ok((source, annotations, pinyin))
}

fn parse_emoji_data(source: &str, source_annotations: &str, pinyin_source: &str) -> EmojiData {
    let annotations = parse_annotations(source_annotations);
    let pinyin = parse_pinyin_index(pinyin_source);
    let mut group = None;
    let mut items = Vec::new();
    let mut item_indices = HashMap::new();
    let mut names: HashMap<String, SharedString> = HashMap::new();
    let mut skin_variants: HashMap<String, Vec<String>> = HashMap::new();

    for line in source.lines() {
        let line = line.trim_end();
        if let Some(value) = line.strip_prefix("# group: ") {
            group = category_for_group(value);
            continue;
        }
        let Some((code_points, metadata)) = line.split_once(';') else {
            continue;
        };
        if !metadata.trim_start().starts_with("fully-qualified") {
            continue;
        }
        let Some(category) = group else {
            continue;
        };
        // 标签序列（英格兰、苏格兰、威尔士旗）在 Windows 上只会画成一面纯黑旗，不收录。
        if code_points.split_whitespace().any(|code_point| {
            u32::from_str_radix(code_point, 16)
                .is_ok_and(|value| (0xE0020..=0xE007F).contains(&value))
        }) {
            continue;
        }
        let Some(comment) = metadata.split_once('#').map(|(_, value)| value.trim()) else {
            continue;
        };
        let Some(glyph) = code_points_to_string(code_points) else {
            continue;
        };
        let base_glyph = remove_skin_modifiers(&glyph);
        if base_glyph != glyph {
            skin_variants
                .entry(annotation_key(&base_glyph))
                .or_default()
                .push(glyph);
            continue;
        }
        let mut comment_parts = comment.split_whitespace();
        let _ = comment_parts.next();
        let _ = comment_parts.next();
        let english_name = comment_parts.collect::<Vec<_>>().join(" ");
        let key = annotation_key(&glyph);
        let annotation = annotations.get(&key);
        let name = annotation
            .and_then(|annotation| annotation.name.clone())
            .unwrap_or_else(|| english_name.to_string());
        let keywords = annotation
            .map(|annotation| annotation.keywords.as_str())
            .unwrap_or("");
        let mut search_text = format!("{glyph} {name} {english_name} {keywords}").to_lowercase();

        // 拼接中文关键词的拼音（全拼/分词/首字母），让拼音输入也能命中；搜索链路仍是子串匹配。
        if let Some(pinyin) = pinyin.get(&key) {
            search_text.push(' ');
            search_text.push_str(pinyin);
        }

        item_indices.insert(key, items.len());
        let display_name = SharedString::from(name);
        names.insert(glyph.clone(), display_name.clone());
        items.push(EmojiItem {
            glyph: SharedString::from(glyph),
            name: display_name,
            search_text,
            category,
            skin_variants: Vec::new(),
        });
    }

    for (key, variants) in skin_variants {
        if let Some(index) = item_indices.get(&key)
            && let Some(item) = items.get_mut(*index)
        {
            item.skin_variants = variants;
        }
    }

    EmojiData { items, names }
}

fn category_for_group(group: &str) -> Option<EmojiCategoryId> {
    Some(match group {
        "Smileys & Emotion" => EmojiCategoryId::SmileysEmotion,
        "People & Body" => EmojiCategoryId::PeopleBody,
        "Animals & Nature" => EmojiCategoryId::AnimalsNature,
        "Food & Drink" => EmojiCategoryId::FoodDrink,
        "Travel & Places" => EmojiCategoryId::TravelPlaces,
        "Activities" => EmojiCategoryId::Activities,
        "Objects" => EmojiCategoryId::Objects,
        "Symbols" => EmojiCategoryId::Symbols,
        "Flags" => EmojiCategoryId::Flags,
        // Component 不能单独使用。
        "Component" => return None,
        _ => return None,
    })
}

#[derive(Default)]
struct Annotation {
    keywords: String,
    name: Option<String>,
}

fn parse_annotations(source: &str) -> HashMap<String, Annotation> {
    let mut annotations: HashMap<String, Annotation> = HashMap::new();
    for line in source.lines() {
        let Some(cp_start) = line.find("<annotation cp=\"") else {
            continue;
        };
        let cp_start = cp_start + "<annotation cp=\"".len();
        let Some(cp_end) = line[cp_start..].find('"') else {
            continue;
        };
        let cp = &line[cp_start..cp_start + cp_end];
        let Some(text_start) = line[cp_start + cp_end..].find('>') else {
            continue;
        };
        let text_start = cp_start + cp_end + text_start + 1;
        let Some(text_end) = line[text_start..].find("</annotation>") else {
            continue;
        };
        let text = unescape_xml(&line[text_start..text_start + text_end]);
        let entry = annotations.entry(annotation_key(cp)).or_default();
        if line.contains("type=\"tts\"") {
            entry.name = Some(text);
        } else {
            entry.keywords = text;
        }
    }
    annotations
}

/// 解析构建期生成的拼音索引（`cp\t段1\t段2…`，每段 = 全拼 分词 首字母），按码点合并成
/// 一段搜索文本。
fn parse_pinyin_index(source: &str) -> HashMap<String, String> {
    let mut pinyin: HashMap<String, String> = HashMap::new();
    for line in source.lines() {
        let mut parts = line.split('\t');
        let Some(cp) = parts.next() else {
            continue;
        };
        let text = parts.collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }
        pinyin.insert(cp.to_string(), text);
    }
    pinyin
}

fn code_points_to_string(code_points: &str) -> Option<String> {
    code_points
        .split_whitespace()
        .map(|code_point| {
            u32::from_str_radix(code_point, 16)
                .ok()
                .and_then(char::from_u32)
        })
        .collect()
}

fn remove_skin_modifiers(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(*c as u32, 0x1F3FB..=0x1F3FF))
        .collect()
}

fn unescape_xml(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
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
}
