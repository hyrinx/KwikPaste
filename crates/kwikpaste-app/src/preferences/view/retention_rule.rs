//! 清理规则编辑弹框与采集顺序的拖放排序。

use super::*;

#[derive(Clone, Copy)]
pub(super) struct CaptureOrderDrag {
    pub(super) kind: CaptureKind,
}

pub(super) struct CaptureOrderPreview {
    pub(super) kind: CaptureKind,
    pub(super) bounds: Bounds<Pixels>,
}

impl Render for CaptureOrderPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let kind = self.kind;
        sortable::drag_card(tokens, self.bounds)
            .child(PrefIcon::Grip.view(rems(1.), tokens.text.faint))
            .child(capture_kind_icon(kind).view(rems(1.), tokens.accent.solid))
            .child(capture_kind_label(kind))
    }
}

/// 移动而不是交换两项，保证被跨过的格式保持原来的相对顺序。
pub(super) fn reorder_capture_kinds(
    order: &mut Vec<CaptureKind>,
    kind: CaptureKind,
    target: usize,
) -> bool {
    let Some(index) = order.iter().position(|candidate| *candidate == kind) else {
        return false;
    };
    if target >= order.len() || index == target {
        return false;
    }
    let kind = order.remove(index);
    order.insert(target, kind);
    true
}

struct RetentionRuleEditor {
    categories: Vec<ContentCategory>,
    min_size: NumberInputState,
    sensitive_only: bool,
    unused_only: bool,
    keep_value: NumberInputState,
    keep_unit: SelectState,
    _min_size_subscription: Subscription,
}

impl RetentionRuleEditor {
    fn new(rule: &RetentionRule, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let keep_value = NumberInputState::new(
            u64::from(rule.keep.value),
            0,
            u64::from(u32::MAX),
            window,
            cx,
        );
        let keep_unit = SelectState::new(
            retention_unit_options(),
            Some(retention_unit_key(rule.keep.unit)),
            window,
            cx,
        );
        let min_size = NumberInputState::new(
            u64::from(rule.min_size_kb),
            0,
            u64::from(u32::MAX),
            window,
            cx,
        );
        let min_size_subscription = min_size.on_commit(window, cx, |_, _, _, cx| cx.notify());
        Self {
            categories: rule.categories.clone(),
            min_size,
            sensitive_only: rule.sensitive_only,
            unused_only: rule.unused_only,
            keep_value,
            keep_unit,
            _min_size_subscription: min_size_subscription,
        }
    }

    fn to_rule(&self, base: &RetentionRule, cx: &App) -> RetentionRule {
        let mut rule = base.clone();
        rule.categories = self.categories.clone();
        rule.min_size_kb = self.min_size.clamped(cx) as u32;
        rule.sensitive_only = self.sensitive_only;
        rule.unused_only = self.unused_only;
        rule.keep.value = self.keep_value.clamped(cx) as u32;
        rule.keep.unit = self
            .keep_unit
            .selected_value(cx)
            .map(|value| retention_unit_from_key(value.as_ref()))
            .unwrap_or(RetentionUnit::Forever);
        rule
    }
}

impl Render for RetentionRuleEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let entity = cx.entity().downgrade();
        let keep_forever = self
            .keep_unit
            .selected_value(cx)
            .is_some_and(|value| value.as_ref() == "forever");
        let min_size_kb = self.min_size.clamped(cx);
        let files_no_size = min_size_kb > 0 && self.categories.contains(&ContentCategory::Files);
        let categories = ContentCategory::ALL.into_iter().map(|category| {
            let checked = self.categories.contains(&category);
            let entity = entity.clone();
            Checkbox::new(format!("retention-category-{category:?}"))
                .label(category_label(category))
                .checked(checked)
                .on_change(move |checked, _, cx| {
                    if let Some(entity) = entity.upgrade() {
                        entity.update(cx, |editor, cx| {
                            if checked {
                                if !editor.categories.contains(&category) {
                                    editor.categories.push(category);
                                }
                            } else {
                                editor.categories.retain(|item| *item != category);
                            }
                            cx.notify();
                        });
                    }
                })
        });
        let condition_entity = cx.entity().downgrade();
        let sensitive = Checkbox::new("retention-sensitive")
            .label(i18n::t("preferences:retentionRules.form.sensitiveOnly"))
            .checked(self.sensitive_only)
            .on_change(move |checked, _, cx| {
                if let Some(entity) = condition_entity.upgrade() {
                    entity.update(cx, |editor, cx| {
                        editor.sensitive_only = checked;
                        cx.notify();
                    });
                }
            });
        let unused_entity = cx.entity().downgrade();
        let unused = Checkbox::new("retention-unused")
            .label(i18n::t("preferences:retentionRules.form.unusedOnly"))
            .checked(self.unused_only)
            .on_change(move |checked, _, cx| {
                if let Some(entity) = unused_entity.upgrade() {
                    entity.update(cx, |editor, cx| {
                        editor.unused_only = checked;
                        cx.notify();
                    });
                }
            });
        // 竖排的表单项（同新增分组弹框）：标题在上、控件在下，项与项之间 16 px。
        div()
            .flex()
            .flex_col()
            .gap(space(4.))
            .pb(space(1.))
            .child(form_field(
                i18n::t("preferences:retentionRules.form.categories"),
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x_4()
                    .gap_y_2()
                    .children(categories)
                    .into_any_element(),
                tokens,
            ))
            .child(form_field(
                i18n::t("preferences:retentionRules.form.minSize"),
                div()
                    .flex()
                    .flex_col()
                    .gap(space(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(space(2.))
                            .child(
                                NumberInput::new(&self.min_size)
                                    .width(CONTROL_WIDTH)
                                    .suffix("KB"),
                            )
                            .when(min_size_kb == 0, |row| {
                                row.child(
                                    div()
                                        .kp_text(TextSize::Xs)
                                        .text_color(tokens.text.muted)
                                        .child(i18n::t(
                                            "preferences:retentionRules.form.minSizePlaceholder",
                                        )),
                                )
                            }),
                    )
                    .when(files_no_size, |field| {
                        field.child(
                            div()
                                .kp_text(TextSize::Xs)
                                .text_color(tokens.text.muted)
                                .child(i18n::t("preferences:retentionRules.form.filesNoSize")),
                        )
                    })
                    .into_any_element(),
                tokens,
            ))
            .child(form_field(
                i18n::t("preferences:retentionRules.form.conditions"),
                div()
                    .flex()
                    .flex_col()
                    .gap(space(2.))
                    .child(sensitive)
                    .child(unused)
                    .into_any_element(),
                tokens,
            ))
            .child(form_field(
                i18n::t("preferences:retentionRules.form.keep"),
                div()
                    .flex()
                    .flex_col()
                    .gap(space(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(space(2.))
                            .when(!keep_forever, |row| {
                                row.child(NumberInput::new(&self.keep_value).width(rems(6.)))
                            })
                            .child(Select::new(&self.keep_unit).width(rems(8.))),
                    )
                    .child(
                        div()
                            .kp_text(TextSize::Xs)
                            .text_color(tokens.text.muted)
                            .child(i18n::t("preferences:retentionRules.form.keepHint")),
                    )
                    .into_any_element(),
                tokens,
            ))
    }
}

impl Preferences {
    pub(super) fn open_retention_rule_editor(
        &self,
        index: Option<usize>,
        base: RetentionRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| RetentionRuleEditor::new(&base, window, cx));
        let title_key = if index.is_some() {
            "preferences:retentionRules.form.titleEdit"
        } else {
            "preferences:retentionRules.form.titleCreate"
        };
        let content = editor.clone();
        let answer = form_dialog(
            DialogSpec::new(i18n::t(title_key))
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
                let Some(rule) = cx.update(|_, cx| editor.read(cx).to_rule(&base, cx)).ok() else {
                    return;
                };
                let _ = entity.update(cx, |this, cx| {
                    let mut rules = this.settings.clipboard.history.rules.clone();
                    if let Some(index) = index {
                        if let Some(current) = rules.get_mut(index).filter(|item| **item == base) {
                            *current = rule;
                        } else {
                            return;
                        }
                    } else {
                        rules.insert(0, rule);
                    }
                    this.update_retention_rules(rules, cx);
                });
            })
            .detach();
    }
}
