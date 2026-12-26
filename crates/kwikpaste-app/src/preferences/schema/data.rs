use kwikpaste_core::settings::paths::SettingKey;

use super::*;

const STORAGE_LIMIT_ACTIONS: &[&str] = &["remind", "cleanup"];

pub(super) fn data_sections() -> Vec<Section> {
    vec![
        Section {
            id: "overview",
            settings: vec![
                Setting::new("overview.dashboard", Control::StorageOverview).keywords(&[
                    "overview",
                    "statistics",
                    "storage",
                    "usage",
                    "count",
                    "category",
                    "trend",
                    "source",
                ]),
            ],
        },
        Section {
            id: "sourceAppMerge",
            settings: vec![
                Setting::new("sourceAppMerge", Control::SourceAppMerge).keywords(&[
                    "app", "source", "merge", "icon", "name", "来源", "应用", "归并", "合并",
                    "图标",
                ]),
            ],
        },
        Section {
            id: "retention",
            settings: vec![
                Setting::new("history.retention", Control::Retention)
                    .path(SettingKey::Retention)
                    .keywords(&["retention", "cleanup", "history", "expire"]),
                Setting::new(
                    "history.maxCount",
                    Control::Number {
                        min: 0,
                        max: u64::from(u32::MAX),
                        suffix: Some("items"),
                    },
                )
                .path(SettingKey::HistoryMaxCount)
                .keywords(&["max", "count", "limit"]),
                Setting::new("history.rules", Control::RetentionRules)
                    .path(SettingKey::HistoryRules)
                    .keywords(&[
                        "retention",
                        "rules",
                        "cleanup",
                        "expire",
                        "image",
                        "text",
                        "size",
                        "sensitive",
                    ]),
                Setting::new(
                    "localData.storageLimit",
                    Control::Number {
                        min: STORAGE_LIMIT_MIN_MB,
                        max: STORAGE_LIMIT_MAX_MB,
                        suffix: Some("mb"),
                    },
                )
                .path(SettingKey::StorageLimitMb)
                .keywords(&["storage", "limit", "size", "quota", "disk"]),
                Setting::new(
                    "localData.storageLimitAction",
                    Control::Segmented(Options::Values(STORAGE_LIMIT_ACTIONS)),
                )
                .path(SettingKey::StorageLimitAction)
                .keywords(&["storage", "limit", "cleanup", "remind"]),
            ],
        },
        Section {
            id: "cleanup",
            settings: vec![
                Setting::new("history.cleanupStatus", Control::CleanupStatus).keywords(&[
                    "cleanup",
                    "status",
                    "protected",
                    "now",
                ]),
                Setting::new("localData.cleanCache", Control::Action { danger: false })
                    .keywords(&["cache", "clean", "storage"]),
                Setting::new("localData.missingFiles", Control::Action { danger: false })
                    .keywords(&["missing files", "broken links", "失效文件", "清理"]),
                Setting::new("localData.clearHistory", Control::Action { danger: true })
                    .keywords(&["clear", "history", "records", "delete"]),
            ],
        },
        Section {
            id: "backup",
            settings: vec![
                Setting::new("backup.export", Control::Action { danger: false }).keywords(&[
                    "export",
                    "backup",
                    "history",
                    "excel",
                    "xlsx",
                    "markdown",
                    "groups",
                    "favorites",
                ]),
                Setting::new("backup.importHistory", Control::Action { danger: false })
                    .keywords(&["import", "backup", "history"]),
                Setting::new("localData.dataDirectory", Control::Action { danger: false })
                    .keywords(&["database", "sqlite", "local", "cache", "image", "icon"]),
            ],
        },
    ]
}
