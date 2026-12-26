//! 来源应用：偏好页的应用过滤列表、手动添加、归并视图与清理。

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Context;
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::app_ids::AppCanonical;
use crate::clipboard::AppIconStore;
use crate::clipboard::apps_registry::{
    self, merge_app_versions, merge_clipboard_apps, refresh_running_apps, sort_clipboard_apps,
};
use crate::db::models::{ClipboardApp, Platform};
use crate::error::Result;
use crate::root::Core;

/// 偏好页来源应用列表项：在数据库模型上补齐图标的绝对路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardAppView {
    pub id: String,
    pub name: String,
    pub icon_file: Option<String>,
    pub icon_path: Option<String>,
    pub platform: Platform,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 来源应用彻底清除后的结果计数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SourceAppPurge {
    pub removed_sources: u64,
    pub removed_items: u64,
    pub removed_icons: u64,
}

/// 历史记录里出现过的一个来源应用（同一归属组的各版本合成一项）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryApp {
    pub ids: Vec<String>,
    pub name: String,
    pub icon_path: Option<String>,
}

/// 单个来源应用的历史记录里收藏与置顶的条数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProtectedItemCounts {
    pub favorites: i64,
    pub pinned: i64,
}

/// 左栏的一个最终归并组：可能同时包含自动归属与用户手动拖入的成员。
#[derive(Debug, Clone)]
pub struct MergeGroup {
    /// 组代表 id（`canonical_id`）。
    pub id: String,
    pub name: String,
    pub icon_path: Option<String>,
    /// 组内全部来源路径，按 id 升序；点击箭头展开显示。
    pub apps: Vec<ClipboardAppView>,
    /// 组内历史记录总数。
    pub history_count: i64,
    /// 组内收藏历史记录总数。
    pub favorite_count: i64,
    /// 组内置顶历史记录总数。
    pub pinned_count: i64,
    /// 组显示名称当前取自哪个成员（自动选择或用户手动指定）。
    pub name_source_id: String,
    /// 组显示图标当前取自哪个成员。
    pub icon_source_id: String,
    /// 是否已有用户手动指定的显示名称或图标；此时右键提供「恢复自动选择」。
    pub has_display_override: bool,
}

/// 「整理 → 来源归并」页的数据：全部来源自动成组，只列一栏待手动调整。
#[derive(Debug, Clone)]
pub struct SourceAppMergeView {
    pub groups: Vec<MergeGroup>,
    /// 每个来源 id 在历史记录里的条数。
    pub history_counts: HashMap<String, i64>,
    /// 每个来源 id 的收藏与置顶条数。
    pub protected_counts: HashMap<String, ProtectedItemCounts>,
}

/// 把来源应用数据库模型转换为偏好页可直接渲染的视图模型。
fn build_clipboard_app_view(store: &AppIconStore, app: ClipboardApp) -> ClipboardAppView {
    let icon_path = app
        .icon_file
        .as_deref()
        .and_then(|name| store.icon_path(name).to_str().map(str::to_owned));

    ClipboardAppView {
        id: app.id,
        name: app.name,
        icon_file: app.icon_file,
        icon_path,
        platform: app.platform,
        created_at: app.created_at,
        updated_at: app.updated_at,
    }
}

impl Core {
    /// 按 id 批量取来源应用。
    pub async fn list_apps(&self, ids: Vec<String>) -> Result<Vec<ClipboardApp>> {
        let core = self.clone();
        self.hop(
            async move { crate::db::apps::list_apps_by_ids(&core.0.db.pool().await, &ids).await },
        )
        .await
    }

    /// 可过滤的应用：数据库里已知的应用加上本次枚举到的运行中应用，同一归属组的多个安装版本只列最新的
    /// 那个（勾选与命中都按应用比较，见 [`crate::app_ids`]），按名称排序。
    pub async fn list_all_apps(&self) -> Result<Vec<ClipboardAppView>> {
        if self.0.fixture_apps {
            return Ok(selftest_apps());
        }

        let core = self.clone();
        self.hop(async move {
            let running = refresh_running_apps(&core.0).await?;
            let known = crate::db::apps::list_all_apps(&core.0.db.pool().await).await?;
            let canonical = core.0.apps.canonical();
            let mut apps = merge_app_versions(merge_clipboard_apps(known, running), &canonical);

            sort_clipboard_apps(&mut apps);
            Ok(apps
                .into_iter()
                .map(|app| build_clipboard_app_view(&core.0.app_icons, app))
                .collect())
        })
        .await
    }

    /// 本次实时枚举到的运行中应用，不合并数据库里留存的来源应用；同一归属组的多个安装版本只列最新的
    /// 那个（勾选与命中都按应用比较，见 [`crate::app_ids`]），按名称排序。
    pub async fn list_running_apps(&self) -> Result<Vec<ClipboardAppView>> {
        if self.0.fixture_apps {
            return Ok(selftest_apps());
        }

        let core = self.clone();
        self.hop(async move {
            let canonical = core.0.apps.canonical();
            let mut apps = merge_app_versions(refresh_running_apps(&core.0).await?, &canonical);
            sort_clipboard_apps(&mut apps);
            Ok(apps
                .into_iter()
                .map(|app| build_clipboard_app_view(&core.0.app_icons, app))
                .collect())
        })
        .await
    }

    /// 历史记录里出现过的来源应用（搜索框的应用筛选），最近复制过的在前。同一归属组的多个安装版本
    /// 合成一项，名称和图标取最近的版本，`ids` 列出全部版本供查询使用。
    pub async fn list_history_apps(&self) -> Result<Vec<HistoryApp>> {
        let core = self.clone();
        self.hop(async move {
            let rows = crate::db::apps::list_history_apps(&core.0.db.pool().await).await?;
            let canonical = AppCanonical::from_apps(&rows);
            let mut apps: Vec<(String, HistoryApp)> = Vec::new();
            for row in rows {
                let group = canonical.key(&row.id);
                if let Some((_, app)) = apps.iter_mut().find(|(key, _)| *key == group) {
                    app.ids.push(row.id);
                    continue;
                }
                let view = build_clipboard_app_view(&core.0.app_icons, row);
                apps.push((
                    group,
                    HistoryApp {
                        ids: vec![view.id],
                        name: view.name,
                        icon_path: view.icon_path,
                    },
                ));
            }
            Ok(apps.into_iter().map(|(_, app)| app).collect())
        })
        .await
    }

    /// 从用户选择的应用路径（macOS `.app` / Windows `.exe`）登记来源应用。
    pub async fn add_app_from_path(&self, path: PathBuf) -> Result<ClipboardAppView> {
        let core = self.clone();
        self.hop(async move {
            let app = apps_registry::add_app_from_path(&core.0, path).await?;
            Ok(build_clipboard_app_view(&core.0.app_icons, app))
        })
        .await
    }

    /// 删除没有被历史记录引用的来源应用，返回实际删除的 id。
    pub async fn delete_unreferenced_apps(&self, ids: Vec<String>) -> Result<Vec<String>> {
        let core = self.clone();
        self.hop(async move { apps_registry::delete_unreferenced_apps(&core.0, ids).await })
            .await
    }

    /// 把 `ids` 所在归并组并入 `target_id` 所在组；只改 `canonical_id`，不改历史记录。
    /// 仅存在于内存缓存、尚未入库的运行中应用先补登记，避免拖入后静默失败。
    pub async fn merge_source_apps(&self, target_id: String, ids: Vec<String>) -> Result<()> {
        let core = self.clone();
        self.hop(async move {
            let pool = core.0.db.pool().await;
            let mut targets: Vec<&str> = ids.iter().map(String::as_str).collect();
            targets.push(target_id.as_str());
            ensure_apps_registered(&core.0, &pool, &targets).await?;
            merge_groups_with_best_representative(&pool, &target_id, &targets).await?;
            core.0.apps.load_from_db(&core.0).await
        })
        .await
    }

    /// 把单个来源应用移入 `target_id` 所在组，原组其余成员保持原组。
    /// 与 [`Self::merge_source_apps`] 的差别：后者把来源所在的整组一起并入。
    pub async fn move_source_app_into(&self, target_id: String, id: String) -> Result<()> {
        let core = self.clone();
        self.hop(async move {
            let pool = core.0.db.pool().await;
            ensure_apps_registered(&core.0, &pool, &[id.as_str(), target_id.as_str()]).await?;
            crate::db::apps::move_app_into_group(&pool, &target_id, &id).await?;
            core.0.apps.load_from_db(&core.0).await
        })
        .await
    }

    /// 把单个来源应用从所属组拆出，自成一组。
    pub async fn detach_source_app(&self, id: String) -> Result<()> {
        let core = self.clone();
        self.hop(async move {
            let pool = core.0.db.pool().await;
            ensure_apps_registered(&core.0, &pool, &[id.as_str()]).await?;
            crate::db::apps::detach_source_app(&pool, &id).await?;
            core.0.apps.load_from_db(&core.0).await
        })
        .await
    }

    /// 彻底清除指定来源应用：删除它们的全部历史记录（含收藏与置顶）、图片与缩略图、
    /// 来源应用记录，以及不再被其他应用引用的图标文件。
    pub async fn purge_source_apps(&self, ids: Vec<String>) -> Result<SourceAppPurge> {
        let core = self.clone();
        self.hop(async move {
            let _ocr = core.0.ocr.suspend().await;
            let _exclusive = core.0.cleanup.exclusive().await;
            let pool = core.0.db.pool().await;
            let purged = crate::db::apps::purge_source_apps(&pool, &ids).await?;
            crate::clipboard::cleanup::apply_outcome(&core.0, &purged.items, "source app").await;

            let mut removed_icons = 0u64;
            for file_name in &purged.unreferenced_icons {
                match core.0.app_icons.remove_icon(file_name) {
                    Ok(()) => removed_icons += 1,
                    Err(error) => {
                        log::warn!("remove unreferenced app icon {file_name} failed: {error:#}");
                    }
                }
            }

            core.0.apps.load_from_db(&core.0).await?;
            Ok(SourceAppPurge {
                removed_sources: purged.removed_apps,
                removed_items: purged.items.removed,
                removed_icons,
            })
        })
        .await
    }

    /// 汇总「来源归并」页的数据：全部来源按当前规则自动成组，用户只能手动拆分或合并。
    pub async fn source_app_merge_view(&self) -> Result<SourceAppMergeView> {
        let core = self.clone();
        self.hop(async move {
            let pool = core.0.db.pool().await;
            let (known, counts) = tokio::join!(crate::db::apps::list_all_apps(&pool), async {
                sqlx::query_as::<_, (String, i64, i64, i64)>(
                    "SELECT source_app_id, COUNT(*), \
                         COALESCE(SUM(is_favorite), 0), COALESCE(SUM(is_pinned), 0) \
                         FROM clipboard_items \
                         WHERE source_app_id IS NOT NULL GROUP BY source_app_id",
                )
                .fetch_all(&pool)
                .await
                .context("failed to count clipboard items per source app")
            },);
            let overrides = crate::db::apps::list_group_display_overrides(&pool).await?;
            let (all, counts) = (known?, counts?);
            let mut history_counts = HashMap::new();
            let mut protected_counts = HashMap::new();
            for (id, total, favorites, pinned) in counts {
                history_counts.insert(id.clone(), total);
                protected_counts.insert(id, ProtectedItemCounts { favorites, pinned });
            }
            let assigned: Vec<ClipboardApp> = all
                .iter()
                .filter(|app| !app.canonical_id.is_empty())
                .cloned()
                .collect();
            let canonical = AppCanonical::from_apps(&assigned);

            let mut by_group: HashMap<String, Vec<ClipboardApp>> = HashMap::new();
            for app in &all {
                by_group
                    .entry(canonical.key(&app.id))
                    .or_default()
                    .push(app.clone());
            }

            let mut groups = Vec::new();
            for (key, mut members) in by_group {
                members.sort_by(|left, right| {
                    history_counts
                        .get(&right.id)
                        .copied()
                        .unwrap_or_default()
                        .cmp(&history_counts.get(&left.id).copied().unwrap_or_default())
                        .then_with(|| left.id.cmp(&right.id))
                });
                let automatic = members
                    .iter()
                    .min_by(|left, right| {
                        left.name
                            .chars()
                            .count()
                            .cmp(&right.name.chars().count())
                            .then_with(|| right.icon_file.is_some().cmp(&left.icon_file.is_some()))
                            .then_with(|| left.id.cmp(&right.id))
                    })
                    .expect("group has at least one app")
                    .id
                    .clone();
                let override_display = overrides.get(&key);
                let name_source_id = override_display
                    .and_then(|display| display.name_source_id.clone())
                    .filter(|id| members.iter().any(|app| &app.id == id))
                    .unwrap_or_else(|| automatic.clone());
                let icon_source_id = override_display
                    .and_then(|display| display.icon_source_id.clone())
                    .filter(|id| members.iter().any(|app| &app.id == id))
                    .unwrap_or_else(|| automatic.clone());
                let has_display_override = override_display.is_some_and(|display| {
                    display.name_source_id.is_some() || display.icon_source_id.is_some()
                });
                let representative_id = key.clone();
                let views: Vec<ClipboardAppView> = members
                    .iter()
                    .cloned()
                    .map(|app| build_clipboard_app_view(&core.0.app_icons, app))
                    .collect();
                let history_count = members
                    .iter()
                    .map(|app| history_counts.get(&app.id).copied().unwrap_or_default())
                    .sum();
                let protected_total = members
                    .iter()
                    .filter_map(|app| protected_counts.get(&app.id).copied())
                    .fold(ProtectedItemCounts::default(), |mut total, counts| {
                        total.favorites += counts.favorites;
                        total.pinned += counts.pinned;
                        total
                    });
                let name_app = members
                    .iter()
                    .find(|app| app.id == name_source_id)
                    .unwrap_or_else(|| {
                        members
                            .iter()
                            .find(|app| app.id == automatic)
                            .expect("group has at least one app")
                    });
                let icon_app = members
                    .iter()
                    .find(|app| app.id == icon_source_id)
                    .unwrap_or(name_app);
                let display_name = if name_app.name.is_empty() {
                    name_app.id.clone()
                } else {
                    name_app.name.clone()
                };
                let display_icon = icon_app
                    .icon_file
                    .clone()
                    .or_else(|| members.iter().find_map(|app| app.icon_file.clone()));
                let display_icon_path = display_icon
                    .as_deref()
                    .and_then(|name| core.0.app_icons.icon_path(name).to_str().map(str::to_owned));
                groups.push(MergeGroup {
                    id: representative_id,
                    name: display_name,
                    icon_path: display_icon_path,
                    apps: views,
                    history_count,
                    favorite_count: protected_total.favorites,
                    pinned_count: protected_total.pinned,
                    name_source_id,
                    icon_source_id,
                    has_display_override,
                });
            }
            groups.sort_by(|left, right| {
                left.name
                    .to_lowercase()
                    .cmp(&right.name.to_lowercase())
                    .then_with(|| left.id.cmp(&right.id))
            });

            Ok(SourceAppMergeView {
                groups,
                history_counts,
                protected_counts,
            })
        })
        .await
    }

    /// 手动指定某个归并组显示的名称或图标取自哪个成员；`None` 表示该项恢复自动选择。
    /// 组显示只影响归并页展示，不改成员归属或历史记录。
    pub async fn set_source_app_group_display(
        &self,
        group_id: String,
        name_source_id: Option<String>,
        icon_source_id: Option<String>,
    ) -> Result<()> {
        let core = self.clone();
        self.hop(async move {
            let pool = core.0.db.pool().await;
            crate::db::apps::set_group_display_override(
                &pool,
                &group_id,
                name_source_id.as_deref(),
                icon_source_id.as_deref(),
            )
            .await?;

            Ok(())
        })
        .await
    }
}

/// 拖动操作可能选中尚未入库的运行中应用；按缓存先登记，后续归并/拆出才能落到数据库。
async fn ensure_apps_registered(
    core: &crate::root::CoreInner,
    pool: &sqlx::SqlitePool,
    ids: &[&str],
) -> Result<()> {
    for &id in ids {
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_apps WHERE id = ?")
            .bind(id)
            .fetch_one(pool)
            .await
            .context("failed to check registered source app")?;
        if exists == 0
            && let Some(app) = core.apps.get(id)
        {
            crate::db::apps::upsert_app(pool, &app).await?;
        }
    }
    Ok(())
}

/// 合并两组的代表：在涉及的全部来源里取名称最短者作新代表（与组显示规则一致），
/// 使组显示名与图标不因拖动方向来回跳动。
async fn merge_groups_with_best_representative(
    pool: &sqlx::SqlitePool,
    target_id: &str,
    ids: &[&str],
) -> Result<()> {
    let apps = crate::db::apps::list_all_apps(pool).await?;
    let group_ids: Vec<String> = apps
        .iter()
        .filter(|app| {
            app.id == target_id
                || ids.contains(&app.id.as_str())
                || ids.contains(&app.canonical_id.as_str())
        })
        .map(|app| app.id.clone())
        .collect();
    let best_id = crate::db::apps::representative_of(&apps, &group_ids)
        .map(|app| app.id.clone())
        .unwrap_or_else(|| target_id.to_owned());
    let ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
    crate::db::apps::merge_into_group(pool, &best_id, &ids).await
}

/// 自测里的来源应用必须不受宿主机当前进程清单影响，截图才能逐像素复现。
fn selftest_apps() -> Vec<ClipboardAppView> {
    [
        ("Fixture Browser", r"C:\KwikPaste\fixture-browser.exe"),
        ("Fixture Editor", r"C:\KwikPaste\fixture-editor.exe"),
        ("Fixture Mail", r"C:\KwikPaste\fixture-mail.exe"),
        ("Fixture Notes", r"C:\KwikPaste\fixture-notes.exe"),
        ("Fixture Terminal", r"C:\KwikPaste\fixture-terminal.exe"),
        ("Fixture Writer", r"C:\KwikPaste\fixture-writer.exe"),
    ]
    .into_iter()
    .map(|(name, id)| ClipboardAppView {
        id: id.to_owned(),
        name: name.to_owned(),
        icon_file: None,
        icon_path: None,
        platform: Platform::Windows,
        created_at: DateTime::UNIX_EPOCH,
        updated_at: DateTime::UNIX_EPOCH,
    })
    .collect()
}
