//! 单个文件路径的类别：只按扩展名（大小写不敏感）区分图片、视频、文档。
//!
//! 入库写 `sub_kind`、列表与预览给每个文件条目的展示字段都走 [`FileCategory::of_path`]，
//! 其余位置不再各自维护扩展名表。

use std::path::Path;

use serde::{Deserialize, Serialize};

/// 文件（非目录）的展示类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileCategory {
    Image,
    Video,
    Document,
}

const IMAGE_FILE_EXTENSIONS: [&str; 13] = [
    "jpg", "jpeg", "png", "webp", "avif", "gif", "svg", "bmp", "ico", "tif", "tiff", "heic", "apng",
];

const VIDEO_FILE_EXTENSIONS: [&str; 26] = [
    "mp4", "m4v", "mov", "mkv", "avi", "wmv", "flv", "f4v", "webm", "mpg", "mpeg", "mpe", "m2v",
    "ts", "mts", "m2ts", "3gp", "3g2", "rm", "rmvb", "vob", "asf", "ogv", "dv", "divx", "mod",
];

const DOCUMENT_FILE_EXTENSIONS: [&str; 35] = [
    "pdf", "doc", "docx", "docm", "dot", "dotx", "xls", "xlsx", "xlsm", "xlsb", "xlt", "xltx",
    "ppt", "pptx", "pptm", "pot", "potx", "pps", "ppsx", "odt", "ods", "odp", "rtf", "txt", "md",
    "markdown", "csv", "tsv", "wps", "et", "dps", "pages", "numbers", "key", "epub",
];

impl FileCategory {
    /// 按路径扩展名判定类别；目录、无扩展名或未知扩展名返回 `None`。
    pub fn of_path(path: &str, is_dir: bool) -> Option<Self> {
        if is_dir {
            return None;
        }

        let ext = Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())?
            .to_ascii_lowercase();
        let ext = ext.as_str();
        if IMAGE_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Image);
        }
        if VIDEO_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Video);
        }
        if DOCUMENT_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Document);
        }

        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_by_extension_case_insensitively() {
        assert_eq!(
            FileCategory::of_path("C:/a/b.PNG", false),
            Some(FileCategory::Image)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.heic", false),
            Some(FileCategory::Image)
        );
        assert_eq!(
            FileCategory::of_path("C:/a/b.MP4", false),
            Some(FileCategory::Video)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.mkv", false),
            Some(FileCategory::Video)
        );
        assert_eq!(
            FileCategory::of_path("C:/a/b.PDF", false),
            Some(FileCategory::Document)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.docx", false),
            Some(FileCategory::Document)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.txt", false),
            Some(FileCategory::Document)
        );
        assert_eq!(FileCategory::of_path("/a/b.zip", false), None);
        assert_eq!(FileCategory::of_path("/a/png", false), None);
    }

    #[test]
    fn directories_are_never_classified() {
        assert_eq!(FileCategory::of_path("C:/a/folder.mp4", true), None);
        assert_eq!(FileCategory::of_path("C:/a/photo.png", true), None);
    }
}
