//! 可勾选、可拖动排序的清单弹框：快捷动作、分组栏等顺序类设置共用。

use super::*;

/// 设置里的顺序在前（去重），缺的项按默认顺序补在末尾，弹框始终列出全部项。
pub(super) fn normalized_order<T: Copy + PartialEq>(current: &[T], defaults: &[T]) -> Vec<T> {
    let mut order = Vec::new();
    for item in current.iter().chain(defaults) {
        if !order.contains(item) {
            order.push(*item);
        }
    }
    order
}

/// 排序弹框里的一项：图标和文案。
pub(super) trait ChecklistItem: Copy + PartialEq + 'static {
    fn glyph(self) -> (IconName, SharedString);
}

impl ChecklistItem for ItemAction {
    fn glyph(self) -> (IconName, SharedString) {
        clipboard::view::quick_action_glyph(self)
    }
}

impl ChecklistItem for GroupBarEntry {
    fn glyph(self) -> (IconName, SharedString) {
        clipboard::view::group_bar_glyph(self)
    }
}

#[derive(Clone, Copy)]
struct ChecklistDrag<T> {
    item: T,
}

struct ChecklistPreview {
    icon: IconName,
    label: SharedString,
    bounds: Bounds<Pixels>,
}

impl Render for ChecklistPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let (icon, label) = (self.icon, self.label.clone());
        sortable::drag_card(tokens, self.bounds)
            .child(PrefIcon::Grip.view(rems(1.), tokens.text.faint))
            .child(Icon::new(icon).size(rems(1.)).color(tokens.text.secondary))
            .child(label)
    }
}

struct ChecklistDialog<T> {
    order: Vec<T>,
    enabled: Vec<T>,
}

impl<T: ChecklistItem> ChecklistDialog<T> {
    fn toggle(&mut self, action: T, checked: bool, cx: &mut Context<Self>) {
        if checked {
            if !self.enabled.contains(&action) {
                self.enabled.push(action);
            }
        } else {
            self.enabled.retain(|candidate| *candidate != action);
        }
        cx.notify();
    }

    fn move_to(&mut self, action: T, target: usize, cx: &mut Context<Self>) {
        if target >= self.order.len() {
            return;
        }
        let Some(index) = self.order.iter().position(|candidate| *candidate == action) else {
            return;
        };
        if index == target {
            return;
        }
        let action = self.order.remove(index);
        self.order.insert(target, action);
        cx.notify();
    }
}

impl<T: ChecklistItem> Render for ChecklistDialog<T> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let rows = self.order.iter().enumerate().map(|(index, action)| {
            let action = *action;
            let checked = self.enabled.contains(&action);
            let (icon, label) = action.glyph();
            let entity = cx.entity().downgrade();
            let checkbox_entity = entity.clone();
            let label_entity = entity.clone();
            sortable::row(format!("checklist-{index}"), tokens)
                .when(index > 0, |row| {
                    row.border_t_1().border_color(tokens.border.divider)
                })
                .on_drag_with_bounds(
                    ChecklistDrag { item: action },
                    |dragged, bounds, _, _, cx| {
                        let (icon, label) = dragged.item.glyph();
                        cx.new(|_| ChecklistPreview {
                            icon,
                            label,
                            bounds,
                        })
                    },
                )
                .drag_over::<ChecklistDrag<T>>(move |style, _, _, _| {
                    sortable::drop_target(style, tokens)
                })
                .on_drop(cx.listener(move |this, dragged: &ChecklistDrag<T>, _, cx| {
                    this.move_to(dragged.item, index, cx);
                }))
                .child(
                    div()
                        .flex_none()
                        .cursor_grab()
                        .child(PrefIcon::Grip.view(rems(1.), tokens.text.faint)),
                )
                .child(
                    Checkbox::new(format!("checklist-check-{index}"))
                        .checked(checked)
                        .accessibility_label(label.clone())
                        .on_change(move |checked, _, cx| {
                            if let Some(entity) = checkbox_entity.upgrade() {
                                entity.update(cx, |dialog, cx| dialog.toggle(action, checked, cx));
                            }
                        }),
                )
                .child(Icon::new(icon).size(rems(1.)).color(tokens.text.secondary))
                .child(
                    div()
                        .id(format!("checklist-label-{index}"))
                        .flex_1()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            if let Some(entity) = label_entity.upgrade() {
                                entity.update(cx, |dialog, cx| {
                                    let checked = !dialog.enabled.contains(&action);
                                    dialog.toggle(action, checked, cx);
                                });
                            }
                        })
                        .child(label),
                )
                .into_any_element()
        });
        div()
            .id("checklist")
            .max_h(rems(28.))
            .overflow_y_scroll()
            .child(list_tile(tokens).children(rows))
    }
}

impl Preferences {
    /// 可勾选、可拖动排序的弹框；改动先留在弹框实体里，保存时把完整顺序和按顺序排好的勾选项交给
    /// `save` 生成补丁。
    pub(super) fn open_checklist<T: ChecklistItem>(
        &self,
        title: SharedString,
        order: Vec<T>,
        enabled: Vec<T>,
        save: impl FnOnce(Vec<T>, Vec<T>) -> serde_json::Value + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|_| ChecklistDialog { order, enabled });
        let content = dialog.clone();
        let answer = form_dialog(
            DialogSpec::new(title)
                .ok_text(i18n::t("common:actions.save"))
                .cancel_text(i18n::t("common:actions.cancel")),
            move |_, _| content.clone().into_any_element(),
            window,
            cx,
        );
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if !answer.await.unwrap_or(false) {
                    return;
                }
                let Some((order, enabled)) = cx
                    .update(|_, cx| {
                        let dialog = dialog.read(cx);
                        let enabled = dialog
                            .order
                            .iter()
                            .copied()
                            .filter(|item| dialog.enabled.contains(item))
                            .collect::<Vec<_>>();
                        (dialog.order.clone(), enabled)
                    })
                    .ok()
                else {
                    return;
                };
                let patch = save(order, enabled);
                let _ = entity.update(cx, |this, cx| this.apply_patch(patch, cx));
            })
            .detach();
    }
}
