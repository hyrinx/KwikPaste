//! 存储位置、历史清理、偏好重置与数据目录操作。

use super::*;

impl Preferences {
    /// 连续刷新时只展示最后一次请求的结果，读取失败时允许原地重试。
    pub(super) fn refresh_storage_overview(&mut self, cx: &mut Context<Self>) {
        let Some(core) = core_host::core(cx).cloned() else {
            self.storage_failed = true;
            cx.notify();
            return;
        };
        self.storage_failed = false;
        self.storage_load = Some(cx.spawn(async move |this, cx| {
            let result = core.storage_overview().await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(overview) => this.storage_overview = Some(overview),
                    Err(error) => {
                        this.storage_overview = None;
                        this.storage_failed = true;
                        log::warn!("storage overview failed: {error:#}");
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// 打开确认框后按内容类别或来源应用清理普通记录；收藏与置顶由 core 保留。
    pub(super) fn clear_storage_scope(
        &self,
        scope: ClearScope,
        title: gpui::SharedString,
        content: gpui::SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.changes.pending() {
            return;
        }
        let entity = cx.entity().downgrade();
        let answer = form_dialog(
            DialogSpec::new(title)
                .ok_text(i18n::t("preferences:overview.clear.confirm"))
                .danger()
                .cancel_text(i18n::t("common:actions.cancel")),
            move |_, _| {
                div()
                    .kp_text(TextSize::Sm)
                    .child(content.clone())
                    .into_any_element()
            },
            window,
            cx,
        );
        window
            .spawn(cx, async move |cx| {
                if !answer.await.unwrap_or(false) {
                    return;
                }
                let _ = entity.update_in(cx, |this, window, cx| {
                    this.clear_confirmed(Some(scope), false, false, window, cx)
                });
            })
            .detach();
    }

    /// 清空记录：收藏和置顶默认保留，勾选后连带删除。
    pub(super) fn clear_history(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.changes.pending() {
            return;
        }
        let delete_favorites = Rc::new(Cell::new(false));
        let delete_pinned = Rc::new(Cell::new(false));
        let answer = form_dialog(
            DialogSpec::new(i18n::t("commands:clearConfirm.title"))
                .ok_text(i18n::t("common:actions.clear"))
                .cancel_text(i18n::t("common:actions.cancel"))
                .danger(),
            {
                let delete_favorites = delete_favorites.clone();
                let delete_pinned = delete_pinned.clone();
                move |_, _| {
                    let toggle = |id: &'static str, key: &str, flag: &Rc<Cell<bool>>| {
                        let flag = flag.clone();
                        Checkbox::new(id)
                            .label(i18n::t(key))
                            .checked(flag.get())
                            .on_change(move |checked, window, _| {
                                flag.set(checked);
                                window.refresh();
                            })
                    };
                    div()
                        .flex()
                        .flex_col()
                        .gap(space(3.))
                        .kp_text(TextSize::Sm)
                        .child(i18n::t("commands:clearConfirm.content"))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_x(space(5.))
                                .gap_y(space(2.))
                                .child(toggle(
                                    "clear-history-favorites",
                                    "commands:clearConfirm.deleteFavorites",
                                    &delete_favorites,
                                ))
                                .child(toggle(
                                    "clear-history-pinned",
                                    "commands:clearConfirm.deletePinned",
                                    &delete_pinned,
                                )),
                        )
                        .into_any_element()
                }
            },
            window,
            cx,
        );
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if !answer.await.unwrap_or(false) {
                    return;
                }
                let _ = entity.update_in(cx, |this, window, cx| {
                    this.clear_confirmed(
                        None,
                        delete_favorites.get(),
                        delete_pinned.get(),
                        window,
                        cx,
                    )
                });
            })
            .detach();
    }

    /// 确认后打开管理员权限启动：写设置并以管理员身份重启。
    pub(super) fn confirm_run_as_admin(&self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = kwikpaste_ui::confirm(
            ConfirmSpec::new(i18n::t(
                "preferences:schema.settings.permissions.adminRestartConfirm.title",
            ))
            .content(i18n::t(
                "preferences:schema.settings.permissions.adminRestartConfirm.content",
            ))
            .ok_text(i18n::t(
                "preferences:schema.settings.permissions.adminRestartConfirm.ok",
            ))
            .cancel_text(i18n::t("common:actions.cancel")),
            window,
            cx,
        );
        window
            .spawn(cx, async move |cx| {
                if answer.await.unwrap_or(false) {
                    let _ = cx.update(|_, cx| crate::platform::autostart::enable_run_as_admin(cx));
                }
            })
            .detach();
    }

    /// 确认后恢复默认偏好（历史记录不动）。各控件的状态只在构造时按设置初始化，
    /// 所以重置后整个视图按新设置重建，保留当前页、滚动位置和窗口内的展开状态。
    pub(super) fn reset_preferences(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        let answer = kwikpaste_ui::confirm(
            ConfirmSpec::new(i18n::t(
                "preferences:schema.settings.diagnostics.resetPreferences.confirmTitle",
            ))
            .content(i18n::t(
                "preferences:schema.settings.diagnostics.resetPreferences.confirmContent",
            ))
            .ok_text(i18n::t("common:actions.reset"))
            .cancel_text(i18n::t("common:actions.cancel"))
            .danger(),
            window,
            cx,
        );
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if !answer.await.unwrap_or(false) {
                    return;
                }
                let result = core.reset_settings().await;
                let _ = entity.update_in(cx, |this, window, cx| match result {
                    Ok(_) => {
                        crate::platform::apply_language(cx);
                        let (tab, scroll, expanded, anchors) = (
                            this.tab,
                            this.scroll.clone(),
                            this.advanced_expanded.clone(),
                            this.setting_anchors.clone(),
                        );
                        *this = Self::new(window, cx);
                        this.tab = tab;
                        this.scroll = scroll;
                        this.advanced_expanded = expanded;
                        this.setting_anchors = anchors;
                        this.refresh_storage_overview(cx);
                        toast::show(
                            Toast::success(i18n::t("commands:messages.settingsReset")),
                            window,
                            cx,
                        );
                        cx.notify();
                    }
                    Err(error) => {
                        log::warn!("resetting preferences failed: {error:#}");
                        let message = i18n::t_args(
                            "commands:error",
                            &[
                                ("label", &i18n::t("commands:labels.resetSettings")),
                                ("message", &error.to_string()),
                            ],
                        );
                        toast::show(Toast::error(message), window, cx);
                    }
                });
            })
            .detach();
    }

    /// 数据目录行右侧的打开 / 更改 / 还原；迁移中只能打开，自定义目录不可用时不能更改。
    pub(super) fn render_storage_actions(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let location = self.storage_location.as_ref();
        let fallback = location.and_then(|location| location.unavailable_custom_path.as_deref());
        let disabled = self.storage_migrating || fallback.is_some();
        let portable = core_host::core(cx).is_some_and(|core| core.paths().is_portable());
        let open = Button::new("storage-open", i18n::t("preferences:storageLocation.open"))
            .disabled(self.storage_migrating)
            .on_click(
                cx.listener(|this, _, _, cx| this.open_directory(PreferenceDirectory::Data, cx)),
            );
        let change = Button::new(
            "storage-change",
            i18n::t("preferences:storageLocation.change"),
        )
        .disabled(disabled)
        .loading(self.storage_migrating)
        .on_click(cx.listener(|this, _, window, cx| this.change_storage_directory(window, cx)));
        let reset = Button::new(
            "storage-reset",
            i18n::t("preferences:storageLocation.reset"),
        )
        .disabled(
            self.storage_migrating
                || (fallback.is_none() && !location.is_some_and(|location| location.is_custom)),
        )
        .on_click(cx.listener(|this, _, window, cx| this.reset_storage_directory(window, cx)));
        let mut actions = div().flex().items_center().gap(space(2.)).child(open);
        if !portable {
            actions = actions.child(change);
        }
        if !portable
            && location.is_some_and(|location| {
                location.is_custom || location.unavailable_custom_path.is_some()
            })
        {
            actions = actions.child(reset);
        }
        actions.into_any_element()
    }

    pub(super) fn change_storage_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.storage_migrating
            || self
                .storage_location
                .as_ref()
                .is_some_and(|location| location.unavailable_custom_path.is_some())
        {
            return;
        }
        let task = crate::clipboard::view::pin::prompt_for_paths(
            gpui::PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(i18n::t("preferences:storageLocation.pickTitle")),
            },
            cx,
        );
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                let Some(paths) = task.await else {
                    return;
                };
                let Some(parent) = paths.into_iter().next() else {
                    return;
                };
                let _ = entity.update_in(cx, |this, window, cx| {
                    if kwikpaste_core::cloud_sync_provider(&parent).is_some() {
                        let answer = kwikpaste_ui::confirm(
                            ConfirmSpec::new(i18n::t(
                                "preferences:storageLocation.cloudConfirmTitle",
                            ))
                            .content(i18n::t("preferences:storageLocation.cloudConfirmContent"))
                            .ok_text(i18n::t("common:actions.continue"))
                            .cancel_text(i18n::t("common:actions.cancel")),
                            window,
                            cx,
                        );
                        let entity = cx.entity().downgrade();
                        window
                            .spawn(cx, async move |cx| {
                                if answer.await.unwrap_or(false) {
                                    let _ = entity.update(cx, |this, cx| {
                                        this.start_storage_change(parent, cx)
                                    });
                                }
                            })
                            .detach();
                    } else {
                        this.start_storage_change(parent, cx);
                    }
                });
            })
            .detach();
    }

    pub(super) fn start_storage_change(&mut self, parent: PathBuf, cx: &mut Context<Self>) {
        if self.storage_migrating {
            return;
        }
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        self.storage_migrating = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = core.change_storage_location(parent).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.storage_migrating = false;
                match result {
                    Ok(result) => {
                        this.storage_location = Some(result.location);
                        this.storage_overview = None;
                        this.refresh_storage_overview(cx);
                        toast::show(
                            Toast::success(i18n::t("preferences:storageLocation.changed")),
                            window,
                            cx,
                        );
                    }
                    Err(error) => {
                        log::warn!("storage location switch failed: {error:#}");
                        let message = i18n::t_args(
                            "commands:error",
                            &[
                                ("label", &i18n::t("commands:labels.changeStorageLocation")),
                                ("message", &error.to_string()),
                            ],
                        );
                        toast::show(Toast::error(message), window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn reset_storage_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.storage_migrating {
            return;
        }
        let content = match self
            .storage_location
            .as_ref()
            .and_then(|location| location.unavailable_custom_path.as_deref())
        {
            Some(path) => i18n::t_args(
                "preferences:storageLocation.resetUnavailableConfirmContent",
                &[("path", path)],
            ),
            None => i18n::t("preferences:storageLocation.resetConfirmContent"),
        };
        let answer = kwikpaste_ui::confirm(
            ConfirmSpec::new(i18n::t("preferences:storageLocation.resetConfirmTitle"))
                .content(content)
                .ok_text(i18n::t("preferences:storageLocation.reset"))
                .cancel_text(i18n::t("common:actions.cancel")),
            window,
            cx,
        );
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                if answer.await.unwrap_or(false) {
                    let _ = entity.update(cx, |this, cx| this.start_storage_reset(cx));
                }
            })
            .detach();
    }

    pub(super) fn start_storage_reset(&mut self, cx: &mut Context<Self>) {
        if self.storage_migrating {
            return;
        }
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        self.storage_migrating = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = core.reset_storage_location().await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.storage_migrating = false;
                match result {
                    Ok(result) => {
                        this.storage_location = Some(result.location);
                        this.storage_overview = None;
                        this.refresh_storage_overview(cx);
                        toast::show(
                            Toast::success(i18n::t("preferences:storageLocation.restored")),
                            window,
                            cx,
                        );
                    }
                    Err(error) => {
                        log::warn!("storage location switch failed: {error:#}");
                        let message = i18n::t_args(
                            "commands:error",
                            &[
                                ("label", &i18n::t("commands:labels.resetStorageLocation")),
                                ("message", &error.to_string()),
                            ],
                        );
                        toast::show(Toast::error(message), window, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_directory(&self, target: PreferenceDirectory, cx: &mut Context<Self>) {
        let Some(core) = core_host::core(cx) else {
            return;
        };
        match core.preference_directory(target) {
            Ok(path) => cx.reveal_path(&path),
            Err(error) => log::warn!("could not open preference directory: {error:#}"),
        }
    }
}
