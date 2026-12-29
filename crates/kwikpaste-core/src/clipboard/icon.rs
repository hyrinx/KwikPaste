//! 跨平台从「任意文件路径」抽取图标，落地为 PNG 字节。
//! macOS 走 NSWorkspace.iconForFile；Windows 的 Shell 路径由 `file_icon_provider` 封装，
//! 配置宿主 helper 后在独立子进程中执行。

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[cfg(target_os = "windows")]
mod helper;
#[cfg(target_os = "windows")]
pub use helper::{run_helper, set_helper_exe};

use image::{ColorType, ImageEncoder, ImageFormat, codecs::png::PngEncoder};

/// 文件类型图标 PNG 的默认像素尺寸：列表卡片 20px、预览窗 24px，2x 屏下 48px 封顶，64px 留余量。
/// 来源应用图标另走 `app_icon_ico`，需要完整的 256px 源图派生多尺寸帧，不在此列。
const DEFAULT_ICON_PIXEL_SIZE: u32 = 64;

/// 目录的 icon 缓存 key。`<>` 是 macOS/Windows 文件名非法字符，不会与真实路径撞 key。
pub const DIR_CACHE_KEY: &str = "<dir>";

/// 生成文件 icon 的缓存 key，用于 `file_type_icons` 表查询。
///
/// 规则：
/// - 目录：[`DIR_CACHE_KEY`]
/// - `.app` / `.exe`：完整路径（每个 bundle 单独缓存）
/// - 有扩展名：`.pdf`、`.txt`（小写、带点）
/// - 无扩展名：文件名本身（`Makefile`、`README` 等由 OS 决定是否有专属 icon）
pub fn get_icon_cache_key(path: &Path) -> String {
    get_icon_cache_key_with_is_dir(path, path.is_dir())
}

/// 已知路径是否为目录时的缓存 key；省掉一次额外的 `is_dir` 文件系统查询（目录查询会阻塞）。
pub fn get_icon_cache_key_with_is_dir(path: &Path, is_dir: bool) -> String {
    if is_dir {
        return DIR_CACHE_KEY.to_string();
    }

    let extname = path.extension().and_then(|s| s.to_str()).unwrap_or("");

    // .app / .exe 用完整路径
    if (cfg!(target_os = "macos") && extname == "app")
        || (cfg!(target_os = "windows") && extname == "exe")
    {
        return path.to_string_lossy().to_string();
    }

    // 无扩展名：用文件名本身（OS 会按需给 Makefile 等返回专属 icon，其余返回通用文件 icon）
    if extname.is_empty() {
        return path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
    }

    // 普通扩展名：小写、带点
    format!(".{}", extname.to_lowercase())
}

/// 抽取指定路径的图标 PNG 字节。`size` 为 `None` 时用内置默认值。
/// 失败一律返回 `None`，由调用方决定回退。
///
/// Windows 的 exe 先直接读图标资源：经 Shell 取图标会把 Shell 命名空间和它的图标缓存
/// 留在进程里（实测常驻约 4.5 MB），直接读只多约 0.4 MB。读不到（没有图标资源等）再走
/// helper；未配置 helper 的 core 使用者仍在当前进程内走 Shell。
pub fn icon_png(path: &Path, size: Option<u32>) -> Option<Vec<u8>> {
    let size = size.unwrap_or(DEFAULT_ICON_PIXEL_SIZE);
    #[cfg(target_os = "windows")]
    let direct = exe_icon::extract(path, size);
    #[cfg(not(target_os = "windows"))]
    let direct = None;
    let icon = match direct {
        Some(icon) => icon,
        None => {
            #[cfg(target_os = "windows")]
            if helper::HELPER_EXE.get().is_some() {
                return helper::helper_icon_png(path, size);
            }
            shell_icon(path, size)?
        }
    };
    encode_icon(icon, path, size)
}

fn shell_icon(path: &Path, size: u32) -> Option<file_icon_provider::Icon> {
    match file_icon_provider::get_file_icon(path, size as u16) {
        Ok(icon) => Some(icon),
        Err(err) => {
            log::warn!(
                "icon_png: get_file_icon failed for {}: {err:?}",
                path.display()
            );
            None
        }
    }
}

fn encode_icon(icon: file_icon_provider::Icon, path: &Path, size: u32) -> Option<Vec<u8>> {
    // write_image 在缓冲长度与宽高对不上时会 panic；系统给的图标按理不会，这里先核对。
    let expected = u64::from(icon.width) * u64::from(icon.height) * 4;
    if icon.pixels.len() as u64 != expected {
        log::warn!(
            "icon_png: {}x{} icon has {} bytes for {}",
            icon.width,
            icon.height,
            icon.pixels.len(),
            path.display()
        );
        return None;
    }
    let mut out = Vec::with_capacity(
        (u64::from(size) * u64::from(size) * 4 / 2).min(16 * 1024 * 1024) as usize,
    );
    let encoder = PngEncoder::new(&mut out);
    if let Err(err) = encoder.write_image(
        &icon.pixels,
        icon.width,
        icon.height,
        ColorType::Rgba8.into(),
    ) {
        log::warn!("icon_png: encode PNG failed for {}: {err}", path.display());
        return None;
    }
    Some(out)
}

/// 应用图标 ICO 里预生成的小尺寸帧（像素）。覆盖 1x/1.25x/1.5x/2x 下卡片 14/16px 与
/// 偏好页 20/28px 的显示尺寸；更大的物理尺寸用 256px 帧缩放到目标。
pub const ICO_FRAME_SIZES: &[u32] = &[16, 20, 24, 32, 40, 48, 64];

/// 单个 ICO 帧的读取上限，防损坏文件。
const ICO_FRAME_MAX_BYTES: usize = 4 * 1024 * 1024;
/// ICO 目录项上限。
const ICO_MAX_FRAMES: usize = 64;

/// 从 256px PNG 派生多尺寸 ICO：小尺寸帧为 PNG 压缩，另附原始 PNG 作为 256px 帧。
/// 渲染端按物理像素挑帧直接解码，避免每次缩放 256px 大图；派生失败时返回 `None`。
pub fn app_icon_ico(png: &[u8]) -> Option<Vec<u8>> {
    let source = crate::imaging::from_bytes(png).ok()?.decode().ok()?;
    let (width, height) = (source.width(), source.height());
    if width == 0 || width != height || width > 256 {
        return None;
    }
    let rgba = source.to_rgba8();
    let mut frames = Vec::with_capacity(ICO_FRAME_SIZES.len() + 1);
    for &size in ICO_FRAME_SIZES {
        let resized =
            image::imageops::resize(&rgba, size, size, image::imageops::FilterType::Triangle);
        let mut bytes = Vec::new();
        resized
            .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
            .ok()?;
        frames.push((size, size, bytes));
    }
    frames.push((width, height, png.to_vec()));
    Some(encode_ico(&frames))
}

fn encode_ico(frames: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * frames.len();
    for (width, height, payload) in frames {
        out.push(if *width >= 256 { 0 } else { *width as u8 });
        out.push(if *height >= 256 { 0 } else { *height as u8 });
        out.push(0);
        out.push(0);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += payload.len();
    }
    for (_, _, payload) in frames {
        out.extend_from_slice(payload);
    }
    out
}

/// 同步读取 ICO 中适合 `target` 物理像素的帧，解成顶行优先的 BGRA。
/// 选不小于目标的最小帧；都比目标小时退回 256px 帧并缩到目标（不超过 256）。
pub fn ico_frame_bgra(path: &Path, target: u32) -> anyhow::Result<(u32, u32, Vec<u8>)> {
    use anyhow::{Context as _, ensure};

    let mut file = File::open(path).with_context(|| format!("open ico {}", path.display()))?;
    let mut header = [0u8; 6];
    file.read_exact(&mut header).context("read ico header")?;
    ensure!(
        u16::from_le_bytes([header[0], header[1]]) == 0
            && u16::from_le_bytes([header[2], header[3]]) == 1,
        "not an ico file"
    );
    let count = u16::from_le_bytes([header[4], header[5]]) as usize;
    ensure!(
        count > 0 && count <= ICO_MAX_FRAMES,
        "bad ico frame count {count}"
    );

    let mut directory = vec![0u8; count * 16];
    file.read_exact(&mut directory)
        .context("read ico directory")?;
    let mut entries = Vec::with_capacity(count);
    for entry in directory.chunks_exact(16) {
        let width = if entry[0] == 0 {
            256
        } else {
            u32::from(entry[0])
        };
        let height = if entry[1] == 0 {
            256
        } else {
            u32::from(entry[1])
        };
        ensure!(
            width > 0 && width == height,
            "bad ico frame {width}x{height}"
        );
        let len = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as u64;
        ensure!(
            len > 0 && len <= ICO_FRAME_MAX_BYTES,
            "bad ico frame length {len}"
        );
        entries.push((width, offset, len));
    }
    let chosen = entries
        .iter()
        .filter(|(size, _, _)| *size >= target)
        .min_by_key(|(size, _, _)| *size)
        .or_else(|| entries.iter().max_by_key(|(size, _, _)| *size))
        .ok_or_else(|| anyhow::anyhow!("ico has no frames"))?;

    let mut payload = vec![0u8; chosen.2];
    file.seek(SeekFrom::Start(chosen.1))?;
    file.read_exact(&mut payload).context("read ico frame")?;

    let image = crate::imaging::from_bytes(&payload)
        .context("decode ico frame")?
        .decode()
        .context("decode ico frame")?
        .to_rgba8();
    ensure!(
        image.width() == chosen.0 && image.height() == chosen.0,
        "ico frame size mismatch: {}x{} vs {}",
        image.width(),
        image.height(),
        chosen.0
    );
    let image = if chosen.0 > 64 {
        let side = target.clamp(1, 256);
        image::imageops::resize(&image, side, side, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let (width, height) = image.dimensions();
    let mut pixels = image.into_raw();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Ok((width, height, pixels))
}

/// 直接从 exe 的图标资源取 RGBA（第 0 个图标组，系统按请求尺寸挑帧或缩放），不经 Shell。
#[cfg(target_os = "windows")]
mod exe_icon {
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::Path;

    use file_icon_provider::Icon;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDIBits, GetObjectW, HBITMAP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW,
    };

    pub(super) fn extract(path: &Path, size: u32) -> Option<Icon> {
        let is_exe = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
        if !is_exe {
            return None;
        }
        let side = i32::try_from(size).ok()?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut icon: HICON = std::ptr::null_mut();
        let mut id = 0u32;
        let count =
            unsafe { PrivateExtractIconsW(wide.as_ptr(), 0, side, side, &mut icon, &mut id, 1, 0) };
        // 出错时返回 0xFFFFFFFF；文件里没有图标时返回 0。
        if count != 1 || icon.is_null() {
            return None;
        }
        let _icon = Guard(icon, |icon| unsafe {
            DestroyIcon(icon);
        });

        let mut info: ICONINFO = unsafe { std::mem::zeroed() };
        if unsafe { GetIconInfo(icon, &mut info) } == 0 {
            return None;
        }
        let _mask = Guard(info.hbmMask, delete_bitmap);
        let _color = Guard(info.hbmColor, delete_bitmap);
        // 单色图标没有彩色位图，交给 Shell。
        if info.hbmColor.is_null() {
            return None;
        }

        let (width, height, mut pixels) = bgra(info.hbmColor)?;
        // 老式图标没有 alpha 通道，透明区域在掩码里（掩码白色 = 透明）。
        if pixels.chunks_exact(4).all(|pixel| pixel[3] == 0) {
            let (mask_width, mask_height, mask) = bgra(info.hbmMask)?;
            if (mask_width, mask_height) != (width, height) {
                return None;
            }
            for (pixel, mask) in pixels.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                pixel[3] = if mask[0] == 0 { 255 } else { 0 };
            }
        }
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }

        Some(Icon {
            width,
            height,
            pixels,
        })
    }

    /// 位图按 32 位自上而下读出 BGRA。
    fn bgra(bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
        let mut header: BITMAP = unsafe { std::mem::zeroed() };
        let read =
            unsafe { GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut header).cast()) };
        if read == 0 || header.bmWidth <= 0 || header.bmHeight <= 0 {
            return None;
        }
        let (width, height) = (header.bmWidth as u32, header.bmHeight as u32);
        let mut pixels = vec![0u8; width as usize * height as usize * 4];

        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = header.bmWidth;
        info.bmiHeader.biHeight = -header.bmHeight;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;

        let dc = unsafe { CreateCompatibleDC(std::ptr::null_mut()) };
        if dc.is_null() {
            return None;
        }
        let lines = unsafe {
            GetDIBits(
                dc,
                bitmap,
                0,
                height,
                pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        unsafe { DeleteDC(dc) };

        (lines == height as i32).then_some((width, height, pixels))
    }

    fn delete_bitmap(bitmap: HBITMAP) {
        if !bitmap.is_null() {
            unsafe { DeleteObject(bitmap) };
        }
    }

    /// 离开作用域时释放 GDI / 图标句柄。
    struct Guard<T: Copy>(T, fn(T));

    impl<T: Copy> Drop for Guard<T> {
        fn drop(&mut self) {
            (self.1)(self.0);
        }
    }
}

#[cfg(test)]
mod ico_tests {
    use super::*;

    fn solid_png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([200, 50, 10, 255]));
        let mut png = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn app_icon_ico_round_trips_frames_by_target_size() {
        let png = solid_png(256, 256);
        let ico = app_icon_ico(&png).expect("build ico");
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("icon.ico");
        std::fs::write(&path, &ico).unwrap();

        let (width, height, pixels) = ico_frame_bgra(&path, 24).unwrap();
        assert_eq!((width, height), (24, 24));
        assert_eq!(&pixels[..4], &[10, 50, 200, 255], "straight BGRA");

        let (width, height, _) = ico_frame_bgra(&path, 80).unwrap();
        assert_eq!((width, height), (80, 80));
    }

    #[test]
    fn app_icon_ico_rejects_invalid_png() {
        assert!(app_icon_ico(b"not a png").is_none());
    }
}

#[cfg(all(test, target_os = "windows"))]
mod windows_tests {
    use super::*;

    fn decoded_size(png: &[u8]) -> (u32, u32) {
        let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .expect("icon_png returns a valid PNG");
        (image.width(), image.height())
    }

    #[test]
    fn icon_png_extracts_exe_folder_and_extension_icons() {
        let system = std::env::var_os("SystemRoot").expect("SystemRoot is set");
        let notepad = Path::new(&system).join("System32").join("notepad.exe");
        let temp = tempfile::tempdir().unwrap();
        let mut paths = vec![notepad, temp.path().to_path_buf()];
        for extension in [
            "txt",
            "pdf",
            "docx",
            "xlsx",
            "png",
            "zip",
            "mp3",
            "kwikpaste-unknown",
        ] {
            let path = temp.path().join(format!("sample.{extension}"));
            std::fs::write(&path, b"sample").unwrap();
            paths.push(path);
        }

        let icons: Vec<Vec<u8>> = paths
            .iter()
            .map(|path| {
                icon_png(path, None).unwrap_or_else(|| panic!("no icon for {}", path.display()))
            })
            .collect();

        for (path, png) in paths.iter().zip(&icons) {
            assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "{}", path.display());
            let (width, height) = decoded_size(png);
            assert!(
                width >= 16 && height >= 16,
                "{}: {width}x{height}",
                path.display()
            );
        }
        // exe 有自己的图标，与 .txt 的关联图标不同。
        assert_ne!(icons[0], icons[2]);
    }

    #[test]
    fn exe_icons_are_read_from_resources_with_transparency() {
        let system = std::env::var_os("SystemRoot").expect("SystemRoot is set");
        let notepad = Path::new(&system).join("System32").join("notepad.exe");

        let icon = exe_icon::extract(&notepad, 64).expect("notepad has an icon resource");

        assert_eq!((icon.width, icon.height), (64, 64));
        let alpha: Vec<u8> = icon.pixels.chunks_exact(4).map(|pixel| pixel[3]).collect();
        assert!(alpha.contains(&0), "has transparent pixels");
        assert!(alpha.iter().any(|&value| value > 200), "has opaque pixels");
        assert!(exe_icon::extract(&Path::new(&system).join("win.ini"), 64).is_none());
    }

    #[test]
    fn icon_png_uses_in_process_shell_without_helper_configuration() {
        assert!(helper::HELPER_EXE.get().is_none());
        let system = std::env::var_os("SystemRoot").expect("SystemRoot is set");
        let path = Path::new(&system).join("win.ini");
        assert!(icon_png(&path, Some(32)).is_some());
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn icon_png_for_finder_returns_bytes() {
        let path = PathBuf::from("/System/Library/CoreServices/Finder.app");
        let png = icon_png(&path, None).expect("expected PNG bytes");
        assert!(png.len() > 100, "PNG too small: {}", png.len());
        // PNG 签名
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        println!("Finder.app icon PNG size: {} bytes", png.len());
    }
}
