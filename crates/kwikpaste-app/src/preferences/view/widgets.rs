//! 偏好设置的通用控件与版式：设置行、分组区块、列表磁贴、动作按钮和双击触发控件。

use super::*;

/// 「选择那一侧」下拉框，与 2.1 一样用下拉菜单选择侧边。
pub(in crate::preferences) fn double_tap_side_dropdown(state: &SelectState) -> gpui::AnyElement {
    Select::new(state)
        .width(rems(6.))
        .accessibility_label(i18n::t(
            "preferences:schema.settings.shortcuts.doubleTapSide.title",
        ))
        .into_any_element()
}

/// 双击触发所在的整行控件：左侧「选择那一侧」下拉、右侧修饰键下拉框，同一行并排。
pub(in crate::preferences) fn double_tap_controls(
    side_control: gpui::AnyElement,
    key_control: gpui::AnyElement,
) -> gpui::AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_end()
        .gap(space(2.))
        .child(side_control)
        .child(key_control)
        .into_any_element()
}

/// 分段切换里的一段（同预览窗的文本方式切换）：选中段在亮色里是浮起的白块，暗色里亮一档。
pub(in crate::preferences) fn segment(
    id: impl Into<gpui::ElementId>,
    label: gpui::SharedString,
    selected: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let tokens = theme::semantic(cx);
    let thumb = match theme::appearance(cx) {
        theme::Appearance::Light => tokens.surface.panel,
        theme::Appearance::Dark => tokens.fill.default,
    };

    div()
        .id(id)
        .role(Role::Tab)
        .aria_label(label)
        .aria_selected(selected)
        .flex()
        .items_center()
        .h(space(6.5))
        .gap(space(1.5))
        .px(px_rems(11.))
        .rounded(theme::radius::SM)
        .border_1()
        .border_color(tokens.accent.solid.opacity(0.))
        .kp_text(TextSize::Sm)
        .cursor_pointer()
        .focus_visible(|style| {
            style
                .border_color(tokens.accent.solid)
                .text_color(tokens.accent.text)
        })
        .map(|segment| {
            if selected {
                segment
                    .bg(thumb)
                    .shadow(tokens.shadow.card.to_vec())
                    .text_color(tokens.text.primary)
            } else {
                segment
                    .text_color(tokens.text.secondary)
                    .focus(|style| style.border_color(tokens.accent.solid))
                    .hover(|style| style.text_color(tokens.text.primary))
            }
        })
}

/// 弹框里竖排的一个表单项：正文字号的灰色标题，下面是控件。
pub(in crate::preferences) fn form_field(
    label: gpui::SharedString,
    control: gpui::AnyElement,
    tokens: &SemanticTokens,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(space(2.))
        .child(
            div()
                .kp_text(TextSize::Sm)
                .text_color(tokens.text.secondary)
                .child(label),
        )
        .child(control)
}

/// 设置行里的列表块（采集顺序、清理规则）：嵌在分组卡片里，只有细边框和小圆角、沿用卡片的底色
/// （铺不透明的面板色在系统材质上会比卡片更深），行间细分隔线由调用方画。
pub(in crate::preferences) fn list_tile(tokens: &SemanticTokens) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .overflow_hidden()
        .rounded(theme::radius::LG)
        .border_1()
        .border_color(tokens.border.subtle)
}

/// 规则列表还空着时的占位：虚线框里一句灰字，不像一个待填的输入框。
pub(in crate::preferences) fn empty_tile(
    text: gpui::SharedString,
    tokens: &SemanticTokens,
) -> gpui::AnyElement {
    div()
        .w_full()
        .px(space(3.))
        .py(space(3.))
        .rounded(theme::radius::LG)
        .border_1()
        .border_dashed()
        .border_color(tokens.border_disabled)
        .kp_text(TextSize::Xs)
        .text_color(tokens.text.muted)
        .child(text)
        .into_any_element()
}

/// 设置行右侧下拉框、数字框、文本框的统一宽度，右边缘和左边缘都对齐。
pub(in crate::preferences) const CONTROL_WIDTH: Rems = Rems(12.);

/// 快捷键区的下拉框统一用常规宽度，与「选择那一侧」一致，避免占用过多横向空间。
pub(in crate::preferences) fn shortcut_select_width(id: &str) -> Rems {
    if id.starts_with("shortcuts.") {
        rems(9.)
    } else {
        CONTROL_WIDTH
    }
}

/// 设置行的外框：左右内边距、最小高度一致，行与行之间一条细分隔线（分组第一行上方不画）。
pub(in crate::preferences) fn row_frame(first: bool, tokens: &SemanticTokens) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(space(4.))
        .py(space(3.))
        .min_h(rems(3.5))
        .when(!first, |row| {
            row.border_t_1().border_color(tokens.border.divider)
        })
}

/// 设置行左侧的标题和说明。
pub(in crate::preferences) fn row_label(
    title: gpui::SharedString,
    description: gpui::SharedString,
    tokens: &SemanticTokens,
) -> gpui::Div {
    // 渐隐目标色与内容区底色一致（浅色用 window，深色用 panel，与 content_background 同源）。
    let fade_into = if tokens.surface.window.l > tokens.text.primary.l {
        tokens.surface.window
    } else {
        tokens.surface.panel
    }
    .alpha(1.);
    div()
        .flex()
        .flex_col()
        .gap(space(0.5))
        .flex_1()
        .min_w_0()
        .when(!title.is_empty(), |label| {
            label.child(row_text(
                title,
                TextSize::Sm,
                tokens.text.primary,
                fade_into,
            ))
        })
        .when(!description.is_empty(), |label| {
            label.child(row_text(
                description,
                TextSize::Xs,
                tokens.text.secondary,
                fade_into,
            ))
        })
}

/// 设置行里的一行文字：单行截断，仅在超出实际可用宽度时末端渐隐到 `fade_into`。
fn row_text(
    text: gpui::SharedString,
    size: TextSize,
    color: Hsla,
    fade_into: Hsla,
) -> gpui::AnyElement {
    let fade_width = space(8.);
    let line_height = size.line_height();

    gpui::container_query(move |bounds, window, _cx| {
        let run = gpui::TextRun {
            len: text.len(),
            font: window.text_style().font(),
            ..gpui::TextRun::default()
        };
        let text_width = window
            .text_system()
            .layout_line(
                &text,
                size.font_size().to_pixels(window.rem_size()),
                &[run],
                None,
            )
            .width
            .as_f32();

        div()
            .relative()
            .w_full()
            .h_full()
            .whitespace_nowrap()
            .overflow_hidden()
            .kp_text(size)
            .text_color(color)
            .child(text.clone())
            .when(text_width > bounds.width.as_f32(), |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(fade_width)
                        .bg(gpui::linear_gradient(
                            90.,
                            gpui::linear_color_stop(fade_into.opacity(0.), 0.),
                            gpui::linear_color_stop(fade_into, 1.),
                        )),
                )
            })
            .into_any_element()
    })
    .w_full()
    .h(line_height)
    .into_any_element()
}

/// 在完整设置行下面展示同一条错误提示；引导窗的可滚动设置列表也复用它。
pub(in crate::preferences) fn row_with_shortcut_feedback(
    row: gpui::AnyElement,
    setting: &Setting,
    settings: &Settings,
    recording: Option<&'static str>,
    cx: &App,
) -> gpui::AnyElement {
    let Some(problem) = shortcut_setting_problem(setting.id, settings, recording, cx) else {
        return row;
    };
    let tokens = theme::semantic(cx);
    div()
        .flex()
        .flex_col()
        .w_full()
        .child(row)
        .child(
            div()
                .kp_text(TextSize::Xs)
                .text_color(tokens.status.danger.solid)
                .px(space(1.))
                .pb(space(2.5))
                .when(setting.parent.is_some(), |note| note.pl(space(5.)))
                .child(problem),
        )
        .into_any_element()
}

/// 一整行设置：标题、说明和右侧控件。
pub(in crate::preferences) fn setting_row(
    first: bool,
    title: gpui::SharedString,
    description: gpui::SharedString,
    control: Option<gpui::AnyElement>,
    tokens: &SemanticTokens,
) -> gpui::AnyElement {
    row_frame(first, tokens)
        .child(row_label(title, description, tokens))
        .children(control.map(|control| {
            div()
                .flex()
                .flex_none()
                .max_w_full()
                .flex_wrap()
                .items_center()
                .gap(space(2.))
                .child(control)
        }))
        .into_any_element()
}

/// 分组里的一句说明（空状态、提示、出错）：没有控件，字号与说明一致。
pub(in crate::preferences) fn note_row(
    first: bool,
    text: gpui::SharedString,
    color: Hsla,
    tokens: &SemanticTokens,
) -> gpui::AnyElement {
    row_frame(first, tokens)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .kp_text(TextSize::Sm)
                .text_color(color)
                .child(text),
        )
        .into_any_element()
}

/// 根据本地化后的名称去重。同名分组在普通页省略，搜索时仍保留一次来源名称。
pub(in crate::preferences) fn section_heading(
    tab: &str,
    section: SharedString,
    searching: bool,
    show_titles: bool,
) -> Option<SharedString> {
    if tab == section.as_ref() {
        return searching.then_some(section);
    }
    if searching {
        return Some(i18n::t_args(
            "preferences:search.group",
            &[("tab", tab), ("section", &section)],
        ));
    }
    show_titles.then_some(section)
}

/// 组标题和附属操作共用基线。标题在框外，和可操作的设置行分开。
pub(in crate::preferences) fn section_header(
    title: SharedString,
    action: Option<gpui::AnyElement>,
    tokens: &SemanticTokens,
) -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(space(2.))
        .min_h(space(6.))
        .child(
            div()
                .id(SharedString::from(format!("preferences-heading-{title}")))
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(title.clone())
                .min_w_0()
                .text_size(px_rems(15.))
                .line_height(space(5.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(tokens.text.primary)
                .child(title),
        )
        .children(action)
}

/// 组内留白用逻辑像素，放大字号时给控件保留可用行宽。
pub(in crate::preferences) const SECTION_INSET: gpui::Pixels = px(16.);

/// 一个功能组只画一次轮廓。子行的分隔线留在内边距内，焦点和悬停也不越过组边界。
pub(in crate::preferences) fn section_body(tokens: &SemanticTokens) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .rounded(space(2.5))
        .border_1()
        .border_color(tokens.border.default)
        .bg(tokens.surface.raised)
        .px(SECTION_INSET)
}

pub(in crate::preferences) fn section_block(
    title: Option<SharedString>,
    action: Option<gpui::AnyElement>,
    rows: Vec<gpui::AnyElement>,
    tokens: &SemanticTokens,
) -> gpui::AnyElement {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .gap(space(2.))
        .when_some(title, |section, title| {
            section.child(section_header(title, action, tokens))
        })
        .when(!rows.is_empty(), |section| {
            section.child(section_body(tokens).children(rows))
        })
        .into_any_element()
}

impl Preferences {
    /// 操作按钮的文字取设置项的 `controlLabel`，没有时显示“打开”；危险操作用红色描边按钮。
    pub(super) fn render_action(
        &self,
        id: &'static str,
        danger: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let label = match id {
            "capture.order" | "history.rules" => {
                i18n::t(&format!("preferences:schema.settings.{id}.title"))
            }
            _ => {
                let label =
                    text::optional(&format!("preferences:schema.settings.{id}.controlLabel"));
                if label.is_empty() {
                    i18n::t("common:actions.open")
                } else {
                    label
                }
            }
        };
        let entity = cx.entity().downgrade();
        let cleanup_action = matches!(
            id,
            "history.cleanupStatus"
                | "localData.cleanCache"
                | "localData.missingFiles"
                | "localData.clearHistory"
        );
        let label = self.changes.action_label(id, label);
        Button::new(format!("action-{id}"), label)
            .disabled(cleanup_action && self.changes.pending())
            .when(danger, |button| button.danger_outline())
            .on_click(move |_, window, cx| {
                let Some(entity) = entity.upgrade() else {
                    return;
                };
                entity.update(cx, |this, cx| match id {
                    "copy.sound.custom" | "paste.sound.custom" => {
                        this.pick_custom_sound(id == "paste.sound.custom", window, cx);
                    }
                    "backup.export" => this.open_export(ExportKind::Backup, window, cx),
                    "backup.importHistory" => this.import_backup(window, cx),
                    "localData.cleanCache" | "localData.missingFiles" | "history.cleanupStatus" => {
                        this.clean_up(id, window, cx)
                    }
                    "localData.clearHistory" => this.clear_history(window, cx),
                    "localData.dataDirectory" => this.open_directory(PreferenceDirectory::Data, cx),
                    "localData.logDirectory" => this.open_directory(PreferenceDirectory::Logs, cx),
                    "actions.visible" => {
                        this.open_action_visibility(window, cx);
                        cx.notify();
                    }
                    "control.reopenOnboarding" => {
                        if let Err(error) = crate::preferences::open_onboarding(cx) {
                            log::warn!("could not reopen onboarding: {error:#}");
                        }
                    }
                    "about.checkUpdates" => crate::platform::updater::check_now(cx),
                    "about.website" => cx.open_url(text::WEBSITE_URL),
                    "about.github" => cx.open_url(text::REPOSITORY_URL),
                    "diagnostics.reportProblem" => this.report_problem(window, cx),
                    "diagnostics.resetPreferences" => this.reset_preferences(window, cx),
                    _ => log::info!("preferences action requested: {id}"),
                });
            })
            .into_any_element()
    }

    /// 删除自定义提示音 WAV，仅在该提示音已配置自定义文件时显示。
    pub(super) fn render_delete_sound(
        &self,
        id: &'static str,
        paste: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let entity = cx.entity().downgrade();
        Button::new(format!("delete-{id}"), i18n::t("common:actions.delete"))
            .danger_outline()
            .on_click(move |_, _, cx| {
                let Some(entity) = entity.upgrade() else {
                    return;
                };
                entity.update(cx, |this, cx| this.delete_custom_sound(paste, cx));
            })
            .into_any_element()
    }
}
