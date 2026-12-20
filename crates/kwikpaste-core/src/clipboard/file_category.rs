//! 单个文件路径的类别：只按扩展名（大小写不敏感）区分子类型。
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
    Audio,
    Document,
    Archive,
    Code,
    Executable,
    Font,
    Design,
}

const IMAGE_FILE_EXTENSIONS: [&str; 13] = [
    "jpg", "jpeg", "png", "webp", "avif", "gif", "svg", "bmp", "ico", "tif", "tiff", "heic", "apng",
];

const VIDEO_FILE_EXTENSIONS: [&str; 26] = [
    "mp4", "m4v", "mov", "mkv", "avi", "wmv", "flv", "f4v", "webm", "mpg", "mpeg", "mpe", "m2v",
    "ts", "mts", "m2ts", "3gp", "3g2", "rm", "rmvb", "vob", "asf", "ogv", "dv", "divx", "mod",
];

const AUDIO_FILE_EXTENSIONS: [&str; 25] = [
    "mp3", "wav", "flac", "aac", "ogg", "oga", "m4a", "wma", "opus", "aiff", "aif", "alac", "amr",
    "mid", "midi", "mka", "ape", "ac3", "dts", "m4b", "m4r", "cda", "dff", "dsf", "pcm",
];

const DOCUMENT_FILE_EXTENSIONS: [&str; 35] = [
    "pdf", "doc", "docx", "docm", "dot", "dotx", "xls", "xlsx", "xlsm", "xlsb", "xlt", "xltx",
    "ppt", "pptx", "pptm", "pot", "potx", "pps", "ppsx", "odt", "ods", "odp", "rtf", "txt", "md",
    "markdown", "csv", "tsv", "wps", "et", "dps", "pages", "numbers", "key", "epub",
];

const ARCHIVE_FILE_EXTENSIONS: [&str; 21] = [
    "zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "zst", "tzst", "lz",
    "lzma", "cab", "arj", "lzh", "jar", "war", "ear", "iso",
];

const CODE_FILE_EXTENSIONS: [&str; 62] = [
    "rs", "tsx", "js", "jsx", "mjs", "cjs", "json", "jsonc", "py", "pyw", "java", "kt", "kts", "c",
    "h", "cc", "cpp", "cxx", "hpp", "hh", "cs", "go", "rb", "php", "swift", "m", "mm", "scala",
    "lua", "sh", "bash", "zsh", "fish", "ps1", "psm1", "bat", "cmd", "html", "htm", "css", "scss",
    "sass", "less", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf", "sql", "vue", "svelte",
    "dart", "r", "pl", "ex", "exs", "erl", "clj", "groovy", "zig",
];

const EXECUTABLE_FILE_EXTENSIONS: [&str; 18] = [
    "exe", "msi", "msix", "appx", "app", "dmg", "pkg", "deb", "rpm", "apk", "ipa", "appimage",
    "com", "lnk", "scr", "bin", "elf", "run",
];

const FONT_FILE_EXTENSIONS: [&str; 9] = [
    "ttf", "otf", "ttc", "otc", "woff", "woff2", "eot", "fon", "fnt",
];

const DESIGN_FILE_EXTENSIONS: [&str; 16] = [
    "psd", "psb", "ai", "eps", "sketch", "fig", "xd", "indd", "indt", "cdr", "afdesign", "afphoto",
    "afpub", "blend", "fbx", "stl",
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
        if AUDIO_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Audio);
        }
        if DOCUMENT_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Document);
        }
        if ARCHIVE_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Archive);
        }
        if CODE_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Code);
        }
        if EXECUTABLE_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Executable);
        }
        if FONT_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Font);
        }
        if DESIGN_FILE_EXTENSIONS.contains(&ext) {
            return Some(Self::Design);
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
        assert_eq!(
            FileCategory::of_path("/a/b.MP3", false),
            Some(FileCategory::Audio)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.zip", false),
            Some(FileCategory::Archive)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.rs", false),
            Some(FileCategory::Code)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.exe", false),
            Some(FileCategory::Executable)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.woff2", false),
            Some(FileCategory::Font)
        );
        assert_eq!(
            FileCategory::of_path("/a/b.psd", false),
            Some(FileCategory::Design)
        );
        assert_eq!(FileCategory::of_path("/a/b.xyz", false), None);
        assert_eq!(FileCategory::of_path("/a/png", false), None);
    }

    #[test]
    fn directories_are_never_classified() {
        assert_eq!(FileCategory::of_path("C:/a/folder.mp4", true), None);
        assert_eq!(FileCategory::of_path("C:/a/photo.png", true), None);
    }
}
