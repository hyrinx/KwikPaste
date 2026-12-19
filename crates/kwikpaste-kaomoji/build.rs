//! 颜文字数据：构建期解析 `assets/kaomoji.json`（分类、文本、名称与关键词），生成静态表
//! 嵌入二进制（`OUT_DIR/kaomoji-data.rs`）：搜索文本包含中文名、关键词和拼音（全拼 / 分词 /
//! 首字母），运行时零解析直接引用。

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::Deserialize;

#[derive(Deserialize)]
struct Dataset {
    categories: Vec<Category>,
}

#[derive(Deserialize)]
struct Category {
    id: String,
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    text: String,
    name: String,
    #[serde(default)]
    keywords: Vec<String>,
}

fn main() {
    println!("cargo:rerun-if-changed=assets/kaomoji.json");

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").expect("缺少构建输出目录"));
    let source = std::fs::read_to_string("assets/kaomoji.json").expect("无法读取颜文字数据");
    let dataset: Dataset = serde_json::from_str(&source).expect("无法解析颜文字数据");

    let mut seen_categories = Vec::new();
    let mut seen_texts = std::collections::HashSet::new();
    let mut seeds = Vec::new();

    for category in &dataset.categories {
        let Some((variant, zh_label)) = category_meta(&category.id) else {
            panic!("颜文字数据包含未知分类 `{}`", category.id);
        };
        if !seen_categories.contains(&category.id) {
            seen_categories.push(category.id.clone());
        }
        if category.items.is_empty() {
            panic!("颜文字分类 `{}` 不能为空", category.id);
        }

        for item in &category.items {
            let text = item.text.trim();
            let name = item.name.trim();
            if text.is_empty() || name.is_empty() {
                panic!("颜文字分类 `{}` 存在空文本或空名称", category.id);
            }
            if !seen_texts.insert(text.to_string()) {
                panic!("颜文字 `{text}` 重复出现（分类 `{}`）", category.id);
            }

            let keywords = item.keywords.join(" ");
            let mut search_text =
                format!("{text} {name} {keywords} {zh_label} {}", category.id).to_lowercase();
            if let Some((full, spaced, initials)) =
                pinyin_of(&format!("{name} {keywords} {zh_label}"))
            {
                search_text.push(' ');
                search_text.push_str(&full);
                search_text.push(' ');
                search_text.push_str(&spaced);
                search_text.push(' ');
                search_text.push_str(&initials);
            }

            seeds.push(Seed {
                text: text.to_string(),
                name: name.to_string(),
                search_text,
                category: variant,
            });
        }
    }

    for id in [
        "happy",
        "sad",
        "angry",
        "surprised",
        "love",
        "cute",
        "greeting",
        "daily",
    ] {
        if !seen_categories.iter().any(|seen| seen == id) {
            panic!("颜文字数据缺少分类 `{id}`");
        }
    }

    write_data(&out_dir, &seeds);
}

/// 数据里的分类 id → 运行时 `KaomojiCategoryId` 变体名与中文名（用于搜索）。
fn category_meta(id: &str) -> Option<(&'static str, &'static str)> {
    Some(match id {
        "happy" => ("Happy", "开心"),
        "sad" => ("Sad", "难过"),
        "angry" => ("Angry", "生气"),
        "surprised" => ("Surprised", "惊讶"),
        "love" => ("Love", "喜爱"),
        "cute" => ("Cute", "卖萌"),
        "greeting" => ("Greeting", "招呼"),
        "daily" => ("Daily", "日常"),
        _ => return None,
    })
}

struct Seed {
    text: String,
    name: String,
    search_text: String,
    category: &'static str,
}

fn write_data(out_dir: &Path, seeds: &[Seed]) {
    let mut out = String::with_capacity(seeds.len() * 200);
    out.push_str("// 由 build.rs 生成：颜文字静态表，请勿手改。\n\n");
    out.push_str("pub(crate) static KAOMOJI_ITEMS: &[KaomojiItem] = &[\n");
    for seed in seeds {
        out.push_str("    KaomojiItem {\n");
        out.push_str(&format!(
            "        text: SharedString::new_static({}),\n",
            rust_str(&seed.text)
        ));
        out.push_str(&format!(
            "        name: SharedString::new_static({}),\n",
            rust_str(&seed.name)
        ));
        out.push_str(&format!(
            "        search_text: {},\n",
            rust_str(&seed.search_text)
        ));
        out.push_str(&format!(
            "        category: KaomojiCategoryId::{},\n",
            seed.category
        ));
        out.push_str("    },\n");
    }
    out.push_str("];\n\n");

    let mut names: BTreeMap<&str, &str> = BTreeMap::new();
    for seed in seeds {
        names.insert(&seed.text, &seed.name);
    }
    out.push_str("pub(crate) static KAOMOJI_NAMES: &[(&str, &str)] = &[\n");
    for (text, name) in names {
        out.push_str(&format!("    ({}, {}),\n", rust_str(text), rust_str(name)));
    }
    out.push_str("];\n");

    std::fs::write(out_dir.join("kaomoji-data.rs"), out).expect("无法写入颜文字静态数据");
}

fn rust_str(value: &str) -> String {
    format!("{value:?}")
}

/// 把文本里的汉字转成（全拼连写、分词全拼、首字母连写）；非汉字跳过，没有汉字返回 `None`。
fn pinyin_of(text: &str) -> Option<(String, String, String)> {
    use pinyin::ToPinyin as _;

    let mut full = String::new();
    let mut spaced = String::new();
    let mut initials = String::new();

    for pinyin in text.to_pinyin().flatten() {
        let plain = pinyin.plain();
        if full.is_empty() {
            spaced.push_str(plain);
        } else {
            spaced.push(' ');
            spaced.push_str(plain);
        }
        full.push_str(plain);
        if let Some(initial) = plain.chars().next() {
            initials.push(initial);
        }
    }

    if full.is_empty() {
        None
    } else {
        Some((full, spaced, initials))
    }
}
