//! 来源应用仓储：以 macOS bundle id / Windows exe 路径作主键去重，
//! 同 id 二次入库走「保留 created_at、刷新 name/icon_file/updated_at」语义——
//! 应用改名或换图标时无需重建条目，引用方（`clipboard_items.source_app_id`）天然跟着更新。
//!
//! 归并组是独立实体（`clipboard_app_groups`）：每个组有独立 id，成员通过
//! `clipboard_apps.group_id` 指向它。显示名称与图标在成组时快照固定，之后只有手动修改才变化；
//! 新来源首次入库时按路径族或「平台 + 归一化名称」继承已有组，否则新建组。有成员成组，
//! 最后一个成员离开后删除组行。

use std::collections::HashSet;

use anyhow::Context;
use chrono::Utc;
use sqlx::{QueryBuilder, Sqlite, SqlitePool, Transaction};
use uuid::Uuid;

use crate::app_ids::InitialMergeIndex;
use crate::db::models::{ClipboardApp, ClipboardAppGroup};
use crate::error::Result;

const SELECT_APP: &str = "SELECT id, name, icon_file, group_id, platform, created_at, updated_at \
     FROM clipboard_apps";

/// 按 id 查单条记录。
#[allow(dead_code)]
pub async fn find_app_by_id(pool: &SqlitePool, id: &str) -> Result<Option<ClipboardApp>> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT_APP);
    qb.push(" WHERE id = ").push_bind(id.to_owned());
    let row = qb
        .build_query_as::<ClipboardApp>()
        .fetch_optional(pool)
        .await
        .context("failed to find clipboard app by id")?;
    Ok(row)
}

/// 按 id 列表批量取——给前端渲染卡片时一次性补齐 icon/name 用。
/// 空列表直接返回空结果，避免拼出 `IN ()` 这种非法 SQL。
pub async fn list_apps_by_ids(pool: &SqlitePool, ids: &[String]) -> Result<Vec<ClipboardApp>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT_APP);
    qb.push(" WHERE id IN (");
    let mut sep = qb.separated(", ");
    for id in ids {
        sep.push_bind(id.clone());
    }
    qb.push(")");
    let rows = qb
        .build_query_as::<ClipboardApp>()
        .fetch_all(pool)
        .await
        .context("failed to list clipboard apps by ids")?;
    Ok(rows)
}

/// 列出全部已知应用（监听过程中捕获、手动添加或默认忽略物化的应用）。
/// 名称按大小写不敏感升序，给前端过滤选择 UI 一个稳定顺序。
pub async fn list_all_apps(pool: &SqlitePool) -> Result<Vec<ClipboardApp>> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT_APP);
    qb.push(" ORDER BY name COLLATE NOCASE ASC, id ASC");
    let rows = qb
        .build_query_as::<ClipboardApp>()
        .fetch_all(pool)
        .await
        .context("failed to list all clipboard apps")?;
    Ok(rows)
}

/// 列出全部来源归并组，按名称稳定排序。
pub async fn list_all_app_groups(pool: &SqlitePool) -> Result<Vec<ClipboardAppGroup>> {
    let rows = sqlx::query_as::<_, ClipboardAppGroup>(
        "SELECT id, name, icon_file, created_at, updated_at FROM clipboard_app_groups \
         ORDER BY name COLLATE NOCASE ASC, id ASC",
    )
    .fetch_all(pool)
    .await
    .context("failed to list all source app groups")?;
    Ok(rows)
}

/// 历史记录里出现过的来源应用，最近复制过的在前（搜索框的应用筛选）。
pub async fn list_history_apps(pool: &SqlitePool) -> Result<Vec<ClipboardApp>> {
    let rows = sqlx::query_as::<_, ClipboardApp>(
        "SELECT clipboard_apps.id, clipboard_apps.name, clipboard_apps.icon_file, \
         clipboard_apps.group_id, clipboard_apps.platform, \
         clipboard_apps.created_at, clipboard_apps.updated_at \
         FROM clipboard_apps JOIN (SELECT source_app_id, MAX(created_at) AS last_copied \
         FROM clipboard_items WHERE source_app_id IS NOT NULL GROUP BY source_app_id) AS used \
         ON used.source_app_id = clipboard_apps.id ORDER BY used.last_copied DESC",
    )
    .fetch_all(pool)
    .await
    .context("failed to list clipboard apps used in history")?;
    Ok(rows)
}

/// 删除未被历史记录引用的来源应用，返回实际删除的应用 id。
/// 删除后若某组再无成员，同事务删除组行。
pub async fn delete_unreferenced_apps(pool: &SqlitePool, ids: &[String]) -> Result<Vec<String>> {
    let mut deleted = Vec::new();
    let mut tx = pool
        .begin()
        .await
        .context("failed to begin unreferenced app deletion")?;

    for id in ids {
        let group_id: Option<String> =
            sqlx::query_scalar("SELECT group_id FROM clipboard_apps WHERE id = ?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .context("failed to read group of unreferenced app")?;
        let Some(group_id) = group_id else {
            continue;
        };
        let result = sqlx::query(
            "DELETE FROM clipboard_apps \
             WHERE id = ? \
               AND NOT EXISTS (SELECT 1 FROM clipboard_items WHERE source_app_id = ? LIMIT 1)",
        )
        .bind(id)
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("failed to delete unreferenced clipboard app")?;

        if result.rows_affected() > 0 {
            deleted.push(id.clone());
            if !group_id.is_empty() {
                prune_empty_group_tx(&mut tx, &group_id).await?;
            }
        }
    }

    tx.commit()
        .await
        .context("failed to commit unreferenced app deletion")?;
    Ok(deleted)
}

/// 为应用新建一个组并返回组 id；显示名称与图标取应用当前值的快照。
async fn create_group_tx(
    tx: &mut Transaction<'_, Sqlite>,
    name: &str,
    icon_file: Option<&str>,
) -> Result<String> {
    let group_id = Uuid::new_v4().simple().to_string();
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO clipboard_app_groups (id, name, icon_file, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(group_id.as_str())
    .bind(name)
    .bind(icon_file)
    .bind(now)
    .bind(now)
    .execute(&mut **tx)
    .await
    .context("failed to insert source app group")?;
    Ok(group_id)
}

/// 组已无成员时删除组行；返回被删组的图标文件名（没有删除或没有图标时为 `None`）。
async fn prune_empty_group_tx(
    tx: &mut Transaction<'_, Sqlite>,
    group_id: &str,
) -> Result<Option<Option<String>>> {
    let row: Option<(Option<String>,)> = sqlx::query_as(
        "DELETE FROM clipboard_app_groups WHERE id = ? \
         AND NOT EXISTS (SELECT 1 FROM clipboard_apps WHERE clipboard_apps.group_id = ?) \
         RETURNING icon_file",
    )
    .bind(group_id)
    .bind(group_id)
    .fetch_optional(&mut **tx)
    .await
    .context("failed to prune empty source app group")?;
    Ok(row.map(|(icon_file,)| icon_file))
}

/// 应用用于显示与建组快照的名称：名称为空时退回 id。
fn app_display_name(app: &ClipboardApp) -> &str {
    if app.name.is_empty() {
        app.id.as_str()
    } else {
        app.name.as_str()
    }
}

/// upsert：id 已存在则只刷新 name / icon_file / updated_at，保留已有组（组显示快照不跟随变化）；
/// 不存在则继承同路径族或同「平台 + 归一化名称」的已有组，否则新建组。返回生效的 `group_id`。
/// 显式分两路而非依赖 `INSERT OR REPLACE`：后者会重置 created_at 与（潜在的）外键级联。
pub async fn upsert_app(pool: &SqlitePool, app: &ClipboardApp) -> Result<String> {
    let now = Utc::now();
    let updated = sqlx::query(
        "UPDATE clipboard_apps SET name = ?, icon_file = ?, updated_at = ? WHERE id = ?",
    )
    .bind(app.name.as_str())
    .bind(app.icon_file.as_deref())
    .bind(now)
    .bind(app.id.as_str())
    .execute(pool)
    .await
    .context("failed to update clipboard app")?;

    if updated.rows_affected() > 0 {
        let group_id: String =
            sqlx::query_scalar("SELECT group_id FROM clipboard_apps WHERE id = ?")
                .bind(app.id.as_str())
                .fetch_one(pool)
                .await
                .context("failed to read group_id of updated app")?;
        if !group_id.is_empty() {
            return Ok(group_id);
        }
        backfill_app_groups(pool).await?;
        let group_id = sqlx::query_scalar("SELECT group_id FROM clipboard_apps WHERE id = ?")
            .bind(app.id.as_str())
            .fetch_one(pool)
            .await
            .context("failed to read backfilled group_id of updated app")?;
        return Ok(group_id);
    }

    let existing = list_all_apps(pool).await?;
    let index = InitialMergeIndex::new(&existing);
    let inherited = index.group_for_new_app(app, &existing);

    let mut tx = pool
        .begin()
        .await
        .context("failed to begin source app insert")?;
    let group_id = match inherited {
        Some(group_id) => group_id,
        None => create_group_tx(&mut tx, app_display_name(app), app.icon_file.as_deref()).await?,
    };
    sqlx::query(
        "INSERT INTO clipboard_apps (id, name, icon_file, group_id, platform, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(app.id.as_str())
    .bind(app.name.as_str())
    .bind(app.icon_file.as_deref())
    .bind(group_id.as_str())
    .bind(app.platform)
    .bind(app.created_at)
    .bind(app.updated_at)
    .execute(&mut *tx)
    .await
    .context("failed to insert clipboard app")?;
    tx.commit()
        .await
        .context("failed to commit source app insert")?;
    Ok(group_id)
}

/// 给尚无有效组的存量应用归组（旧备份导入后或脏数据修复），并清理没有成员的组；幂等。
/// 返回本次分配组的应用行数。
pub async fn backfill_app_groups(pool: &SqlitePool) -> Result<usize> {
    sqlx::query(
        "DELETE FROM clipboard_app_groups WHERE NOT EXISTS \
         (SELECT 1 FROM clipboard_apps WHERE clipboard_apps.group_id = clipboard_app_groups.id)",
    )
    .execute(pool)
    .await
    .context("failed to prune empty source app groups")?;

    let groups: HashSet<String> = sqlx::query_scalar("SELECT id FROM clipboard_app_groups")
        .fetch_all(pool)
        .await
        .context("failed to load source app group ids")?
        .into_iter()
        .collect();
    let apps = list_all_apps(pool).await?;
    let mut assigned: Vec<ClipboardApp> = apps
        .iter()
        .filter(|app| groups.contains(&app.group_id))
        .cloned()
        .collect();
    let missing: Vec<ClipboardApp> = apps
        .into_iter()
        .filter(|app| !groups.contains(&app.group_id))
        .collect();
    if missing.is_empty() {
        return Ok(0);
    }

    let mut tx = pool
        .begin()
        .await
        .context("failed to begin source app group backfill")?;
    let mut assigned_count = 0usize;
    for mut app in missing {
        let index = InitialMergeIndex::new(&assigned);
        let group_id = match index.group_for_new_app(&app, &assigned) {
            Some(group_id) => group_id,
            None => {
                create_group_tx(&mut tx, app_display_name(&app), app.icon_file.as_deref()).await?
            }
        };
        sqlx::query("UPDATE clipboard_apps SET group_id = ? WHERE id = ?")
            .bind(group_id.as_str())
            .bind(app.id.as_str())
            .execute(&mut *tx)
            .await
            .context("failed to backfill clipboard app group")?;
        app.group_id = group_id;
        assigned.push(app);
        assigned_count += 1;
    }
    tx.commit()
        .await
        .context("failed to commit source app group backfill")?;
    Ok(assigned_count)
}

/// 归并组可单独指定的显示字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupDisplayField {
    Name,
    Icon,
}

/// 手动指定某个归并组的显示名称或图标取自哪个成员，写入组显示值的快照。
/// 只接受组内成员；非成员或组不存在时不做改动。
pub async fn set_group_display_source(
    pool: &SqlitePool,
    group_id: &str,
    field: GroupDisplayField,
    source_id: &str,
) -> Result<()> {
    let Some(app) = find_app_by_id(pool, source_id).await? else {
        return Ok(());
    };
    if app.group_id != group_id {
        return Ok(());
    }
    let now = Utc::now();
    match field {
        GroupDisplayField::Name => {
            sqlx::query("UPDATE clipboard_app_groups SET name = ?, updated_at = ? WHERE id = ?")
                .bind(app_display_name(&app))
                .bind(now)
                .bind(group_id)
                .execute(pool)
                .await
                .context("failed to update source app group name")?;
        }
        GroupDisplayField::Icon => {
            sqlx::query(
                "UPDATE clipboard_app_groups SET icon_file = ?, updated_at = ? WHERE id = ?",
            )
            .bind(app.icon_file.as_deref())
            .bind(now)
            .bind(group_id)
            .execute(pool)
            .await
            .context("failed to update source app group icon")?;
        }
    }
    Ok(())
}

/// 把 `source_group_ids` 各组的全部成员并入 `target_group_id` 组（保留目标组显示值），
/// 源组无成员后删除。只改 `group_id`，不改历史记录。
pub async fn merge_groups(
    pool: &SqlitePool,
    target_group_id: &str,
    source_group_ids: &[String],
) -> Result<()> {
    if source_group_ids
        .iter()
        .all(|source| source == target_group_id)
    {
        return Ok(());
    }
    let mut tx = pool
        .begin()
        .await
        .context("failed to begin app group merge")?;
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_app_groups WHERE id = ?")
        .bind(target_group_id)
        .fetch_one(&mut *tx)
        .await
        .context("failed to check target app group")?;
    if exists == 0 {
        tx.rollback()
            .await
            .context("failed to roll back empty app group merge")?;
        return Ok(());
    }

    let mut moved = false;
    for source in source_group_ids {
        if source == target_group_id {
            continue;
        }
        let updated = sqlx::query("UPDATE clipboard_apps SET group_id = ? WHERE group_id = ?")
            .bind(target_group_id)
            .bind(source.as_str())
            .execute(&mut *tx)
            .await
            .context("failed to repoint app group membership")?;
        moved |= updated.rows_affected() > 0;
        prune_empty_group_tx(&mut tx, source).await?;
    }
    if moved {
        sqlx::query("UPDATE clipboard_app_groups SET updated_at = ? WHERE id = ?")
            .bind(Utc::now())
            .bind(target_group_id)
            .execute(&mut *tx)
            .await
            .context("failed to touch merged app group")?;
    }
    tx.commit()
        .await
        .context("failed to commit app group merge")?;
    Ok(())
}

/// 把单个来源应用移入 `target_group_id` 组；原组其余成员保持原组，原组无成员后删除组行。
pub async fn move_app_into_group(pool: &SqlitePool, target_group_id: &str, id: &str) -> Result<()> {
    let mut tx = pool.begin().await.context("failed to begin app move")?;
    let target_exists: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_app_groups WHERE id = ?")
            .bind(target_group_id)
            .fetch_one(&mut *tx)
            .await
            .context("failed to check target app group")?;
    if target_exists == 0 {
        tx.rollback()
            .await
            .context("failed to roll back missing app move")?;
        return Ok(());
    }
    let current: Option<String> =
        sqlx::query_scalar("SELECT group_id FROM clipboard_apps WHERE id = ?")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .context("failed to load moved app group")?;
    let Some(current) = current else {
        tx.rollback()
            .await
            .context("failed to roll back missing moved app")?;
        return Ok(());
    };
    if current == target_group_id {
        tx.rollback()
            .await
            .context("failed to roll back noop app move")?;
        return Ok(());
    }

    sqlx::query("UPDATE clipboard_apps SET group_id = ? WHERE id = ?")
        .bind(target_group_id)
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("failed to move app group membership")?;
    if !current.is_empty() {
        prune_empty_group_tx(&mut tx, &current).await?;
    }
    sqlx::query("UPDATE clipboard_app_groups SET updated_at = ? WHERE id = ?")
        .bind(Utc::now())
        .bind(target_group_id)
        .execute(&mut *tx)
        .await
        .context("failed to touch target app group")?;
    tx.commit().await.context("failed to commit app move")?;
    Ok(())
}

/// 彻底清除来源应用的数据库结果：删除的记录（含需要清理的图片文件名）、
/// 删除的应用行数，以及不再被任何来源应用或组显示引用的图标文件名。
#[derive(Debug, Default)]
pub struct PurgedSourceApps {
    pub items: crate::db::items::CleanupOutcome,
    pub removed_apps: u64,
    pub unreferenced_icons: Vec<String>,
}

/// 彻底删除指定来源应用：删除它们的全部历史记录（含收藏与置顶）、应用记录，
/// 删除因此变空的组，并返回不再被引用的图标文件名。
/// 图片文件、图标文件与内存缓存由调用方清理。
pub async fn purge_source_apps(pool: &SqlitePool, ids: &[String]) -> Result<PurgedSourceApps> {
    let mut ids: Vec<String> = ids.iter().filter(|id| !id.is_empty()).cloned().collect();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Ok(PurgedSourceApps::default());
    }

    let mut tx = pool
        .begin()
        .await
        .context("failed to begin source app purge")?;

    let mut qb = QueryBuilder::<Sqlite>::new(
        "SELECT id, icon_file, group_id FROM clipboard_apps WHERE id IN (",
    );
    {
        let mut sep = qb.separated(", ");
        for id in &ids {
            sep.push_bind(id.clone());
        }
    }
    qb.push(")");
    let deleted_rows: Vec<(String, Option<String>, String)> = qb
        .build_query_as()
        .fetch_all(&mut *tx)
        .await
        .context("failed to load source apps for purge")?;
    if deleted_rows.is_empty() {
        tx.rollback()
            .await
            .context("failed to roll back empty source app purge")?;
        return Ok(PurgedSourceApps::default());
    }

    let mut qb =
        QueryBuilder::<Sqlite>::new("DELETE FROM clipboard_items WHERE source_app_id IN (");
    {
        let mut sep = qb.separated(", ");
        for id in &ids {
            sep.push_bind(id.clone());
        }
    }
    qb.push(") RETURNING kind, content, size");
    let deleted_items = qb
        .build_query_as::<crate::db::items::DeletedRow>()
        .fetch_all(&mut *tx)
        .await
        .context("failed to delete clipboard items of purged source apps")?;
    let mut items = crate::db::items::CleanupOutcome::default();
    crate::db::items::absorb_deleted(&mut items, deleted_items);

    let mut qb = QueryBuilder::<Sqlite>::new("DELETE FROM clipboard_apps WHERE id IN (");
    {
        let mut sep = qb.separated(", ");
        for id in &ids {
            sep.push_bind(id.clone());
        }
    }
    qb.push(")");
    let removed_apps = qb
        .build()
        .execute(&mut *tx)
        .await
        .context("failed to delete purged source apps")?
        .rows_affected();

    let mut affected_groups: HashSet<String> = HashSet::new();
    let mut candidate_icons: HashSet<String> = HashSet::new();
    for (_, icon_file, group_id) in &deleted_rows {
        if !group_id.is_empty() {
            affected_groups.insert(group_id.clone());
        }
        if let Some(icon_file) = icon_file {
            candidate_icons.insert(icon_file.clone());
        }
    }
    for group_id in affected_groups {
        if let Some(Some(icon_file)) = prune_empty_group_tx(&mut tx, &group_id).await? {
            candidate_icons.insert(icon_file);
        }
    }

    let mut unreferenced_icons = Vec::new();
    if !candidate_icons.is_empty() {
        let referenced: Vec<String> = sqlx::query_scalar(
            "SELECT icon_file FROM clipboard_apps WHERE icon_file IS NOT NULL \
             UNION SELECT icon_file FROM clipboard_app_groups WHERE icon_file IS NOT NULL",
        )
        .fetch_all(&mut *tx)
        .await
        .context("failed to load remaining app icon references")?;
        let referenced: HashSet<String> = referenced.into_iter().collect();
        unreferenced_icons = candidate_icons
            .into_iter()
            .filter(|icon_file| !referenced.contains(icon_file))
            .collect();
        unreferenced_icons.sort();
    }

    tx.commit()
        .await
        .context("failed to commit source app purge")?;
    Ok(PurgedSourceApps {
        items,
        removed_apps,
        unreferenced_icons,
    })
}

/// 把 `id` 从所属组拆出，新建一个独立的组；原组无剩余成员时删除组行。
/// 本来就单独成组的应用不做改动。
pub async fn detach_source_app(pool: &SqlitePool, id: &str) -> Result<()> {
    let Some(app) = find_app_by_id(pool, id).await? else {
        return Ok(());
    };
    let mut tx = pool.begin().await.context("failed to begin app detach")?;
    if !app.group_id.is_empty() {
        let members: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_apps WHERE group_id = ?")
                .bind(app.group_id.as_str())
                .fetch_one(&mut *tx)
                .await
                .context("failed to count app group members")?;
        if members <= 1 {
            tx.rollback()
                .await
                .context("failed to roll back single-member app detach")?;
            return Ok(());
        }
    }

    let group_id =
        create_group_tx(&mut tx, app_display_name(&app), app.icon_file.as_deref()).await?;
    sqlx::query("UPDATE clipboard_apps SET group_id = ? WHERE id = ?")
        .bind(group_id.as_str())
        .bind(app.id.as_str())
        .execute(&mut *tx)
        .await
        .context("failed to detach app group membership")?;
    if !app.group_id.is_empty() {
        prune_empty_group_tx(&mut tx, &app.group_id).await?;
    }
    tx.commit().await.context("failed to commit app detach")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::Platform;
    use crate::db::test_support::memory_pool;
    use chrono::DateTime;

    fn sample_app(id: &str) -> ClipboardApp {
        let ts = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        ClipboardApp {
            id: id.to_owned(),
            name: format!("name-{id}"),
            icon_file: Some(format!("{id}.ico")),
            group_id: String::new(),
            platform: Platform::Macos,
            created_at: ts,
            updated_at: ts,
        }
    }

    async fn group_of(pool: &SqlitePool, id: &str) -> String {
        find_app_by_id(pool, id).await.unwrap().unwrap().group_id
    }

    async fn group_row(pool: &SqlitePool, group_id: &str) -> (String, Option<String>) {
        sqlx::query_as("SELECT name, icon_file FROM clipboard_app_groups WHERE id = ?")
            .bind(group_id)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    async fn group_ids(pool: &SqlitePool) -> Vec<String> {
        let mut ids: Vec<String> = sqlx::query_scalar("SELECT id FROM clipboard_app_groups")
            .fetch_all(pool)
            .await
            .unwrap();
        ids.sort();
        ids
    }

    #[tokio::test]
    async fn insert_creates_group_with_display_snapshot() {
        let pool = memory_pool().await;
        let mut app = sample_app("com.example.foo");
        app.icon_file = Some("foo.ico".to_owned());
        let group_id = upsert_app(&pool, &app).await.unwrap();
        assert!(!group_id.is_empty());

        let got = find_app_by_id(&pool, &app.id).await.unwrap().unwrap();
        assert_eq!(got.id, app.id);
        assert_eq!(got.group_id, group_id);
        assert_eq!(got.name, "name-com.example.foo");
        assert_eq!(got.icon_file.as_deref(), Some("foo.ico"));
        assert_eq!(
            group_row(&pool, &group_id).await,
            (
                "name-com.example.foo".to_owned(),
                Some("foo.ico".to_owned())
            )
        );
    }

    #[tokio::test]
    async fn upsert_refreshes_name_and_icon_but_keeps_created_at_and_group_display() {
        let pool = memory_pool().await;
        let foo = sample_app("com.example.foo");
        let bar = sample_app("com.example.bar");
        let foo_group = upsert_app(&pool, &foo).await.unwrap();
        let bar_group = upsert_app(&pool, &bar).await.unwrap();
        merge_groups(&pool, &foo_group, &[bar_group]).await.unwrap();
        let first = find_app_by_id(&pool, &bar.id).await.unwrap().unwrap();

        // 手动组保留：同 id 再写改名、换图标不会把归属重算回去，也不改组显示快照。
        let mut app = sample_app("com.example.bar");
        app.name = "renamed".to_owned();
        app.icon_file = Some("other.ico".to_owned());
        upsert_app(&pool, &app).await.unwrap();

        let after = find_app_by_id(&pool, &app.id).await.unwrap().unwrap();
        assert_eq!(after.name, "renamed");
        assert_eq!(after.icon_file.as_deref(), Some("other.ico"));
        assert_eq!(after.group_id, foo_group);
        assert_eq!(after.created_at, first.created_at);
        assert!(after.updated_at >= first.updated_at);
        assert_eq!(
            group_row(&pool, &foo_group).await,
            (
                "name-com.example.foo".to_owned(),
                Some("com.example.foo.ico".to_owned())
            )
        );
    }

    #[tokio::test]
    async fn find_missing_returns_none() {
        let pool = memory_pool().await;
        assert!(find_app_by_id(&pool, "nope").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn new_version_inherits_group_family_and_semantic_match() {
        let pool = memory_pool().await;
        let mut old = sample_app(r"C:\A\app-1.0\foo.exe");
        old.name = "Foo".to_owned();
        old.icon_file = Some("foo.ico".to_owned());
        old.platform = Platform::Windows;
        let group_id = upsert_app(&pool, &old).await.unwrap();
        let upgraded = ClipboardApp {
            id: r"C:\A\app-2.0\FOO.exe".to_owned(),
            name: "Foo 2".to_owned(),
            icon_file: Some("new.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        assert_eq!(upsert_app(&pool, &upgraded).await.unwrap(), group_id);

        let moved = ClipboardApp {
            id: r"D:\Other\foo.exe".to_owned(),
            name: " foo ".to_owned(),
            icon_file: old.icon_file.clone(),
            platform: Platform::Windows,
            ..sample_app("")
        };
        assert_eq!(upsert_app(&pool, &moved).await.unwrap(), group_id);
        assert_eq!(group_ids(&pool).await.len(), 1);
        // 后加入的成员不改变成组时固定的显示快照。
        assert_eq!(
            group_row(&pool, &group_id).await,
            ("Foo".to_owned(), Some("foo.ico".to_owned()))
        );
    }

    #[tokio::test]
    async fn merge_and_detach_change_group_membership() {
        let pool = memory_pool().await;
        for id in ["a", "b", "c"] {
            upsert_app(&pool, &sample_app(id)).await.unwrap();
        }
        let ga = group_of(&pool, "a").await;
        let gb = group_of(&pool, "b").await;
        let gc = group_of(&pool, "c").await;
        assert_eq!(group_ids(&pool).await.len(), 3);

        merge_groups(&pool, &gb, &[ga.clone(), gc.clone()])
            .await
            .unwrap();
        assert_eq!(group_of(&pool, "a").await, gb);
        assert_eq!(group_of(&pool, "b").await, gb);
        assert_eq!(group_of(&pool, "c").await, gb);
        assert_eq!(group_ids(&pool).await, vec![gb.clone()]);

        // 拆出 b：原组仍有成员保持组 id，b 得到新组。
        detach_source_app(&pool, "b").await.unwrap();
        let b_group = group_of(&pool, "b").await;
        assert_ne!(b_group, gb);
        assert_eq!(group_of(&pool, "a").await, gb);
        assert_eq!(group_of(&pool, "c").await, gb);
        assert_eq!(group_ids(&pool).await.len(), 2);

        // 单独成组的应用拆出无变化。
        detach_source_app(&pool, "b").await.unwrap();
        assert_eq!(group_of(&pool, "b").await, b_group);
    }

    #[tokio::test]
    async fn group_display_identity_is_frozen_at_group_formation() {
        let pool = memory_pool().await;
        let old = ClipboardApp {
            id: r"C:\A\app-1.0\pulse.exe".to_owned(),
            name: "Pulse Legacy Beta".to_owned(),
            icon_file: Some("old.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        let new = ClipboardApp {
            id: r"C:\A\app-2.0\pulse.exe".to_owned(),
            name: "Pulse".to_owned(),
            icon_file: Some("new.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        let group_id = upsert_app(&pool, &old).await.unwrap();
        assert_eq!(upsert_app(&pool, &new).await.unwrap(), group_id);
        assert_eq!(
            group_row(&pool, &group_id).await,
            ("Pulse Legacy Beta".to_owned(), Some("old.ico".to_owned()))
        );

        // 成员改名、换图标后，组显示快照保持不变，直到用户手动选择。
        let mut renamed = old.clone();
        renamed.name = "Renamed".to_owned();
        renamed.icon_file = Some("renamed.ico".to_owned());
        upsert_app(&pool, &renamed).await.unwrap();
        assert_eq!(
            group_row(&pool, &group_id).await,
            ("Pulse Legacy Beta".to_owned(), Some("old.ico".to_owned()))
        );

        // 手动选择另一个成员作为显示：写入快照值，另一项不变。
        set_group_display_source(&pool, &group_id, GroupDisplayField::Name, &new.id)
            .await
            .unwrap();
        assert_eq!(
            group_row(&pool, &group_id).await,
            ("Pulse".to_owned(), Some("old.ico".to_owned()))
        );
        set_group_display_source(&pool, &group_id, GroupDisplayField::Icon, &new.id)
            .await
            .unwrap();
        assert_eq!(
            group_row(&pool, &group_id).await,
            ("Pulse".to_owned(), Some("new.ico".to_owned()))
        );

        // 非成员被忽略。
        set_group_display_source(&pool, &group_id, GroupDisplayField::Name, "not-a-member")
            .await
            .unwrap();
        assert_eq!(group_row(&pool, &group_id).await.0, "Pulse");

        // 被选成员离开组后，组显示仍保持固定快照。
        detach_source_app(&pool, &new.id).await.unwrap();
        assert_eq!(
            group_row(&pool, &group_id).await,
            ("Pulse".to_owned(), Some("new.ico".to_owned()))
        );
        assert_ne!(group_of(&pool, &new.id).await, group_id);
    }

    #[tokio::test]
    async fn backfill_assigns_missing_groups_once_and_prunes_orphans() {
        let pool = memory_pool().await;
        for (id, name, icon) in [
            (r"C:\A\foo.exe", "Foo", "foo.ico"),
            (r"D:\B\foo.exe", "Foo", "foo.ico"),
            (r"E:\C\bar.exe", "Bar", "bar.ico"),
        ] {
            sqlx::query(
                "INSERT INTO clipboard_apps (id, name, icon_file, group_id, platform, created_at, updated_at) \
                 VALUES (?, ?, ?, '', 'windows', '2026-01-01T00:00:00+00:00', '2026-01-01T00:00:00+00:00')",
            )
            .bind(id)
            .bind(name)
            .bind(icon)
            .execute(&pool)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO clipboard_app_groups (id, name, icon_file, created_at, updated_at) \
             VALUES ('orphan', 'Orphan', NULL, '2026-01-01T00:00:00+00:00', '2026-01-01T00:00:00+00:00')",
        )
        .execute(&pool)
        .await
        .unwrap();

        assert_eq!(backfill_app_groups(&pool).await.unwrap(), 3);
        assert_eq!(backfill_app_groups(&pool).await.unwrap(), 0);
        let foo_group = group_of(&pool, r"C:\A\foo.exe").await;
        assert_eq!(group_of(&pool, r"D:\B\foo.exe").await, foo_group);
        assert_eq!(
            group_row(&pool, &foo_group).await,
            ("Foo".to_owned(), Some("foo.ico".to_owned()))
        );
        assert_ne!(group_of(&pool, r"E:\C\bar.exe").await, foo_group);
        assert!(!group_ids(&pool).await.contains(&"orphan".to_owned()));
        assert_eq!(group_ids(&pool).await.len(), 2);
    }

    #[tokio::test]
    async fn move_app_into_group_only_moves_one_source_and_prunes_empty_group() {
        let pool = memory_pool().await;
        for id in ["a", "b", "c", "d"] {
            upsert_app(&pool, &sample_app(id)).await.unwrap();
        }
        let ga = group_of(&pool, "a").await;
        let gb = group_of(&pool, "b").await;
        let gc = group_of(&pool, "c").await;
        let gd = group_of(&pool, "d").await;
        merge_groups(&pool, &ga, &[gb.clone(), gc.clone()])
            .await
            .unwrap();
        assert_eq!(group_of(&pool, "b").await, ga);

        move_app_into_group(&pool, &gd, "b").await.unwrap();
        assert_eq!(group_of(&pool, "b").await, gd);
        assert_eq!(group_of(&pool, "a").await, ga);
        assert_eq!(group_of(&pool, "c").await, ga);

        // 移走最后一员后源组被删除。
        move_app_into_group(&pool, &gd, "a").await.unwrap();
        move_app_into_group(&pool, &gd, "c").await.unwrap();
        assert_eq!(group_of(&pool, "a").await, gd);
        assert_eq!(group_of(&pool, "c").await, gd);
        assert!(!group_ids(&pool).await.contains(&ga));
    }

    #[tokio::test]
    async fn delete_unreferenced_apps_removes_empty_group() {
        let pool = memory_pool().await;
        upsert_app(&pool, &sample_app("a")).await.unwrap();
        upsert_app(&pool, &sample_app("b")).await.unwrap();
        let ga = group_of(&pool, "a").await;
        let gb = group_of(&pool, "b").await;
        merge_groups(&pool, &ga, &[gb]).await.unwrap();

        let deleted = delete_unreferenced_apps(&pool, &["a".into()])
            .await
            .unwrap();
        assert_eq!(deleted, vec!["a".to_owned()]);
        assert_eq!(group_of(&pool, "b").await, ga);
        let deleted = delete_unreferenced_apps(&pool, &["b".into()])
            .await
            .unwrap();
        assert_eq!(deleted, vec!["b".to_owned()]);
        assert!(group_ids(&pool).await.is_empty());
    }

    #[tokio::test]
    async fn purge_deletes_items_apps_groups_and_unreferenced_icons() {
        let pool = memory_pool().await;
        let mut shared = sample_app("a");
        shared.icon_file = Some("shared.ico".to_owned());
        let mut b = sample_app("b");
        b.icon_file = Some("shared.ico".to_owned());
        let mut c = sample_app("c");
        c.icon_file = Some("c.ico".to_owned());
        let mut d = sample_app("d");
        d.icon_file = Some("shared.ico".to_owned());
        for app in [&shared, &b, &c, &d] {
            upsert_app(&pool, app).await.unwrap();
        }
        let ga = group_of(&pool, "a").await;
        let gb = group_of(&pool, "b").await;
        let gc = group_of(&pool, "c").await;
        merge_groups(&pool, &ga, &[gb, gc]).await.unwrap();

        for (id, app_id, favorite, pinned) in [
            ("i1", "a", 0, 0),
            ("i2", "a", 1, 0),
            ("i3", "b", 0, 1),
            ("i4", "d", 0, 0),
        ] {
            sqlx::query(
                "INSERT INTO clipboard_items \
                 (id, kind, source_app_id, content, content_hash, size, is_favorite, is_pinned, platform, created_at, updated_at) \
                 VALUES (?, 'text', ?, ?, ?, 4, ?, ?, 'windows', \
                 '2026-01-01T00:00:00+00:00', '2026-01-01T00:00:00+00:00')",
            )
            .bind(id)
            .bind(app_id)
            .bind(format!("text {id}"))
            .bind(format!("hash-{id}"))
            .bind(favorite)
            .bind(pinned)
            .execute(&pool)
            .await
            .unwrap();
        }

        let purged = purge_source_apps(&pool, &["a".into(), "b".into(), "c".into()])
            .await
            .unwrap();
        assert_eq!(purged.items.removed, 3, "收藏与置顶记录一并删除");
        assert_eq!(purged.removed_apps, 3);
        // ga 只剩 a/b/c，删空后组行被删除；d 仍在并引用 shared.ico，只有 c.ico 无人引用。
        assert_eq!(purged.unreferenced_icons, vec!["c.ico".to_owned()]);
        assert!(!group_ids(&pool).await.contains(&ga));

        let remaining_items: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT id, source_app_id FROM clipboard_items ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(
            remaining_items,
            vec![("i4".to_owned(), Some("d".to_owned()))]
        );
        let remaining_apps: Vec<String> =
            sqlx::query_scalar("SELECT id FROM clipboard_apps ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(remaining_apps, vec!["d".to_owned()]);
    }

    #[tokio::test]
    async fn purge_keeps_group_icon_snapshot_after_source_app_removed() {
        let pool = memory_pool().await;
        let mut a = sample_app("a");
        a.icon_file = Some("a.ico".to_owned());
        let mut b = sample_app("b");
        b.icon_file = Some("b.ico".to_owned());
        upsert_app(&pool, &a).await.unwrap();
        upsert_app(&pool, &b).await.unwrap();
        let ga = group_of(&pool, "a").await;
        let gb = group_of(&pool, "b").await;
        merge_groups(&pool, &ga, &[gb]).await.unwrap();

        let purged = purge_source_apps(&pool, &["a".into()]).await.unwrap();
        assert_eq!(purged.unreferenced_icons, Vec::<String>::new());
        assert_eq!(
            group_row(&pool, &ga).await,
            ("name-a".to_owned(), Some("a.ico".to_owned()))
        );
        assert_eq!(group_of(&pool, "b").await, ga);
    }

    #[tokio::test]
    async fn same_name_different_icons_inherit_and_can_be_detached() {
        let pool = memory_pool().await;
        let first = ClipboardApp {
            id: r"C://A//pulse.exe".to_owned(),
            name: "pulse".to_owned(),
            icon_file: Some("a.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        let group_id = upsert_app(&pool, &first).await.unwrap();
        let second = ClipboardApp {
            id: r"D://B//pulse.exe".to_owned(),
            name: "pulse".to_owned(),
            icon_file: Some("b.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        // 同名不同图标不自动归并，各自成组。
        let second_group = upsert_app(&pool, &second).await.unwrap();
        assert_ne!(second_group, group_id);
        // 可在归并页手动并入，再拆出后新组快照使用该成员自己的名称与图标。
        merge_groups(&pool, &group_id, &[second_group])
            .await
            .unwrap();
        assert_eq!(group_of(&pool, &second.id).await, group_id);
        detach_source_app(&pool, &second.id).await.unwrap();
        let detached = group_of(&pool, &second.id).await;
        assert_ne!(detached, group_id);
        assert_eq!(
            group_row(&pool, &detached).await,
            ("pulse".to_owned(), Some("b.ico".to_owned()))
        );
    }
}
