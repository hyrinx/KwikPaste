//! 按来源应用自动归组：列表沿用文本匹配规则的样式，编辑弹框是分组下拉加应用勾选列表。
use super::*;
use crate::clipboard::{source::Group, view::group_dialogs};
use kwikpaste_core::{
    ops::ClipboardAppView,
    settings::{AutoGroupRule, paths::AUTO_GROUP_RULES},
};

/// 规则行里的应用名：优先取已知应用的名称，取不到时用 exe 文件名或 bundle id。
fn app_label(id: &str, apps: &[ClipboardAppView], canonical: &app_ids::AppCanonical) -> String {
    if let Some(app) = apps
        .iter()
        .find(|app| !app.name.is_empty() && app_ids::same_app_with(canonical, &app.id, id))
    {
        return app.name.clone();
    }
    let tail = id.rsplit(['/', '\\']).next().unwrap_or(id);
    tail.strip_suffix(".exe").unwrap_or(tail).to_owned()
}

impl Preferences {
    fn update_auto_group_rules(&mut self, rules: Vec<AutoGroupRule>, cx: &mut Context<Self>) {
        self.update(AUTO_GROUP_RULES, json!(rules), cx);
    }

    pub(super) fn refresh_auto_group_apps(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.clipboard.auto_group_rules.is_empty() {
            return;
        }
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            match core.list_all_apps().await {
                Ok(apps) => {
                    let _ = this.update(cx, |this, cx| {
                        this.auto_group_apps = apps;
                        cx.notify();
                    });
                }
                Err(error) => log::warn!("auto group apps could not be loaded: {error:#}"),
            }
        })
        .detach();
    }

    /// 先取可选应用（含运行中的）再打开编辑弹框；`existing` 为 `None` 时新增规则。
    fn open_auto_group_rule(
        &self,
        existing: Option<AutoGroupRule>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        let editing = existing.is_some();
        // 新规则的 id 到保存时才分配（见 `save_rule`）：取应用列表期间可能又开了一个弹框。
        let base = existing.unwrap_or_default();
        let groups = self
            .groups
            .iter()
            .map(|group| (group.id.clone(), group.name.clone()))
            .collect();
        let claimed = self.claimed_apps(&base.id);
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                let apps = match core.list_all_apps().await {
                    Ok(apps) => apps,
                    Err(error) => {
                        log::warn!("could not load source apps: {error:#}");
                        return;
                    }
                };
                let _ = cx.update(|window, cx| {
                    open_rule_editor(
                        base, editing, groups, apps, claimed, core, entity, window, cx,
                    );
                });
            })
            .detach();
    }

    /// 别的启用规则已收走的应用及提示：同一应用只按第一条启用且匹配的规则归组。
    fn claimed_apps(&self, editing_id: &str) -> Vec<(String, gpui::SharedString)> {
        self.settings
            .clipboard
            .auto_group_rules
            .iter()
            .filter(|rule| rule.enabled && rule.id != editing_id)
            .flat_map(|rule| {
                let group = self
                    .groups
                    .iter()
                    .find(|group| group.id == rule.group_id)
                    .map_or_else(
                        || text::words("autoGroup", "missingGroup"),
                        |group| group.name.clone().into(),
                    );
                let hint = i18n::t_args("preferences:autoGroup.claimed", &[("group", &group)]);
                rule.app_ids
                    .iter()
                    .map(move |id| (id.clone(), hint.clone()))
            })
            .collect()
    }

    pub(super) fn render_auto_group_rules(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let tokens = theme::semantic(cx);
        let entity = cx.entity().downgrade();
        let canonical = self.app_canonical(cx);
        let rules = &self.settings.clipboard.auto_group_rules;
        let rows = rules
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                let toggle = entity.clone();
                let edit = entity.clone();
                let remove = entity.clone();
                let id = rule.id.clone();
                let delete_id = rule.id.clone();
                let base = rule.clone();
                let group: gpui::SharedString = self
                    .groups
                    .iter()
                    .find(|group| group.id == rule.group_id)
                    .map_or_else(
                        || text::words("autoGroup", "missingGroup"),
                        |group| group.name.clone().into(),
                    );
                let apps = rule
                    .app_ids
                    .iter()
                    .map(|id| app_label(id, &self.auto_group_apps, &canonical))
                    .collect::<Vec<_>>()
                    .join("、");
                rule_list::RuleRow {
                    prefix: "auto-group",
                    index,
                    title: group,
                    subtitle: apps.into(),
                    enabled: rule.enabled,
                    on_toggle: Box::new(move |enabled, cx| {
                        if let Some(entity) = toggle.upgrade() {
                            entity.update(cx, |this, cx| {
                                let mut rules = this.settings.clipboard.auto_group_rules.clone();
                                if rule_list::set_rule_enabled(&mut rules, &id, enabled) {
                                    this.update_auto_group_rules(rules, cx);
                                }
                            });
                        }
                    }),
                    on_edit: Box::new(move |window, cx| {
                        if let Some(entity) = edit.upgrade() {
                            entity.update(cx, |this, cx| {
                                this.open_auto_group_rule(Some(base.clone()), window, cx)
                            });
                        }
                    }),
                    on_delete: Box::new(move |cx| {
                        if let Some(entity) = remove.upgrade() {
                            entity.update(cx, |this, cx| {
                                let mut rules = this.settings.clipboard.auto_group_rules.clone();
                                if rule_list::remove_rule(&mut rules, &delete_id) {
                                    this.update_auto_group_rules(rules, cx);
                                }
                            });
                        }
                    }),
                }
                .render(tokens)
            })
            .collect::<Vec<_>>();
        let add = entity.clone();
        rule_list::rule_list(
            tokens,
            text::words("autoGroup", "empty"),
            rows,
            Button::new("auto-group-add", text::words("autoGroup", "add"))
                .small()
                .with_icon(IconName::Plus)
                .on_click(move |_, window, cx| {
                    if let Some(entity) = add.upgrade() {
                        entity.update(cx, |this, cx| this.open_auto_group_rule(None, window, cx));
                    }
                }),
        )
        .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn open_rule_editor(
    base: AutoGroupRule,
    editing: bool,
    groups: Vec<(String, String)>,
    apps: Vec<ClipboardAppView>,
    claimed: Vec<(String, gpui::SharedString)>,
    core: kwikpaste_core::Core,
    parent: WeakEntity<Preferences>,
    window: &mut Window,
    cx: &mut App,
) {
    let icons = cx.new(|_| KpImageCache::with_capacity(128));
    let list = cx.new(|cx| {
        cx.observe(&icons, |_, _, cx| cx.notify()).detach();
        SourceAppsDialog::new(
            apps,
            base.app_ids.clone(),
            claimed,
            &core.app_canonical(),
            icons,
            window,
            cx,
        )
    });
    let source: Arc<dyn ClipboardSource> = Arc::new(
        clipboard::source::core_source::CoreSource::new(core.clone()),
    );
    let editor = cx.new(|cx| RuleEditor::new(base, groups, list.clone(), source, window, cx));
    let adder = list.downgrade();
    let saved_apps = list;
    rule_list::run_rule_dialog(
        parent,
        text::words("autoGroup", if editing { "edit" } else { "add" }),
        editor,
        |editor, cx| {
            editor.submitted = true;
            cx.notify();
            editor.is_valid(cx)
        },
        Some(Box::new(move |_, _| {
            add_app_button(adder.clone(), core.clone())
        })),
        move |editor, cx| (editor.to_rule(cx), saved_apps.read(cx).apps.clone()),
        move |this, saved, cx| {
            let (rule, apps) = saved;
            this.auto_group_apps = apps;
            let mut rules = this.settings.clipboard.auto_group_rules.clone();
            if rule_list::save_rule(&mut rules, rule, editing, "auto-group-") {
                this.update_auto_group_rules(rules, cx);
            }
        },
        window,
        cx,
    );
}

struct RuleEditor {
    base: AutoGroupRule,
    /// 分组下拉的选项（id、名称）；弹框里新建的分组追加在末尾。
    groups: Vec<(String, String)>,
    group: SelectState,
    apps: gpui::Entity<SourceAppsDialog>,
    source: Arc<dyn ClipboardSource>,
    /// 点过保存后才提示未填项，刚打开时不报错。
    submitted: bool,
}

impl RuleEditor {
    fn new(
        base: AutoGroupRule,
        groups: Vec<(String, String)>,
        apps: gpui::Entity<SourceAppsDialog>,
        source: Arc<dyn ClipboardSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let group = SelectState::new(
            group_options(&groups),
            Some(base.group_id.as_str()),
            window,
            cx,
        );
        cx.observe(&apps, |_, _, cx| cx.notify()).detach();
        Self {
            base,
            groups,
            group,
            apps,
            source,
            submitted: false,
        }
    }

    fn is_valid(&self, cx: &App) -> bool {
        self.group
            .selected_value(cx)
            .is_some_and(|value| !value.is_empty())
            && !self.apps.read(cx).selected.is_empty()
    }

    fn to_rule(&self, cx: &App) -> AutoGroupRule {
        let mut rule = self.base.clone();
        rule.group_id = self
            .group
            .selected_value(cx)
            .map(|value| value.to_string())
            .unwrap_or_default();
        rule.app_ids = self.apps.read(cx).selected.clone();
        rule
    }

    fn add_group(&mut self, group: Group, window: &mut Window, cx: &mut Context<Self>) {
        self.groups
            .push((group.id.to_string(), group.name.to_string()));
        self.group
            .set_options(group_options(&self.groups), window, cx);
        self.group.set_value(&group.id, window, cx);
        cx.notify();
    }
}

fn group_options(groups: &[(String, String)]) -> Vec<SelectOption> {
    groups
        .iter()
        .map(|(id, name)| SelectOption::new(id.clone(), name.clone()))
        .collect()
}

impl Render for RuleEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let entity = cx.entity().downgrade();
        let source = self.source.clone();
        let error =
            (self.submitted && !self.is_valid(cx)).then(|| text::words("autoGroup", "required"));
        div()
            .flex()
            .flex_col()
            .gap(space(3.))
            .child(form_field(
                text::words("autoGroup", "group"),
                div()
                    .flex()
                    .items_center()
                    .gap(space(2.))
                    .child(
                        div().flex_1().min_w_0().child(
                            Select::new(&self.group)
                                .placeholder(text::words("autoGroup", "pickGroup"))
                                .accessibility_label(text::words("autoGroup", "group")),
                        ),
                    )
                    .child(
                        Button::new("auto-group-new-group", text::words("autoGroup", "newGroup"))
                            .with_icon(IconName::Plus)
                            .on_click(move |_, window, cx| {
                                let entity = entity.clone();
                                group_dialogs::edit_group(
                                    source.clone(),
                                    None,
                                    move |group, window, cx| {
                                        let _ = entity.update(cx, |editor, cx| {
                                            editor.add_group(group, window, cx)
                                        });
                                    },
                                    window,
                                    cx,
                                );
                            }),
                    )
                    .into_any_element(),
                tokens,
            ))
            .child(form_field(
                text::words("autoGroup", "apps"),
                self.apps.clone().into_any_element(),
                tokens,
            ))
            .when_some(error, |view, error| {
                view.child(
                    div()
                        .kp_text(TextSize::Xs)
                        .text_color(tokens.status.danger.solid)
                        .child(error),
                )
            })
    }
}
