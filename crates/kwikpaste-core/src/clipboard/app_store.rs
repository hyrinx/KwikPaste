//! 应用 icon 落盘：按原始 PNG 字节 blake3 命名，平铺在单层目录下。
//!
//! 目录：`<app_local_data>/resources/app-icons/<hash>.ico`（原始 PNG 派生多尺寸 ICO 帧）。
//! 同 icon（同字节）天然去重：不同应用若指向相同 icon 二进制只占一份。
//! `clipboard_apps.icon_file` 存「`<hash>.ico`」纯文件名，不入库目录前缀。
//!
//! 不像剪贴板图片那样按 hash 前缀分片：icon 数量受「用户从多少个不同应用复制过」约束，
//! 撑死几十到低几百个，单层目录足够，分片只是徒增复杂度。

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::Context;
use blake3::Hasher;

use crate::error::Result;
use crate::paths::CorePaths;

/// 应用 icon 目录名，挂在 [`CorePaths::resources_dir`] 下（与 `clipboard-images` 并列）。
const APP_ICONS_DIR: &str = "app-icons";

#[derive(Clone)]
pub struct AppIconStore {
    root: Arc<RwLock<PathBuf>>,
}

impl AppIconStore {
    pub fn new(paths: &CorePaths) -> Result<Self> {
        Ok(Self {
            root: Arc::new(RwLock::new(paths.resources_dir()?.join(APP_ICONS_DIR))),
        })
    }

    #[cfg(test)]
    pub(crate) fn for_test(root: PathBuf) -> Self {
        Self {
            root: Arc::new(RwLock::new(root)),
        }
    }

    /// 重新绑定到当前真实数据根；数据目录热迁移后由存储命令调用。
    pub fn rebase(&self, paths: &CorePaths) -> Result<()> {
        let next = paths.resources_dir()?.join(APP_ICONS_DIR);
        *self
            .root
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
        Ok(())
    }

    /// 落盘从原始 PNG 派生的多尺寸 ICO，返回 `<hash>.ico`。已存在则跳过写入（幂等）。
    /// 派生失败（非方形、损坏或超过 256px）返回错误，由调用方按无图标处理。
    pub fn store_app_icon(&self, png_bytes: &[u8]) -> Result<String> {
        let ico = crate::clipboard::icon::app_icon_ico(png_bytes)
            .ok_or_else(|| anyhow::anyhow!("failed to build app icon ico"))?;
        let digest = blake3_hex(png_bytes);
        let file_name = format!("{digest}.ico");
        write_if_absent(&self.root().join(&file_name), &ico)?;
        Ok(file_name)
    }

    /// 删除指定的图标文件；文件已不存在时静默返回。只接受平铺目录下的纯文件名。
    pub fn remove_icon(&self, file_name: &str) -> anyhow::Result<()> {
        if file_name.is_empty() || file_name.contains(['/', '\\']) || file_name.contains("..") {
            return Ok(());
        }
        let path = self.icon_path(file_name);
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err).with_context(|| format!("failed to remove app icon {path:?}")),
        }
    }

    /// 删除目录里遗留的旧版 `.png` 图标文件；目录不存在时静默返回。
    pub fn remove_legacy_png(&self) {
        let root = self.root();
        let entries = match std::fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => {
                log::warn!("failed to scan app-icons dir {root:?}: {err}");
                return;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_png = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
            if is_png && let Err(err) = std::fs::remove_file(&path) {
                log::warn!("failed to remove legacy app icon {path:?}: {err}");
            }
        }
    }

    pub fn icon_path(&self, file_name: &str) -> PathBuf {
        self.root().join(file_name)
    }

    fn root(&self) -> PathBuf {
        self.root
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

fn blake3_hex(bytes: &[u8]) -> String {
    let mut hasher = Hasher::new();
    hasher.update(bytes);
    hasher.finalize().to_hex().to_string()
}

fn write_if_absent(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create app-icons dir {parent:?}"))?;
    }
    std::fs::write(path, bytes).with_context(|| format!("failed to write app icon {path:?}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (TempDir, AppIconStore) {
        let dir = TempDir::new();
        let store = AppIconStore::for_test(dir.path().join("app-icons"));
        (dir, store)
    }

    fn sample_png() -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(64, 64, image::Rgba([20, 120, 220, 255]));
        let mut png = Vec::new();
        image
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn stores_flat_under_root_and_is_idempotent() {
        let (_d, store) = temp_store();
        let bytes = sample_png();

        let a = store.store_app_icon(&bytes).unwrap();
        let b = store.store_app_icon(&bytes).unwrap();
        assert_eq!(a, b, "same bytes -> same file name");
        assert!(a.ends_with(".ico"));

        let path = store.icon_path(&a);
        assert!(path.exists());
        let stored = std::fs::read(&path).unwrap();
        assert_eq!(&stored[..4], &[0, 0, 1, 0], "ico header");
        // 平铺：文件直接落在 root 下，无分片子目录。
        assert_eq!(path, store.root().join(&a));
        assert_eq!(
            store.store_app_icon(b"not a png").unwrap_err().to_string(),
            "failed to build app icon ico"
        );
    }

    #[test]
    fn removes_only_requested_icon_file() {
        let (_d, store) = temp_store();
        let bytes = sample_png();
        let name = store.store_app_icon(&bytes).unwrap();

        store.remove_icon(&name).unwrap();
        assert!(!store.icon_path(&name).exists());
        // 重复删除与非法文件名都是静默成功。
        store.remove_icon(&name).unwrap();
        store.remove_icon("../escape.ico").unwrap();
    }

    #[test]
    fn removes_only_legacy_png_files() {
        let (_d, store) = temp_store();
        let root = store.root();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("old.png"), b"png").unwrap();
        std::fs::write(root.join("keep.ico"), b"ico").unwrap();

        store.remove_legacy_png();

        assert!(!root.join("old.png").exists());
        assert!(root.join("keep.ico").exists());
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> Self {
            let p =
                std::env::temp_dir().join(format!("kwikpaste-appicon-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }
}
