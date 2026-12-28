//! 分类标签的展示元数据：从 [`TagKind::meta`] 派生文案与表情，唯一一处把配色槽映射到主题 token。

use gpui::SharedString;
use kwikpaste_core::clipboard::{TagKind, TagPalette};
use kwikpaste_ui::theme::components::{ComponentTokens, KindTag};

use crate::i18n::t;

/// 分类标签在设置页等处用来做视觉区分的小表情。
pub fn tag_emoji(kind: TagKind) -> &'static str {
    kind.meta().emoji
}

/// 分类标签的文案，与筛选菜单、设置页同源。
pub fn tag_label(kind: TagKind) -> SharedString {
    t(&format!("clipboard:types.{}", kind.meta().type_key()))
}

/// 分类标签的主题默认配色（前景、淡色底）；用户自定义色由调用方优先生效。
pub fn tag_default_palette(components: &ComponentTokens, kind: TagKind) -> KindTag {
    match kind.meta().palette {
        TagPalette::Link => components.kind_tag.link,
        TagPalette::Cloud => components.kind_tag.cloud,
        TagPalette::Email => components.kind_tag.email,
        TagPalette::Color => components.kind_tag.color,
        TagPalette::Path => components.kind_tag.path,
        TagPalette::Image => components.kind_tag.image,
        TagPalette::Video => components.kind_tag.video,
        TagPalette::Audio => components.kind_tag.audio,
        TagPalette::Document => components.kind_tag.document,
        TagPalette::Archive => components.kind_tag.archive,
        TagPalette::Code => components.kind_tag.code,
        TagPalette::Executable => components.kind_tag.executable,
        TagPalette::Font => components.kind_tag.font,
        TagPalette::Design => components.kind_tag.design,
        TagPalette::Files => components.kind_tag.files,
        TagPalette::Directory => components.kind_tag.directory,
    }
}
