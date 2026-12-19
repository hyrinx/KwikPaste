//! 网站图标（favicon）缓存：按页面主机名取图标、解码统一成 PNG 落盘。
//!
//! 目录：`<resources>/favicons/<hash>.png`，`hash` 为小写 host（含显式端口）的 blake3。
//! 首次展示链接卡片时在后台联网抓取，成功后写入缓存；同一主机只保留一份。
//! 取图顺序：`/favicon.ico` → 首页 HTML 里声明的 `<link rel="icon">` → `/apple-touch-icon.png`
//! → `/favicon.png`。都不可用时返回 `None`，同一会话内不再重试。

use std::collections::HashSet;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use anyhow::Context as _;
use regex::Regex;
use url::Url;

use crate::error::Result;
use crate::paths::CorePaths;

/// favicon 目录名，挂在 [`CorePaths::resources_dir`] 下。
const FAVICONS_DIR: &str = "favicons";
/// 落盘图标的像素上限（最长边）：卡片按 16 px 显示，64 px 覆盖 4x 屏。
const ICON_PIXELS: u32 = 64;
/// 单张图标响应体上限。
const MAX_ICON_BYTES: u64 = 512 * 1024;
/// 解码前允许的图标原始宽高上限，避免异常大图占用内存。
const MAX_ICON_DIMENSION: u32 = 1024;
/// 首页 HTML 最多读取的字节数，只用于找 `<link rel="icon">`。
const MAX_HTML_BYTES: usize = 256 * 1024;
/// 建连超时与单次请求超时。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// 一次完整取图的超时：多个候选地址不会无限拖下去。
const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
/// 部分站点会拒绝浏览器的默认 UA 或空 UA，这里用常见的兼容写法。
const USER_AGENT: &str = "Mozilla/5.0 (compatible; KwikPaste/2)";

/// 链接地址对应的网站图标缓存键：小写 host，带非默认端口时为 `host:port`。
/// 非 http/https 地址返回 `None`。
pub fn favicon_key(raw: &str) -> Option<String> {
    let url = parse_http_url(raw)?;
    let host = url.host_str()?.to_ascii_lowercase();
    // `www.` 与裸域名共用同一份图标缓存。
    let host = match host.strip_prefix("www.") {
        Some(rest) if rest.contains('.') => rest.to_owned(),
        _ => host,
    };
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

/// 邮箱地址对应的图标站点地址：常见邮箱指向其网页版入口（图标带品牌标识），其它用域名本身。
/// 不是邮箱或域名不合法时返回 `None`。
pub fn email_icon_url(raw_email: &str) -> Option<String> {
    let (_, domain) = raw_email.trim().rsplit_once('@')?;
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if domain.is_empty() || domain.len() > 253 || !domain.contains('.') {
        return None;
    }
    if !domain
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        || domain.starts_with('.')
        || domain.starts_with('-')
        || domain.ends_with('-')
        || domain.contains("..")
    {
        return None;
    }

    let host = match domain.as_str() {
        "qq.com" | "foxmail.com" | "vip.qq.com" | "vip.foxmail.com" => "mail.qq.com",
        "163.com" | "vip.163.com" | "yeah.net" | "188.com" => "mail.163.com",
        "126.com" | "vip.126.com" => "mail.126.com",
        "gmail.com" | "googlemail.com" => "mail.google.com",
        "outlook.com" | "hotmail.com" | "live.com" | "msn.com" => "outlook.com",
        "yahoo.com" | "ymail.com" | "rocketmail.com" => "mail.yahoo.com",
        "icloud.com" | "me.com" | "mac.com" => "www.icloud.com",
        "aliyun.com" | "aliyun.cn" => "mail.aliyun.com",
        "sina.com" | "sina.cn" | "vip.sina.com" => "mail.sina.com.cn",
        "sohu.com" => "mail.sohu.com",
        "139.com" => "mail.139.com",
        "189.cn" => "mail.189.cn",
        "21cn.com" => "mail.21cn.com",
        "tom.com" => "mail.tom.com",
        "protonmail.com" | "proton.me" | "pm.me" => "mail.proton.me",
        "zoho.com" | "zoho.com.cn" => "mail.zoho.com",
        "fastmail.com" | "fastmail.fm" => "app.fastmail.com",
        "yandex.com" | "yandex.ru" => "mail.yandex.com",
        "aol.com" => "mail.aol.com",
        "hey.com" => "app.hey.com",
        "tutanota.com" | "tutanota.de" | "tuta.com" | "tuta.io" => "mail.tutanota.com",
        other => other,
    };
    Some(format!("https://{host}/"))
}

fn parse_http_url(raw: &str) -> Option<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let candidate;
    let input = if trimmed
        .get(..4)
        .is_some_and(|head| head.eq_ignore_ascii_case("www."))
    {
        candidate = format!("https://{trimmed}");
        candidate.as_str()
    } else {
        trimmed
    };
    let url = Url::parse(input).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    Some(url)
}

/// 网站图标缓存与抓取器，由 [`crate::Core`] 持有。
pub struct FaviconService {
    root: Arc<RwLock<PathBuf>>,
    http: reqwest::Client,
    failed: Mutex<HashSet<String>>,
}

impl FaviconService {
    pub fn new(paths: &CorePaths) -> Result<Self> {
        let root = paths
            .resources_dir()
            .context("failed to resolve resources dir for favicons")?
            .join(FAVICONS_DIR);
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent(USER_AGENT)
            .build()
            .context("failed to build favicon HTTP client")?;
        Ok(Self {
            root: Arc::new(RwLock::new(root)),
            http,
            failed: Mutex::new(HashSet::new()),
        })
    }

    #[cfg(test)]
    fn for_test(root: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent(USER_AGENT)
            .build()
            .expect("test favicon client");
        Self {
            root: Arc::new(RwLock::new(root)),
            http,
            failed: Mutex::new(HashSet::new()),
        }
    }

    /// 重新绑定到当前真实数据根；数据目录热迁移后由存储命令调用。
    pub fn rebase(&self, paths: &CorePaths) -> Result<()> {
        let next = paths
            .resources_dir()
            .context("failed to resolve resources dir for favicons")?
            .join(FAVICONS_DIR);
        *self
            .root
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
        self.failed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
        Ok(())
    }

    /// 确保这个地址对应主机的图标已缓存：命中直接返回路径，没有就联网取图并落盘。
    /// 取不到（网络失败、不是 http/https、站点无图标等）返回 `Ok(None)`。
    pub async fn ensure(&self, raw_url: &str) -> Result<Option<PathBuf>> {
        let Some(page) = parse_http_url(raw_url) else {
            return Ok(None);
        };
        let Some(key) = favicon_key(raw_url) else {
            return Ok(None);
        };
        let path = self.path_for(&key);
        if path.exists() {
            return Ok(Some(path));
        }
        if self.is_failed(&key) {
            return Ok(None);
        }

        let fetched = tokio::time::timeout(FETCH_TIMEOUT, self.fetch(&page))
            .await
            .ok()
            .flatten();
        let Some(png) = fetched else {
            self.mark_failed(key);
            return Ok(None);
        };
        match self.write_icon(&key, &png) {
            Ok(path) => Ok(Some(path)),
            Err(err) => {
                log::warn!("failed to store favicon for {key}: {err:#}");
                Ok(None)
            }
        }
    }

    fn path_for(&self, key: &str) -> PathBuf {
        let digest = blake3::hash(key.as_bytes()).to_hex().to_string();
        self.root().join(format!("{digest}.png"))
    }

    fn root(&self) -> PathBuf {
        self.root
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn is_failed(&self, key: &str) -> bool {
        self.failed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(key)
    }

    fn mark_failed(&self, key: String) {
        self.failed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(key);
    }

    fn write_icon(&self, key: &str, png: &[u8]) -> Result<PathBuf> {
        let path = self.path_for(key);
        if path.exists() {
            return Ok(path);
        }
        let root = self.root();
        std::fs::create_dir_all(&root)
            .with_context(|| format!("failed to create favicon dir {root:?}"))?;
        let temp = root.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
        std::fs::write(&temp, png).with_context(|| format!("failed to write favicon {temp:?}"))?;
        if let Err(err) = std::fs::rename(&temp, &path) {
            let _ = std::fs::remove_file(&temp);
            // 并发抓同一主机时可能已经被另一路写好。
            if !path.exists() {
                let err =
                    anyhow::Error::new(err).context(format!("failed to move favicon to {path:?}"));
                return Err(err.into());
            }
        }
        Ok(path)
    }

    async fn fetch(&self, page: &Url) -> Option<Vec<u8>> {
        let origin = page.origin().ascii_serialization();
        if origin == "null" {
            return None;
        }

        if let Some(png) = self.fetch_image(&format!("{origin}/favicon.ico")).await {
            return Some(png);
        }

        if let Ok(base) = Url::parse(&format!("{origin}/")) {
            if let Some(html) = self.fetch_text(base.as_str()).await {
                for href in icon_links(&html) {
                    let Ok(icon_url) = base.join(&href) else {
                        continue;
                    };
                    if !matches!(icon_url.scheme(), "http" | "https") {
                        continue;
                    }
                    if let Some(png) = self.fetch_image(icon_url.as_str()).await {
                        return Some(png);
                    }
                }
            }
        }

        for path in ["/apple-touch-icon.png", "/favicon.png"] {
            if let Some(png) = self.fetch_image(&format!("{origin}{path}")).await {
                return Some(png);
            }
        }
        None
    }

    async fn fetch_image(&self, url: &str) -> Option<Vec<u8>> {
        let response = self
            .http
            .get(url)
            .header(reqwest::header::ACCEPT, "image/*,*/*;q=0.8")
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_ICON_BYTES)
        {
            return None;
        }
        let bytes = read_limited(response, MAX_ICON_BYTES as usize).await.ok()?;
        normalize_icon(&bytes)
    }

    async fn fetch_text(&self, url: &str) -> Option<String> {
        let response = self
            .http
            .get(url)
            .header(
                reqwest::header::ACCEPT,
                "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8",
            )
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_HTML_BYTES as u64)
        {
            return None;
        }
        let bytes = read_limited(response, MAX_HTML_BYTES).await.ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
}

async fn read_limited(mut response: reqwest::Response, max: usize) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if out.len().saturating_add(chunk.len()) > max {
            anyhow::bail!("response exceeds {max} bytes");
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// 从 HTML 里找出声明的图标地址（保持文档顺序，支持 rel=icon / shortcut icon / apple-touch-icon）。
fn icon_links(html: &str) -> Vec<String> {
    use std::sync::LazyLock;

    static LINK_TAG_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?is)<link\b[^>]*>").expect("invalid link tag regex"));
    static ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?is)([a-z_:][-a-z0-9_:.]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))"#)
            .expect("invalid attribute regex")
    });

    let mut links = Vec::new();
    for tag in LINK_TAG_RE.find_iter(html) {
        let mut rel = String::new();
        let mut href = None;
        for attr in ATTR_RE.captures_iter(tag.as_str()) {
            let name = attr[1].to_ascii_lowercase();
            let value = attr
                .get(2)
                .or_else(|| attr.get(3))
                .or_else(|| attr.get(4))
                .map(|matched| matched.as_str())
                .unwrap_or_default();
            match name.as_str() {
                "rel" => rel = value.to_ascii_lowercase(),
                "href" if href.is_none() => href = Some(decode_html_entities(value)),
                _ => {}
            }
        }
        let rel: Vec<&str> = rel.split_whitespace().collect();
        let is_icon = rel.contains(&"icon")
            || rel.contains(&"apple-touch-icon")
            || rel.contains(&"apple-touch-icon-precomposed");
        if !is_icon {
            continue;
        }
        let Some(href) = href else {
            continue;
        };
        let href = href.trim();
        if href.is_empty() || href.len() > 2048 {
            continue;
        }
        if href
            .get(..5)
            .is_some_and(|head| head.eq_ignore_ascii_case("data:"))
        {
            continue;
        }
        links.push(href.to_owned());
    }
    links
}

fn decode_html_entities(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

/// 把抓到的图标字节解码并统一成不超过 [`ICON_PIXELS`] 的 PNG；解不了返回 `None`。
fn normalize_icon(bytes: &[u8]) -> Option<Vec<u8>> {
    let reader = crate::imaging::from_bytes(bytes).ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    if width == 0 || height == 0 || width > MAX_ICON_DIMENSION || height > MAX_ICON_DIMENSION {
        return None;
    }

    let image = crate::imaging::from_bytes(bytes).ok()?.decode().ok()?;
    let image = if image.width() > ICON_PIXELS || image.height() > ICON_PIXELS {
        image.thumbnail(ICON_PIXELS, ICON_PIXELS)
    } else {
        image
    };
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favicon_key_normalizes_hosts_and_ports() {
        assert_eq!(
            favicon_key("https://Example.COM:443/path?x=1").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            favicon_key("  www.example.com/a  ").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            favicon_key("http://localhost:8080/x").as_deref(),
            Some("localhost:8080")
        );
        assert_eq!(favicon_key("ftp://example.com/file"), None);
        assert_eq!(favicon_key("not a url"), None);
        assert_eq!(favicon_key(""), None);
    }

    #[test]
    fn email_icon_url_maps_providers_and_falls_back_to_domain() {
        assert_eq!(
            email_icon_url("someone@qq.com").as_deref(),
            Some("https://mail.qq.com/")
        );
        assert_eq!(
            email_icon_url("a.b+tag@163.COM").as_deref(),
            Some("https://mail.163.com/")
        );
        assert_eq!(
            email_icon_url("x@126.com").as_deref(),
            Some("https://mail.126.com/")
        );
        assert_eq!(
            email_icon_url("x@Gmail.com").as_deref(),
            Some("https://mail.google.com/")
        );
        assert_eq!(
            email_icon_url("x@company.example").as_deref(),
            Some("https://company.example/")
        );
        assert_eq!(email_icon_url("not-an-email"), None);
        assert_eq!(email_icon_url("a@localhost"), None);
        assert_eq!(email_icon_url("a@bad domain.com"), None);
        assert_eq!(email_icon_url("a@-bad.com"), None);
    }

    #[test]
    fn icon_links_find_declared_icons_in_order() {
        let html = r#"
            <html><head>
              <link rel="stylesheet" href="/a.css">
              <link href="/assets/icon.png?v=1&amp;x=2" rel="icon" type="image/png">
              <link rel='apple-touch-icon' href='/touch.png'>
              <link rel="mask-icon" href="/mask.svg">
              <link rel="icon" href="data:image/png;base64,AAAA">
              <link rel="shortcut icon" href="/favicon2.ico">
            </head></html>
        "#;
        assert_eq!(
            icon_links(html),
            vec![
                "/assets/icon.png?v=1&x=2".to_string(),
                "/touch.png".to_string(),
                "/favicon2.ico".to_string(),
            ]
        );
    }

    #[test]
    fn normalize_icon_scales_to_at_most_64_px() {
        let source = image::RgbaImage::from_pixel(128, 64, image::Rgba([200, 40, 20, 255]));
        let mut bytes = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(source)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();

        let png = normalize_icon(bytes.get_ref()).expect("valid png");
        let icon = image::load_from_memory(&png).expect("normalized png decodes");
        assert_eq!((icon.width(), icon.height()), (64, 32));
        assert_eq!(normalize_icon(b"not an image"), None);
    }

    #[test]
    fn cached_icon_is_written_once_and_reused() {
        let dir = std::env::temp_dir().join(format!("kwikpaste-favicon-{}", uuid::Uuid::new_v4()));
        let service = FaviconService::for_test(dir.clone());
        let source_bytes = {
            let source = image::RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 255]));
            let mut bytes = Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(source)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            bytes.into_inner()
        };
        let png = normalize_icon(&source_bytes).unwrap();

        let path = service.write_icon("example.com", &png).unwrap();
        assert!(path.exists());
        assert_eq!(std::fs::read(&path).unwrap(), png);
        assert_eq!(service.write_icon("example.com", &png).unwrap(), path);
        assert_ne!(service.write_icon("example.org", &png).unwrap(), path);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
