use kwikpaste_core::settings::paths::SettingKey;

use super::*;

/// 表情与符号（emoji、公式、颜文字、表情包等）的设置集中在独立页签。
/// 设置项以类型为前缀区分：`emoji.cellStroke` 是 emoji 专属，后续各类型各自独立设置项。
pub(super) fn symbols_sections() -> Vec<Section> {
    vec![Section {
        id: "symbols",
        settings: vec![
            Setting::new(
                "emoji.cellStroke",
                Control::Tiles(TilesKind::EmojiCellStroke),
            )
            .path(SettingKey::EmojiCellStroke)
            .keywords(&[
                "emoji", "stroke", "border", "grid", "表情", "格子", "描边", "边框",
            ]),
        ],
    }]
}
