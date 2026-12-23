//! 备份导入：选文件、确认导入范围与冲突策略，再交给 core 应用。

use super::*;

impl Preferences {
    pub(super) fn import_backup(&self, _window: &mut Window, cx: &mut Context<Self>) {
        let prompt = clipboard::view::pin::prompt_for_paths(
            gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: None,
            },
            cx,
        );
        let entity = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let Some(path) = prompt.await.and_then(|paths| paths.into_iter().next()) else {
                return;
            };
            let _ = entity.update_in(cx, |_this, window, cx| {
                Preferences::show_import_confirmation(path, window, cx);
            });
        })
        .detach();
    }
}

impl Preferences {
    pub(super) fn show_import_confirmation(path: PathBuf, window: &mut Window, cx: &mut App) {
        let mode = match backup::inspect_backup_file(&path) {
            Ok(mode) => mode,
            Err(error) => {
                log::warn!("invalid backup file: {}: {error:#}", path.display());
                toast::show(
                    Toast::error(i18n::t_args(
                        "commands:error",
                        &[
                            ("label", &i18n::t("commands:labels.importBackup")),
                            ("message", &error.to_string()),
                        ],
                    )),
                    window,
                    cx,
                );
                return;
            }
        };
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        let password = TextInput::new(i18n::t("preferences:backup.import.password"), window, cx);
        let strategy = SelectState::new(
            vec![
                SelectOption::new("merge", i18n::t("preferences:backup.import.strategyMerge")),
                SelectOption::new(
                    "overwrite",
                    i18n::t("preferences:backup.import.strategyOverwrite"),
                ),
            ],
            Some("merge"),
            window,
            cx,
        );
        let import_settings = Rc::new(Cell::new(true));
        let password_for_content = password.clone();
        let strategy_for_content = strategy.clone();
        let settings_for_content = import_settings.clone();
        let answer = form_dialog(
            DialogSpec::new(i18n::t("preferences:backup.import.title"))
                .ok_text(i18n::t("preferences:backup.import.ok"))
                .cancel_text(i18n::t("common:actions.cancel")),
            move |_, _cx| {
                let settings_flag = settings_for_content.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(space(2.))
                    .child(div().kp_text(TextSize::Sm).child(match mode {
                        BackupContainerMode::Encrypted => {
                            i18n::t("preferences:backup.import.typeEncrypted")
                        }
                        BackupContainerMode::Plain => {
                            i18n::t("preferences:backup.import.typePlain")
                        }
                    }))
                    .child(Input::new(&password_for_content))
                    .child(
                        Select::new(&strategy_for_content)
                            .width(rems(16.))
                            .accessibility_label(i18n::t("preferences:backup.import.strategy")),
                    )
                    .child(
                        Checkbox::new("backup-import-settings")
                            .label(i18n::t("preferences:backup.import.importSettings"))
                            .checked(settings_flag.get())
                            .on_change(move |checked, window, _| {
                                settings_flag.set(checked);
                                window.refresh();
                            }),
                    )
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
                let (password, strategy) = cx
                    .update(|_, cx| {
                        (
                            password.value(cx).to_string(),
                            strategy
                                .selected_value(cx)
                                .unwrap_or_else(|| "merge".into()),
                        )
                    })
                    .unwrap_or_default();
                let strategy = if strategy == "overwrite" {
                    BackupImportStrategy::Overwrite
                } else {
                    BackupImportStrategy::Merge
                };
                let result = core
                    .import_history_backup(
                        backup::ImportHistoryBackupInput {
                            path: path.clone(),
                            password: (!password.is_empty()).then_some(password),
                            import_settings: import_settings.get(),
                        },
                        strategy,
                    )
                    .await;
                let message = match result {
                    Ok(result) => {
                        log::info!(
                            "history backup imported: {} items, {} skipped, restart_required={}",
                            result.imported_items,
                            result.skipped_items,
                            result.requires_restart
                        );
                        Toast::success(match result.strategy {
                            BackupImportStrategy::Merge => i18n::t_args(
                                "commands:messages.backupImported",
                                &[
                                    ("imported", &result.imported_items.to_string()),
                                    ("skipped", &result.skipped_items.to_string()),
                                ],
                            ),
                            BackupImportStrategy::Overwrite => {
                                i18n::t("commands:messages.backupOverwriteImported")
                            }
                        })
                    }
                    Err(error) => {
                        log::warn!("history backup import failed: {error:#}");
                        Toast::error(i18n::t_args(
                            "commands:error",
                            &[
                                ("label", &i18n::t("commands:labels.importBackup")),
                                ("message", &error.to_string()),
                            ],
                        ))
                    }
                };
                let _ = cx.update(|window, cx| toast::show(message, window, cx));
            })
            .detach();
    }
}

pub(crate) fn backup_confirmation_required(_: BackupContainerMode) -> bool {
    true
}
