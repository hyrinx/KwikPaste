//! 文件记录的展示：文件条目、文件类型图标与路径判断。

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::Serialize;
use sqlx::SqlitePool;

use crate::clipboard::FileCategory;
use crate::clipboard::{FileIconStore, get_icon_cache_key_with_is_dir, icon_png};
use crate::db::models::Platform;
use crate::error::{AppError, Result};

/// 单个文件路径的图标与存在状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileIconResult {
    /// icon 文件磁盘绝对路径；抽取失败 / 路径已删除且未缓存时为 `None`。
    pub icon_path: Option<String>,
    /// 当前路径是否仍存在于磁盘。
    pub exists: bool,
}

/// 统计 files payload 中的有效路径数量。
pub(crate) fn count_file_paths(content: &str) -> usize {
    content.split('\n').filter(|path| !path.is_empty()).count()
}

/// 只复制了一个仍在磁盘上的图片文件时，返回这个文件：预览和大图都按图片显示它，与列表的单图卡片一致。
pub(crate) fn single_image_file(content: &str) -> Option<PathBuf> {
    let mut paths = content.split('\n').filter(|path| !path.is_empty());
    let path = paths.next()?;
    if paths.next().is_some() || FileCategory::of_path(path, false) != Some(FileCategory::Image) {
        return None;
    }

    let path = PathBuf::from(path);
    path.is_file().then_some(path)
}

/// 解析文件是否为目录：存在时信任实时 metadata，缺失时回退到入库时保存的 file_types。
pub(crate) fn resolve_preview_file_is_dir(
    path: &Path,
    file_types: Option<&str>,
    index: usize,
) -> bool {
    if let Ok(metadata) = path.metadata() {
        return metadata.is_dir();
    }

    file_types
        .and_then(|types| types.split(',').nth(index))
        .map(|file_type| file_type == "d")
        .unwrap_or(false)
}

/// 解析普通文件大小；目录或缺失路径不显示 size。
pub(crate) fn resolve_preview_file_size(path: &Path, is_dir: bool) -> Option<i64> {
    if is_dir {
        return None;
    }

    path.metadata().ok().map(|metadata| metadata.len() as i64)
}

/// 将本地路径转为 UTF-8 字符串，失败时返回 clipboard 错误。
pub(crate) fn path_to_string(path: &Path, label: &str) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| AppError::Clipboard(format!("{label} is not valid utf-8")))
}

/// 解析文件 icon 路径：优先命中缓存，未命中时在路径存在的前提下抽取并落盘缓存。
/// 返回 `(icon_path, exists, modified)`，其中修改时间为 Unix 毫秒，无法读取时为空。
/// 抽取在阻塞线程池里做，必须在 core runtime 里调用。
/// 落盘的文件类型图标是单个 PNG（不是来源应用的多尺寸 ICO），界面层按扩展名分流解码。
pub(crate) async fn resolve_file_icon_path(
    pool: &SqlitePool,
    file_icon_store: &FileIconStore,
    path: &str,
    file_types: Option<&str>,
    index: usize,
) -> Result<(Option<String>, bool, Option<i64>)> {
    let recorded_dir = file_types
        .and_then(|types| types.split(',').nth(index))
        .is_some_and(|file_type| file_type == "d");

    let results = resolve_file_icon_paths(pool, file_icon_store, &[(path, recorded_dir)]).await?;
    Ok(results.into_iter().next().unwrap_or((None, false, None)))
}

/// 当前平台的图标缓存键；一次列表页里所有路径共用。
fn icon_platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Macos
    } else {
        Platform::Windows
    }
}

/// 一次解析一批文件路径的图标与存在状态，返回与输入同序的 `(icon_path, exists, modified)`。
///
/// 列表一页最多几十个文件条目，逐条查会让每条都经历「stat 路径 → 查图标表 → stat 图标文件」
/// 三次阻塞往返。这里把整页合并成：一次阻塞任务 stat 全部路径、一次数据库查询取图标映射、
/// 一次阻塞任务检查图标文件是否还在；只有未命中缓存的才逐条抽取。
pub(crate) async fn resolve_file_icon_paths(
    pool: &SqlitePool,
    file_icon_store: &FileIconStore,
    paths: &[(&str, bool)],
) -> Result<Vec<(Option<String>, bool, Option<i64>)>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }

    // 路径存在性、是否为目录、修改时间都在同一个阻塞任务里读，避免阻塞 core runtime 线程。
    let owned_paths: Vec<String> = paths.iter().map(|(path, _)| (*path).to_owned()).collect();
    let stats = tokio::task::spawn_blocking(move || {
        owned_paths
            .iter()
            .map(|path| {
                std::fs::metadata(path).ok().map(|metadata| {
                    let modified = metadata
                        .modified()
                        .ok()
                        .map(|time| chrono::DateTime::<chrono::Utc>::from(time).timestamp_millis());
                    (metadata.is_dir(), modified)
                })
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|err| AppError::Clipboard(format!("file metadata task join failed: {err}")))?;

    let platform = icon_platform();
    let mut keys: Vec<String> = Vec::with_capacity(paths.len());
    for ((path, recorded_dir), stat) in paths.iter().zip(stats.iter()) {
        let is_dir = *recorded_dir || stat.as_ref().is_some_and(|(is_dir, _)| *is_dir);
        keys.push(get_icon_cache_key_with_is_dir(Path::new(path), is_dir));
    }

    // 图标表只查一次：去重后的 cache_key 一次 IN 查询取回映射。
    let mut unique_keys: Vec<String> = keys.clone();
    unique_keys.sort();
    unique_keys.dedup();
    let cached = crate::db::file_icons::get_icons(pool, &unique_keys, platform).await?;

    // DB 命中后还要确认 icon 文件仍在磁盘上：用户清缓存 / 手动删 file-icons 目录后，
    // 表里的 <hash>.png 映射就成了死引用。缺了就当 miss 重抽。图标文件按文件名去重检查。
    let mut icon_files: Vec<String> = cached.values().cloned().collect();
    icon_files.sort();
    icon_files.dedup();
    let icon_paths: Vec<(String, PathBuf)> = icon_files
        .iter()
        .map(|icon_file| (icon_file.clone(), file_icon_store.icon_path(icon_file)))
        .collect();
    let check_paths: Vec<PathBuf> = icon_paths.iter().map(|(_, path)| path.clone()).collect();
    let on_disk = tokio::task::spawn_blocking(move || {
        check_paths
            .iter()
            .map(|path| path.exists())
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|err| AppError::Clipboard(format!("file icon check task join failed: {err}")))?;
    let live_icons: HashMap<String, PathBuf> = icon_paths
        .into_iter()
        .zip(on_disk)
        .filter_map(|((icon_file, path), exists)| exists.then_some((icon_file, path)))
        .collect();

    let mut results: Vec<(Option<String>, bool, Option<i64>)> = Vec::with_capacity(paths.len());
    for (key, stat) in keys.iter().zip(stats.iter()) {
        let icon_path = cached
            .get(key)
            .and_then(|icon_file| live_icons.get(icon_file))
            .and_then(|path| path.to_str().map(str::to_owned));
        let exists = stat.is_some();
        let modified = stat.as_ref().and_then(|(_, modified)| *modified);
        results.push((icon_path, exists, modified));
    }

    // 仍未拿到图标的条目：路径存在就抽取一次并落盘缓存，同一 cache_key 只抽一次。
    let mut extracted: HashMap<String, Option<String>> = HashMap::new();
    for (index, (key, stat)) in keys.iter().zip(stats.iter()).enumerate() {
        let (icon_path, _, _) = &results[index];
        if icon_path.is_some() || stat.is_none() {
            continue;
        }
        if let Some(cached_result) = extracted.get(key) {
            results[index].0 = cached_result.clone();
            continue;
        }

        let path_for_extract = PathBuf::from(paths[index].0);
        let png_bytes = tokio::task::spawn_blocking(move || icon_png(&path_for_extract, None))
            .await
            .map_err(|err| AppError::Clipboard(format!("icon extract task join failed: {err}")))?;
        let extracted_path = match png_bytes {
            Some(png) => {
                let icon_file = file_icon_store.store(&png)?;
                crate::db::file_icons::upsert_icon(pool, key, platform, &icon_file).await?;
                file_icon_store
                    .icon_path(&icon_file)
                    .to_str()
                    .map(str::to_owned)
            }
            None => None,
        };
        results[index].0 = extracted_path.clone();
        extracted.insert(key.clone(), extracted_path);
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_paths_fall_back_to_stored_file_types() {
        let missing = Path::new("/kwikpaste/missing/dir");

        assert!(resolve_preview_file_is_dir(missing, Some("f,d"), 1));
        assert!(!resolve_preview_file_is_dir(missing, Some("f,d"), 0));
        assert!(!resolve_preview_file_is_dir(missing, None, 0));
        assert_eq!(resolve_preview_file_size(missing, false), None);
        assert_eq!(count_file_paths("a\n\nb\n"), 2);
    }
}
