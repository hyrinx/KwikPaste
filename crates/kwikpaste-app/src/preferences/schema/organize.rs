use kwikpaste_core::settings::paths::SettingKey;

use super::*;

const SORTS: &[&str] = &["createdAtDesc", "updatedAtDesc", "useCountDesc"];

pub(super) fn organize_sections() -> Vec<Section> {
    vec![
        Section {
            id: "groupBar",
            settings: vec![
                Setting::new("organizing.groupBarLayout", Control::GroupBarLayout).keywords(&[
                    "group",
                    "bar",
                    "order",
                    "visible",
                    "分组栏",
                    "分组",
                    "排序",
                    "显示",
                    "隐藏",
                ]),
            ],
        },
        Section {
            id: "organizeRules",
            settings: vec![
                Setting::new("autoGroupRules", Control::AutoGroupRules)
                    .path(SettingKey::AutoGroupRules)
                    .keywords(&["group", "app", "source", "code", "editor", "snippet"]),
                Setting::new("customRules", Control::CustomRules)
                    .path(SettingKey::CustomRules)
                    .keywords(&["regex", "pattern", "snippet", "sensitive", "ignore"]),
            ],
        },
        Section {
            id: "sort",
            settings: vec![
                Setting::new("search.sort", Control::Segmented(Options::Values(SORTS)))
                    .path(SettingKey::Sort)
                    .keywords(&["sort", "frequency", "usage", "created", "updated"]),
                Setting::new("copy.updateOnReuse", Control::Switch)
                    .path(SettingKey::UpdateOnReuse)
                    .keywords(&[
                        "copy",
                        "paste",
                        "reuse",
                        "sort",
                        "frequency",
                        "复用",
                        "重新使用",
                    ]),
            ],
        },
        Section {
            id: "organizing",
            settings: vec![
                Setting::new("organizing.hideFavoritesInAll", Control::Switch)
                    .path(SettingKey::HideFavoritesInAll)
                    .keywords(&["favorite", "hide", "all", "收藏", "隐藏"]),
                Setting::new("organizing.autoFavorite", Control::Switch)
                    .path(SettingKey::AutoFavorite)
                    .keywords(&["note", "favorite", "auto"]),
            ],
        },
        Section {
            id: "deleteProtection",
            settings: vec![
                Setting::new("actions.deleteConfirm", Control::Switch)
                    .path(SettingKey::DeleteConfirm)
                    .keywords(&["delete", "confirm"]),
                Setting::new("actions.deleteFavoriteItems", Control::Switch)
                    .path(SettingKey::DeleteFavoriteItems)
                    .keywords(&["delete", "favorite", "allow"]),
                Setting::new("actions.deleteFavoriteConfirm", Control::Switch)
                    .path(SettingKey::DeleteFavoriteConfirm)
                    .keywords(&["delete", "favorite", "confirm"])
                    .child_of("actions.deleteFavoriteItems", |settings| {
                        !settings.clipboard.content.delete_favorite_items
                    }),
                Setting::new(
                    "actions.deleteFavoriteItemsOnlyInFavoriteGroup",
                    Control::Switch,
                )
                .path(SettingKey::DeleteFavoriteItemsOnlyInFavoriteGroup)
                .keywords(&["delete", "favorite", "group"])
                .child_of("actions.deleteFavoriteItems", |settings| {
                    !settings.clipboard.content.delete_favorite_items
                }),
                Setting::new("actions.deletePinnedItems", Control::Switch)
                    .path(SettingKey::DeletePinnedItems)
                    .keywords(&["delete", "pinned", "pin", "allow"]),
                Setting::new("actions.deletePinnedConfirm", Control::Switch)
                    .path(SettingKey::DeletePinnedConfirm)
                    .keywords(&["delete", "pinned", "pin", "confirm"])
                    .child_of("actions.deletePinnedItems", |settings| {
                        !settings.clipboard.content.delete_pinned_items
                    }),
            ],
        },
    ]
}
