//! 剪贴板卡片上展示的分类标签：日志/设置键与数据库 `sub_kind` 的对应关系。
//!
//! 标签颜色与显隐按 [`TagKind`] 在设置里单独配置；数据库里仍以 `sub_kind` 为唯一事实来源。

use serde::{Deserialize, Serialize};

use crate::db::models::ClipboardSubKind;

/// 卡片头部类型标签的种类；网盘分享链接有独立的 `cloud` 标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagKind {
    Link,
    Cloud,
    Email,
    Color,
    Path,
    Image,
    Video,
    Audio,
    Document,
    Archive,
    Code,
    Executable,
    Font,
    Design,
    Files,
    Directory,
}

impl TagKind {
    pub const ALL: [Self; 16] = [
        Self::Link,
        Self::Cloud,
        Self::Email,
        Self::Color,
        Self::Path,
        Self::Image,
        Self::Video,
        Self::Audio,
        Self::Document,
        Self::Archive,
        Self::Code,
        Self::Executable,
        Self::Font,
        Self::Design,
        Self::Files,
        Self::Directory,
    ];

    /// 设置文件里的线格式（小写）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Link => "link",
            Self::Cloud => "cloud",
            Self::Email => "email",
            Self::Color => "color",
            Self::Path => "path",
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Document => "document",
            Self::Archive => "archive",
            Self::Code => "code",
            Self::Executable => "executable",
            Self::Font => "font",
            Self::Design => "design",
            Self::Files => "files",
            Self::Directory => "directory",
        }
    }

    /// 解析设置里的标签键；未知值返回 `None`。
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }

    /// 入库子类型对应的标签；网盘分享与普通链接分别显示。
    pub fn from_sub_kind(sub_kind: ClipboardSubKind) -> Self {
        match sub_kind {
            ClipboardSubKind::Cloud => Self::Cloud,
            ClipboardSubKind::Url => Self::Link,
            ClipboardSubKind::Email => Self::Email,
            ClipboardSubKind::Color => Self::Color,
            ClipboardSubKind::Path => Self::Path,
            ClipboardSubKind::Image => Self::Image,
            ClipboardSubKind::Video => Self::Video,
            ClipboardSubKind::Audio => Self::Audio,
            ClipboardSubKind::Document => Self::Document,
            ClipboardSubKind::Archive => Self::Archive,
            ClipboardSubKind::Code => Self::Code,
            ClipboardSubKind::Executable => Self::Executable,
            ClipboardSubKind::Font => Self::Font,
            ClipboardSubKind::Design => Self::Design,
            ClipboardSubKind::Files => Self::Files,
            ClipboardSubKind::Directory => Self::Directory,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_and_stay_unique() {
        for kind in TagKind::ALL {
            assert_eq!(TagKind::parse(kind.as_str()), Some(kind));
        }
        let unique = TagKind::ALL
            .into_iter()
            .map(TagKind::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(unique.len(), TagKind::ALL.len());
    }

    #[test]
    fn cloud_drive_has_its_own_tag() {
        assert_eq!(
            TagKind::from_sub_kind(ClipboardSubKind::Cloud),
            TagKind::Cloud
        );
        assert_eq!(TagKind::from_sub_kind(ClipboardSubKind::Url), TagKind::Link);
    }
}
