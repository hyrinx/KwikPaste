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
    /// 独立来源组 id（`clipboard_app_groups.id`）。
    pub id: String,
    /// 成组时固定、可手动修改的显示名称快照。
    pub name: String,
    /// 固定显示图标的文件名快照。
    pub icon_file: Option<String>,
    pub icon_path: Option<String>,
    /// 组内全部来源路径，按 id 升序；点击箭头展开显示。
    pub apps: Vec<ClipboardAppView>,
    /// 组内历史记录总数。
    pub history_count: i64,
    /// 组内收藏历史记录总数。
    pub favorite_count: i64,
    /// 组内置顶历史记录总数。
    pub pinned_count: i64,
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
            let mut positions: HashMap<String, usize> = HashMap::new();
            let mut apps: Vec<HistoryApp> = Vec::new();
            for row in rows {
                let group = canonical.key(&row.id);
                if let Some(&index) = positions.get(&group) {
                    apps[index].ids.push(row.id);
                    continue;
                }
                let view = build_clipboard_app_view(&core.0.app_icons, row);
                positions.insert(group, apps.len());
                apps.push(HistoryApp {
                    ids: vec![view.id],
                    name: view.name,
                    icon_path: view.icon_path,
                });
            }
            Ok(apps)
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

    /// 把 `source_group_ids` 各组的全部成员并入 `target_group_id` 组；只改 `group_id`，
    /// 保留目标组的固定显示值，源组变空后删除组行。
    pub async fn merge_source_apps(
        &self,
        target_group_id: String,
        source_group_ids: Vec<String>,
    ) -> Result<()> {
        let core = self.clone();
        self.hop(async move {
            let pool = core.0.db.pool().await;
            crate::db::apps::merge_groups(&pool, &target_group_id, &source_group_ids).await?;
            core.0.apps.load_from_db(&core.0).await
        })
        .await
    }

    /// 把单个来源应用移入 `target_group_id` 组，原组其余成员保持原组。
    /// 与 [`Self::merge_source_apps`] 的差别：后者把来源所在的整组一起并入。
    pub async fn move_source_app_into(&self, target_group_id: String, id: String) -> Result<()> {
        let core = self.clone();
        self.hop(async move {
            let pool = core.0.db.pool().await;
            ensure_apps_registered(&core.0, &pool, &[id.as_str()]).await?;
            crate::db::apps::move_app_into_group(&pool, &target_group_id, &id).await?;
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
            let (known, counts, group_rows) = tokio::join!(
                crate::db::apps::list_all_apps(&pool),
                async {
                    sqlx::query_as::<_, (String, i64, i64, i64)>(
                        "SELECT source_app_id, COUNT(*), \
                             COALESCE(SUM(is_favorite), 0), COALESCE(SUM(is_pinned), 0) \
                             FROM clipboard_items \
                             WHERE source_app_id IS NOT NULL GROUP BY source_app_id",
                    )
                    .fetch_all(&pool)
                    .await
                    .context("failed to count clipboard items per source app")
                },
                crate::db::apps::list_all_app_groups(&pool),
            );
            let (all, counts, group_rows) = (known?, counts?, group_rows?);
            let group_by_id: HashMap<String, crate::db::models::ClipboardAppGroup> = group_rows
                .into_iter()
                .map(|group| (group.id.clone(), group))
                .collect();
            let mut history_counts = HashMap::new();
            let mut protected_counts = HashMap::new();
            for (id, total, favorites, pinned) in counts {
                history_counts.insert(id.clone(), total);
                protected_counts.insert(id, ProtectedItemCounts { favorites, pinned });
            }
            let mut by_group: HashMap<String, Vec<ClipboardApp>> = HashMap::new();
            for app in &all {
                if !app.group_id.is_empty() {
                    by_group
                        .entry(app.group_id.clone())
                        .or_default()
                        .push(app.clone());
                }
            }

            let mut groups = Vec::new();
            for (group_id, mut members) in by_group {
                let Some(group) = group_by_id.get(&group_id) else {
                    continue;
                };
                members.sort_by(|left, right| {
                    history_counts
                        .get(&right.id)
                        .copied()
                        .unwrap_or_default()
                        .cmp(&history_counts.get(&left.id).copied().unwrap_or_default())
                        .then_with(|| left.id.cmp(&right.id))
                });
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
                let display_icon_path = group
                    .icon_file
                    .as_deref()
                    .and_then(|name| core.0.app_icons.icon_path(name).to_str().map(str::to_owned));
                groups.push(MergeGroup {
                    id: group_id,
                    name: group.name.clone(),
                    icon_file: group.icon_file.clone(),
                    icon_path: display_icon_path,
                    apps: views,
                    history_count,
                    favorite_count: protected_total.favorites,
                    pinned_count: protected_total.pinned,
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

    /// 手动指定某个归并组的显示名称或图标取自哪个成员，把该成员的当前值写入组显示快照。
    /// 组显示只影响归并展示，不改成员归属或历史记录。
    pub async fn set_source_app_group_display(
        &self,
        group_id: String,
        field: crate::db::apps::GroupDisplayField,
        source_id: String,
    ) -> Result<()> {
        let core = self.clone();
        self.hop(async move {
            let pool = core.0.db.pool().await;
            crate::db::apps::set_group_display_source(&pool, &group_id, field, &source_id).await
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
