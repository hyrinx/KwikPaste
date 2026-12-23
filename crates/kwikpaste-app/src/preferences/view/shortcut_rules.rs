//! 快捷键冲突判定、录制归一化、默认键位文案与设置路径映射。

use super::*;

pub(crate) fn shortcut_conflicts(left: &str, right: &str) -> bool {
    fn normalized(value: &str) -> Vec<String> {
        let mut keys: Vec<String> = value
            .split('+')
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(|key| key.to_ascii_lowercase())
            .collect();
        keys.sort_unstable();
        keys
    }

    !left.trim().is_empty() && normalized(left) == normalized(right)
}

/// 找出冲突的另一项设置；快速粘贴按一个设置处理，不与自己的数字组合比较。
pub(crate) fn shortcut_conflicts_with_settings(
    setting_id: &str,
    candidate: &str,
    settings: &Settings,
) -> Option<&'static str> {
    if candidate.trim().is_empty()
        || !matches!(
            setting_id,
            "shortcuts.openClipboard"
                | "shortcuts.openPreference"
                | "shortcuts.pastePlain"
                | "shortcuts.screenshotOcr"
                | "shortcuts.screenshotTranslate"
                | "shortcuts.quickPaste"
        )
    {
        return None;
    }
    for (id, shortcut) in [
        (
            "shortcuts.openClipboard",
            settings.shortcuts.open_clipboard.as_str(),
        ),
        (
            "shortcuts.openPreference",
            settings.shortcuts.open_preference.as_str(),
        ),
        (
            "shortcuts.pastePlain",
            settings.shortcuts.paste_plain.as_str(),
        ),
        (
            "shortcuts.screenshotOcr",
            settings.shortcuts.screenshot_ocr.as_str(),
        ),
        (
            "shortcuts.screenshotTranslate",
            settings.shortcuts.screenshot_translate.as_str(),
        ),
    ] {
        if id != setting_id && shortcut_conflicts(candidate, shortcut) {
            return Some(id);
        }
    }
    if setting_id != "shortcuts.quickPaste"
        && hotkey::wanted_quick_paste(&settings.shortcuts)
            .iter()
            .any(|(_, offset)| {
                let shortcut = quick_paste_accelerator(settings, *offset);
                shortcut_conflicts(candidate, &shortcut)
            })
    {
        return Some("shortcuts.quickPaste");
    }
    None
}

/// 快速粘贴的序号顺序为 1–9、0，保持设置中的修饰键顺序供显示和冲突比对。
pub(super) fn quick_paste_accelerator(settings: &Settings, offset: i64) -> String {
    format!(
        "{}+{}",
        settings.shortcuts.quick_paste.modifiers.accelerator(),
        (offset + 1) % 10
    )
}

/// 这些快捷键设置的标题不分平台，与设置行显示的 i18n 标题相同。
pub(super) fn shortcut_conflict_message(other: &str) -> gpui::SharedString {
    let title = i18n::t(&format!("preferences:schema.settings.{other}.title"));
    i18n::t_args("preferences:controls.shortcutConflict", &[("name", &title)])
}

pub(crate) fn shortcut_from_keystroke(keystroke: &Keystroke) -> Option<String> {
    let mut modifiers = Vec::new();
    if keystroke.modifiers.platform {
        #[cfg(target_os = "macos")]
        modifiers.push("Command");
        #[cfg(not(target_os = "macos"))]
        modifiers.push("Super");
    }
    if keystroke.modifiers.control {
        modifiers.push("Control");
    }
    if keystroke.modifiers.alt {
        modifiers.push("Alt");
    }
    let (key, shifted) = normalize_recorded_key(keystroke.key.as_str())?;
    if keystroke.modifiers.shift || shifted {
        modifiers.push("Shift");
    }
    if modifiers.is_empty()
        && !key.strip_prefix('F').is_some_and(|number| {
            number
                .parse::<u8>()
                .is_ok_and(|number| (1..=24).contains(&number))
        })
    {
        return None;
    }
    modifiers.push(key.as_str());
    Some(modifiers.join("+"))
}

pub(crate) fn shortcut_path(id: &str) -> Option<&'static str> {
    match id {
        "shortcuts.openClipboard" => Some("shortcuts.openClipboard"),
        "shortcuts.openPreference" => Some("shortcuts.openPreference"),
        "shortcuts.pastePlain" => Some("shortcuts.pastePlain"),
        "shortcuts.screenshotOcr" => Some("shortcuts.screenshotOcr"),
        "shortcuts.screenshotTranslate" => Some("shortcuts.screenshotTranslate"),
        _ => None,
    }
}

/// GPUI 把标点键报成字符本身，Shift+数字/标点报成上档字符并去掉 Shift；
/// 按美式键位还原主键写法，第二项表示需要补回 Shift。
pub(super) fn normalize_recorded_key(key: &str) -> Option<(String, bool)> {
    const SHIFTED: [(char, char); 21] = [
        ('~', '`'),
        ('!', '1'),
        ('@', '2'),
        ('#', '3'),
        ('$', '4'),
        ('%', '5'),
        ('^', '6'),
        ('&', '7'),
        ('*', '8'),
        ('(', '9'),
        (')', '0'),
        ('_', '-'),
        ('+', '='),
        ('{', '['),
        ('}', ']'),
        ('|', '\\'),
        (':', ';'),
        ('"', '\''),
        ('<', ','),
        ('>', '.'),
        ('?', '/'),
    ];
    let lower = key.to_ascii_lowercase();
    let mut chars = lower.chars();
    if let (Some(key), None) = (chars.next(), chars.next()) {
        if key.is_ascii_alphanumeric() || "`-=[]\\;',./".contains(key) {
            return Some((key.to_ascii_uppercase().to_string(), false));
        }
        return SHIFTED
            .iter()
            .find(|(shifted, _)| *shifted == key)
            .map(|(_, base)| (base.to_string(), true));
    }
    if let Some(number) = lower.strip_prefix('f')
        && let Ok(number) = number.parse::<u8>()
        && (1..=24).contains(&number)
    {
        return Some((format!("F{number}"), false));
    }
    let name = match lower.as_str() {
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "enter" | "return" => "Enter",
        "escape" | "esc" => "Esc",
        "home" => "Home",
        "end" => "End",
        "insert" => "Insert",
        "pageup" | "page_up" => "PageUp",
        "pagedown" | "page_down" => "PageDown",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "space" => "Space",
        "tab" => "Tab",
        _ => return None,
    };
    Some((name.to_owned(), false))
}

/// 录制按钮的提示和行内提示共用原因；自身冲突优先于系统注册失败。
pub(super) fn shortcut_recorder_problem(
    id: &str,
    current: &str,
    settings: &Settings,
    recording: bool,
    cx: &App,
) -> Option<gpui::SharedString> {
    if recording || current.trim().is_empty() {
        return None;
    }
    if let Some(other) = shortcut_conflicts_with_settings(id, current, settings) {
        return Some(shortcut_conflict_message(other));
    }
    hotkey::registration_failed(id, cx).then(|| i18n::t("preferences:controls.shortcutInUse"))
}

/// 仅修饰键子行显示快速粘贴的问题；双击修饰键只观察事件，没有可检测的冲突。
pub(super) fn shortcut_setting_problem(
    id: &str,
    settings: &Settings,
    recording: Option<&'static str>,
    cx: &App,
) -> Option<gpui::SharedString> {
    let current = match id {
        "shortcuts.openClipboard" => &settings.shortcuts.open_clipboard,
        "shortcuts.openPreference" => &settings.shortcuts.open_preference,
        "shortcuts.pastePlain" => &settings.shortcuts.paste_plain,
        "shortcuts.screenshotOcr" => &settings.shortcuts.screenshot_ocr,
        "shortcuts.screenshotTranslate" => &settings.shortcuts.screenshot_translate,
        "shortcuts.quickPaste" => {
            let status = hotkey::registration_status(cx);
            let mut reasons = Vec::new();
            let mut occupied = Vec::new();
            for (hotkey, offset) in hotkey::wanted_quick_paste(&settings.shortcuts) {
                let shortcut = quick_paste_accelerator(settings, offset);
                let formatted = text::format_shortcut(&shortcut);
                if let Some(other) = shortcut_conflicts_with_settings(id, &shortcut, settings) {
                    reasons.push(format!(
                        "{formatted} — {}",
                        shortcut_conflict_message(other)
                    ));
                } else if status.quick_paste_failed.contains(&hotkey) {
                    occupied.push(formatted);
                }
            }
            let (key_separator, reason_separator) = match i18n::language() {
                i18n::Language::ZhCN => ("、", "；"),
                i18n::Language::EnUS => (", ", "; "),
            };
            if !occupied.is_empty() {
                reasons.push(
                    i18n::t_args(
                        "preferences:controls.quickPasteInUse",
                        &[("keys", &occupied.join(key_separator))],
                    )
                    .to_string(),
                );
            }
            return (!reasons.is_empty()).then(|| reasons.join(reason_separator).into());
        }
        _ => return None,
    };
    shortcut_recorder_problem(id, current, settings, recording == Some(id), cx)
}

/// 偏好设置与首次引导共用的快捷键录制控件外观。
pub(crate) fn shortcut_recorder_button(
    id: &'static str,
    current: &str,
    settings: &Settings,
    recording: bool,
    cx: &App,
) -> Button {
    let problem = shortcut_recorder_problem(id, current, settings, recording, cx);
    let label: gpui::SharedString = if recording {
        i18n::t("preferences:controls.recordShortcut")
    } else if current.trim().is_empty() {
        i18n::t("preferences:controls.shortcutNotSet")
    } else {
        text::format_shortcut(current).into()
    };
    Button::new(format!("shortcut-{id}"), label)
        // 冲突用描边提示，原因在悬停提示和行内说明里：红色实心按钮看起来像「删除」。
        .when(problem.is_some(), |button| button.danger_outline())
        .tooltip(problem.unwrap_or_else(|| i18n::t("preferences:controls.recordShortcut")))
}

impl Preferences {
    pub(super) fn begin_recording(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.recording_panel.is_some() {
            self.finish_panel_recording(cx);
        }
        self.shortcut_conflict = None;
        self.recording = Some(id);
        hotkey::suspend(cx.entity_id(), cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn finish_recording(&mut self, cx: &mut Context<Self>) {
        self.recording = None;
        hotkey::resume(cx.entity_id(), cx);
        cx.notify();
    }

    /// 结束正在进行的全局快捷键或窗口内按键录制。
    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording.is_some() {
            self.finish_recording(cx);
        }
        if self.recording_panel.is_some() {
            self.finish_panel_recording(cx);
        }
    }

    pub(super) fn capture_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.recording else {
            return;
        };
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.finish_recording(cx);
            return;
        }
        if !event.keystroke.modifiers.control
            && !event.keystroke.modifiers.alt
            && !event.keystroke.modifiers.shift
            && !event.keystroke.modifiers.platform
            && matches!(
                event.keystroke.key.to_ascii_lowercase().as_str(),
                "backspace" | "delete"
            )
        {
            self.save_recorded_shortcut(id, String::new(), window, cx);
            return;
        }
        let Some(shortcut) = shortcut_from_keystroke(&event.keystroke) else {
            return;
        };
        if let Some(user) = shortcut_page::global_shortcut_user(id, &shortcut, &self.settings) {
            self.hold_conflict(
                shortcut_page::ShortcutTarget::Global(id),
                shortcut,
                user,
                cx,
            );
            return;
        }
        self.save_recorded_shortcut(id, shortcut, window, cx);
    }

    pub(super) fn save_recorded_shortcut(
        &mut self,
        path_id: &'static str,
        value: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = shortcut_path(path_id) else {
            self.finish_recording(cx);
            return;
        };
        let patch = values::patch(path, json!(value));
        if let Some(core) = core_host::core(cx).cloned() {
            cx.spawn(async move |this, cx| {
                let result = core.update_settings(patch).await;
                let _ = this.update(cx, |this, cx| {
                    this.recording = None;
                    hotkey::resume(cx.entity_id(), cx);
                    match result {
                        Ok(settings) => this.settings = settings,
                        Err(error) => log::error!("shortcut update failed: {error}"),
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            let merged = values::merge(values::to_json(&self.settings), patch);
            if let Ok(settings) = serde_json::from_value(merged) {
                self.settings = settings;
            }
            self.finish_recording(cx);
        }
    }
}
