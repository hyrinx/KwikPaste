//! 构建期导出：用 headless Edge/Chrome 把 Segoe UI Emoji 画成 PNG，并写输入/输出对照预览页。
//!
//! 为什么必须走浏览器：本机 `seguiemj.ttf` 是 COLRv1（渐变 + 变换 + 合成），
//! DirectWrite 的 `TranslateColorGlyphRun` + alpha 蒙版只能取到每层纯色，导出结果是
//! flat 风格；Chromium 的 Skia 走完整 COLRv1 光栅化，才是系统真实外观。
//!
//! 三个必须照抄的排版参数：
//! 1. 基线用 `alphabetic` + 字体度量校正。`textBaseline='middle'` 会让字形整体上移约
//!    8px、顶部被切；实测只有这一种与浏览器 CSS 居中逐像素一致。
//! 2. 不逐图归一化。按包围盒放大到满格会把蚂蚁放大成和笑脸一样大，破坏相对大小。
//! 3. 国旗单独用小字号：Windows 上国旗回退成两个字母（`CN`、`MW`），天然更宽。

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
};

use super::{EmojiSource, log_build};

/// 输出画布尺寸；字号按比例换算，普通 60 / 国旗 52。
const SIZE: u32 = 72;
const HALF: u32 = SIZE / 2;
const FONT_NORMAL: u32 = SIZE * 60 / 72;
const FONT_FLAG: u32 = SIZE * 52 / 72;

/// 一张渲染完成的 PNG：原始字节写盘，base64 留给预览页内嵌。
struct RenderedPng {
    bytes: Vec<u8>,
    base64: String,
}

/// 并行渲染全部表情，校验齐全后一次性写盘并生成对照预览。
///
/// 批次按并发数均分，每个线程起一个独立的 headless 实例；渲染参数完全相同，
/// 只是从串行改成并行，输出字节不变。
pub fn export(png_dir: &Path, sources: &[EmojiSource], out_dir: &Path) {
    let browser = find_browser();
    let workers = worker_count(sources.len());
    let per_batch = sources.len().div_ceil(workers);
    let mut images: HashMap<String, RenderedPng> = HashMap::with_capacity(sources.len());

    log_build(&format!(
        "表情导出：{} 张，{} 个浏览器实例并行",
        sources.len(),
        workers
    ));
    std::thread::scope(|scope| {
        let handles: Vec<_> = sources
            .chunks(per_batch)
            .enumerate()
            .map(|(index, batch)| {
                let browser = browser.as_path();
                scope.spawn(move || render_batch(browser, batch, out_dir, index))
            })
            .collect();
        for handle in handles {
            for (key, png) in handle
                .join()
                .unwrap_or_else(|_| panic!("表情渲染线程异常退出"))
            {
                images.insert(key, png);
            }
            log_build(&format!("已渲染 {} / {}", images.len(), sources.len()));
        }
    });

    if images.len() != sources.len() {
        panic!(
            "只渲染出 {} 张，应为 {} 张；本次结果未写入",
            images.len(),
            sources.len()
        );
    }

    std::fs::create_dir_all(png_dir).expect("无法创建资源目录");
    // 先删掉不在本次清单里的旧图：Unicode 修订会让英文名变动，残留会被一起内嵌。
    let wanted: std::collections::HashSet<&str> =
        sources.iter().map(|source| source.slug.as_str()).collect();
    let dir = std::fs::read_dir(png_dir).expect("无法读取资源目录");
    for entry in dir.filter_map(|entry| entry.ok()) {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some(slug) = name.strip_suffix(".png")
            && !wanted.contains(slug)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    for source in sources {
        let png = &images[&source.key];
        std::fs::write(png_dir.join(format!("{}.png", source.slug)), &png.bytes)
            .expect("无法写入表情 PNG");
    }
    log_build(&format!("表情 PNG 已生成 {} 张", sources.len()));

    write_preview(sources, &images);
}

/// 并发数：跟随逻辑核数，限制在 2–8，避免起太多 headless 实例把内存吃满。
fn worker_count(len: usize) -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(4);
    cpus.clamp(2, 8).min(len.max(1))
}

/// 渲染一个批次：写临时页面、起浏览器、解析回传的 base64。
fn render_batch(
    browser: &Path,
    batch: &[EmojiSource],
    out_dir: &Path,
    index: usize,
) -> Vec<(String, RenderedPng)> {
    let html_path = out_dir.join(format!("emoji-batch-{index}.html"));
    // 每个实例独立 profile：多个 headless 共用 profile 会触发单例复用，dump-dom 拿不到输出。
    let profile = out_dir.join(format!("emoji-profile-{index}"));
    let _ = std::fs::remove_dir_all(&profile);
    let profile_arg = format!("--user-data-dir={}", profile.display());
    std::fs::write(&html_path, batch_html(&batch_payload(batch))).expect("无法写入批次页面");

    let output = Command::new(browser)
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            &profile_arg,
            "--dump-dom",
            &file_url(&html_path),
        ])
        .output()
        .unwrap_or_else(|error| panic!("无法启动浏览器 {}：{error}", browser.display()));

    let _ = std::fs::remove_file(&html_path);
    let dom = String::from_utf8_lossy(&output.stdout);
    let body = dom
        .split_once("<pre id=\"o\">")
        .and_then(|(_, rest)| rest.split_once("</pre>"))
        .map(|(body, _)| body)
        .unwrap_or_else(|| panic!("浏览器没有返回绘制结果（第 {} 批）", index + 1));

    let mut rendered = Vec::with_capacity(batch.len());
    for line in body.lines() {
        let line = line.trim_end_matches('\r');
        let Some((key, encoded)) = line.split_once('\t') else {
            continue;
        };
        let bytes = decode_base64(encoded);
        assert!(
            bytes.starts_with(b"\x89PNG"),
            "第 {} 批的 {key} 不是 PNG",
            index + 1
        );
        rendered.push((
            key.to_string(),
            RenderedPng {
                bytes,
                base64: encoded.to_string(),
            },
        ));
    }
    rendered
}

/// 生成浏览器端的 payload：`[[key, [码位…], 字号], …]`。
///
/// 用码位数组而不是字形字符串，避免在 HTML 里处理引号与转义问题。
fn batch_payload(batch: &[EmojiSource]) -> String {
    let mut out = String::with_capacity(batch.len() * 48);
    for (index, source) in batch.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('[');
        out.push('"');
        out.push_str(&source.key);
        out.push_str("\",[");
        let code_points: Vec<String> = source
            .glyph
            .chars()
            .map(|c| (c as u32).to_string())
            .collect();
        out.push_str(&code_points.join(","));
        out.push_str("],");
        out.push_str(&font_px(source).to_string());
        out.push(']');
    }
    out
}

/// 普通字形 60px，国旗 52px（两字母回退字形更宽）。
fn font_px(source: &EmojiSource) -> u32 {
    if is_flag(&source.key) {
        FONT_FLAG
    } else {
        FONT_NORMAL
    }
}

/// 键是两个区域指示符（`1f1e6_1f1fd`）时按国旗处理。
fn is_flag(key: &str) -> bool {
    let mut parts = key.split('_');
    let (Some(first), Some(second), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let in_range = |part: &str| {
        u32::from_str_radix(part, 16).is_ok_and(|value| (0x1F1E6..=0x1F1FF).contains(&value))
    };
    in_range(first) && in_range(second)
}

/// 批量绘制页面：72×72 canvas、alphabetic 校正基线、只回传 PNG 字节。
fn batch_html(items: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"></head><body><pre id="o"></pre><script>
const items=[{items}];const out=[];
const c=document.createElement('canvas');c.width={SIZE};c.height={SIZE};
const x=c.getContext('2d');
for(const [key,cps,fontPx] of items){{
  x.clearRect(0,0,{SIZE},{SIZE});
  x.font=fontPx+'px "Segoe UI Emoji"';
  x.textAlign='center';
  x.textBaseline='alphabetic';
  const glyph=String.fromCodePoint(...cps);
  const m=x.measureText(glyph);
  x.fillText(glyph,{HALF},{HALF}+(m.fontBoundingBoxAscent-m.fontBoundingBoxDescent)/2);
  out.push(key+'\t'+c.toDataURL('image/png').split(',')[1]);
}}
document.getElementById('o').textContent=out.join('\n');
</script></body></html>"#
    )
}

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') {
        format!("file://{text}")
    } else {
        format!("file:///{text}")
    }
}

/// Chromium 内核浏览器；COLRv1 只有它的 Skia 能完整光栅化。
fn find_browser() -> PathBuf {
    let candidates: &[&str] = if cfg!(windows) {
        &[
            "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
            "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
            "C:/Program Files/Google/Chrome/Application/chrome.exe",
            "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
        ]
    } else {
        &[
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ]
    };
    for candidate in candidates {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    panic!("未找到 Edge 或 Chrome：COLRv1 需要 Chromium 内核浏览器");
}

/// 标准 base64 解码；忽略换行等非字母表字符，`=` 之后不再取值。
fn decode_base64(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    out
}

/// 写「浏览器实际渲染（输入）vs 导出 PNG（输出）」的全量对照页。
///
/// 产出物不进版本库：它依赖本机字体版本，体积约 26 MB，只用于人工核对裁切与偏移。
fn write_preview(sources: &[EmojiSource], images: &HashMap<String, RenderedPng>) {
    let path = Path::new("assets/emoji-preview.html");
    let mut html = String::with_capacity(32 * 1024 * 1024);
    html.push_str("<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">\n");
    html.push_str(&format!(
        "<title>表情导出对照（{}）</title>\n",
        sources.len()
    ));
    html.push_str(
        r#"<style>
:root{--bg:#fff;--fg:#1a1a1a;--muted:#6b7280;--line:#e5e7eb;--card:#fafafa}
@media (prefers-color-scheme:dark){:root{--bg:#141414;--fg:#ececec;--muted:#9ca3af;--line:#2a2a2a;--card:#1c1c1c}}
body{margin:0;padding:20px;background:var(--bg);color:var(--fg);font:13px/1.5 system-ui,"Segoe UI",sans-serif}
h1{font-size:16px;margin:0 0 4px}
p.sub{margin:0 0 16px;color:var(--muted);font-size:12px}
#q{position:sticky;top:0;z-index:9;background:var(--bg);padding:8px 0;margin-bottom:12px}
input{width:100%;max-width:460px;padding:8px 12px;border:1px solid var(--line);border-radius:8px;
background:var(--card);color:var(--fg);font-size:13px;outline:none}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(156px,1fr));gap:8px}
.card{background:var(--card);border:1px solid var(--line);border-radius:10px;padding:8px 6px;
display:flex;flex-direction:column;align-items:center;gap:4px;overflow:hidden}
.pair{display:flex;align-items:center;gap:6px}
.ref,.pair img{width:72px;height:72px;display:flex;align-items:center;justify-content:center;
font:60px/1 "Segoe UI Emoji";box-sizing:border-box;border-radius:6px}
.pair img{border:1px solid var(--line)}
.card .cp{font-size:9px;color:var(--muted);font-family:ui-monospace,Consolas,monospace;word-break:break-all;text-align:center}
.card em{font-size:9px;color:var(--muted);font-style:normal;text-align:center;line-height:1.25;
display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:2;line-clamp:2;overflow:hidden}
</style></head><body>
"#,
    );
    html.push_str(&format!("<h1>表情导出对照 · {} 项</h1>\n", sources.len()));
    html.push_str(
        "<p class=\"sub\">左：浏览器用 Segoe UI Emoji 直接渲染（输入）· 右：导出的 72×72 PNG（输出）· 磁盘文件名由 CLDR 英文名转写</p>\n",
    );
    html.push_str(
        "<div id=\"q\"><input id=\"s\" placeholder=\"搜索文件名 / 码位 / 英文名…\" autocomplete=\"off\"></div>\n<div class=\"grid\" id=\"g\">\n",
    );
    for source in sources {
        let png = &images[&source.key];
        html.push_str("<div class=\"card\">\n<div class=\"pair\"><span class=\"ref\">");
        html.push_str(&source.glyph);
        html.push_str("</span><img src=\"data:image/png;base64,");
        html.push_str(&png.base64);
        html.push_str(
            "\" width=\"72\" height=\"72\" loading=\"lazy\" alt=\"\"></div>\n<span class=\"cp\">",
        );
        html.push_str(&source.key);
        html.push_str("</span>\n<em>");
        html.push_str(&source.name);
        html.push_str("</em>\n</div>\n");
    }
    html.push_str(
        r#"</div><script>
const s=document.getElementById('s'),g=document.getElementById('g');
s.addEventListener('input',()=>{const v=s.value.trim().toLowerCase();
for(const c of g.children){c.style.display=(!v||c.textContent.toLowerCase().includes(v))?'':'none';}});
</script></body></html>"#,
    );
    std::fs::write(path, html).expect("无法写入表情预览页");
    log_build(&format!("表情预览已写入 {}", path.display()));
}
