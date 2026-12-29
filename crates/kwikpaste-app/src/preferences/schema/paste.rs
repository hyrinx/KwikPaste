use kwikpaste_core::settings::CopySoundTone;
use kwikpaste_core::settings::paths::SettingKey;

use super::*;

const COPY_SOUND_TONES: &[&str] = &["classic", "chirp", "bubble", "chime", "tick", "custom"];

pub(super) fn paste_sections() -> Vec<Section> {
    vec![
        Section {
            id: "copy",
            settings: vec![
                Setting::new("binding.copy", Control::Select(Options::Values(MOUSE_KEYS)))
                    .path(SettingKey::MouseBindingCopy)
                    .keywords(&["copy", "binding", "mouse", "key", "鼠标", "键位", "绑定"]),
                Setting::new("copy.plainDefault", Control::Switch)
                    .path(SettingKey::CopyPlain)
                    .keywords(&["copy", "plain", "format"])
                    .child_of("binding.copy", |settings| {
                        settings.clipboard.content.mouse_bindings.copy == MouseKey::Disabled
                    }),
                Setting::new("copy.hideWindow", Control::Switch)
                    .path(SettingKey::CopyThenHideWindow)
                    .keywords(&["copy", "hide", "window"]),
                Setting::new("copy.sound", Control::Switch)
                    .path(SettingKey::CopySound)
                    .keywords(&["sound", "feedback", "copy", "音效", "提示音", "声音"]),
                Setting::new(
                    "copy.sound.tone",
                    Control::Segmented(Options::Values(COPY_SOUND_TONES)),
                )
                .path(SettingKey::CopySoundTone)
                .keywords(&["音色", "音效", "提示音", "试听", "tone", "sound", "preview"])
                .child_of("copy.sound", |settings| {
                    !settings.clipboard.feedback.copy_sound
                }),
                Setting::new("copy.sound.custom", Control::Action { danger: false })
                    .keywords(&["自定义", "wav", "提示音", "音色", "custom", "sound"])
                    .child_of("copy.sound", |settings| {
                        !settings.clipboard.feedback.copy_sound
                            || settings.clipboard.feedback.copy_sound_tone != CopySoundTone::Custom
                    }),
                Setting::new("copy.sound.volume", Control::Slider { min: 0, max: 100 })
                    .path(SettingKey::CopySoundVolume)
                    .keywords(&["音量", "音效", "试听", "volume", "sound", "preview"])
                    .child_of("copy.sound", |settings| {
                        !settings.clipboard.feedback.copy_sound
                    }),
            ],
        },
        Section {
            id: "paste",
            settings: vec![
                Setting::new(
                    "binding.paste",
                    Control::Select(Options::Values(MOUSE_KEYS)),
                )
                .path(SettingKey::MouseBindingPaste)
                .keywords(&["paste", "binding", "mouse", "key", "鼠标", "键位", "绑定"]),
                Setting::new("paste.plainDefault", Control::Switch)
                    .path(SettingKey::ContentPastePlain)
                    .keywords(&["plain", "paste", "format"])
                    .child_of("binding.paste", |settings| {
                        settings.clipboard.content.mouse_bindings.paste == MouseKey::Disabled
                    }),
                Setting::new("paste.restoreLastOnEmpty", Control::Switch)
                    .path(SettingKey::RestoreLastOnEmpty)
                    .keywords(&[
                        "empty",
                        "clear",
                        "restore",
                        "paste",
                        "清空",
                        "空白",
                        "恢复",
                        "上一条",
                        "粘贴",
                    ]),
                Setting::new("paste.hideWindow", Control::Switch)
                    .path(SettingKey::PasteThenHideWindow)
                    .keywords(&["paste", "hide", "window"]),
                Setting::new("paste.fileMode", Control::Switch)
                    .path(SettingKey::PasteFilesAsPath)
                    .keywords(&["file", "path", "paste"]),
                Setting::new("paste.imageAsFile", Control::Switch)
                    .path(SettingKey::PasteImageAsFile)
                    .keywords(&[
                        "image",
                        "picture",
                        "file",
                        "desktop",
                        "explorer",
                        "图片",
                        "桌面",
                        "资源管理器",
                        "文件",
                    ]),
                Setting::new("paste.sound", Control::Switch)
                    .path(SettingKey::PasteSound)
                    .keywords(&["sound", "feedback", "paste", "音效", "提示音", "声音"]),
                Setting::new(
                    "paste.sound.tone",
                    Control::Segmented(Options::Values(COPY_SOUND_TONES)),
                )
                .path(SettingKey::PasteSoundTone)
                .keywords(&["音色", "音效", "提示音", "试听", "tone", "sound", "preview"])
                .child_of("paste.sound", |settings| {
                    !settings.clipboard.feedback.paste_sound
                }),
                Setting::new("paste.sound.custom", Control::Action { danger: false })
                    .keywords(&["自定义", "wav", "提示音", "音色", "custom", "sound"])
                    .child_of("paste.sound", |settings| {
                        !settings.clipboard.feedback.paste_sound
                            || settings.clipboard.feedback.paste_sound_tone != CopySoundTone::Custom
                    }),
                Setting::new("paste.sound.volume", Control::Slider { min: 0, max: 100 })
                    .path(SettingKey::PasteSoundVolume)
                    .keywords(&["音量", "音效", "试听", "volume", "sound", "preview"])
                    .child_of("paste.sound", |settings| {
                        !settings.clipboard.feedback.paste_sound
                    }),
            ],
        },
    ]
}
