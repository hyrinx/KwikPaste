//! 剪贴板读取：经 [`ClipboardBackend`] 读取，产出带类型标记的 [`ClipboardPayload`]。
//!
//! 平台读取由后端负责（正式运行是 clipboard-rs 封装的 macOS `NSPasteboard` / Windows 剪贴板），
//! 这里只负责按用户设置的优先级归类，并过滤掉空内容。
//!
//! 图片读取走「PNG 直通优先」：源本身是 PNG 时直取原始字节、从头部解析尺寸（零解码/编码）；
//! 仅当源是 TIFF/DIB 等非 PNG 时才回退到库的解码 + 重编码 PNG。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::backend::{ClipboardBackend, ClipboardFormat, SystemClipboard};
use super::file_category::FileCategory;
use super::payload::{ClipboardPayload, ImagePayload, TextPayload};
use crate::error::Result;
use crate::settings::{Capture, CaptureKind};

/// 持有一个剪贴板后端的读取器。轻量，可按需创建；监听线程会持有一个长生命周期实例复用。
pub struct ClipboardReader<B = SystemClipboard> {
    backend: B,
}

impl ClipboardReader<SystemClipboard> {
    /// 读取本机系统剪贴板。`!Send`，在读取所在的线程上创建。
    pub fn new() -> Result<Self> {
        Ok(Self::with_backend(SystemClipboard::new()?))
    }
}

impl<B: ClipboardBackend> ClipboardReader<B> {
    pub fn with_backend(backend: B) -> Self {
        Self { backend }
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// 读取当前剪贴板，按用户配置的内容类型顺序归类为单一载荷。
    ///
    /// 同一次复制可能同时存在文件、图片、HTML、RTF、纯文本表示；这里只返回第一个启用且可读取的类型。
    pub fn read_with_capture(&self, capture: &Capture) -> Result<Option<ClipboardPayload>> {
        let mut text_payload: Option<Option<TextPayload>> = None;
        // 文件读取失败不能丢掉同一次复制里的图片和文本：先记下，其余类型都没有载荷时再报出，交外层重试。
        let mut files_error = None;

        for kind in capture.ordered_kinds() {
            if !capture.is_enabled(kind) {
                continue;
            }

            match kind {
                CaptureKind::Files => match self.read_files() {
                    Ok(Some(files)) => {
                        if let Some(image) = self.app_cache_image(capture, &files) {
                            return Ok(Some(ClipboardPayload::Image(image)));
                        }
                        return Ok(Some(ClipboardPayload::Files(files)));
                    }
                    Ok(None) => {}
                    Err(err) => files_error = Some(err),
                },
                CaptureKind::Image => {
                    if self.backend.has(ClipboardFormat::Image)
                        && let Some(image) = self.read_image()?
                    {
                        return Ok(Some(ClipboardPayload::Image(image)));
                    }
                    if self.backend.has(ClipboardFormat::Rtf) {
                        if text_payload.is_none() {
                            text_payload = Some(self.read_text_payload()?);
                        }
                        if let Some(image) = text_payload
                            .as_ref()
                            .and_then(Option::as_ref)
                            .and_then(|text| rtf_picture_only(text, capture.max_image_bytes()))
                        {
                            return Ok(Some(ClipboardPayload::Image(image)));
                        }
                    }
                }
                CaptureKind::Html | CaptureKind::Rtf | CaptureKind::Text => {
                    if text_payload.is_none() {
                        text_payload = Some(self.read_text_payload()?);
                    }

                    let Some(text) = text_payload.as_ref().and_then(|payload| payload.as_ref())
                    else {
                        continue;
                    };

                    if text_contains_kind(text, kind) {
                        let Some(mut text) = text_payload.take().flatten() else {
                            continue;
                        };
                        text.html = text
                            .html
                            .take()
                            .map(|html| self.embed_temp_images(html, capture));
                        return Ok(Some(ClipboardPayload::Text(text)));
                    }
                }
            }
        }

        files_error.map_or(Ok(None), Err)
    }

    /// 把 HTML 里指向系统临时目录的图片内嵌为 data URI；没有临时目录或没有可内嵌的图片时保留原 HTML。
    fn embed_temp_images(&self, html: String, capture: &Capture) -> String {
        let Some(temp) = self.backend.temp_dir() else {
            return html;
        };
        embed_temp_images(
            &html,
            &temp,
            capture.max_text_bytes(),
            capture.max_image_bytes(),
        )
        .unwrap_or(html)
    }

    /// 系统剪贴板是否确实没有可用内容，不受采集开关影响。
    /// 用于区分「剪贴板被清空」与「关掉了某类内容的采集」。
    pub fn is_cleared(&self) -> Result<bool> {
        if self.backend.has(ClipboardFormat::Image) || self.backend.has(ClipboardFormat::Png) {
            return Ok(false);
        }
        if self.read_files()?.is_some() {
            return Ok(false);
        }

        let Some(text) = self.read_text_payload()? else {
            return Ok(true);
        };
        Ok(text.text.trim().is_empty()
            && text.html.as_deref().is_none_or(html_is_blank)
            && text.rtf.as_deref().is_none_or(|rtf| rtf.trim().is_empty()))
    }

    /// 读取当前剪贴板而不受采集设置影响，供一次性的全局纯文本粘贴使用。
    /// 文件优先于文本；图片即使和文本一起存在也会被忽略。
    pub fn read_current(&self) -> Result<Option<ClipboardPayload>> {
        if let Some(files) = self.read_files()? {
            return Ok(Some(ClipboardPayload::Files(files)));
        }
        Ok(self.read_text_payload()?.map(ClipboardPayload::Text))
    }

    /// 读取剪贴板文件路径列表；空列表视为无可用文件内容。
    fn read_files(&self) -> Result<Option<Vec<String>>> {
        if !self.backend.has(ClipboardFormat::Files) {
            return Ok(None);
        }

        let files: Vec<String> = self
            .backend
            .get_files()?
            .into_iter()
            .filter(|path| !path.is_empty())
            .collect();
        if files.is_empty() {
            return Ok(None);
        }

        Ok(Some(files))
    }

    /// 复制的「文件」其实是别的应用自己缓存的一张图时，取图片载荷。
    ///
    /// macOS：QQ、微信复制聊天图片，会同时放图片数据和指向沙盒容器里缓存文件的 URL。
    /// 这个文件是对方应用的内部存储：读它会被系统的「其他 App 的数据」权限拦下，对方清缓存后也会消失，
    /// 所以只在剪贴板也带着这张图时按图片收录，且绝不读文件本身。
    /// Windows：Snow Shot 等只放一个指向临时目录里图片的文件列表、没有位图，微信、QQ 放的是它们数据目录里的图，
    /// 剪贴板没带图时直接读这个文件。
    /// 访达/资源管理器复制文件时放的图片是文件图标，所以只认应用私有目录里的文件。
    fn app_cache_image(&self, capture: &Capture, files: &[String]) -> Option<ImagePayload> {
        let [only] = files else {
            return None;
        };
        if !capture.is_enabled(CaptureKind::Image)
            || !is_app_cache_file(only, self.backend.temp_dir().as_deref())
        {
            return None;
        }

        if self.backend.has(ClipboardFormat::Image) {
            self.read_image().ok().flatten()
        } else if cfg!(windows) {
            read_image_file(Path::new(only), capture.max_image_bytes())
        } else {
            None
        }
    }

    /// 读取剪贴板中的文本族表示，包含纯文本、HTML 和 RTF。
    fn read_text_payload(&self) -> Result<Option<TextPayload>> {
        let has_text = self.backend.has(ClipboardFormat::Text);
        let has_html = self.backend.has(ClipboardFormat::Html);
        let has_rtf = self.backend.has(ClipboardFormat::Rtf);
        if !has_text && !has_html && !has_rtf {
            return Ok(None);
        }

        let text = if has_text {
            self.backend.get_text()?
        } else {
            String::new()
        };
        let html = read_optional(has_html, || self.backend.get_html());
        let rtf = read_optional(has_rtf, || self.backend.get_rich_text());

        if text.is_empty() && html.is_none() && rtf.is_none() {
            return Ok(None);
        }

        Ok(Some(TextPayload { text, html, rtf }))
    }

    /// 读取图片为 PNG 载荷。
    ///
    /// 快路径：剪贴板原生就带 PNG（浏览器复制图片等）时，直接取原始 PNG 字节，
    /// 宽高从 PNG 头（IHDR）解析——全程零图像解码/编码。
    ///
    /// 慢路径回退：源是 TIFF（macOS 截图/多数 App）/ DIB（Windows）等非 PNG 时，
    /// 交给后端解码再编码为 PNG（存储格式恒为 PNG，这次转码无法避免）。
    fn read_image(&self) -> Result<Option<ImagePayload>> {
        // 原始 PNG 在时读失败多半是剪贴板正被占用：报错交给外层重试，不退回位图重新编码。
        // 重新编码出的字节不同，写回守卫和去重都认不出这是同一张图。
        if self.backend.has(ClipboardFormat::Png) {
            let bytes = self.backend.get_png()?;
            if let Some((width, height)) = png_dimensions(&bytes) {
                return Ok(Some(ImagePayload {
                    bytes,
                    width,
                    height,
                }));
            }
            // 拿到了 PNG 格式字节但解析不出尺寸（异常/截断）：落到下方回退，由库重新解码。
        }

        let image = self.backend.get_image_as_png()?;
        if image.width == 0 || image.height == 0 {
            return Ok(None);
        }

        if image.png.is_empty() {
            return Ok(None);
        }

        Ok(Some(ImagePayload {
            bytes: image.png,
            width: image.width,
            height: image.height,
        }))
    }
}

/// 从 PNG 字节解析宽高（不解码像素）。
///
/// PNG 布局固定：8 字节签名 + 4 字节 IHDR 长度 + 4 字节 "IHDR" + 宽(大端 u32) + 高(大端 u32)。
/// 宽高位于偏移 16..24。校验签名与 IHDR 标记，任一不符返回 `None`（交回退路径处理）。
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if bytes.len() < 24 || bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

/// `path` 是否是放在 `roots` 某个目录下的图片文件（按扩展名判断）。
fn is_app_cache_image(path: &str, roots: &[PathBuf]) -> bool {
    FileCategory::of_path(path, false) == Some(FileCategory::Image)
        && roots.iter().any(|root| Path::new(path).starts_with(root))
}

/// `path` 是否是别的应用缓存的图片：macOS 看私有存储根目录，Windows 看系统临时目录和微信、QQ 的数据目录。
fn is_app_cache_file(path: &str, temp_dir: Option<&Path>) -> bool {
    is_app_cache_image(path, &app_cache_roots())
        || (cfg!(windows) && is_windows_app_image(path, temp_dir))
}

/// Windows 上的应用缓存图片：在系统临时目录（后端给出的规范化路径）下，或路径里有微信的数据目录
/// （4.x `xwechat_files`、3.9 `WeChat Files`）或 QQ 的数据目录（`Tencent Files\<QQ 号>\nt_qq`）。
/// 这些目录常被用户搬到别的盘，所以按目录名匹配而不是固定根。
/// 官方微信输入法把手机传来的图片放在 `WeType\ClipboardTmp`，收到下一张就删掉上一张。
/// 动图（GIF、APNG，如微信表情）照常按文件收录：转成图片记录只剩第一帧。
fn is_windows_app_image(path: &str, temp_dir: Option<&Path>) -> bool {
    if FileCategory::of_path(path, false) != Some(FileCategory::Image) {
        return false;
    }
    let path = Path::new(path);
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif") || ext.eq_ignore_ascii_case("apng"))
    {
        return false;
    }
    let in_chat_dir = path.components().any(|part| {
        ["xwechat_files", "WeChat Files", "nt_qq"]
            .iter()
            .any(|dir| part.as_os_str().eq_ignore_ascii_case(dir))
    });
    let in_wetype_tmp = path.parent().is_some_and(|dir| {
        dir.file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("ClipboardTmp"))
            && dir
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|name| name.eq_ignore_ascii_case("WeType"))
    });
    in_chat_dir
        || in_wetype_tmp
        || temp_dir.is_some_and(|temp| {
            std::fs::canonicalize(path).is_ok_and(|file| file.starts_with(temp))
        })
}

/// 选区里只有图、没有字时（WPS 按文字范围复制嵌入图），剪贴板上既没有位图也没有纯文本，
/// 图只在 RTF 里：取第一张 PNG / JPEG 按图片收录。带字的照常按文本收录。
fn rtf_picture_only(text: &TextPayload, max_bytes: Option<u64>) -> Option<ImagePayload> {
    if !text.text.trim().is_empty() {
        return None;
    }
    let bytes = first_rtf_picture(text.rtf.as_deref()?)?;
    if max_bytes.is_some_and(|max| (bytes.len() as u64) > max) {
        return None;
    }
    image_payload(bytes)
}

/// RTF 里第一张 PNG / JPEG 图片（`{\pict … \pngblip … <十六进制数据>}`）的原始字节；
/// WMF、EMF 等别的图片格式跳过。
fn first_rtf_picture(rtf: &str) -> Option<Vec<u8>> {
    let bytes = rtf.as_bytes();
    let mut from = 0;
    while let Some(found) = rtf[from..].find(r"\pict") {
        from += found + r"\pict".len();
        if bytes.get(from).is_some_and(u8::is_ascii_alphabetic) {
            continue;
        }
        if let Some(data) = pict_data(&bytes[from..]) {
            return Some(data);
        }
    }
    None
}

/// `bytes` 开头连续满足 `pred` 的字节数。
fn count_while(bytes: &[u8], pred: impl Fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|&&byte| pred(byte)).count()
}

/// 解析 `\pict` 之后到它所在的组结束：本层的控制字给出图片格式，其余字符是十六进制数据，
/// 嵌套的组（`{\*\blipuid …}` 等）整个跳过。是 PNG / JPEG 时返回解出的字节。
fn pict_data(rest: &[u8]) -> Option<Vec<u8>> {
    let mut supported = false;
    let mut hex = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            b'{' => depth += 1,
            b'}' if depth == 0 => break,
            b'}' => depth -= 1,
            b'\\' => {
                let after = &rest[i + 1..];
                let name = &after[..count_while(after, |c| c.is_ascii_alphabetic())];
                if name.is_empty() {
                    // 控制符号（`\*`、`\'xx`、`\{` 等）：跳过反斜杠和后面那个字符。
                    i += 2;
                    continue;
                }
                if depth == 0 && matches!(name, b"pngblip" | b"jpegblip") {
                    supported = true;
                }
                i += 1 + name.len();
                i += count_while(&rest[i..], |c| c == b'-' || c.is_ascii_digit());
                continue;
            }
            c if depth == 0 && c.is_ascii_hexdigit() => hex.push(c),
            _ => {}
        }
        i += 1;
    }
    if !supported || hex.is_empty() || hex.len() % 2 != 0 {
        return None;
    }
    hex.chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// 图片字节转 PNG 载荷：PNG 原样直通，其他格式按 [`crate::imaging`] 的上限解码后重编码。
fn image_payload(bytes: Vec<u8>) -> Option<ImagePayload> {
    if let Some((width, height)) = png_dimensions(&bytes) {
        return Some(ImagePayload {
            bytes,
            width,
            height,
        });
    }

    let image = crate::imaging::from_bytes(&bytes).ok()?.decode().ok()?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some(ImagePayload {
        bytes: png,
        width: image.width(),
        height: image.height(),
    })
}

/// 读图片文件为 PNG 载荷。超过大小上限、读不到或解不开都返回 `None`，调用方退回按文件收录。
fn read_image_file(path: &Path, max_bytes: Option<u64>) -> Option<ImagePayload> {
    let len = std::fs::metadata(path).ok()?.len();
    if max_bytes.is_some_and(|max| len > max) {
        return None;
    }
    image_payload(std::fs::read(path).ok()?)
}

/// 把 `html` 里指向 `temp` 下图片的 `src="file:…"` 换成 data URI。
/// 只按文本/图片预算逐张内嵌：超预算的图片跳过，其余照常内嵌；一张都没换时返回 `None`。
fn embed_temp_images(
    html: &str,
    temp: &Path,
    max_text: Option<u64>,
    max_image: Option<u64>,
) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut out = String::new();
    let mut copied = 0;
    let mut cache: HashMap<String, Option<String>> = HashMap::new();
    let mut budget = max_text.map(|max| max.saturating_sub(html.len() as u64));

    for (at, _) in lower.match_indices("src=") {
        if at < copied {
            continue;
        }
        let value = at + "src=".len();
        let Some(quote) = html[value..]
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''))
        else {
            continue;
        };
        let start = value + 1;
        let Some(len) = html[start..].find(quote) else {
            continue;
        };
        let end = start + len;
        let url = &html[start..end];
        let data_uri = cache
            .entry(url.to_owned())
            .or_insert_with(|| temp_image_data_uri(url, temp, max_image))
            .clone();
        let Some(data_uri) = data_uri else {
            continue;
        };

        if let Some(remaining) = budget {
            if data_uri.len() > len {
                let delta = (data_uri.len() - len) as u64;
                if delta > remaining {
                    continue;
                }
                budget = Some(remaining - delta);
            } else {
                budget = Some(remaining + (len - data_uri.len()) as u64);
            }
        }
        out.push_str(&html[copied..start]);
        out.push_str(&data_uri);
        copied = end;
    }

    if copied == 0 {
        return None;
    }
    out.push_str(&html[copied..]);
    Some(out)
}

/// `file:` 地址指向 `temp` 下一张能认出格式的图片时，返回它的 data URI。
fn temp_image_data_uri(url: &str, temp: &Path, max_image: Option<u64>) -> Option<String> {
    use base64::Engine as _;

    if !url.get(..5)?.eq_ignore_ascii_case("file:") {
        return None;
    }
    let target = &url[5..];
    #[cfg(windows)]
    let target = target.trim_start_matches('/');
    #[cfg(not(windows))]
    let target = target.strip_prefix("//").unwrap_or(target);
    let decoded = percent_decode_utf8(target);
    let path = Path::new(&decoded);
    if !path.is_absolute() {
        return None;
    }
    let path = std::fs::canonicalize(path).ok()?;
    if !path.starts_with(temp) {
        return None;
    }
    let len = std::fs::metadata(&path).ok()?.len();
    if max_image.is_some_and(|max| len > max) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let mime = image_mime(&bytes)?;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    Some(format!("data:{mime};base64,{data}"))
}

/// 解码 `file:` URL 里的 `%XX` 转义；非法序列或非法 UTF-8 时保留原文。
fn percent_decode_utf8(input: &str) -> String {
    if !input.contains('%') {
        return input.to_owned();
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 按文件头识别可内嵌的常见位图格式，避免把任意文件塞进 HTML。
fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::Gif => Some("image/gif"),
        image::ImageFormat::WebP => Some("image/webp"),
        image::ImageFormat::Bmp => Some("image/bmp"),
        image::ImageFormat::Ico => Some("image/x-icon"),
        image::ImageFormat::Tiff => Some("image/tiff"),
        _ => None,
    }
}

/// 应用私有存储的根目录：沙盒容器、应用组容器、缓存和每用户临时目录。
/// iCloud 云盘（`Mobile Documents`）、`CloudStorage` 下的网盘同样在 `~/Library` 里，但那是用户自己的文件，不算。
#[cfg(target_os = "macos")]
fn app_cache_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/private/var/folders"),
        PathBuf::from("/var/folders"),
    ];
    if let Some(home) = dirs::home_dir() {
        let library = home.join("Library");
        roots.extend(["Containers", "Group Containers", "Caches"].map(|dir| library.join(dir)));
    }
    roots
}

/// 只有 macOS 用目录根判断；Windows 的规则见 [`is_windows_app_image`]。
#[cfg(not(target_os = "macos"))]
fn app_cache_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// 仅当 `available` 时读取，读取失败或空串都归并为 `None`，
/// 让「格式存在但内容为空」与「格式不存在」对下游表现一致。
fn read_optional(available: bool, read: impl FnOnce() -> Result<String>) -> Option<String> {
    if !available {
        return None;
    }
    read().ok().filter(|value| !value.is_empty())
}

/// 判断文本载荷中是否实际带有指定文本族表示。
fn text_contains_kind(text: &TextPayload, kind: CaptureKind) -> bool {
    let has_plain = !text.text.trim().is_empty();

    match kind {
        CaptureKind::Text => has_plain,
        CaptureKind::Html => {
            has_plain
                && text
                    .html
                    .as_ref()
                    .is_some_and(|html| !html.trim().is_empty())
        }
        CaptureKind::Rtf => {
            has_plain && text.rtf.as_ref().is_some_and(|rtf| !rtf.trim().is_empty())
        }
        CaptureKind::Files | CaptureKind::Image => false,
    }
}

/// HTML 只有标签、注释和空白（如 `<p> </p>` 及 Windows CF_HTML 外壳）时算作空。
/// `<img>` 等自带内容的标签不算空，避免把富文本图片误判为剪贴板已清空。
fn html_is_blank(html: &str) -> bool {
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        if !html_text_is_blank(&rest[..open]) {
            return false;
        }
        let Some(close) = rest[open..].find('>') else {
            return false;
        };
        let tag = &rest[open + 1..open + close];
        let name = tag
            .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "img" | "svg" | "canvas" | "video" | "audio" | "object" | "embed" | "iframe"
        ) {
            return false;
        }
        rest = &rest[open + close + 1..];
    }
    html_text_is_blank(rest)
}

fn html_text_is_blank(text: &str) -> bool {
    if text.chars().all(char::is_whitespace) {
        return true;
    }
    let mut normalized = text.to_owned();
    for entity in [
        "&nbsp;", "&#160;", "&#xA0;", "&#xa0;", "&ensp;", "&emsp;", "&thinsp;", "&#8201;",
        "&#8202;",
    ] {
        normalized = normalized.replace(entity, " ");
    }
    normalized.chars().all(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::backend::{MemoryClipboard, MemoryState};

    /// 用 image crate 生成一张纯色 PNG，取其真实头部字节验证解析。
    fn sample_png(w: u32, h: u32) -> Vec<u8> {
        use std::io::Cursor;
        let buf = image::RgbaImage::from_pixel(w, h, image::Rgba([1, 2, 3, 255]));
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(buf)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn png_dimensions_reads_real_png_header() {
        assert_eq!(png_dimensions(&sample_png(123, 45)), Some((123, 45)));
    }

    #[test]
    fn png_dimensions_rejects_non_png_and_truncated() {
        // 非 PNG 签名。
        assert_eq!(png_dimensions(b"not a png at all really"), None);
        // 截断到 24 字节以下。
        assert_eq!(png_dimensions(&sample_png(8, 8)[..20]), None);
        // 空。
        assert_eq!(png_dimensions(&[]), None);
    }

    #[test]
    fn rich_text_without_plain_is_not_captureable_text() {
        let text = TextPayload {
            text: String::new(),
            html: Some("<b>only html</b>".to_owned()),
            rtf: Some(r"{\rtf1 only rtf}".to_owned()),
        };

        assert!(!text_contains_kind(&text, CaptureKind::Html));
        assert!(!text_contains_kind(&text, CaptureKind::Rtf));
        assert!(!text_contains_kind(&text, CaptureKind::Text));
    }

    fn read(state: MemoryState, capture: &Capture) -> Option<ClipboardPayload> {
        ClipboardReader::with_backend(MemoryClipboard::with_state(state))
            .read_with_capture(capture)
            .unwrap()
    }

    #[test]
    fn reads_text_with_rich_representations() {
        let payload = read(
            MemoryState {
                text: Some("hello kwikpaste".to_owned()),
                html: Some("<b>hello</b> kwikpaste".to_owned()),
                rtf: Some(String::new()),
                ..MemoryState::default()
            },
            &Capture::default(),
        )
        .expect("clipboard should contain text");

        assert_eq!(
            payload,
            ClipboardPayload::Text(TextPayload {
                text: "hello kwikpaste".to_owned(),
                html: Some("<b>hello</b> kwikpaste".to_owned()),
                // 存在但为空的表示与不存在等同。
                rtf: None,
            })
        );
    }

    #[test]
    fn files_win_over_text_in_default_order_and_follow_custom_order() {
        let state = MemoryState {
            text: Some("C:/a.txt".to_owned()),
            files: Some(vec!["C:/a.txt".to_owned(), String::new()]),
            ..MemoryState::default()
        };

        assert_eq!(
            read(state.clone(), &Capture::default()),
            Some(ClipboardPayload::Files(vec!["C:/a.txt".to_owned()]))
        );

        let text_first = Capture {
            order: vec![CaptureKind::Text, CaptureKind::Files],
            ..Capture::default()
        };
        assert!(matches!(
            read(state, &text_first),
            Some(ClipboardPayload::Text(_))
        ));
    }

    #[test]
    fn app_cache_image_matches_images_under_the_roots_only() {
        let roots = [PathBuf::from("/Users/me/Library/Containers")];
        let cached = "/Users/me/Library/Containers/com.tencent.qq/Data/Pic/ed8b.png";

        assert!(is_app_cache_image(cached, &roots));
        assert!(!is_app_cache_image(
            "/Users/me/Library/Containers/com.tencent.qq/Data/a.docx",
            &roots
        ));
        assert!(!is_app_cache_image("/Users/me/Desktop/ed8b.png", &roots));
        assert!(!is_app_cache_image(
            "/Users/me/Library/ContainersBackup/ed8b.png",
            &roots
        ));
        assert!(!is_app_cache_image(cached, &[]));
    }

    // QQ 复制聊天图片：沙盒容器里的缓存文件 + 图片数据，按图片收录；关掉图片收录时退回文件。
    #[cfg(target_os = "macos")]
    #[test]
    fn app_cache_file_with_image_data_is_read_as_image() {
        let cached = dirs::home_dir()
            .unwrap()
            .join("Library/Containers/com.tencent.qq/Data/Pic/ed8b.png")
            .to_string_lossy()
            .into_owned();
        let png = sample_png(6, 4);
        let state = MemoryState {
            files: Some(vec![cached.clone()]),
            png: Some(png.clone()),
            ..MemoryState::default()
        };

        assert_eq!(
            read(state.clone(), &Capture::default()),
            Some(ClipboardPayload::Image(ImagePayload {
                bytes: png,
                width: 6,
                height: 4,
            }))
        );

        let no_images = Capture {
            image: false,
            ..Capture::default()
        };
        assert_eq!(
            read(state, &no_images),
            Some(ClipboardPayload::Files(vec![cached]))
        );
    }

    // 访达复制文件也会带一张图（文件图标），用户目录里的文件照常按文件收录。
    #[test]
    fn user_file_with_image_data_stays_files() {
        let photo = dirs::home_dir()
            .unwrap()
            .join("Desktop/photo.png")
            .to_string_lossy()
            .into_owned();
        let state = MemoryState {
            files: Some(vec![photo.clone()]),
            png: Some(sample_png(6, 4)),
            ..MemoryState::default()
        };

        assert_eq!(
            read(state, &Capture::default()),
            Some(ClipboardPayload::Files(vec![photo]))
        );
    }

    // 微信 4.x 的图片在它自己的数据目录里，剪贴板同时带着位图时按图片收录，与目录在哪个盘无关。
    #[cfg(target_os = "windows")]
    #[test]
    fn wechat_data_dir_file_with_image_data_is_read_as_image() {
        let cached = "D:/Data/xwechat_files/wxid_x/msg/attach/ab/Img/1.png".to_owned();
        let png = sample_png(6, 4);
        let state = MemoryState {
            files: Some(vec![cached]),
            png: Some(png.clone()),
            ..MemoryState::default()
        };

        assert_eq!(
            read(state, &Capture::default()),
            Some(ClipboardPayload::Image(ImagePayload {
                bytes: png,
                width: 6,
                height: 4,
            }))
        );
    }

    // QQ 的聊天图片在它的数据目录里：静态图算应用缓存图片，动图和目录外的文件照常按文件收录。
    #[cfg(target_os = "windows")]
    #[test]
    fn qq_data_dir_images_are_app_images() {
        let pic = r"D:\Tencent Files\10000\nt_qq\nt_data\Pic\2026-12\Ori";

        assert!(is_windows_app_image(&format!(r"{pic}\ab.png"), None));
        assert!(is_windows_app_image(&format!(r"{pic}\ab.jpg"), None));
        assert!(!is_windows_app_image(&format!(r"{pic}\ab.gif"), None));
        assert!(!is_windows_app_image(
            r"D:\Tencent Files\10000\FileRecv\ab.png",
            None
        ));
    }

    // Snow Shot「复制图片文件」只放一个指向临时目录的文件列表，没有位图。
    #[cfg(target_os = "windows")]
    #[test]
    fn temp_dir_image_file_without_image_data_is_read_as_image() {
        let dir = std::env::temp_dir().join(format!("kwikpaste-read-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("SnowShot_1.png");
        let png = sample_png(6, 4);
        std::fs::write(&file, &png).unwrap();
        let state = MemoryState {
            files: Some(vec![file.to_string_lossy().into_owned()]),
            temp_dir: Some(std::fs::canonicalize(&dir).unwrap()),
            ..MemoryState::default()
        };

        let payload = read(state, &Capture::default());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            payload,
            Some(ClipboardPayload::Image(ImagePayload {
                bytes: png,
                width: 6,
                height: 4,
            }))
        );
    }

    // 官方微信输入法收到手机图片只放一个指向 WeType\ClipboardTmp 的文件列表，文件很快会被它删掉。
    #[cfg(target_os = "windows")]
    #[test]
    fn wetype_clipboard_tmp_file_is_read_as_image() {
        let root =
            std::env::temp_dir().join(format!("kwikpaste-read-wetype-{}", std::process::id()));
        let dir = root.join("Tencent").join("WeType").join("ClipboardTmp");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("1795519120561_d.png");
        let png = sample_png(6, 4);
        std::fs::write(&file, &png).unwrap();
        let state = MemoryState {
            files: Some(vec![file.to_string_lossy().into_owned()]),
            ..MemoryState::default()
        };

        let payload = read(state, &Capture::default());
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            payload,
            Some(ClipboardPayload::Image(ImagePayload {
                bytes: png,
                width: 6,
                height: 4,
            }))
        );
    }

    #[test]
    fn unreadable_files_do_not_drop_the_rest_of_the_capture() {
        let png = sample_png(6, 4);
        let with_image = MemoryState {
            files_unreadable: true,
            png: Some(png.clone()),
            ..MemoryState::default()
        };
        assert_eq!(
            read(with_image, &Capture::default()),
            Some(ClipboardPayload::Image(ImagePayload {
                bytes: png,
                width: 6,
                height: 4,
            }))
        );

        let only_files = MemoryState {
            files_unreadable: true,
            ..MemoryState::default()
        };
        assert!(
            ClipboardReader::with_backend(MemoryClipboard::with_state(only_files))
                .read_with_capture(&Capture::default())
                .is_err()
        );
    }

    #[test]
    fn png_is_passed_through_without_reencoding() {
        let png = sample_png(7, 5);
        let payload = read(
            MemoryState {
                png: Some(png.clone()),
                ..MemoryState::default()
            },
            &Capture::default(),
        );

        assert_eq!(
            payload,
            Some(ClipboardPayload::Image(ImagePayload {
                bytes: png,
                width: 7,
                height: 5,
            }))
        );
    }

    #[test]
    fn is_cleared_distinguishes_blank_text_from_real_content() {
        let cleared = |state| {
            ClipboardReader::with_backend(MemoryClipboard::with_state(state))
                .is_cleared()
                .unwrap()
        };

        assert!(cleared(MemoryState::default()));
        assert!(cleared(MemoryState {
            text: Some("  \n\t".to_owned()),
            html: Some(" <p> </p> ".to_owned()),
            ..MemoryState::default()
        }));
        assert!(!cleared(MemoryState {
            text: Some("hello".to_owned()),
            ..MemoryState::default()
        }));
        assert!(!cleared(MemoryState {
            png: Some(sample_png(2, 2)),
            ..MemoryState::default()
        }));
        assert!(!cleared(MemoryState {
            files: Some(vec!["C:/a.txt".to_owned()]),
            ..MemoryState::default()
        }));
        assert!(cleared(MemoryState {
            html: Some(
                "<html>\r\n<body>\r\n<!--StartFragment--><p>&nbsp;</p><!--EndFragment-->\r\n</body>\r\n</html>"
                    .to_owned()
            ),
            ..MemoryState::default()
        }));
        assert!(!cleared(MemoryState {
            html: Some("<p><img src=\"file:///C:/a.png\"></p>".to_owned()),
            ..MemoryState::default()
        }));
        assert!(!cleared(MemoryState {
            html: Some("<p>hello</p>".to_owned()),
            ..MemoryState::default()
        }));
    }

    #[test]
    fn disabled_kinds_and_blank_text_are_not_read() {
        let state = MemoryState {
            text: Some("  ".to_owned()),
            png: Some(sample_png(2, 2)),
            ..MemoryState::default()
        };
        let no_images = Capture {
            image: false,
            ..Capture::default()
        };

        assert_eq!(read(state, &no_images), None);
        assert_eq!(read(MemoryState::default(), &Capture::default()), None);
    }

    // WPS 选区带字和图：HTML 里的图指向系统临时目录，收录时内嵌成 data URI；临时目录以外的文件不读。
    #[test]
    fn html_temp_images_are_embedded() {
        use base64::Engine as _;

        let root =
            std::env::temp_dir().join(format!("kwikpaste-read-html-{}", uuid::Uuid::new_v4()));
        let temp = root.join("temp");
        std::fs::create_dir_all(&temp).unwrap();
        let png = sample_png(6, 4);
        let inside = temp.join("wps1.png");
        let outside = root.join("other.png");
        std::fs::write(&inside, &png).unwrap();
        std::fs::write(&outside, &png).unwrap();
        let inside_url = format!("file://{}", inside.display());
        let outside_url = format!("file://{}", outside.display());
        let html = format!(r#"<p>caption<img src="{inside_url}"><img src='{outside_url}'></p>"#);
        let state = MemoryState {
            text: Some("caption".to_owned()),
            html: Some(html),
            temp_dir: Some(std::fs::canonicalize(&temp).unwrap()),
            ..MemoryState::default()
        };

        let payload = read(state, &Capture::default());
        std::fs::remove_dir_all(&root).unwrap();
        let Some(ClipboardPayload::Text(text)) = payload else {
            panic!("expected text, got {payload:?}");
        };
        let html = text.html.unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(&png);
        assert!(html.contains(&format!(r#"src="data:image/png;base64,{data}""#)));
        assert!(html.contains(&format!("src='{outside_url}'")));
    }

    #[test]
    fn html_temp_images_embed_percent_encoded_paths() {
        use base64::Engine as _;

        let root =
            std::env::temp_dir().join(format!("kwikpaste-read-pct-{}", uuid::Uuid::new_v4()));
        let temp = root.join("temp dir");
        std::fs::create_dir_all(&temp).unwrap();
        let png = sample_png(5, 3);
        let inside = temp.join("wps 1.png");
        std::fs::write(&inside, &png).unwrap();
        let url = format!("file://{}", inside.display()).replace(' ', "%20");
        let html = format!(r#"<p>caption<img src="{url}"></p>"#);
        let embedded = embed_temp_images(&html, &std::fs::canonicalize(&temp).unwrap(), None, None);
        std::fs::remove_dir_all(&root).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(&png);
        assert_eq!(
            embedded.unwrap(),
            format!(r#"<p>caption<img src="data:image/png;base64,{data}"></p>"#)
        );
    }

    #[test]
    fn embed_temp_images_respects_text_and_image_budgets() {
        use base64::Engine as _;

        let root =
            std::env::temp_dir().join(format!("kwikpaste-read-budget-{}", uuid::Uuid::new_v4()));
        let temp = root.join("temp");
        std::fs::create_dir_all(&temp).unwrap();
        let small = sample_png(2, 2);
        let big = sample_png(40, 40);
        let small_path = temp.join("small.png");
        let big_path = temp.join("big.png");
        std::fs::write(&small_path, &small).unwrap();
        std::fs::write(&big_path, &big).unwrap();
        let small_url = format!("file://{}", small_path.display());
        let big_url = format!("file://{}", big_path.display());
        let html = format!(r#"<p>text<img src="{small_url}"><img src="{big_url}"></p>"#);
        let small_data = base64::engine::general_purpose::STANDARD.encode(&small);
        let small_delta = format!("data:image/png;base64,{small_data}").len() - small_url.len();
        let canonical = std::fs::canonicalize(&temp).unwrap();

        let within_text = embed_temp_images(
            &html,
            &canonical,
            Some((html.len() + small_delta) as u64),
            None,
        );
        let within_image = embed_temp_images(&html, &canonical, None, Some(small.len() as u64));
        std::fs::remove_dir_all(&root).unwrap();

        for result in [within_text.unwrap(), within_image.unwrap()] {
            assert!(result.contains(&format!(r#"src="data:image/png;base64,{small_data}""#)));
            assert!(result.contains(&format!(r#"src="{big_url}""#)));
        }
    }

    // WPS 文字按文字范围只复制嵌入图：没有位图、纯文本为空，原图只在 RTF 的 \shppict 里
    // （\nonshppict 里是 WMF 备份）。选区带字时照常按文本收录。
    #[test]
    fn picture_only_rtf_is_read_as_image() {
        let png = sample_png(6, 4);
        let hex: String = png.iter().map(|byte| format!("{byte:02x}")).collect();
        let rtf = [
            r"{\rtf1 {\*\shppict{\pict{\*\picprop{\sp{\sn wzName}{\sv \'cd\'bc}}}\picw360\pich240 \pngblip {\*\blipuid 7637}",
            &hex,
            r"}}{\nonshppict{\pict\picw360 \wmetafile8 {\*\blipuid 7637}0100}}\par}",
        ]
        .concat();
        let state = MemoryState {
            text: Some(String::new()),
            html: Some(r#"<img src="file:///C:\Temp\ksohtml1\wps1.jpg">"#.to_owned()),
            rtf: Some(rtf.clone()),
            ..MemoryState::default()
        };

        assert_eq!(
            read(state.clone(), &Capture::default()),
            Some(ClipboardPayload::Image(ImagePayload {
                bytes: png,
                width: 6,
                height: 4,
            }))
        );
        assert!(
            rtf_picture_only(
                &TextPayload {
                    text: String::new(),
                    html: None,
                    rtf: Some(rtf),
                },
                Some(1),
            )
            .is_none()
        );

        let with_text = MemoryState {
            text: Some("caption".to_owned()),
            ..state
        };
        assert!(matches!(
            read(with_text, &Capture::default()),
            Some(ClipboardPayload::Text(_))
        ));
    }
}
