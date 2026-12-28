//! 剪贴板卡片上展示的分类标签：设置键 / 文案 / 表情 / 主题配色槽 / 数据库 `sub_kind` 的单一元数据表。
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

/// 主题 `KindTagTokens` 的配色槽；与 [`TagKind`] 一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TagPalette {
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

/// 一个分类标签的静态元数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagMeta {
    /// 设置文件里的标签键（小写）。
    pub key: &'static str,
    /// 设置页分类标签的表情。
    pub emoji: &'static str,
    /// 主题默认配色槽。
    pub palette: TagPalette,
    /// 数据库里唯一对应的 `sub_kind`。
    pub sub_kind: ClipboardSubKind,
}

impl TagMeta {
    /// `clipboard:types.<type_key>` 的文案键；链接与网盘各有独立文案。
    pub fn type_key(self) -> &'static str {
        self.sub_kind.as_str()
    }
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

    /// 分类标签的全部静态元数据：文案键、表情、配色槽与数据库子类型的唯一事实来源。
    pub fn meta(self) -> TagMeta {
        use ClipboardSubKind as Sub;
        use TagPalette as Pal;

        let (key, emoji, palette, sub_kind) = match self {
            Self::Link => ("link", "🔗", Pal::Link, Sub::Url),
            Self::Cloud => ("cloud", "☁️", Pal::Cloud, Sub::Cloud),
            Self::Email => ("email", "📧", Pal::Email, Sub::Email),
            Self::Color => ("color", "🎨", Pal::Color, Sub::Color),
            Self::Path => ("path", "📍", Pal::Path, Sub::Path),
            Self::Image => ("image", "🖼️", Pal::Image, Sub::Image),
            Self::Video => ("video", "🎬", Pal::Video, Sub::Video),
            Self::Audio => ("audio", "🎵", Pal::Audio, Sub::Audio),
            Self::Document => ("document", "📄", Pal::Document, Sub::Document),
            Self::Archive => ("archive", "🗜️", Pal::Archive, Sub::Archive),
            Self::Code => ("code", "💻", Pal::Code, Sub::Code),
            Self::Executable => ("executable", "⚙️", Pal::Executable, Sub::Executable),
            Self::Font => ("font", "🔤", Pal::Font, Sub::Font),
            Self::Design => ("design", "🖌️", Pal::Design, Sub::Design),
            Self::Files => ("files", "🗂️", Pal::Files, Sub::Files),
            Self::Directory => ("directory", "📁", Pal::Directory, Sub::Directory),
        };

        TagMeta {
            key,
            emoji,
            palette,
            sub_kind,
        }
    }

    /// 设置文件里的线格式（小写）。
    pub fn as_str(self) -> &'static str {
        self.meta().key
    }

    /// 解析设置里的标签键；未知值返回 `None`。
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }

    /// 入库子类型对应的标签；网盘分享与普通链接分别显示。
    pub fn from_sub_kind(sub_kind: ClipboardSubKind) -> Self {
        Self::ALL
            .into_iter()
            .find(|kind| kind.meta().sub_kind == sub_kind)
            .unwrap_or(Self::Link)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_and_stay_unique() {
        for kind in TagKind::ALL {
            assert_eq!(TagKind::parse(kind.as_str()), Some(kind));
            assert_eq!(TagKind::from_sub_kind(kind.meta().sub_kind), kind);
        }
        let unique = TagKind::ALL
            .into_iter()
            .map(TagKind::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(unique.len(), TagKind::ALL.len());
    }

    #[test]
    fn meta_covers_every_sub_kind_and_palette_slot() {
        use std::collections::HashSet;

        let sub_kinds = TagKind::ALL
            .into_iter()
            .map(|kind| kind.meta().sub_kind)
            .collect::<HashSet<_>>();
        assert_eq!(sub_kinds.len(), TagKind::ALL.len());

        let palettes = TagKind::ALL
            .into_iter()
            .map(|kind| kind.meta().palette)
            .collect::<HashSet<_>>();
        assert_eq!(palettes.len(), TagKind::ALL.len());

        for kind in TagKind::ALL {
            assert_eq!(kind.meta().type_key(), kind.meta().sub_kind.as_str());
        }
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
