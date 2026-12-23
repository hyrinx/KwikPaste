use super::*;

pub(super) fn extensions_sections() -> Vec<Section> {
    vec![
        Section {
            id: "extensions",
            settings: vec![
                Setting::new("extensions.manager", Control::Extensions).keywords(&[
                    "扩展",
                    "插件",
                    "extension",
                    "plugin",
                    "OCR",
                    "文字识别",
                ]),
            ],
        },
        Section {
            id: "imageText",
            settings: vec![
                Setting::new("ocr.status", Control::ImageTextStatus).keywords(&[
                    "ocr",
                    "image",
                    "text",
                    "recognize",
                    "progress",
                    "language",
                    "文字识别",
                ]),
            ],
        },
    ]
}
