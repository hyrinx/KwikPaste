//! 来源应用选择弹框与内嵌应用列表：搜索、图标缓存、添加应用和勾选结果写回。

use gpui::{Animation, AnimationExt as _};

use super::*;

/// 中性应用占位图标：没有图标、解码中、解码失败都显示它，尺寸与真实图标一致。
fn placeholder_app_icon(
    size: gpui::Rems,
    fallback: gpui::Rems,
    tokens: &kwikpaste_ui::theme::SemanticTokens,
) -> gpui::AnyElement {
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(IconName::Monitor)
                .size(fallback)
                .color(tokens.text.muted),
        )
        .into_any_element()
}

/// 解码完成的应用图标：100ms 淡入替换占位；减少动画时直接显示。
pub(in crate::preferences) fn ready_app_icon(
    path: &str,
    key: &str,
    image: std::sync::Arc<gpui::RenderImage>,
    size: gpui::Rems,
) -> gpui::AnyElement {
    let id = gpui::ElementId::Name(gpui::SharedString::from(format!("app-icon-{key}:{path}")));
    gpui::img(gpui::ImageSource::Render(image))
        .size(size)
        .flex_none()
        .with_animation(
            id,
            Animation::new(kwikpaste_ui::theme::motion::MICRO)
                .with_easing(kwikpaste_ui::motion::ease_out),
            |image, delta| image.opacity(delta),
        )
        .into_any_element()
}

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

/// 显示来源应用缓存图标；抽取失败时用固定尺寸的中性窗口图标占位。
impl SourceAppsDialog {
    pub(super) fn cached_app_icon(
        &mut self,
        path: Option<&str>,
        key: &str,
        tokens: &kwikpaste_ui::theme::SemanticTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let size = rems(1.25);
        let placeholder = || placeholder_app_icon(size, rems(1.1), tokens);
        let Some(path) = path.filter(|path| !path.is_empty()) else {
            return placeholder();
        };
        let physical = (px_rems(20.).to_pixels(window.rem_size()).as_f32() * window.scale_factor())
            .ceil()
            .max(1.) as u32;
        let state = self.icons.update(cx, |icons, cx| {
            icons.request(
                ImageKey {
                    modified: None,
                    path: path_of(path),
                    width: physical,
                    height: physical,
                    resize: ResizeMode::Contain,
                },
                window,
                cx,
            )
        });
        match state {
            ImageState::Ready(image) => ready_app_icon(path, key, image, size),
            ImageState::Loading | ImageState::Failed => placeholder(),
        }
    }
}

/// 在不带缓存上下文的引导/概览行里显示来源应用图标。
pub(in crate::preferences) fn app_icon(
    _path: Option<&str>,
    tokens: &kwikpaste_ui::theme::SemanticTokens,
) -> gpui::AnyElement {
    div()
        .size(rems(1.25))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(IconName::Monitor)
                .size(rems(1.1))
                .color(tokens.text.muted),
        )
        .into_any_element()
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
                                .child(self.cached_app_icon(
                                    app.icon_path.as_deref(),
                                    &app.id,
                                    tokens,
                                    window,
                                    cx,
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
        let prompt = clipboard::view::pin::prompt_for_paths(
            gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: None,
            },
            cx,
        );
        let adder = adder.clone();
        let core = core.clone();
        cx.spawn(async move |cx| {
            let Some(path) = prompt.await.and_then(|paths| paths.into_iter().next()) else {
                return;
            };
            match core.add_app_from_path(path).await {
                Ok(app) => {
                    let _ = adder.update(cx, |dialog, cx| {
                        if !dialog.apps.iter().any(|known| {
                            app_ids::same_app_with(&dialog.canonical, &known.id, &app.id)
                        }) {
                            dialog.apps.push(app);
                        }
                        cx.notify();
                    });
                }
                Err(error) => {
                    log::warn!("could not add source app: {error:#}");
                    let _ = window_handle.update(cx, |_, window, cx| {
                        toast::show(
                            Toast::error(i18n::t(
                                "preferences:schema.settings.source.appTransfer.notAnApp",
                            )),
                            window,
                            cx,
                        );
                    });
                }
            }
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
    pub(super) fn cached_app_icon(
        &self,
        path: Option<&str>,
        key: &str,
        size: gpui::Rems,
        tokens: &kwikpaste_ui::theme::SemanticTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let fallback = rems(size.0 * 0.88);
        let placeholder = || placeholder_app_icon(size, fallback, tokens);
        let Some(path) = path.filter(|path| !path.is_empty()) else {
            return placeholder();
        };
        let physical = (size.to_pixels(window.rem_size()).as_f32() * window.scale_factor())
            .ceil()
            .max(1.) as u32;
        let state = self.icons.update(cx, |icons, cx| {
            icons.request(
                ImageKey {
                    modified: None,
                    path: path_of(path),
                    width: physical,
                    height: physical,
                    resize: ResizeMode::Contain,
                },
                window,
                cx,
            )
        });
        match state {
            ImageState::Ready(image) => ready_app_icon(path, key, image, size),
            ImageState::Loading | ImageState::Failed => placeholder(),
        }
    }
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
                "clipboard.capture.mergeLinesAppIds",
                self.settings.clipboard.capture.merge_lines_app_ids.clone(),
            ),
            _ => (
                "preferences:schema.settings.source.excludedApps.title",
                "clipboard.filters.excludedAppIds",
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
