//! 收录页的设置控件：采集类型与顺序、自动保留规则、快捷动作可见性与应用排除。

use super::*;

impl Preferences {
    /// 拖放按当前位置移入目标行；未启用的格式仍保留在顺序中，避免开关采集类型时丢失位置。
    pub(super) fn move_capture_kind_to(
        &mut self,
        kind: CaptureKind,
        target: usize,
        cx: &mut Context<Self>,
    ) {
        let mut order = self.settings.clipboard.capture.ordered_kinds();
        if !reorder_capture_kinds(&mut order, kind, target) {
            return;
        }
        match serde_json::to_value(order) {
            Ok(value) => self.update("clipboard.capture.order", value, cx),
            Err(error) => log::warn!("could not encode capture order: {error}"),
        }
    }

    /// 打开快捷动作排序弹框，保存时一次写回顺序和勾选项。
    pub(super) fn open_action_visibility(&self, window: &mut Window, cx: &mut Context<Self>) {
        let content = &self.settings.clipboard.content;
        self.open_checklist(
            i18n::t("preferences:schema.settings.actions.visible.title"),
            normalized_order(
                &content.item_action_order,
                &Content::default().item_action_order,
            ),
            content.item_actions.clone(),
            |order, enabled| {
                values::merge(
                    values::patch("clipboard.content.itemActionOrder", json!(order)),
                    values::patch("clipboard.content.itemActions", json!(enabled)),
                )
            },
            window,
            cx,
        );
    }

    pub(super) fn add_retention_rule(&self, window: &mut Window, cx: &mut Context<Self>) {
        let rules = &self.settings.clipboard.history.rules;
        let id = (1..=rules.len() + 1)
            .map(|index| format!("custom-{index}"))
            .find(|candidate| !rules.iter().any(|rule| rule.id == *candidate))
            .unwrap_or_else(|| format!("custom-{}", rules.len() + 1));
        let mut rule = RetentionRule {
            id,
            enabled: true,
            keep: kwikpaste_core::settings::Retention {
                value: 7,
                unit: RetentionUnit::Days,
            },
            ..RetentionRule::default()
        };
        rule.categories = Vec::new();
        self.open_retention_rule_editor(None, rule, window, cx);
    }

    pub(super) fn update_retention_rules(
        &mut self,
        rules: Vec<RetentionRule>,
        cx: &mut Context<Self>,
    ) {
        match serde_json::to_value(rules) {
            Ok(value) => self.update("clipboard.history.rules", value, cx),
            Err(error) => log::warn!("could not encode retention rules: {error}"),
        }
    }

    pub(super) fn edit_retention_rule(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rule) = self.settings.clipboard.history.rules.get(index).cloned() else {
            return;
        };
        self.open_retention_rule_editor(Some(index), rule, window, cx);
    }

    pub(super) fn render_capture_order(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tokens = theme::semantic(cx);
        let order = self.settings.clipboard.capture.ordered_kinds();
        let rows = order.iter().enumerate().map(|(index, kind)| {
            let kind = *kind;
            let label = capture_kind_label(kind);
            let icon = capture_kind_icon(kind);
            sortable::row(format!("capture-order-{index}"), tokens)
                .when(index > 0, |row| {
                    row.border_t_1().border_color(tokens.border.divider)
                })
                .on_drag_with_bounds(CaptureOrderDrag { kind }, |dragged, bounds, _, _, cx| {
                    cx.new(|_| CaptureOrderPreview {
                        kind: dragged.kind,
                        bounds,
                    })
                })
                .drag_over::<CaptureOrderDrag>(move |style, _, _, _| {
                    sortable::drop_target(style, tokens)
                })
                .on_drop(cx.listener(move |this, dragged: &CaptureOrderDrag, _, cx| {
                    this.move_capture_kind_to(dragged.kind, index, cx);
                }))
                .child(
                    div()
                        .flex_none()
                        .cursor_grab()
                        .child(PrefIcon::Grip.view(rems(1.), tokens.text.faint)),
                )
                .child(icon.view(rems(1.), tokens.text.secondary))
                .child(div().flex_1().kp_text(TextSize::Sm).child(label))
                .into_any_element()
        });
        list_tile(tokens).children(rows).into_any_element()
    }

    pub(super) fn render_retention_rules(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let entity = cx.entity().downgrade();
        let tokens = theme::semantic(cx);
        let rules = &self.settings.clipboard.history.rules;
        let rows = rules.iter().enumerate().map(|(index, rule)| {
            let rule_id = rule.id.clone();
            let up = entity.clone();
            let down = entity.clone();
            let remove = entity.clone();
            let enabled = rule.enabled;
            let summary = retention_rule_summary(rule);
            let keep = retention_label(rule.keep.value, rule.keep.unit);
            div()
                .flex()
                .items_center()
                .gap(space(2.))
                .px(space(3.))
                .py(space(2.))
                .when(index > 0, |row| {
                    row.border_t_1().border_color(tokens.border.divider)
                })
                .child(
                    Switch::new(format!("retention-enabled-{index}"))
                        .small()
                        .checked(enabled)
                        .disabled(self.changes.pending())
                        .accessibility_label(summary.clone())
                        .on_change({
                            let entity = entity.clone();
                            let id = rule_id.clone();
                            move |checked, _, cx| {
                                if let Some(entity) = entity.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        let mut next =
                                            this.settings.clipboard.history.rules.clone();
                                        if let Some(rule) =
                                            next.iter_mut().find(|rule| rule.id == id)
                                        {
                                            rule.enabled = checked;
                                        }
                                        this.update_retention_rules(next, cx);
                                    });
                                }
                            }
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(space(0.5))
                        .flex_1()
                        .child(div().kp_text(TextSize::Sm).child(summary))
                        .child(
                            div()
                                .kp_text(TextSize::Xs)
                                .text_color(tokens.text.muted)
                                .child(if enabled {
                                    keep
                                } else {
                                    i18n::t("preferences:retentionRules.disabled")
                                }),
                        ),
                )
                .child(
                    Button::new(
                        format!("retention-up-{index}"),
                        i18n::t("preferences:retentionRules.moveUp"),
                    )
                    .small()
                    .ghost()
                    .disabled(self.changes.pending() || index == 0)
                    .on_click(move |_, _, cx| {
                        if let Some(entity) = up.upgrade() {
                            entity.update(cx, |this, cx| {
                                let mut next = this.settings.clipboard.history.rules.clone();
                                if index > 0 {
                                    next.swap(index, index - 1);
                                    this.update_retention_rules(next, cx);
                                }
                            });
                        }
                    }),
                )
                .child(
                    Button::new(
                        format!("retention-down-{index}"),
                        i18n::t("preferences:retentionRules.moveDown"),
                    )
                    .small()
                    .ghost()
                    .disabled(self.changes.pending() || index + 1 >= rules.len())
                    .on_click(move |_, _, cx| {
                        if let Some(entity) = down.upgrade() {
                            entity.update(cx, |this, cx| {
                                let mut next = this.settings.clipboard.history.rules.clone();
                                if index + 1 < next.len() {
                                    next.swap(index, index + 1);
                                    this.update_retention_rules(next, cx);
                                }
                            });
                        }
                    }),
                )
                .child(
                    Button::new(
                        format!("retention-edit-{index}"),
                        i18n::t("preferences:retentionRules.edit"),
                    )
                    .small()
                    .ghost()
                    .disabled(self.changes.pending())
                    .on_click({
                        let entity = entity.clone();
                        move |_, window, cx| {
                            if let Some(entity) = entity.upgrade() {
                                entity.update(cx, |this, cx| {
                                    this.edit_retention_rule(index, window, cx);
                                });
                            }
                        }
                    }),
                )
                .child(
                    Button::new(
                        format!("retention-delete-{index}"),
                        i18n::t("preferences:retentionRules.delete"),
                    )
                    .small()
                    .danger_outline()
                    .disabled(self.changes.pending())
                    .on_click(move |_, _, cx| {
                        if let Some(entity) = remove.upgrade() {
                            entity.update(cx, |this, cx| {
                                let next = this
                                    .settings
                                    .clipboard
                                    .history
                                    .rules
                                    .iter()
                                    .filter(|rule| rule.id != rule_id)
                                    .cloned()
                                    .collect();
                                this.update_retention_rules(next, cx);
                            });
                        }
                    }),
                )
                .into_any_element()
        });
        let add = entity.clone();
        // 规则列表与采集顺序同样是浅灰底的列表块；“添加规则”是列表下方按内容宽度的小按钮。
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(space(2.))
            .child(if rules.is_empty() {
                empty_tile(i18n::t("preferences:retentionRules.empty"), tokens)
            } else {
                list_tile(tokens).children(rows).into_any_element()
            })
            .child(
                div().flex().child(
                    Button::new("retention-add", i18n::t("preferences:retentionRules.add"))
                        .small()
                        .with_icon(IconName::Plus)
                        .disabled(self.changes.pending())
                        .on_click(move |_, window, cx| {
                            if let Some(entity) = add.upgrade() {
                                entity.update(cx, |this, cx| this.add_retention_rule(window, cx));
                            }
                        }),
                ),
            )
            .into_any_element()
    }

    /// 应用选择统一内嵌展示：停用快捷键、换行合并、来源排除共用同一套列表，不再弹窗。
    pub(super) fn render_app_exclusion(
        &self,
        setting_id: &'static str,
        _value: Option<serde_json::Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        self.render_inline_apps(setting_id, window, cx)
    }

    /// 采集类型使用五项多选控件，并一次性提交对象补丁。
    pub(super) fn render_capture_kinds(
        &self,
        value: Option<serde_json::Value>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let capture = value.unwrap_or_default();
        let entity = cx.entity().downgrade();
        div()
            .flex()
            .flex_wrap()
            .gap(space(2.))
            .children(values::CAPTURE_KINDS.into_iter().map(|kind| {
                let checked = capture
                    .get(kind)
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let label = i18n::t(&format!("preferences:schema.captureKinds.{kind}"));
                let callback_entity = entity.clone();
                Checkbox::new(format!("capture-kind-{kind}"))
                    .label(label.clone())
                    .accessibility_label(label)
                    .checked(checked)
                    .on_change(move |checked, _, cx| {
                        if let Some(entity) = callback_entity.upgrade() {
                            entity.update(cx, |this, cx| {
                                let current = values::to_json(&this.settings);
                                let selected: Vec<&str> = values::CAPTURE_KINDS
                                    .into_iter()
                                    .filter(|candidate| {
                                        if *candidate == kind {
                                            checked
                                        } else {
                                            values::get(
                                                &current,
                                                format!("clipboard.capture.{candidate}"),
                                            )
                                            .and_then(serde_json::Value::as_bool)
                                            .unwrap_or(false)
                                        }
                                    })
                                    .collect();
                                this.apply_patch(values::capture_kinds_patch(&selected), cx);
                            });
                        }
                    })
            }))
            .into_any_element()
    }

    pub(super) fn render_retention(&self, cx: &App) -> gpui::AnyElement {
        let Some(value_state) = self.number_inputs.get("history.retention.value") else {
            return div().into_any_element();
        };
        let Some(unit_state) = self.selects.get("history.retention.unit") else {
            return div().into_any_element();
        };
        let keep_forever = unit_state
            .selected_value(cx)
            .is_some_and(|value| value.as_ref() == "forever");
        // 数值和单位合起来与其他控件同宽；“永久保留”时只剩单位，仍占满这一列。
        div()
            .flex()
            .items_center()
            .gap(space(2.))
            .when(!keep_forever, |row| {
                row.child(
                    NumberInput::new(value_state)
                        .width(rems(4.5))
                        .disabled(self.changes.busy()),
                )
            })
            .child(
                Select::new(unit_state)
                    .disabled(self.changes.busy())
                    .width(if keep_forever {
                        CONTROL_WIDTH
                    } else {
                        rems(7.)
                    })
                    .accessibility_label(i18n::t(
                        "preferences:schema.settings.history.retention.title",
                    )),
            )
            .into_any_element()
    }
}
