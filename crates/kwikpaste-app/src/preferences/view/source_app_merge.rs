//! 「整理 → 来源归并」页签：全部来源按规则自动成组，只展示一栏最终归并结果
//! （默认收起，点箭头展开组内路径）。自动归并不对时再手动调整：展开组内路径把某个来源拖到
//! 另一组即可移入该组，把组内路径拖到空白处即拆出自成一组；拖动组标题到另一组则整组合并。
//! 只改 `canonical_id`，不改历史记录。

use gpui::{
    InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use kwikpaste_core::ops::ClipboardAppView;
use kwikpaste_ui::{ConfirmSpec, MenuEntry, MenuItem, Submenu, context_menu};

use super::*;

/// 拖动中的来源应用：整组或组内单个成员。
#[derive(Clone)]
struct DraggedSourceApp {
    id: String,
    name: String,
    icon_path: Option<String>,
    /// `true` 表示拖动的是整组；只有整组拖到另一组才整组合并。
    is_group: bool,
}

struct SourceAppDragPreview {
    name: String,
    bounds: Bounds<Pixels>,
}

impl Render for SourceAppDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        sortable::drag_card(tokens, self.bounds)
            .child(PrefIcon::Grip.view(rems(0.875), tokens.text.faint))
            .child(
                Icon::new(IconName::Monitor)
                    .size(rems(0.875))
                    .color(tokens.text.secondary),
            )
            .child(self.name.clone())
    }
}

fn app_display_name(app: &ClipboardAppView) -> String {
    if app.name.is_empty() {
        app.id.clone()
    } else {
        app.name.clone()
    }
}

/// 右键菜单里的「删除全部数据」条目（危险操作）。
#[allow(clippy::too_many_arguments)]
fn purge_menu_entry(
    entity: WeakEntity<Preferences>,
    name: String,
    ids: Vec<String>,
    items: i64,
    sources: usize,
    favorites: i64,
    pinned: i64,
) -> MenuEntry {
    MenuItem::new(
        i18n::t("preferences:sourceAppMerge.purgeAction"),
        move |window, cx| {
            let Some(entity) = entity.upgrade() else {
                return;
            };
            let name = name.clone();
            let ids = ids.clone();
            let _ = entity.update(cx, |this, cx| {
                this.request_purge_source_apps(
                    name, ids, items, sources, favorites, pinned, window, cx,
                );
            });
        },
    )
    .danger()
    .into()
}

impl Preferences {
    /// 拉取归并页数据；进入页签、完成调整或重新打开偏好窗时调用。
    /// 多个请求并发时只接受最新一代结果，避免较早的查询覆盖后续状态。
    pub(super) fn refresh_source_app_merges(&mut self, cx: &mut Context<Self>) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        self.source_app_merge_loading = true;
        self.source_app_merge_generation = self.source_app_merge_generation.wrapping_add(1);
        let generation = self.source_app_merge_generation;
        cx.spawn(async move |this, cx| {
            let result = core.source_app_merge_view().await;
            let _ = this.update(cx, |this, cx| {
                if this.source_app_merge_generation != generation {
                    return;
                }
                this.source_app_merge_loading = false;
                match result {
                    Ok(view) => this.source_app_merge_view = Some(view),
                    Err(error) => log::warn!("could not load source app merge view: {error:#}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_after_source_app_change(&mut self, cx: &mut Context<Self>) {
        self.refresh_source_app_merges(cx);
        self.refresh_all_apps(cx);
        self.refresh_storage_overview(cx);
        crate::platform::trigger_pause::apply(&self.settings.shortcuts, &*cx);
        cx.notify();
    }

    /// 把 `dragged` 所在组并入 `target_id` 所在组。
    fn merge_source_app_into(
        &mut self,
        target_id: String,
        dragged: DraggedSourceApp,
        cx: &mut Context<Self>,
    ) {
        if target_id == dragged.id {
            return;
        }
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Err(error) = core
                .merge_source_apps(target_id, vec![dragged.id.clone()])
                .await
            {
                log::warn!("could not merge source app {}: {error:#}", dragged.id);
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.refresh_after_source_app_change(cx);
            });
        })
        .detach();
    }

    /// 把单个来源移入 `target_id` 所在组，不动其原组其余成员。
    fn move_source_app_into(
        &mut self,
        target_id: String,
        dragged: DraggedSourceApp,
        cx: &mut Context<Self>,
    ) {
        if target_id == dragged.id {
            return;
        }
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Err(error) = core
                .move_source_app_into(target_id, dragged.id.clone())
                .await
            {
                log::warn!("could not move source app {}: {error:#}", dragged.id);
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.refresh_after_source_app_change(cx);
            });
        })
        .detach();
    }

    /// 把组内某个来源拆出，恢复为独立成组。
    fn detach_source_app(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Err(error) = core.detach_source_app(id.clone()).await {
                log::warn!("could not detach source app {id}: {error:#}");
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.refresh_after_source_app_change(cx);
            });
        })
        .detach();
    }

    /// 把某组的显示名称 / 图标指定为某个成员提供；`None` 恢复自动选择。
    fn set_source_app_group_display(
        &mut self,
        group_id: String,
        name_source_id: Option<String>,
        icon_source_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            if let Err(error) = core
                .set_source_app_group_display(group_id, name_source_id, icon_source_id)
                .await
            {
                log::warn!("could not set source app group display: {error:#}");
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.refresh_after_source_app_change(cx);
            });
        })
        .detach();
    }

    fn toggle_source_app_group(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.source_app_expanded.remove(&id) {
            self.source_app_expanded.insert(id);
        }
        cx.notify();
    }

    /// 右键菜单：确认后彻底清除这些来源应用的全部数据。
    #[allow(clippy::too_many_arguments)]
    fn request_purge_source_apps(
        &mut self,
        name: String,
        ids: Vec<String>,
        items: i64,
        sources: usize,
        favorites: i64,
        pinned: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        let sources_text = sources.to_string();
        let items_text = items.to_string();
        let is_group = sources > 1;
        let title = i18n::t(if is_group {
            "preferences:sourceAppMerge.purgeGroupTitle"
        } else {
            "preferences:sourceAppMerge.purgeTitle"
        });
        let content = if is_group {
            i18n::t_args(
                "preferences:sourceAppMerge.purgeGroupContent",
                &[
                    ("name", &name),
                    ("sources", &sources_text),
                    ("items", &items_text),
                ],
            )
        } else {
            i18n::t_args(
                "preferences:sourceAppMerge.purgeContent",
                &[("name", &name), ("items", &items_text)],
            )
        };
        let favorites_text = favorites.to_string();
        let pinned_text = pinned.to_string();
        let check_label = match (favorites > 0, pinned > 0) {
            (true, true) => Some(i18n::t_args(
                "preferences:sourceAppMerge.purgeCheckBoth",
                &[("favorites", &favorites_text), ("pinned", &pinned_text)],
            )),
            (true, false) => Some(i18n::t_args(
                "preferences:sourceAppMerge.purgeCheckFavorites",
                &[("favorites", &favorites_text)],
            )),
            (false, true) => Some(i18n::t_args(
                "preferences:sourceAppMerge.purgeCheckPinned",
                &[("pinned", &pinned_text)],
            )),
            (false, false) => None,
        };
        let mut spec = ConfirmSpec::new(title)
            .content(content)
            .ok_text(i18n::t("common:actions.delete"))
            .cancel_text(i18n::t("common:actions.cancel"))
            .danger();
        if let Some(check_label) = check_label {
            spec = spec.require_check(check_label);
        }
        let answer = kwikpaste_ui::confirm(spec, window, cx);
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if !answer.await.unwrap_or(false) {
                    return;
                }
                let result = core.purge_source_apps(ids.clone()).await;
                let _ = entity.update_in(cx, |this, window, cx| match result {
                    Ok(purge) => {
                        this.source_app_expanded
                            .retain(|expanded| !ids.contains(expanded));
                        toast::show(
                            Toast::success(i18n::t_args(
                                "preferences:sourceAppMerge.purgeDone",
                                &[
                                    ("sources", &purge.removed_sources.to_string()),
                                    ("items", &purge.removed_items.to_string()),
                                ],
                            )),
                            window,
                            cx,
                        );
                        this.refresh_after_source_app_change(cx);
                    }
                    Err(error) => {
                        log::warn!("could not purge source apps: {error:#}");
                        let label = i18n::t("preferences:sourceAppMerge.purgeAction");
                        toast::show(
                            Toast::error(i18n::t_args(
                                "commands:error",
                                &[("label", &label), ("message", &error.to_string())],
                            )),
                            window,
                            cx,
                        );
                    }
                });
            })
            .detach();
    }

    /// 来源应用图标：解码中或失败时用固定尺寸的中性占位。
    fn cached_source_app_icon(
        &self,
        path: Option<&str>,
        key: &str,
        tokens: &kwikpaste_ui::theme::SemanticTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let size = rems(1.25);
        let placeholder = || {
            div()
                .size(size)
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
        };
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

    /// 渲染「来源归并」页签：归并结果排成左右两列（窄窗单列），每行显示数据条数和来源数。
    pub(super) fn render_source_app_merges(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let tokens = theme::semantic(cx);
        let compact = self.compact_page(window);

        let mut cards = Vec::new();
        if let Some(view) = &self.source_app_merge_view {
            for group in &view.groups {
                let expanded = self.source_app_expanded.contains(&group.id);
                let detachable = group.apps.len() > 1;
                let group_id = group.id.clone();
                let highlight_group_id = group.id.clone();
                let toggle_group_id = group.id.clone();
                let toggle_entity = cx.entity().downgrade();
                let group_dragged = DraggedSourceApp {
                    id: group.id.clone(),
                    name: group.name.clone(),
                    icon_path: group.icon_path.clone(),
                    is_group: true,
                };
                let mut row = div()
                    .id(SharedString::from(format!("source-app-group-{}", group.id)))
                    .flex()
                    .flex_col()
                    .rounded(radius::MD)
                    .border_1()
                    .border_color(tokens.border.divider)
                    .bg(tokens.fill.subtle)
                    .drag_over::<DraggedSourceApp>(move |style, dragged, _, _| {
                        if dragged.id == highlight_group_id {
                            style
                        } else {
                            style.bg(tokens.accent.subtle)
                        }
                    })
                    .on_drop(cx.listener(move |this, dragged: &DraggedSourceApp, _, cx| {
                        let dragged = dragged.clone();
                        if dragged.is_group {
                            this.merge_source_app_into(group_id.clone(), dragged, cx);
                        } else {
                            this.move_source_app_into(group_id.clone(), dragged, cx);
                        }
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "source-app-group-toggle-{}",
                                group.id
                            )))
                            .flex()
                            .items_center()
                            .gap(space(2.))
                            .min_h(space(9.))
                            .px(space(2.))
                            .cursor_pointer()
                            .on_drag_with_bounds(group_dragged, |dragged, bounds, _, _, cx| {
                                cx.new(|_| SourceAppDragPreview {
                                    name: dragged.name.clone(),
                                    bounds,
                                })
                            })
                            .on_click(move |_, _, cx| {
                                if let Some(entity) = toggle_entity.upgrade() {
                                    entity.update(cx, |this, cx| {
                                        this.toggle_source_app_group(toggle_group_id.clone(), cx);
                                    });
                                }
                            })
                            .child(
                                Icon::new(IconName::GripVertical)
                                    .size(rems(0.75))
                                    .color(tokens.text.faint),
                            )
                            .child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(rems(0.875))
                                .color(tokens.text.muted),
                            )
                            .child(self.cached_source_app_icon(
                                group.icon_path.as_deref(),
                                &group.id,
                                tokens,
                                window,
                                cx,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .kp_text(TextSize::Sm)
                                    .text_color(tokens.text.primary)
                                    .child(group.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .kp_text(TextSize::Xs)
                                    .text_color(tokens.text.muted)
                                    .child(SharedString::from(format!(
                                        "{} {}",
                                        group.history_count,
                                        i18n::t("preferences:sourceAppMerge.items")
                                    ))),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .kp_text(TextSize::Xs)
                                    .text_color(tokens.text.muted)
                                    .child(SharedString::from(format!(
                                        "{} {}",
                                        group.apps.len(),
                                        i18n::t("preferences:sourceAppMerge.sources")
                                    ))),
                            ),
                    );
                if expanded {
                    let mut paths = div()
                        .flex()
                        .flex_col()
                        .gap(space(0.5))
                        .px(space(2.))
                        .pb(space(2.));
                    for app in &group.apps {
                        let dragged = DraggedSourceApp {
                            id: app.id.clone(),
                            name: app_display_name(app),
                            icon_path: app.icon_path.clone(),
                            is_group: false,
                        };
                        let history_count = view
                            .history_counts
                            .get(&app.id)
                            .copied()
                            .unwrap_or_default();
                        let mut member = div()
                            .id(SharedString::from(format!("source-app-member-{}", app.id)))
                            .flex()
                            .items_center()
                            .gap(space(2.))
                            .min_h(space(8.))
                            .px(space(2.))
                            .rounded(radius::SM)
                            .hover(|style| style.bg(tokens.fill.faint));
                        member = member
                            .cursor_grab()
                            .on_drag_with_bounds(dragged, |dragged, bounds, _, _, cx| {
                                cx.new(|_| SourceAppDragPreview {
                                    name: dragged.name.clone(),
                                    bounds,
                                })
                            })
                            .child(
                                Icon::new(IconName::GripVertical)
                                    .size(rems(0.75))
                                    .color(tokens.text.faint),
                            )
                            .child(self.cached_source_app_icon(
                                app.icon_path.as_deref(),
                                &app.id,
                                tokens,
                                window,
                                cx,
                            ));
                        member = member
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .kp_text(TextSize::Xs)
                                    .text_color(tokens.text.secondary)
                                    .child(app.id.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .px(space(1.5))
                                    .py(space(0.5))
                                    .rounded(radius::SM)
                                    .bg(tokens.fill.strong)
                                    .kp_text(TextSize::Xs)
                                    .text_color(tokens.text.muted)
                                    .child(format!(
                                        "{} {}",
                                        history_count,
                                        i18n::t("preferences:sourceAppMerge.items")
                                    )),
                            );
                        let purge_entity = cx.entity().downgrade();
                        let purge_name = app_display_name(app);
                        let purge_ids = vec![app.id.clone()];
                        let protected = view
                            .protected_counts
                            .get(&app.id)
                            .copied()
                            .unwrap_or_default();
                        let can_detach = detachable;
                        let detach_entity = cx.entity().downgrade();
                        let detach_id = app.id.clone();
                        paths = paths.child(context_menu(member, move |_, _| {
                            let mut entries = Vec::new();
                            if can_detach {
                                let detach_entity = detach_entity.clone();
                                let detach_id = detach_id.clone();
                                entries.push(
                                    MenuItem::new(
                                        i18n::t("preferences:sourceAppMerge.detachAction"),
                                        move |_, cx| {
                                            let Some(entity) = detach_entity.upgrade() else {
                                                return;
                                            };
                                            let _ = entity.update(cx, |this, cx| {
                                                this.detach_source_app(detach_id.clone(), cx);
                                            });
                                        },
                                    )
                                    .into(),
                                );
                            }
                            entries.push(purge_menu_entry(
                                purge_entity.clone(),
                                purge_name.clone(),
                                purge_ids.clone(),
                                history_count,
                                1,
                                protected.favorites,
                                protected.pinned,
                            ));
                            entries
                        }));
                    }
                    row = row.child(paths);
                }
                let purge_entity = cx.entity().downgrade();
                let purge_name = group.name.clone();
                let purge_ids: Vec<String> = group.apps.iter().map(|app| app.id.clone()).collect();
                let purge_items = group.history_count;
                let purge_sources = group.apps.len();
                let purge_favorites = group.favorite_count;
                let purge_pinned = group.pinned_count;
                let menu_entity = cx.entity().downgrade();
                let menu_group_id = group.id.clone();
                let menu_name_source = group.name_source_id.clone();
                let menu_icon_source = group.icon_source_id.clone();
                let menu_icon_source_opt = Some(group.icon_source_id.clone());
                let menu_name_source_opt = Some(group.name_source_id.clone());
                let menu_has_override = group.has_display_override;
                let mut member_names: Vec<(
                    String,
                    String,
                    Option<std::sync::Arc<gpui::RenderImage>>,
                )> = group
                    .apps
                    .iter()
                    .map(|app| {
                        let image = app.icon_path.as_deref().and_then(|path| {
                            let physical = (px_rems(20.).to_pixels(window.rem_size()).as_f32()
                                * window.scale_factor())
                            .ceil()
                            .max(1.) as u32;
                            let key = ImageKey {
                                modified: None,
                                path: path_of(path),
                                width: physical,
                                height: physical,
                                resize: ResizeMode::Contain,
                            };
                            match self
                                .icons
                                .update(cx, |icons, cx| icons.request(key, window, cx))
                            {
                                ImageState::Ready(image) => Some(image),
                                ImageState::Loading | ImageState::Failed => None,
                            }
                        });
                        (app.id.clone(), app_display_name(app), image)
                    })
                    .collect();
                member_names
                    .sort_by(|left, right| left.1.to_lowercase().cmp(&right.1.to_lowercase()));
                // 子菜单只列出真正可区分的选择：名称子菜单按名称去重，图标子菜单按图标去重；
                // 当前生效来源保留其 id，避免把「当前生效」判成别的重复项。
                let name_options = distinct_display_options(
                    &member_names,
                    |(_, name, _)| name.to_lowercase(),
                    &menu_name_source,
                );
                let icon_options = distinct_display_options(
                    &member_names,
                    |(id, _, _)| {
                        group
                            .apps
                            .iter()
                            .find(|app| &app.id == id)
                            .and_then(|app| app.icon_file.clone())
                            .unwrap_or_default()
                    },
                    &menu_icon_source,
                );
                cards.push(context_menu(row, move |_, _| {
                    let mut entries: Vec<MenuEntry> = Vec::new();
                    let truncate = |label: &str| {
                        if label.chars().count() > 24 {
                            format!("{}…", label.chars().take(24).collect::<String>())
                        } else {
                            label.to_owned()
                        }
                    };
                    if name_options.len() > 1 {
                        let name_entries: Vec<MenuEntry> = name_options
                            .iter()
                            .map(|(id, name, _)| {
                                let entity = menu_entity.clone();
                                let group_id = menu_group_id.clone();
                                let icon_source = menu_icon_source_opt.clone();
                                let source_id = id.clone();
                                let checked = *id == menu_name_source;
                                MenuItem::new(truncate(name), move |_, cx| {
                                    let Some(entity) = entity.upgrade() else {
                                        return;
                                    };
                                    let name_source = if checked {
                                        None
                                    } else {
                                        Some(source_id.clone())
                                    };
                                    entity.update(cx, |this, cx| {
                                        this.set_source_app_group_display(
                                            group_id.clone(),
                                            name_source.clone(),
                                            icon_source.clone(),
                                            cx,
                                        );
                                    });
                                })
                                .checked(checked)
                                .into()
                            })
                            .collect();
                        entries.push(
                            Submenu::new(
                                i18n::t("preferences:sourceAppMerge.groupDisplayNameMenu"),
                                name_entries,
                            )
                            .into(),
                        );
                    }
                    if icon_options.len() > 1 {
                        let icon_entries: Vec<MenuEntry> = icon_options
                            .iter()
                            .map(|(id, name, image)| {
                                let entity = menu_entity.clone();
                                let group_id = menu_group_id.clone();
                                let name_source = menu_name_source_opt.clone();
                                let source_id = id.clone();
                                let checked = *id == menu_icon_source;
                                MenuItem::new(truncate(name), move |_, cx| {
                                    let Some(entity) = entity.upgrade() else {
                                        return;
                                    };
                                    let icon_source = if checked {
                                        None
                                    } else {
                                        Some(source_id.clone())
                                    };
                                    entity.update(cx, |this, cx| {
                                        this.set_source_app_group_display(
                                            group_id.clone(),
                                            name_source.clone(),
                                            icon_source.clone(),
                                            cx,
                                        );
                                    });
                                })
                                .image(image.clone())
                                .image_placeholder(IconName::Monitor)
                                .checked(checked)
                                .into()
                            })
                            .collect();
                        entries.push(
                            Submenu::new(
                                i18n::t("preferences:sourceAppMerge.groupDisplayIconMenu"),
                                icon_entries,
                            )
                            .into(),
                        );
                    }
                    if menu_has_override {
                        let entity = menu_entity.clone();
                        let group_id = menu_group_id.clone();
                        entries.push(
                            MenuItem::new(
                                i18n::t("preferences:sourceAppMerge.restoreAutoDisplay"),
                                move |_, cx| {
                                    let Some(entity) = entity.upgrade() else {
                                        return;
                                    };
                                    entity.update(cx, |this, cx| {
                                        this.set_source_app_group_display(
                                            group_id.clone(),
                                            None,
                                            None,
                                            cx,
                                        );
                                    });
                                },
                            )
                            .into(),
                        );
                    }
                    entries.push(purge_menu_entry(
                        purge_entity.clone(),
                        purge_name.clone(),
                        purge_ids.clone(),
                        purge_items,
                        purge_sources,
                        purge_favorites,
                        purge_pinned,
                    ));
                    entries
                }));
            }
        }

        let empty = cards.is_empty();
        let grid = if compact {
            div()
                .id(SharedString::from("source-app-merge-list"))
                .flex()
                .flex_col()
                .gap(space(2.))
                .drag_over::<DraggedSourceApp>(|style, dragged, _, _| {
                    if dragged.is_group {
                        style
                    } else {
                        style.bg(tokens.fill.faint)
                    }
                })
                .on_drop(cx.listener(|this, dragged: &DraggedSourceApp, _, cx| {
                    if dragged.is_group {
                        return;
                    }
                    this.detach_source_app(dragged.id.clone(), cx);
                }))
                .children(cards)
                .into_any_element()
        } else {
            let mut columns = [Vec::new(), Vec::new()];
            for (index, card) in cards.into_iter().enumerate() {
                columns[index % 2].push(card);
            }
            let [left, right] = columns;
            div()
                .id(SharedString::from("source-app-merge-list"))
                .flex()
                .items_start()
                .gap(space(4.))
                .drag_over::<DraggedSourceApp>(|style, dragged, _, _| {
                    if dragged.is_group {
                        style
                    } else {
                        style.bg(tokens.fill.faint)
                    }
                })
                .on_drop(cx.listener(|this, dragged: &DraggedSourceApp, _, cx| {
                    if dragged.is_group {
                        return;
                    }
                    this.detach_source_app(dragged.id.clone(), cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(space(2.))
                        .flex_1()
                        .min_w_0()
                        .children(left),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(space(2.))
                        .flex_1()
                        .min_w_0()
                        .children(right),
                )
                .into_any_element()
        };

        let list = div()
            .flex()
            .flex_col()
            .gap(space(2.))
            .when(empty, |column| {
                column.child(
                    div()
                        .py(space(4.))
                        .kp_text(TextSize::Sm)
                        .text_color(tokens.text.muted)
                        .child(i18n::t("preferences:sourceAppMerge.noGroups")),
                )
            })
            .when(!empty, |column| column.child(grid));

        div()
            .flex()
            .flex_col()
            .gap(space(3.))
            .child(list)
            .into_any_element()
    }
}

/// 从组内成员里挑出去重后的可选项：按 `key` 判断重复，重复时优先保留当前生效来源的 id；
/// 返回的第三项位图原样带出，供图标子菜单显示。
fn distinct_display_options<I, F>(
    members: &[(String, String, Option<std::sync::Arc<gpui::RenderImage>>)],
    key: F,
    current_source: &str,
) -> Vec<(String, String, Option<std::sync::Arc<gpui::RenderImage>>)>
where
    F: Fn(&(String, String, Option<std::sync::Arc<gpui::RenderImage>>)) -> I,
    I: PartialEq,
{
    let mut seen: Vec<(
        I,
        (String, String, Option<std::sync::Arc<gpui::RenderImage>>),
    )> = Vec::new();
    for member in members {
        let next_key = key(member);
        if let Some((existing_key, existing)) = seen.iter_mut().find(|(k, _)| *k == next_key) {
            let _ = existing_key;
            if &existing.0 != current_source && &member.0 == current_source {
                *existing = member.clone();
            }
            continue;
        }
        seen.push((next_key, member.clone()));
    }

    seen.into_iter().map(|(_, member)| member).collect()
}
