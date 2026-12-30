//! 自定义文本规则的列表行、列表外壳、编辑弹框流程与规则 id 分配。

use super::*;
use kwikpaste_core::clipboard::rules::CustomRule;

/// 规则项需要的最小能力：读写稳定 id，切换启用状态。
pub(super) trait RuleItem {
    fn rule_id(&self) -> &str;
    fn set_rule_id(&mut self, id: String);
    fn set_enabled(&mut self, enabled: bool);
}

impl RuleItem for CustomRule {
    fn rule_id(&self) -> &str {
        &self.id
    }

    fn set_rule_id(&mut self, id: String) {
        self.id = id;
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }
}

/// 把弹框保存的规则并进当前规则：编辑时原规则已被删就丢弃这次保存，不让它复活；
/// 新增时取 `prefix` 下最小未占用的编号（沿用已有的 `text-rule-N` 形式）。
/// 返回是否有改动。
pub(super) fn save_rule<T: RuleItem>(
    rules: &mut Vec<T>,
    mut rule: T,
    editing: bool,
    prefix: &str,
) -> bool {
    if editing {
        let Some(current) = rules
            .iter_mut()
            .find(|current| current.rule_id() == rule.rule_id())
        else {
            return false;
        };
        *current = rule;
        return true;
    }

    let count = rules.len();
    let id = (1..=count + 1)
        .map(|i| format!("{prefix}{i}"))
        .find(|id| !rules.iter().any(|rule| rule.rule_id() == *id))
        .unwrap_or_else(|| format!("{prefix}{}", count + 1));
    rule.set_rule_id(id);
    rules.push(rule);
    true
}

/// 修改指定规则的启用状态；找不到这条规则时返回 false。
pub(super) fn set_rule_enabled<T: RuleItem>(rules: &mut [T], id: &str, enabled: bool) -> bool {
    let Some(rule) = rules.iter_mut().find(|rule| rule.rule_id() == id) else {
        return false;
    };
    rule.set_enabled(enabled);
    true
}

/// 删除指定规则；没有这条规则时返回 false。
pub(super) fn remove_rule<T: RuleItem>(rules: &mut Vec<T>, id: &str) -> bool {
    let before = rules.len();
    rules.retain(|rule| rule.rule_id() != id);
    rules.len() != before
}

/// 行内开关状态变更回调。
pub(super) type RuleToggleHandler = Box<dyn Fn(bool, &mut App)>;
/// 行内编辑按钮回调。
pub(super) type RuleEditHandler = Box<dyn Fn(&mut Window, &mut App)>;
/// 规则弹框左下角额外按钮回调。
pub(super) type RuleFooterHandler = Box<dyn Fn(&mut Window, &mut App) -> gpui::AnyElement>;

/// 规则列表一行的内容与回调。
pub(super) struct RuleRow {
    /// 控件 ElementId 前缀，避免不同列表的 id 冲突。
    pub(super) prefix: &'static str,
    pub(super) index: usize,
    pub(super) title: gpui::SharedString,
    pub(super) subtitle: gpui::SharedString,
    pub(super) enabled: bool,
    pub(super) on_toggle: RuleToggleHandler,
    pub(super) on_edit: RuleEditHandler,
    pub(super) on_delete: Box<dyn Fn(&mut App)>,
}

impl RuleRow {
    /// 行布局：启用开关、标题与说明两行文字、编辑与删除按钮；非首行带顶部分隔线。
    pub(super) fn render(self, tokens: &SemanticTokens) -> gpui::Div {
        let Self {
            prefix,
            index,
            title,
            subtitle,
            enabled,
            on_toggle,
            on_edit,
            on_delete,
        } = self;
        let label = title.clone();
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
                Switch::new(format!("{prefix}-enabled-{index}"))
                    .small()
                    .checked(enabled)
                    .accessibility_label(label)
                    .on_change(move |value, _, cx| on_toggle(value, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().kp_text(TextSize::Sm).truncate().child(title))
                    .child(
                        div()
                            .kp_text(TextSize::Xs)
                            .text_color(tokens.text.secondary)
                            .truncate()
                            .child(subtitle),
                    ),
            )
            .child(
                Button::new(
                    format!("{prefix}-edit-{index}"),
                    i18n::t("preferences:ruleList.edit"),
                )
                .small()
                .ghost()
                .on_click(move |_, window, cx| on_edit(window, cx)),
            )
            .child(
                Button::new(
                    format!("{prefix}-delete-{index}"),
                    i18n::t("preferences:ruleList.delete"),
                )
                .small()
                .danger_outline()
                .on_click(move |_, _, cx| on_delete(cx)),
            )
    }
}

/// 规则列表外壳：空态或带分隔线的行列表，下面接「添加规则」按钮；调用方可继续追加说明行。
pub(super) fn rule_list(
    tokens: &SemanticTokens,
    empty: gpui::SharedString,
    rows: Vec<gpui::Div>,
    add: impl IntoElement,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .gap(space(2.))
        .child(if rows.is_empty() {
            empty_tile(empty, tokens)
        } else {
            list_tile(tokens).children(rows).into_any_element()
        })
        .child(div().flex().child(add))
}

/// 规则编辑弹框的通用流程：标题、保存/取消、校验；确认后从编辑器取出规则交给 `save` 写回。
///
/// `validate` 在每次点保存时调用，可同时修改编辑器状态（例如标记已提交以显示错误）。
/// `footer_extra` 是弹框左下角的额外按钮。
#[allow(clippy::too_many_arguments)]
pub(super) fn run_rule_dialog<E, T>(
    parent: WeakEntity<Preferences>,
    title: gpui::SharedString,
    editor: gpui::Entity<E>,
    validate: impl Fn(&mut E, &mut Context<E>) -> bool + 'static,
    footer_extra: Option<RuleFooterHandler>,
    to_rule: impl Fn(&E, &App) -> T + 'static,
    save: impl FnOnce(&mut Preferences, T, &mut Context<Preferences>) + 'static,
    window: &mut Window,
    cx: &mut App,
) where
    E: Render + 'static,
    T: 'static,
{
    let check = editor.clone();
    let mut spec = DialogSpec::new(title)
        .ok_text(i18n::t("common:actions.save"))
        .cancel_text(i18n::t("common:actions.cancel"))
        .validate(move |_, cx| check.update(cx, |editor, cx| validate(editor, cx)));
    if let Some(footer_extra) = footer_extra {
        spec = spec.footer_extra(move |window, cx| footer_extra(window, cx));
    }

    let content = editor.clone();
    let answer = form_dialog(
        spec,
        move |_, _| content.clone().into_any_element(),
        window,
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let Ok(rule) = cx.update(|_, cx| to_rule(editor.read(cx), cx)) else {
                return;
            };
            let _ = parent.update(cx, |this, cx| save(this, rule, cx));
        })
        .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_rules_get_unique_ids_on_save_and_edits_of_deleted_rules_are_dropped() {
        let new_rule = |name: &str| CustomRule {
            id: String::new(),
            name: name.to_owned(),
            pattern: String::new(),
            action: kwikpaste_core::clipboard::rules::RuleAction::Snippet,
            enabled: true,
        };
        let mut rules = Vec::new();
        // 两个同时打开的新增弹框：各自保存时都拿到没用过的 id。
        assert!(save_rule(
            &mut rules,
            new_rule("first"),
            false,
            "text-rule-"
        ));
        assert!(save_rule(
            &mut rules,
            new_rule("second"),
            false,
            "text-rule-"
        ));
        assert_eq!(
            rules
                .iter()
                .map(|rule| rule.id.as_str())
                .collect::<Vec<_>>(),
            ["text-rule-1", "text-rule-2"]
        );

        let mut edited = rules[0].clone();
        edited.name = "edited".to_owned();
        assert!(save_rule(&mut rules, edited, true, "text-rule-"));
        assert_eq!(rules[0].name, "edited");

        let deleted = rules.remove(1);
        assert!(!save_rule(&mut rules, deleted, true, "text-rule-"));
        assert_eq!(rules.len(), 1);
    }

    #[test]
    fn custom_rules_keep_their_id_prefix_and_reuse_the_lowest_free_number() {
        let mut rules = vec![CustomRule {
            id: "text-rule-2".to_owned(),
            name: String::new(),
            pattern: String::new(),
            action: kwikpaste_core::clipboard::rules::RuleAction::Snippet,
            enabled: true,
        }];
        assert!(save_rule(
            &mut rules,
            CustomRule {
                id: String::new(),
                name: "new".to_owned(),
                pattern: String::new(),
                action: kwikpaste_core::clipboard::rules::RuleAction::Snippet,
                enabled: true,
            },
            false,
            "text-rule-"
        ));
        assert_eq!(
            rules
                .iter()
                .map(|rule| rule.id.as_str())
                .collect::<Vec<_>>(),
            ["text-rule-2", "text-rule-1"]
        );
        assert!(set_rule_enabled(&mut rules, "text-rule-2", false));
        assert!(!set_rule_enabled(&mut rules, "missing", true));
        assert!(remove_rule(&mut rules, "text-rule-1"));
        assert!(!remove_rule(&mut rules, "text-rule-1"));
    }
}
