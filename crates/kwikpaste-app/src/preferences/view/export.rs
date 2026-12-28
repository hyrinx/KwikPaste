//! 导出弹框：加密备份包与可读导出（Excel / Markdown）共用同一个入口。

use super::*;
use crate::format::format_bytes;

/// 导出弹框的两种产物：可完整恢复的 `.kwikpastebak` 备份包，或给人看的 Excel / Markdown。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ExportKind {
    Backup,
    Readable,
}

/// 备份包里放哪些记录：全部、只要收藏，或指定分组。
#[derive(Clone, Copy, PartialEq, Eq)]
enum BackupRange {
    All,
    Favorites,
    Groups,
}

/// 备份密码的最短长度，与 core 导出时的校验一致。
const BACKUP_PASSWORD_MIN_CHARS: usize = 8;

/// 「导出」弹框的内容：顶部分段切换导出类型，下面是对应的表单；可读导出沿用 [`ReadableExportDialog`]。
struct ExportDialog {
    kind: ExportKind,
    backup_mode: SelectState,
    password: TextInput,
    backup_range: BackupRange,
    backup_group_ids: Vec<String>,
    backup_include_ungrouped: bool,
    groups: Vec<kwikpaste_core::presenter::ClipboardGroup>,
    readable: gpui::Entity<ReadableExportDialog>,
    _subscriptions: Vec<Subscription>,
}

impl ExportDialog {
    fn new(
        kind: ExportKind,
        core: kwikpaste_core::Core,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let backup_mode = SelectState::new(
            vec![
                SelectOption::new(
                    "encrypted",
                    i18n::t("preferences:backup.export.modeEncrypted"),
                ),
                SelectOption::new("plain", i18n::t("preferences:backup.export.modePlain")),
            ],
            Some("encrypted"),
            window,
            cx,
        );
        let mode_subscription = backup_mode.on_change(cx, |_, _, cx| cx.notify());

        Self {
            kind,
            backup_mode,
            password: TextInput::new(i18n::t("preferences:backup.export.passwordMin"), window, cx),
            backup_range: BackupRange::All,
            backup_group_ids: Vec::new(),
            backup_include_ungrouped: false,
            groups: Vec::new(),
            readable: cx.new(|cx| ReadableExportDialog::new(core, window, cx)),
            _subscriptions: vec![mode_subscription],
        }
    }

    fn backup_encrypted(&self, cx: &App) -> bool {
        self.backup_mode
            .selected_value(cx)
            .is_none_or(|mode| mode != "plain")
    }

    fn backup_scope(&self) -> BackupScope {
        match self.backup_range {
            BackupRange::All => BackupScope::default(),
            BackupRange::Favorites => BackupScope {
                favorites_only: true,
                ..BackupScope::default()
            },
            BackupRange::Groups => BackupScope {
                favorites_only: false,
                group_ids: Some(self.backup_group_ids.clone()),
                include_ungrouped: self.backup_include_ungrouped,
            },
        }
    }

    /// 点导出前的校验：返回要提示的错误，`None` 表示可以导出。
    fn validation_error(&self, cx: &App) -> Option<gpui::SharedString> {
        match self.kind {
            ExportKind::Backup => {
                if self.backup_range == BackupRange::Groups
                    && self.backup_group_ids.is_empty()
                    && !self.backup_include_ungrouped
                {
                    return Some(i18n::t("preferences:readableExport.noGroups"));
                }
                if !self.backup_encrypted(cx) {
                    return None;
                }
                let length = self.password.value(cx).chars().count();
                if length == 0 {
                    Some(i18n::t("preferences:backup.export.passwordRequired"))
                } else if length < BACKUP_PASSWORD_MIN_CHARS {
                    Some(i18n::t("preferences:backup.export.passwordMin"))
                } else {
                    None
                }
            }
            ExportKind::Readable => {
                let readable = self.readable.read(cx);
                let valid = readable.preview.as_ref().is_some_and(|preview| {
                    preview.item_count > 0
                        && (!readable.include_sensitive || readable.sensitive_confirmed)
                });
                (!valid).then(|| i18n::t("preferences:readableExport.previewRequired"))
            }
        }
    }

    /// 备份范围：分段切换全部 / 仅收藏 / 指定分组，选指定分组时下面列出分组勾选框。
    fn render_backup_range(&self, cx: &Context<Self>) -> gpui::AnyElement {
        let tokens = theme::semantic(cx);
        let entity = cx.entity().downgrade();
        let ranges = div()
            .flex()
            .flex_none()
            .gap(space(0.5))
            .p(space(0.5))
            .rounded(theme::radius::MD)
            .bg(tokens.fill.subtle)
            .children(
                [
                    (
                        BackupRange::All,
                        "backup-range-all",
                        "preferences:readableExport.allRecords",
                    ),
                    (
                        BackupRange::Favorites,
                        "backup-range-favorites",
                        "preferences:readableExport.favorites",
                    ),
                    (
                        BackupRange::Groups,
                        "backup-range-groups",
                        "preferences:readableExport.selectedGroups",
                    ),
                ]
                .map(|(range, id, key)| {
                    let label = i18n::t(key);
                    segment(id, label.clone(), self.backup_range == range, cx)
                        .child(label)
                        .on_click(cx.listener(move |dialog, _, _, cx| {
                            if dialog.backup_range != range {
                                dialog.backup_range = range;
                                cx.notify();
                            }
                        }))
                }),
            );
        let groups = (self.backup_range == BackupRange::Groups).then(|| {
            let rows = self.groups.iter().map(|group| {
                let id = group.id.clone();
                let entity = entity.clone();
                Checkbox::new(format!("backup-group-{id}"))
                    .label(group.name.clone())
                    .checked(self.backup_group_ids.contains(&id))
                    .on_change(move |checked, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |dialog, cx| {
                                dialog.backup_group_ids.retain(|value| value != &id);
                                if checked {
                                    dialog.backup_group_ids.push(id.clone());
                                }
                                cx.notify();
                            });
                        }
                    })
            });
            div().flex().flex_col().gap(space(1.)).children(rows).child(
                Checkbox::new("backup-ungrouped")
                    .label(i18n::t("preferences:readableExport.ungrouped"))
                    .checked(self.backup_include_ungrouped)
                    .on_change(move |checked, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |dialog, cx| {
                                dialog.backup_include_ungrouped = checked;
                                cx.notify();
                            });
                        }
                    }),
            )
        });

        div()
            .flex()
            .flex_col()
            .gap(space(2.))
            .child(div().flex().child(ranges))
            .when_some(groups, |field, rows| {
                field.child(list_tile(tokens).px(space(3.)).py(space(2.5)).child(rows))
            })
            .into_any_element()
    }
}

impl Render for ExportDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = theme::semantic(cx);
        let kinds = div()
            .flex()
            .flex_none()
            .gap(space(0.5))
            .p(space(0.5))
            .rounded(theme::radius::MD)
            .bg(tokens.fill.subtle)
            .children([ExportKind::Backup, ExportKind::Readable].map(|kind| {
                let (id, label) = match kind {
                    ExportKind::Backup => (
                        "export-kind-backup",
                        i18n::t("preferences:backup.export.kindBackup"),
                    ),
                    ExportKind::Readable => (
                        "export-kind-readable",
                        i18n::t("preferences:backup.export.kindReadable"),
                    ),
                };
                segment(id, label.clone(), self.kind == kind, cx)
                    .child(label)
                    .on_click(cx.listener(move |dialog, _, _, cx| {
                        if dialog.kind != kind {
                            dialog.kind = kind;
                            cx.notify();
                        }
                    }))
            }));
        let hint = match (self.kind, self.backup_range) {
            (ExportKind::Backup, BackupRange::All) => {
                i18n::t("preferences:backup.export.kindBackupHint")
            }
            (ExportKind::Backup, _) => i18n::t("preferences:backup.export.partialHint"),
            (ExportKind::Readable, _) => i18n::t("preferences:readableExport.notBackup"),
        };
        let body = match self.kind {
            ExportKind::Backup => div()
                .flex()
                .flex_col()
                .gap(space(4.))
                .pb(space(1.))
                .child(form_field(
                    i18n::t("preferences:backup.export.scope"),
                    self.render_backup_range(cx),
                    tokens,
                ))
                .child(form_field(
                    i18n::t("preferences:backup.export.mode"),
                    div()
                        .flex()
                        .child(
                            Select::new(&self.backup_mode)
                                .width(CONTROL_WIDTH)
                                .accessibility_label(i18n::t("preferences:backup.export.mode")),
                        )
                        .into_any_element(),
                    tokens,
                ))
                .map(|form| {
                    if self.backup_encrypted(cx) {
                        form.child(form_field(
                            i18n::t("preferences:backup.export.password"),
                            div()
                                .flex()
                                .flex_col()
                                .gap(space(1.5))
                                .child(Input::new(&self.password))
                                .child(
                                    div()
                                        .kp_text(TextSize::Xs)
                                        .text_color(tokens.text.secondary)
                                        .child(i18n::t("preferences:backup.export.encryptedHint")),
                                )
                                .into_any_element(),
                            tokens,
                        ))
                    } else {
                        form.child(
                            div()
                                .kp_text(TextSize::Xs)
                                .text_color(tokens.status.warning.solid)
                                .child(i18n::t("preferences:backup.export.plainWarning")),
                        )
                    }
                })
                .into_any_element(),
            ExportKind::Readable => self.readable.clone().into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .gap(space(4.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space(2.))
                    .child(div().flex().child(kinds))
                    .child(
                        div()
                            .kp_text(TextSize::Xs)
                            .text_color(tokens.text.secondary)
                            .child(hint),
                    ),
            )
            .child(body)
    }
}

/// 按弹框里的选项导出备份包：先选保存位置，再交给 core 打包（加密时带密码）。
async fn export_backup_file(
    core: kwikpaste_core::Core,
    dialog: gpui::Entity<ExportDialog>,
    cx: &mut gpui::AsyncWindowContext,
) {
    let Ok((encrypted, password, scope)) = cx.update(|_, cx| {
        let dialog = dialog.read(cx);
        (
            dialog.backup_encrypted(cx),
            dialog.password.value(cx).to_string(),
            dialog.backup_scope(),
        )
    }) else {
        return;
    };
    let name = if scope.favorites_only {
        "KwikPaste-favorites.kwikpastebak"
    } else {
        "KwikPaste-history.kwikpastebak"
    };
    let Ok(prompt) = cx.update(|_, cx| {
        let directory = core
            .preference_directory(PreferenceDirectory::Data)
            .unwrap_or_else(|_| std::env::temp_dir());
        clipboard::view::pin::prompt_for_new_path(&directory, name, cx)
    }) else {
        log::warn!("could not open backup save dialog");
        return;
    };
    let Some(path) = prompt.await else {
        return;
    };
    // 明文备份不能带密码（core 会拒绝），切到明文前输过的密码在这里丢掉。
    let options = backup::ExportHistoryBackupOptions {
        mode: if encrypted {
            BackupExportMode::Encrypted
        } else {
            BackupExportMode::Plain
        },
        password: encrypted.then_some(password),
        scope,
    };
    let message = match core.export_history_backup(path, options).await {
        Ok(result) => {
            log::info!("history backup exported: {}", result.path);
            Toast::success(i18n::t_args(
                "commands:messages.backupExported",
                &[
                    ("count", &result.item_count.to_string()),
                    ("size", &format_bytes(result.total_bytes)),
                ],
            ))
        }
        Err(error) => {
            log::warn!("history backup export failed: {error:#}");
            Toast::error(i18n::t_args(
                "commands:error",
                &[
                    ("label", &i18n::t("commands:labels.exportBackup")),
                    ("message", &error.to_string()),
                ],
            ))
        }
    };
    let _ = cx.update(|window, cx| toast::show(message, window, cx));
}

/// 按弹框里预览过的选项导出 Excel / Markdown：按分组拆分时选目录，否则选文件。
async fn export_readable_files(
    core: kwikpaste_core::Core,
    dialog: gpui::Entity<ExportDialog>,
    cx: &mut gpui::AsyncWindowContext,
) {
    let Ok((options, fingerprint)) = cx.update(|_, cx| {
        let readable = dialog.read(cx).readable.read(cx);
        (
            readable.export_options(cx),
            readable
                .preview
                .as_ref()
                .map(|preview| preview.fingerprint.clone()),
        )
    }) else {
        return;
    };
    let Some(fingerprint) = fingerprint else {
        log::warn!("readable export confirmed without a preview");
        return;
    };
    let path = if options.split_by_group {
        let Ok(prompt) = cx.update(|_, cx| {
            clipboard::view::pin::prompt_for_paths(
                gpui::PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: None,
                },
                cx,
            )
        }) else {
            log::warn!("could not open readable export directory dialog");
            return;
        };
        prompt.await.and_then(|paths| paths.into_iter().next())
    } else {
        let Ok(prompt) = cx.update(|_, cx| {
            let directory = core
                .preference_directory(PreferenceDirectory::Data)
                .unwrap_or_else(|_| std::env::temp_dir());
            let name = if options.format == ExportFormat::Markdown {
                "KwikPaste-readable.md"
            } else {
                "KwikPaste-readable.xlsx"
            };
            clipboard::view::pin::prompt_for_new_path(&directory, name, cx)
        }) else {
            log::warn!("could not open readable export save dialog");
            return;
        };
        prompt.await
    };
    let Some(path) = path else {
        return;
    };
    match core.export_readable_data(options, fingerprint, path).await {
        Ok(result) => log::info!("readable export written: {}", result.path),
        Err(error) => {
            log::warn!("readable export failed: {error:#}");
            let _ = cx.update(|window, cx| {
                toast::show(
                    Toast::error(i18n::t_args(
                        "commands:error",
                        &[
                            ("label", &i18n::t("commands:labels.exportReadableData")),
                            ("message", &error.to_string()),
                        ],
                    )),
                    window,
                    cx,
                )
            });
        }
    }
}

struct ReadableExportDialog {
    core: kwikpaste_core::Core,
    format: SelectState,
    _subscriptions: Vec<Subscription>,
    favorites_only: bool,
    include_sensitive: bool,
    sensitive_confirmed: bool,
    groups: Vec<kwikpaste_core::presenter::ClipboardGroup>,
    groups_ready: bool,
    group_ids: Option<Vec<String>>,
    include_ungrouped: bool,
    split_by_group: bool,
    preview: Option<ExportPreview>,
    preview_generation: u64,
    preview_failed: bool,
}

impl ReadableExportDialog {
    fn new(core: kwikpaste_core::Core, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let format = SelectState::new(
            vec![
                SelectOption::new("xlsx", i18n::t("preferences:readableExport.formatXlsx")),
                SelectOption::new(
                    "markdown",
                    i18n::t("preferences:readableExport.formatMarkdown"),
                ),
            ],
            Some("xlsx"),
            window,
            cx,
        );
        let format_subscription = format.on_change(cx, |this, _, cx| {
            this.invalidate_preview(cx);
        });
        Self {
            core,
            format,
            _subscriptions: vec![format_subscription],
            favorites_only: false,
            include_sensitive: false,
            sensitive_confirmed: false,
            groups: Vec::new(),
            groups_ready: false,
            group_ids: None,
            include_ungrouped: true,
            split_by_group: false,
            preview: None,
            preview_generation: 0,
            preview_failed: false,
        }
    }

    fn export_options(&self, cx: &App) -> ExportOptions {
        ExportOptions {
            format: if self
                .format
                .selected_value(cx)
                .is_some_and(|format| format == "markdown")
            {
                ExportFormat::Markdown
            } else {
                ExportFormat::Xlsx
            },
            favorites_only: self.favorites_only,
            group_ids: self.group_ids.clone(),
            include_ungrouped: self.include_ungrouped,
            split_by_group: self.split_by_group,
            include_sensitive: self.include_sensitive,
        }
    }

    fn invalidate_preview(&mut self, cx: &mut Context<Self>) {
        self.preview_generation = self.preview_generation.wrapping_add(1);
        self.preview = None;
        self.preview_failed = false;
        cx.notify();
    }

    fn prepare_preview(&mut self, cx: &mut Context<Self>) {
        let options = self.export_options(cx);
        let core = self.core.clone();
        self.invalidate_preview(cx);
        let generation = self.preview_generation;
        cx.spawn(async move |this, cx| {
            let result = core.preview_readable_export(options).await;
            let _ = this.update(cx, |dialog, cx| {
                if dialog.preview_generation != generation {
                    return;
                }
                match result {
                    Ok(preview) => dialog.preview = Some(preview),
                    Err(error) => {
                        dialog.preview_failed = true;
                        log::warn!("readable export preview failed: {error:#}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ReadableExportDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity().downgrade();
        let selected_groups = self.group_ids.clone();
        let group_rows = selected_groups.map(|selected| {
            let rows = self.groups.iter().map(|group| {
                let id = group.id.clone();
                let checked = selected.contains(&id);
                let entity = entity.clone();
                Checkbox::new(format!("readable-group-{id}"))
                    .label(group.name.clone())
                    .checked(checked)
                    .disabled(!self.groups_ready)
                    .on_change(move |checked, _, cx| {
                        if let Some(entity) = entity.upgrade() {
                            entity.update(cx, |dialog, cx| {
                                let ids = dialog.group_ids.get_or_insert_with(Vec::new);
                                if checked {
                                    if !ids.contains(&id) {
                                        ids.push(id.clone());
                                    }
                                } else {
                                    ids.retain(|value| value != &id);
                                }
                                dialog.invalidate_preview(cx);
                            });
                        }
                    })
            });
            div().flex().flex_col().gap(space(1.)).children(rows).child(
                Checkbox::new("readable-ungrouped")
                    .label(i18n::t("preferences:readableExport.ungrouped"))
                    .checked(self.include_ungrouped)
                    .on_change({
                        let entity = entity.clone();
                        move |checked, _, cx| {
                            if let Some(entity) = entity.upgrade() {
                                entity.update(cx, |dialog, cx| {
                                    dialog.include_ungrouped = checked;
                                    dialog.invalidate_preview(cx);
                                });
                            }
                        }
                    }),
            )
        });
        let tokens = theme::semantic(cx);
        let preview_summary = self.preview.as_ref().map(|preview| {
            let summary = i18n::t_args(
                "preferences:readableExport.summary",
                &[
                    ("groups", &preview.groups.len().to_string()),
                    ("items", &preview.item_count.to_string()),
                    ("files", &preview.file_count.to_string()),
                ],
            );
            div()
                .flex()
                .flex_col()
                .gap(space(1.))
                .p(space(3.))
                .rounded(theme::radius::MD)
                .bg(tokens.fill.faint)
                .kp_text(TextSize::Xs)
                .text_color(tokens.text.secondary)
                .child(
                    div()
                        .kp_text(TextSize::Sm)
                        .text_color(tokens.text.primary)
                        .child(summary),
                )
                .child(i18n::t_args(
                    "preferences:readableExport.excluded",
                    &[("count", &preview.excluded_sensitive.to_string())],
                ))
                .children(
                    preview
                        .groups
                        .iter()
                        .map(|group| format!("{} · {}", group.name, group.count)),
                )
                .when(preview.item_count == 0, |element| {
                    element.child(
                        div()
                            .text_color(tokens.status.warning.solid)
                            .child(i18n::t("preferences:readableExport.empty")),
                    )
                })
        });
        let selecting_groups = self.group_ids.is_some();
        let groups_mode = div()
            .flex()
            .flex_none()
            .gap(space(0.5))
            .p(space(0.5))
            .rounded(theme::radius::MD)
            .bg(tokens.fill.subtle)
            .children([false, true].map(|selected_mode| {
                let label = if selected_mode {
                    i18n::t("preferences:readableExport.selectedGroups")
                } else {
                    i18n::t("preferences:readableExport.allGroups")
                };
                segment(
                    if selected_mode {
                        "readable-groups-selected"
                    } else {
                        "readable-groups-all"
                    },
                    label.clone(),
                    selecting_groups == selected_mode,
                    cx,
                )
                .child(label)
                .on_click(cx.listener(move |dialog, _, _, cx| {
                    if dialog.group_ids.is_some() != selected_mode {
                        dialog.group_ids = selected_mode.then(Vec::new);
                        dialog.invalidate_preview(cx);
                    }
                }))
            }));
        // 竖排的表单项：文件格式、分组范围、输出方式、内容范围，最后是预览按钮和预览结果。
        div()
            .flex()
            .flex_col()
            .gap(space(4.))
            .pb(space(1.))
            .child(form_field(
                i18n::t("preferences:readableExport.format"),
                div()
                    .flex()
                    .child(
                        Select::new(&self.format)
                            .width(CONTROL_WIDTH)
                            .accessibility_label(i18n::t("preferences:readableExport.format")),
                    )
                    .into_any_element(),
                tokens,
            ))
            .child(form_field(
                i18n::t("preferences:readableExport.groups"),
                div()
                    .flex()
                    .flex_col()
                    .gap(space(2.))
                    .child(div().flex().child(groups_mode))
                    .when_some(group_rows, |field, rows| {
                        field.child(list_tile(tokens).px(space(3.)).py(space(2.5)).child(rows))
                    })
                    .into_any_element(),
                tokens,
            ))
            .child(form_field(
                i18n::t("preferences:readableExport.output"),
                Checkbox::new("readable-split")
                    .label(i18n::t("preferences:readableExport.split"))
                    .checked(self.split_by_group)
                    .on_change({
                        let entity = entity.clone();
                        move |checked, _, cx| {
                            if let Some(entity) = entity.upgrade() {
                                entity.update(cx, |dialog, cx| {
                                    dialog.split_by_group = checked;
                                    dialog.invalidate_preview(cx);
                                });
                            }
                        }
                    })
                    .into_any_element(),
                tokens,
            ))
            .child(form_field(
                i18n::t("preferences:readableExport.range"),
                div()
                    .flex()
                    .flex_col()
                    .gap(space(2.))
                    .child(
                        Checkbox::new("readable-favorites")
                            .label(i18n::t("preferences:readableExport.favorites"))
                            .checked(self.favorites_only)
                            .on_change({
                                let entity = entity.clone();
                                move |checked, _, cx| {
                                    if let Some(entity) = entity.upgrade() {
                                        entity.update(cx, |dialog, cx| {
                                            dialog.favorites_only = checked;
                                            dialog.invalidate_preview(cx);
                                        });
                                    }
                                }
                            }),
                    )
                    .child(
                        Checkbox::new("readable-sensitive")
                            .label(i18n::t("preferences:readableExport.includeSensitive"))
                            .checked(self.include_sensitive)
                            .on_change({
                                let entity = entity.clone();
                                move |checked, _, cx| {
                                    if let Some(entity) = entity.upgrade() {
                                        entity.update(cx, |dialog, cx| {
                                            dialog.include_sensitive = checked;
                                            dialog.sensitive_confirmed = false;
                                            dialog.invalidate_preview(cx);
                                        });
                                    }
                                }
                            }),
                    )
                    .when(self.include_sensitive, |element| {
                        let entity = entity.clone();
                        element.child(
                            Checkbox::new("readable-sensitive-confirm")
                                .label(i18n::t("preferences:readableExport.confirmSensitive"))
                                .checked(self.sensitive_confirmed)
                                .on_change(move |checked, _, cx| {
                                    if let Some(entity) = entity.upgrade() {
                                        entity.update(cx, |dialog, cx| {
                                            dialog.sensitive_confirmed = checked;
                                            cx.notify();
                                        });
                                    }
                                }),
                        )
                    })
                    .into_any_element(),
                tokens,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space(2.))
                    .child(
                        div().flex().child(
                            Button::new(
                                "readable-preview",
                                i18n::t("preferences:readableExport.preview"),
                            )
                            .on_click(cx.listener(
                                |dialog, _, _, cx| {
                                    dialog.prepare_preview(cx);
                                },
                            )),
                        ),
                    )
                    .when(self.preview_failed, |element| {
                        element.child(
                            div()
                                .kp_text(TextSize::Xs)
                                .text_color(tokens.status.warning.solid)
                                .child(i18n::t("preferences:readableExport.retryPreview")),
                        )
                    })
                    .when_some(preview_summary, |element, summary| element.child(summary)),
            )
    }
}

impl Preferences {
    /// 「导出」弹框：备份包和 Excel / Markdown 共用一个弹框，`kind` 决定先显示哪一种。
    pub(super) fn open_export(
        &self,
        kind: ExportKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        let dialog = cx.new(|cx| ExportDialog::new(kind, core.clone(), window, cx));
        let readable = dialog.read(cx).readable.downgrade();
        let backup_dialog = dialog.downgrade();
        let groups_core = core.clone();
        window
            .spawn(cx, async move |cx| match groups_core.list_groups().await {
                Ok(groups) => {
                    let _ = backup_dialog.update(cx, |dialog, cx| {
                        dialog.groups = groups.clone();
                        cx.notify();
                    });
                    let _ = readable.update(cx, |dialog, cx| {
                        dialog.groups = groups;
                        dialog.groups_ready = true;
                        cx.notify();
                    });
                }
                Err(error) => log::warn!("load readable export groups failed: {error:#}"),
            })
            .detach();
        let content = dialog.clone();
        let validation_dialog = dialog.downgrade();
        let answer = form_dialog(
            DialogSpec::new(i18n::t("preferences:backup.export.dialogTitle"))
                .ok_text(i18n::t("preferences:readableExport.export"))
                .cancel_text(i18n::t("common:actions.cancel"))
                .validate(move |window, cx| {
                    let Some(dialog) = validation_dialog.upgrade() else {
                        return false;
                    };
                    let Some(error) = dialog.read(cx).validation_error(cx) else {
                        return true;
                    };
                    toast::show(Toast::error(error), window, cx);
                    false
                }),
            move |_, _| content.clone().into_any_element(),
            window,
            cx,
        );
        window
            .spawn(cx, async move |cx| {
                if !answer.await.unwrap_or(false) {
                    return;
                }
                let Ok(kind) = cx.update(|_, cx| dialog.read(cx).kind) else {
                    return;
                };
                match kind {
                    ExportKind::Backup => export_backup_file(core, dialog, cx).await,
                    ExportKind::Readable => export_readable_files(core, dialog, cx).await,
                }
            })
            .detach();
    }
}
