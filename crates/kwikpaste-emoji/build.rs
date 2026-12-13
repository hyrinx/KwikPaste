fn main() {
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("缺少构建输出目录"));
    // 原始数据保留在仓库中，二进制仅嵌入无损压缩后的内容。
    for (source, name) in [
        ("assets/data/emoji-test.txt", "emoji-test.txt.zst"),
        ("assets/data/annotations-zh.xml", "annotations-zh.xml.zst"),
    ] {
        println!("cargo:rerun-if-changed={source}");
        let data = std::fs::read(source).expect("无法读取 emoji 数据");
        let packed = zstd::stream::encode_all(data.as_slice(), 19).expect("无法压缩 emoji 数据");
        std::fs::write(out_dir.join(name), packed).expect("无法保存压缩后的 emoji 数据");
    }

    // 中文拼音索引：把 CLDR 中文注释转成「全拼 / 分词 / 首字母」匹配文本，构建期一次生成，
    // 运行时只解压拼进搜索文本（搜索链路仍是普通子串匹配）。
    let annotations =
        std::fs::read_to_string("assets/data/annotations-zh.xml").expect("无法读取中文注释");
    let pinyin = build_pinyin_index(&annotations);
    let packed = zstd::stream::encode_all(pinyin.as_bytes(), 19).expect("无法压缩拼音索引");
    std::fs::write(out_dir.join("emoji-pinyin.txt.zst"), packed).expect("无法保存拼音索引");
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
