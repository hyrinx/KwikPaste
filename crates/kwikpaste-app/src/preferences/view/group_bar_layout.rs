//! 「收藏 > 分组」：左右并列管理内置与自定义分组，拖动排序与勾选显隐即时生效。

use std::{rc::Rc, sync::Arc};

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, div, px, rems,
};
use kwikpaste_core::settings::GroupBarEntry;
use kwikpaste_ui::{
    Button, Checkbox, Icon, IconName, KpStyled as _,
    theme::{self, SemanticTokens, TextSize, px_rems, radius, space},
};
use serde_json::json;

use super::{Preferences, values};
use crate::{
    clipboard::{
        source::ClipboardSource,
        view::{group_bar_glyph, group_dialogs, group_dialogs::GroupManager},
    },
    i18n::t,
};

#[derive(Clone, Copy)]
struct BuiltinDrag {
    entry: GroupBarEntry,
}

struct BuiltinPreview {
    icon: IconName,
    label: SharedString,
}

impl Render for BuiltinPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        div()
            .flex()
            .items_center()
            .gap(space(2.))
            .h(space(8.))
            .px(space(3.))
            .rounded(radius::MD)
            .border_1()
            .border_color(tokens.accent.solid)
            .bg(tokens.surface.raised)
            .shadow(tokens.shadow.overlay.to_vec())
            .kp_text(TextSize::Sm)
            .text_color(tokens.text.primary)
            .child(
                Icon::new(self.icon)
                    .size(rems(1.))
                    .color(tokens.text.secondary),
            )
            .child(self.label.clone())
    }
}

pub(super) struct GroupBarLayout {
    order: Vec<GroupBarEntry>,
    enabled: Vec<GroupBarEntry>,
    custom: Entity<GroupManager>,
    preferences: WeakEntity<Preferences>,
}

impl GroupBarLayout {
    /// `order` 是完整的内置顺序，`enabled` 是实际写入设置的显隐列表。
    pub(super) fn new(
        order: Vec<GroupBarEntry>,
        enabled: Vec<GroupBarEntry>,
        source: Arc<dyn ClipboardSource>,
        preferences: WeakEntity<Preferences>,
        cx: &mut App,
    ) -> Entity<Self> {
        let on_changed: group_dialogs::Changed = Rc::new(|_, _| {});
        let custom = GroupManager::embedded(Vec::new(), source.clone(), on_changed, cx);

        let weak_custom = custom.downgrade();
        cx.spawn(async move |cx| {
            let Ok(groups) = source.groups().await else {
                log::warn!("could not load groups for group bar layout");
                return;
            };
            weak_custom
                .update(cx, |manager, cx| manager.set_groups(groups, cx))
                .ok();
        })
        .detach();

        cx.new(|_| Self {
            order,
            enabled,
            custom,
            preferences,
        })
    }

    fn toggle(&mut self, entry: GroupBarEntry, checked: bool, cx: &mut Context<Self>) {
        if checked {
            if !self.enabled.contains(&entry) {
                self.enabled.push(entry);
            }
        } else {
            self.enabled.retain(|candidate| *candidate != entry);
        }
        self.reorder_enabled();
        self.publish(cx);
    }

    fn move_to(&mut self, entry: GroupBarEntry, target: usize, cx: &mut Context<Self>) {
        let Some(index) = self.order.iter().position(|candidate| *candidate == entry) else {
            return;
        };
        if index == target || target >= self.order.len() {
            return;
        }
        let entry = self.order.remove(index);
        self.order.insert(target, entry);
        self.reorder_enabled();
        self.publish(cx);
    }

    fn reorder_enabled(&mut self) {
        self.enabled.retain(|entry| self.order.contains(entry));
        self.enabled.sort_by_key(|entry| {
            self.order
                .iter()
                .position(|candidate| candidate == entry)
                .unwrap_or(usize::MAX)
        });
    }

    fn publish(&self, cx: &mut Context<Self>) {
        let patch = values::patch("clipboard.window.groupBar", json!(self.enabled));
        let _ = self
            .preferences
            .update(cx, |this, cx| this.apply_patch(patch, cx));
        cx.notify();
    }

    fn column(
        &self,
        title: SharedString,
        content: impl IntoElement,
        tokens: &SemanticTokens,
    ) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(space(2.))
            .child(
                div()
                    .kp_text(TextSize::Xs)
                    .text_color(tokens.text.muted)
                    .child(title),
            )
            .child(content)
    }
}

impl Render for GroupBarLayout {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let enabled = self.enabled.clone();
        let adder = self.custom.downgrade();
        let title = t("preferences:schema.settings.organizing.groupBarLayout.title");
        let description = t("preferences:schema.settings.organizing.groupBarLayout.description");
        let rows = self.order.iter().enumerate().map(|(index, entry)| {
            let entry = *entry;
            let checked = enabled.contains(&entry);
            let (icon, label) = group_bar_glyph(entry);
            let toggler = cx.entity().downgrade();
            let label_entity = cx.entity().downgrade();

            div()
                .id(SharedString::from(format!("group-bar-builtin-{index}")))
                .flex()
                .items_center()
                .gap(space(2.))
                .h(space(9.))
                .pl(space(1.))
                .pr(space(1.))
                .rounded(radius::MD)
                .hover(|style| style.bg(tokens.fill.faint))
                .on_drag(BuiltinDrag { entry }, |dragged, _, _, cx| {
                    let (icon, label) = group_bar_glyph(dragged.entry);
                    cx.new(|_| BuiltinPreview { icon, label })
                })
                .drag_over::<BuiltinDrag>(move |style, _, _, _| style.bg(tokens.accent.subtle))
                .on_drop(cx.listener(move |this, dragged: &BuiltinDrag, _, cx| {
                    this.move_to(dragged.entry, index, cx);
                }))
                .child(
                    div()
                        .flex_none()
                        .cursor_grab()
                        .text_color(tokens.text.faint)
                        .child(Icon::new(IconName::GripVertical).size(rems(0.875))),
                )
                .child(
                    Checkbox::new(SharedString::from(format!(
                        "group-bar-builtin-check-{index}"
                    )))
                    .checked(checked)
                    .accessibility_label(label.clone())
                    .on_change(move |checked, _, cx| {
                        if let Some(entity) = toggler.upgrade() {
                            entity.update(cx, |this, cx| this.toggle(entry, checked, cx));
                        }
                    }),
                )
                .child(Icon::new(icon).size(rems(1.)).color(tokens.text.secondary))
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "group-bar-builtin-label-{index}"
                        )))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .kp_text(TextSize::Sm)
                        .text_color(if checked {
                            tokens.text.primary
                        } else {
                            tokens.text.secondary
                        })
                        .on_click(move |_, _, cx| {
                            if let Some(entity) = label_entity.upgrade() {
                                entity.update(cx, |this, cx| {
                                    let checked = !this.enabled.contains(&entry);
                                    this.toggle(entry, checked, cx);
                                });
                            }
                        })
                        .child(label),
                )
                .into_any_element()
        });

        let builtin = div()
            .flex()
            .flex_col()
            .gap(space(0.5))
            .children(rows)
            .into_any_element();
        let custom = div().child(self.custom.clone()).into_any_element();

        div()
            .flex()
            .flex_col()
            .gap(space(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(space(3.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(space(0.5))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px_rems(15.))
                                    .line_height(space(5.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(tokens.text.primary)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .kp_text(TextSize::Xs)
                                    .text_color(tokens.text.secondary)
                                    .child(description),
                            ),
                    )
                    .child(
                        Button::new("group-bar-layout-add", t("preferences:groupBarLayout.add"))
                            .on_click(move |_, window, cx| {
                                adder
                                    .update(cx, |manager, cx| manager.open_editor(None, window, cx))
                                    .ok();
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_stretch()
                    .child(div().flex_1().min_w_0().pr(space(4.)).child(self.column(
                        t("preferences:groupBarLayout.builtin"),
                        builtin,
                        tokens,
                    )))
                    .child(div().flex_none().w(px(1.)).bg(tokens.border.divider))
                    .child(div().flex_1().min_w_0().pl(space(4.)).child(self.column(
                        t("preferences:groupBarLayout.custom"),
                        custom,
                        tokens,
                    ))),
            )
    }
}
