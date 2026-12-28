//! 来源应用选择弹框与内嵌应用列表：搜索、图标缓存、添加应用和勾选结果写回。

use super::*;
use crate::app_icon::app_icon_element;

/// 每个应用一行（同一应用的多个安装版本已在 core 合并）。设置里存的 id 原样保留，可能是旧版本的
/// 路径；勾选状态与增删都按应用比较，见 [`app_ids`]。
pub(super) struct SourceAppsDialog {
    pub(super) apps: Vec<kwikpaste_core::ops::ClipboardAppView>,
    pub(super) selected: Vec<String>,
    /// 应用 id 与显示在它下面的提示（自动分组：已被别的规则收走）。
    claimed: Vec<(String, gpui::SharedString)>,
    /// 来源归并归属判定器。
    canonical: app_ids::AppCanonical,
    icons: gpui::Entity<KpImageCache>,
    search: TextInput,
    _search_subscription: Subscription,
}

/// 应用列表的搜索过滤：按名称或路径做不区分大小写的包含匹配，空查询全部命中。
pub(in crate::preferences) fn app_matches_query(
    app: &kwikpaste_core::ops::ClipboardAppView,
    query: &str,
) -> bool {
    let query = query.trim().to_lowercase();

    query.is_empty()
        || app.name.to_lowercase().contains(&query)
        || app.id.to_lowercase().contains(&query)
}

/// 内嵌应用列表的候选：实时运行中的应用，加上设置里已勾选的应用（用于取消勾选）。
/// 数据库里其余未勾选的来源不展示，避免历史来源占满列表；已勾选但未运行的应用从已知
/// 应用里补名称与图标，查不到时由 id 派生，最后按名称排序。
pub(in crate::preferences) fn selectable_apps(
    running: &[kwikpaste_core::ops::ClipboardAppView],
    known: &[kwikpaste_core::ops::ClipboardAppView],
    selected_ids: &[String],
    canonical: &app_ids::AppCanonical,
) -> Vec<kwikpaste_core::ops::ClipboardAppView> {
    use kwikpaste_core::db::models::Platform;
    use kwikpaste_core::ops::ClipboardAppView;

    let mut apps = running.to_vec();
    for id in selected_ids {
        if apps
            .iter()
            .any(|app| app_ids::same_app_with(canonical, &app.id, id))
        {
            continue;
        }
        let app = known
            .iter()
            .find(|app| app.id.as_str() == id.as_str())
            .or_else(|| {
                known
                    .iter()
                    .find(|app| app_ids::same_app_with(canonical, &app.id, id))
            })
            .cloned()
            .unwrap_or_else(|| {
                let tail = id.rsplit(['/', '\\']).next().unwrap_or(id);
                ClipboardAppView {
                    id: id.clone(),
                    name: tail
                        .strip_suffix(".exe")
                        .or_else(|| tail.strip_suffix(".EXE"))
                        .unwrap_or(tail)
                        .to_owned(),
                    icon_file: None,
                    icon_path: None,
                    platform: if cfg!(target_os = "macos") {
                        Platform::Macos
                    } else {
                        Platform::Windows
                    },
                    created_at: chrono::DateTime::UNIX_EPOCH,
                    updated_at: chrono::DateTime::UNIX_EPOCH,
                }
            });
        apps.push(app);
    }
    apps.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.id.cmp(&right.id))
    });
    apps
}

impl SourceAppsDialog {
    pub(super) fn new(
        apps: Vec<kwikpaste_core::ops::ClipboardAppView>,
        selected: Vec<String>,
        claimed: Vec<(String, gpui::SharedString)>,
        canonical: &app_ids::AppCanonical,
        icons: gpui::Entity<KpImageCache>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = TextInput::new(
            i18n::t("preferences:schema.settings.source.appTransfer.searchPlaceholder"),
            window,
            cx,
        );
        let search_subscription = search.on_change(cx, |_, _, cx| cx.notify());

        Self {
            apps,
            selected,
            claimed,
            canonical: canonical.clone(),
            icons,
            search,
            _search_subscription: search_subscription,
        }
    }

    fn set_selected(&mut self, id: &str, checked: bool, cx: &mut Context<Self>) {
        app_ids::set_app_listed_with(&self.canonical, &mut self.selected, id, checked);
        cx.notify();
    }
}

impl Render for SourceAppsDialog {
    /// 浅灰列表块里每行一个应用：勾选框、应用图标和应用名，下面一行灰色小字是路径（同引导的忽略应用）。
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let search = self.search.clone();
        let query = search.value(cx);
        let apps: Vec<_> = self
            .apps
            .iter()
            .filter(|app| app_matches_query(app, &query))
            .cloned()
            .collect();
        let selected = self.selected.clone();
        let canonical = self.canonical.clone();
        let rows = apps.iter().enumerate().map(|(index, app)| {
            let id = app.id.clone();
            let checked = app_ids::contains_app_with(&canonical, &selected, &id);
            let name = if app.name.is_empty() {
                id.clone()
            } else {
                app.name.clone()
            };
            let path = (!app.name.is_empty()).then(|| id.clone());
            let claimed = self
                .claimed
                .iter()
                .find(|(claimed, _)| app_ids::same_app_with(&canonical, claimed, &id))
                .map(|(_, hint)| hint.clone());
            let entity = cx.entity().downgrade();
            div()
                .flex()
                .flex_col()
                .gap(space(0.5))
                .px(space(3.))
                .py(space(2.))
                .when(index > 0, |row| {
                    row.border_t_1().border_color(tokens.border.divider)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(space(2.))
                        .child(
                            Checkbox::new(format!("excluded-app-{id}"))
                                .accessibility_label(name.clone())
                                .checked(checked)
                                .on_change({
                                    let entity = entity.clone();
                                    let id = id.clone();
                                    move |checked, _, cx| {
                                        if let Some(entity) = entity.upgrade() {
                                            entity.update(cx, |this, cx| {
                                                this.set_selected(&id, checked, cx)
                                            });
                                        }
                                    }
                                }),
                        )
                        .child(
                            div()
                                .id(format!("excluded-app-label-{index}"))
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(space(2.))
                                .cursor_pointer()
                                .on_click(move |_, _, cx| {
                                    if let Some(entity) = entity.upgrade() {
                                        entity.update(cx, |this, cx| {
                                            this.set_selected(&id, !checked, cx)
                                        });
                                    }
                                })
                                .child(app_icon_element(
                                    &self.icons,
                                    cx,
                                    app.icon_path.as_deref(),
                                    &app.id,
                                    rems(1.25),
                                    window,
                                ))
                                .child(div().min_w_0().truncate().child(name)),
                        ),
                )
                .children(path.map(|path| {
                    div()
                        .pl(space(13.))
                        .kp_text(TextSize::Xs)
                        .text_color(tokens.text.muted)
                        .truncate()
                        .child(path)
                }))
                .children(claimed.map(|hint| {
                    div()
                        .pl(space(13.))
                        .kp_text(TextSize::Xs)
                        .text_color(tokens.status.warning.solid)
                        .child(hint)
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap(space(2.))
            .child(Input::new(&search))
            .child(
                div()
                    .id("excluded-apps-list")
                    .max_h(rems(24.))
                    .overflow_y_scroll()
                    .child(list_tile(tokens).children(rows)),
            )
    }
}

/// 选一个应用文件并登记到应用列表；取消或不是应用时返回 `None`（失败弹提示）。
pub(in crate::preferences) fn pick_and_add_app(
    core: kwikpaste_core::Core,
    window_handle: gpui::AnyWindowHandle,
    cx: &mut App,
) -> gpui::Task<Option<kwikpaste_core::ops::ClipboardAppView>> {
    let prompt = clipboard::view::pin::prompt_file(cx);
    cx.spawn(async move |cx| {
        let path = prompt.await?;
        match core.add_app_from_path(path).await {
            Ok(app) => Some(app),
            Err(error) => {
                log::warn!("could not add app from path: {error:#}");
                let _ = window_handle.update(cx, |_, window, cx| {
                    toast::show(
                        Toast::error(i18n::t(
                            "preferences:schema.settings.source.appTransfer.notAnApp",
                        )),
                        window,
                        cx,
                    );
                });
                None
            }
        }
    })
}

/// 应用列表弹框页脚的「添加应用」：选一个应用文件加进列表，已列出的同一应用不重复加。
pub(super) fn add_app_button(
    adder: WeakEntity<SourceAppsDialog>,
    core: kwikpaste_core::Core,
) -> gpui::AnyElement {
    Button::new(
        "source-app-add",
        i18n::t("preferences:schema.settings.source.appTransfer.addApp"),
    )
    .with_icon(IconName::Plus)
    .ghost()
    .on_click(move |_, window, cx| {
        let window_handle = window.window_handle();
        let prompt = pick_and_add_app(core.clone(), window_handle, cx);
        let adder = adder.clone();
        cx.spawn(async move |cx| {
            let Some(app) = prompt.await else {
                return;
            };
            let _ = adder.update(cx, |dialog, cx| {
                if !dialog
                    .apps
                    .iter()
                    .any(|known| app_ids::same_app_with(&dialog.canonical, &known.id, &app.id))
                {
                    dialog.apps.push(app);
                }
                cx.notify();
            });
        })
        .detach();
    })
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn open_source_apps_dialog(
    apps: Vec<kwikpaste_core::ops::ClipboardAppView>,
    excluded: Vec<String>,
    core: kwikpaste_core::Core,
    parent: WeakEntity<Preferences>,
    title_key: &'static str,
    settings_path: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    let icons = cx.new(|_| KpImageCache::with_capacity(128));
    let dialog = cx.new(|cx| {
        cx.observe(&icons, |_, _, cx| cx.notify()).detach();
        SourceAppsDialog::new(
            apps,
            excluded,
            Vec::new(),
            &core.app_canonical(),
            icons,
            window,
            cx,
        )
    });
    let content = dialog.clone();
    let adder = dialog.downgrade();
    let answer = form_dialog(
        DialogSpec::new(i18n::t(title_key))
            .ok_text(i18n::t("common:actions.save"))
            .cancel_text(i18n::t("common:actions.cancel"))
            .footer_extra(move |_, _| add_app_button(adder.clone(), core.clone())),
        move |_, _| content.clone().into_any_element(),
        window,
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let selected = cx
                .update(|_, cx| dialog.read(cx).selected.clone())
                .unwrap_or_default();
            let _ = parent.update(cx, |preferences, cx| {
                preferences.update(settings_path, json!(selected), cx);
            });
        })
        .detach();
}

impl Preferences {
    pub(super) fn open_source_apps(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_source_apps_for("source.excludedApps", window, cx);
    }

    pub(super) fn open_source_apps_for(
        &self,
        setting_id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        let (title_key, settings_path, excluded) = match setting_id {
            "capture.mergeLinesApps" => (
                "preferences:schema.settings.capture.mergeLinesApps.title",
                paths::CAPTURE_MERGE_LINES_APP_IDS,
                self.settings.clipboard.capture.merge_lines_app_ids.clone(),
            ),
            _ => (
                "preferences:schema.settings.source.excludedApps.title",
                paths::EXCLUDED_APP_IDS,
                self.settings.clipboard.filters.excluded_app_ids.clone(),
            ),
        };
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
                    open_source_apps_dialog(
                        apps,
                        excluded,
                        core,
                        entity,
                        title_key,
                        settings_path,
                        window,
                        cx,
                    );
                });
            })
            .detach();
    }
}
