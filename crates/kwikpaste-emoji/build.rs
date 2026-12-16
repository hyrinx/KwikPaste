#[path = "build/emoji_export.rs"]
mod emoji_export;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

fn main() {
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("缺少构建输出目录"));

    // emoji-test.txt 原样压缩；原始数据保留在仓库中。
    write_zst(
        &out_dir,
        "emoji-test.txt.zst",
        &std::fs::read("assets/data/emoji-test.txt").expect("无法读取 emoji-test.txt"),
    );
    println!("cargo:rerun-if-changed=assets/data/emoji-test.txt");

    // CLDR 把中文注释拆成两份：annotations/ 只有单码位，annotationsDerived/ 覆盖国旗、
    // ZWJ 组合、keycap 等派生表情。derived 打底、annotations 同名同类型覆盖，合并后
    // 同时供运行期解析与拼音索引使用。
    let primary =
        std::fs::read_to_string("assets/data/annotations-zh.xml").expect("无法读取中文注释");
    let derived = std::fs::read_to_string("assets/data/annotations-derived-zh.xml")
        .expect("无法读取派生中文注释");
    println!("cargo:rerun-if-changed=assets/data/annotations-zh.xml");
    println!("cargo:rerun-if-changed=assets/data/annotations-derived-zh.xml");
    let annotations = merge_annotations(&primary, &derived);
    write_zst(&out_dir, "annotations-zh.xml.zst", annotations.as_bytes());

    // 中文拼音索引：把合并后的 CLDR 中文注释转成「全拼 / 分词 / 首字母」匹配文本，
    // 构建期一次生成，运行时只解压拼进搜索文本（搜索链路仍是普通子串匹配）。
    let pinyin = build_pinyin_index(&annotations);
    write_zst(&out_dir, "emoji-pinyin.txt.zst", pinyin.as_bytes());

    build_emoji_png(&out_dir);
}

/// 把数据以 zstd 最高档压缩写到构建输出目录。
fn write_zst(out_dir: &Path, name: &str, data: &[u8]) {
    let packed = zstd::stream::encode_all(data, 19).expect("无法压缩 emoji 数据");
    std::fs::write(out_dir.join(name), packed).expect("无法保存压缩后的 emoji 数据");
}

/// 解析一行 `<annotation cp="…" [type="tts"]>文本</annotation>`，返回
/// （去 VS16 的码点键, 是否 tts, 原始行）；与运行期解析的归一化口径一致。
fn parse_annotation_raw(line: &str) -> Option<(String, bool, &str)> {
    let marker = "<annotation cp=\"";
    let cp_start = line.find(marker)? + marker.len();
    let cp_end = line[cp_start..].find('"')? + cp_start;
    let cp = strip_variation_selector(&line[cp_start..cp_end]);
    if cp.is_empty() || !line.contains("</annotation>") {
        return None;
    }
    let is_tts = line[cp_end..].contains("type=\"tts\"");
    Some((cp, is_tts, line.trim()))
}

/// 合并 CLDR 的两份中文注释：`derived` 打底，`annotations` 同名同类型覆盖。
fn merge_annotations(primary: &str, derived: &str) -> String {
    use std::collections::BTreeMap;

    let mut entries: BTreeMap<(String, bool), &str> = BTreeMap::new();
    for source in [derived, primary] {
        for line in source.lines() {
            if let Some((cp, is_tts, raw)) = parse_annotation_raw(line) {
                entries.insert((cp, is_tts), raw);
            }
        }
    }

    let mut merged = String::with_capacity(primary.len() + derived.len());
    merged.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<annotations>\n");
    for raw in entries.values() {
        merged.push_str(raw);
        merged.push('\n');
    }
    merged.push_str("</annotations>\n");
    merged
}

/// emoji-test.txt 的一条 fully-qualified 记录。
struct EmojiSource {
    /// 运行时键：去掉 VS16 的小写十六进制（`1f600`）。
    key: String,
    /// CLDR 英文短名（`grinning face`）。
    name: String,
    /// 实际渲染用的字形，保留 VS16。
    glyph: String,
    /// 磁盘文件名（不含扩展名）。
    slug: String,
}

/// 表情 PNG：按文件名排序拼接成一块，索引在编译期生成，运行时按偏移切片解码。
///
/// 不做 zstd：这块直接落在 rodata，由系统按页管理，不进堆，也不需要运行期解压；
/// 代价是二进制体积等于 PNG 原始体积。
///
/// 磁盘上用英文名（`grinning-face.png`）便于人工查看；内嵌时经 `emoji-test.txt`
/// 反查码位，索引键改回十六进制（`1f600`），与运行时 [`crate::png_cache::file_key`] 一致。
/// 这样运行时不需要知道英文名，也不必为长字符串付内存。
fn build_emoji_png(out_dir: &Path) {
    let png_dir = Path::new("assets/emoji-win-modern");
    println!("cargo:rerun-if-changed=assets/emoji-win-modern");
    println!("cargo:rerun-if-env-changed=KP_EXPORT_EMOJI");

    let sources = read_emoji_sources();
    let slugs: HashMap<String, String> = sources
        .iter()
        .map(|source| (source.slug.clone(), source.key.clone()))
        .collect();

    let mut scanned = scan_emoji_png(png_dir, &slugs);
    // 开关语义是"重新生成"，不是"校验失败才生成"：字体或排版参数变化时也要能主动重跑。
    if export_requested() {
        log_build("KP_EXPORT_EMOJI=1：重新生成表情 PNG…");
        emoji_export::export(png_dir, &sources, out_dir);
        scanned = scan_emoji_png(png_dir, &slugs);
    }
    if let Err(reason) = check_emoji_png(&scanned.0, &scanned.1, &slugs) {
        panic!(
            "表情 PNG 缺失或与 emoji-test.txt 不一致（{reason}）。\n\
             运行 `$env:KP_EXPORT_EMOJI=1; cargo build -p kwikpaste-emoji` 重新生成\
             （需要 Windows 与 Edge/Chrome）。"
        );
    }
    let mut entries = scanned.0;

    // 顺序即运行期二分查找的前提，必须是码位字符串的字典序。
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut blob = Vec::new();
    let mut index = String::from(
        "// 由 build.rs 生成：码位键（十六进制）→ 单块内的偏移与长度。\npub static EMOJI_PNG_INDEX: &[(&str, u32, u32)] = &[\n",
    );
    for (key, path) in &entries {
        let data = std::fs::read(path).expect("无法读取表情 PNG");
        let offset = blob.len() as u32;
        blob.extend_from_slice(&data);
        index.push_str(&format!("    ({:?}, {offset}, {}),\n", key, data.len()));
    }
    index.push_str("];\n");

    std::fs::write(out_dir.join("emoji-png.blob"), &blob).expect("无法写入表情 PNG 存档");
    std::fs::write(out_dir.join("emoji-png-index.rs"), index).expect("无法写入表情 PNG 索引");
}

/// 解析 `emoji-test.txt`，得到按文件顺序排列的 fully-qualified 条目。
///
/// 只按第一个 `#` 分割：`keycap: #` 这类条目的名字里本身就含 `#`。
/// 标签序列（英格兰、苏格兰、威尔士旗）在 Windows 上只画一面黑旗，两侧都跳过。
fn read_emoji_sources() -> Vec<EmojiSource> {
    let source =
        std::fs::read_to_string("assets/data/emoji-test.txt").expect("无法读取 emoji-test.txt");
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((code_points, metadata)) = line.split_once(';') else {
            continue;
        };
        let Some(hash_at) = metadata.find('#') else {
            continue;
        };
        if !metadata[..hash_at]
            .trim_start()
            .starts_with("fully-qualified")
        {
            continue;
        }
        if code_points
            .split_whitespace()
            .filter_map(|c| u32::from_str_radix(c, 16).ok())
            .any(|value| (0xE0020..=0xE007F).contains(&value))
        {
            continue;
        }
        // 注释形如「1F600 E1.0 grinning face」，前两段是码位与版本。
        let name = metadata[hash_at + 1..]
            .split_whitespace()
            .skip(2)
            .collect::<Vec<_>>()
            .join(" ");
        let key = hex_key(code_points);
        let mut slug = slugify(&name);
        // 兜底：slug 为空或与前面重名时附加码位前缀，避免两图抢同一个文件名。
        // 当前 emoji-test 里 0 例，保留只为 Unicode 修订后不悄悄覆盖。
        if slug.is_empty() {
            slug = key.clone();
        } else if seen.contains(&slug) {
            slug = format!("{key}-{slug}");
        }
        seen.insert(slug.clone());
        items.push(EmojiSource {
            glyph: glyph_of(code_points),
            key,
            name,
            slug,
        });
    }
    items
}

/// 码位串（`1F600 200D 1F469`）→ 字形字符串，保留 VS16。
fn glyph_of(code_points: &str) -> String {
    code_points
        .split_whitespace()
        .filter_map(|c| u32::from_str_radix(c, 16).ok())
        .filter_map(char::from_u32)
        .collect()
}

/// 扫描资源目录，把每个 PNG 的英文名反查成码位键。
///
/// 返回 `(entries, unknown)`：`unknown` 是反查不到码位的文件名。它们必须计入校验，
/// 否则残留的旧图会被静默忽略、数量看起来"变少了"，掩盖真正的问题。
fn scan_emoji_png(
    png_dir: &Path,
    slugs: &HashMap<String, String>,
) -> (Vec<(String, PathBuf)>, Vec<String>) {
    let Ok(dir) = std::fs::read_dir(png_dir) else {
        return (Vec::new(), Vec::new());
    };
    let mut entries = Vec::new();
    let mut unknown = Vec::new();
    for entry in dir.filter_map(|entry| entry.ok()) {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(slug) = name.strip_suffix(".png") else {
            continue;
        };
        match slugs.get(slug) {
            Some(key) => entries.push((key.clone(), entry.path())),
            None => unknown.push(name),
        }
    }
    (entries, unknown)
}

/// 校验资源集合是否与 `emoji-test.txt` 完全对应。
///
/// 要求「不多、不少、键不重复」：多出无法反查的文件说明残留了旧图，
/// 少了说明导出中断，键重复说明两张图抢同一个码位，三者都会让运行时取到错误的图。
fn check_emoji_png(
    entries: &[(String, PathBuf)],
    unknown: &[String],
    slugs: &HashMap<String, String>,
) -> Result<(), String> {
    if !unknown.is_empty() {
        return Err(format!(
            "有 {} 个文件名无法反查码位（例：{}）",
            unknown.len(),
            unknown.first().map(String::as_str).unwrap_or_default()
        ));
    }
    if entries.is_empty() {
        return Err("资源目录不存在或没有任何 PNG".into());
    }
    if entries.len() != slugs.len() {
        return Err(format!(
            "{} 张 PNG，但应有 {} 张",
            entries.len(),
            slugs.len()
        ));
    }
    let unique: HashSet<&str> = entries.iter().map(|(key, _)| key.as_str()).collect();
    if unique.len() != entries.len() {
        return Err("存在重复的码位键".into());
    }
    Ok(())
}

fn export_requested() -> bool {
    std::env::var_os("KP_EXPORT_EMOJI").is_some_and(|value| value == "1")
}

/// 构建期提示。`warning:` 前缀会被 Cargo 原样显示在构建输出里。
fn log_build(message: &str) {
    println!("cargo:warning={message}");
}

/// 与磁盘文件名规则一致：小写、非字母数字转连字符、去首尾连字符。
///
/// `#` / `*` 先换成英文词：两者去掉后都只剩 `keycap`，会撞名；`*` 还是 Windows
/// 文件名保留字符。其余符号（`:`、`,` 等）统一转连字符不会丢信息。
fn slugify(name: &str) -> String {
    let expanded = name.replace('#', " number-sign ").replace('*', " star ");
    let mut slug = String::with_capacity(expanded.len());
    let mut pending_dash = false;
    for ch in expanded.chars() {
        if ch.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch.to_ascii_lowercase());
        } else {
            pending_dash = true;
        }
    }
    slug
}

/// 码位串（`1F600 200D 1F469`）→ 运行时键（`1f600_200d_1f469`）。
///
/// 必须与运行时 [`crate::png_cache::file_key`] 逐字一致：去掉 VS16、**去前导零**的小写十六进制。
/// emoji-test.txt 里的码位是补零四位的（`0023`），不去零就与 `format!("{:x}")` 对不上。
fn hex_key(code_points: &str) -> String {
    code_points
        .split_whitespace()
        .filter(|c| !c.eq_ignore_ascii_case("fe0f"))
        .map(|c| {
            u32::from_str_radix(c, 16)
                .map(|value| format!("{value:x}"))
                .unwrap_or_else(|_| c.to_ascii_lowercase())
        })
        .collect::<Vec<_>>()
        .join("_")
}

/// 逐行提取 `<annotation cp="…">文本</annotation>`（tts 名称与关键词都算），把每个码点的
/// 中文文本转成拼音，输出 `cp\t段1\t段2…` 行（每段 = 全拼 分词 首字母，tts 与关键词各一段）；
/// 没有汉字的码点跳过。
fn build_pinyin_index(source: &str) -> String {
    let mut entries: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for line in source.lines() {
        let Some((cp, text)) = parse_annotation_line(line) else {
            continue;
        };
        if let Some((full, spaced, initials)) = pinyin_of(&text) {
            entries
                .entry(cp)
                .or_default()
                .push(format!("{full} {spaced} {initials}"));
        }
    }
    entries
        .into_iter()
        .map(|(cp, parts)| format!("{cp}\t{}\n", parts.join("\t")))
        .collect()
}

/// 解析一行 annotation，返回（归一化码点文本, 内容文本）；无码点或空文本返回 `None`。
fn parse_annotation_line(line: &str) -> Option<(String, String)> {
    let cp_start = line.find("<annotation cp=\"")? + "<annotation cp=\"".len();
    let cp_end = line[cp_start..].find('"')? + cp_start;
    let cp = strip_variation_selector(&line[cp_start..cp_end]);
    let text_start = line[cp_end..].find('>')? + cp_end + 1;
    let text_end = line[text_start..].find("</annotation>")? + text_start;
    let text = unescape_xml(&line[text_start..text_end]);
    if cp.is_empty() || text.is_empty() {
        return None;
    }
    Some((cp, text))
}

/// 与运行时 [`crate::data`] 的 `annotation_key` 一致：去掉 VS16，让拼音索引跟 emoji-test.txt
/// 的字形对得上。
fn strip_variation_selector(value: &str) -> String {
    value.chars().filter(|c| *c != '\u{fe0f}').collect()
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

fn unescape_xml(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}
