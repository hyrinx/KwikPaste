//! 来源应用仓储：以 macOS bundle id / Windows exe 路径作主键去重，
//! 同 id 二次入库走「保留 created_at、刷新 name/icon_file/updated_at」语义——
//! 应用改名或换图标时无需重建条目，引用方（`clipboard_items.source_app_id`）天然跟着更新。
//!
//! 归并归属只落在 `clipboard_apps.canonical_id`：新来源首次入库时一次性继承同路径族或同
//! 「平台 + 归一化名称 + 图标」的归属，之后不以运行时重算覆盖；用户拖拽归并/拆出也只改这一列。

use std::collections::{HashMap, HashSet};

use anyhow::Context;
use chrono::Utc;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use crate::app_ids::InitialMergeIndex;
use crate::db::models::ClipboardApp;
use crate::error::Result;

const SELECT_APP: &str = "SELECT id, name, icon_file, canonical_id, platform, created_at, updated_at \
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

/// 历史记录里出现过的来源应用，最近复制过的在前（搜索框的应用筛选）。
pub async fn list_history_apps(pool: &SqlitePool) -> Result<Vec<ClipboardApp>> {
    let rows = sqlx::query_as::<_, ClipboardApp>(
        "SELECT clipboard_apps.id, clipboard_apps.name, clipboard_apps.icon_file, \
         clipboard_apps.canonical_id, clipboard_apps.platform, \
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
/// 若删掉的是某个归并组的代表，剩余成员改由字典序最小者代表，避免留下悬空 `canonical_id`。
pub async fn delete_unreferenced_apps(pool: &SqlitePool, ids: &[String]) -> Result<Vec<String>> {
    let mut deleted = Vec::new();
    let mut tx = pool
        .begin()
        .await
        .context("failed to begin unreferenced app deletion")?;

    for id in ids {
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
        }
    }

    if !deleted.is_empty() {
        let remaining: Vec<(String, String)> =
            sqlx::query_as("SELECT id, canonical_id FROM clipboard_apps")
                .fetch_all(&mut *tx)
                .await
                .context("failed to load remaining clipboard apps")?;
        let existing: HashSet<&str> = remaining.iter().map(|(id, _)| id.as_str()).collect();
        let mut dangling: HashMap<String, Vec<String>> = HashMap::new();
        for (id, canonical) in &remaining {
            if !canonical.is_empty() && !existing.contains(canonical.as_str()) {
                dangling
                    .entry(canonical.clone())
                    .or_default()
                    .push(id.clone());
            }
        }
        for (old_group, mut members) in dangling {
            members.sort();
            let Some(next) = members.first().cloned() else {
                continue;
            };
            relocate_group_display_tx(&mut tx, &old_group, &next).await?;
            for member in members {
                sqlx::query("UPDATE clipboard_apps SET canonical_id = ? WHERE id = ?")
                    .bind(next.as_str())
                    .bind(member.as_str())
                    .execute(&mut *tx)
                    .await
                    .context("failed to repoint group after unreferenced app deletion")?;
            }
        }
    }

    tx.commit()
        .await
        .context("failed to commit unreferenced app deletion")?;
    Ok(deleted)
}

/// upsert：id 已存在则只刷新 name / icon_file / updated_at，保留已有归属；
/// 不存在则按同路径族或强语义键继承归属，否则自成一组。返回生效的 `canonical_id`。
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
        let canonical: String =
            sqlx::query_scalar("SELECT canonical_id FROM clipboard_apps WHERE id = ?")
                .bind(app.id.as_str())
                .fetch_one(pool)
                .await
                .context("failed to read canonical_id of updated app")?;
        return Ok(if canonical.is_empty() {
            app.id.clone()
        } else {
            canonical
        });
    }

    let existing = list_all_apps(pool).await?;
    let index = InitialMergeIndex::new(&existing);
    let canonical = index.canonical_for_new_app(app, &existing);

    sqlx::query(
        "INSERT INTO clipboard_apps (id, name, icon_file, canonical_id, platform, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(app.id.as_str())
    .bind(app.name.as_str())
    .bind(app.icon_file.as_deref())
    .bind(canonical.as_str())
    .bind(app.platform)
    .bind(app.created_at)
    .bind(app.updated_at)
    .execute(pool)
    .await
    .context("failed to insert clipboard app")?;
    pin_new_group_display(pool, &canonical).await?;
    Ok(canonical)
}

/// 迁移 0019 之后一次性回填 `canonical_id = ''` 的存量行；幂等，只改空值行。
pub async fn backfill_app_canonical_ids(pool: &SqlitePool) -> Result<usize> {
    let all = list_all_apps(pool).await?;
    if !all.iter().any(|app| app.canonical_id.is_empty()) {
        return Ok(0);
    }
    let map = InitialMergeIndex::canonical_map(&all);
    let mut tx = pool
        .begin()
        .await
        .context("failed to begin canonical_id backfill")?;
    let mut filled = 0;
    for (id, canonical) in map {
        let result = sqlx::query(
            "UPDATE clipboard_apps SET canonical_id = ? WHERE id = ? AND canonical_id = ''",
        )
        .bind(canonical)
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("failed to backfill canonical_id")?;
        filled += result.rows_affected() as usize;
    }
    tx.commit()
        .await
        .context("failed to commit canonical_id backfill")?;
    Ok(filled)
}

/// 组显示代表的排序：名称字符数最少优先，其次带图标优先，再按 id 字典序。
fn display_member_order(left: &ClipboardApp, right: &ClipboardApp) -> std::cmp::Ordering {
    left.name
        .chars()
        .count()
        .cmp(&right.name.chars().count())
        .then_with(|| right.icon_file.is_some().cmp(&left.icon_file.is_some()))
        .then_with(|| left.id.cmp(&right.id))
}

/// 在 `ids` 里选出组显示名与显示图标要用的代表：优先原名最短、其次材料最全、再按 id 字典序。
/// 返回 `id`；`ids` 为空返回 `None`。
pub fn representative_of<'a>(apps: &'a [ClipboardApp], ids: &[String]) -> Option<&'a ClipboardApp> {
    apps.iter()
        .filter(|app| ids.iter().any(|id| id == &app.id))
        .min_by(|left, right| display_member_order(left, right))
}

/// 归并组可单独指定的显示字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupDisplayField {
    Name,
    Icon,
}

/// 归并组首次出现时固定下来的自动显示来源：名称和图标分别由哪个成员提供。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupDisplayPins {
    pub name_source_id: String,
    pub icon_source_id: String,
}

/// 归并组展示身份：名称与图标分别取自哪个成员，以及解析后的名称和图标文件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupDisplayIdentity {
    pub name_source_id: String,
    pub icon_source_id: String,
    pub name: String,
    pub icon_file: Option<String>,
}

fn effective_group_key(app: &ClipboardApp) -> &str {
    if app.canonical_id.is_empty() {
        app.id.as_str()
    } else {
        app.canonical_id.as_str()
    }
}

/// 按组内成员自动选择展示代表：名称最短优先，其次带图标，再按 id 字典序。
fn automatic_display_member(members: &[ClipboardApp]) -> Option<&ClipboardApp> {
    members
        .iter()
        .min_by(|left, right| display_member_order(left, right))
}

/// 解析归并组展示名称和图标：以固定来源为准，来源成员已不在组内时退回自动代表；
/// 返回解析后的来源 id，调用方据此判断是否需要写回固定来源。没有成员时返回 `None`。
fn group_display_identity(
    members: &[ClipboardApp],
    pins: Option<&GroupDisplayPins>,
) -> Option<GroupDisplayIdentity> {
    let automatic = automatic_display_member(members)?;
    let resolve = |source_id: Option<&str>| {
        source_id
            .filter(|id| members.iter().any(|app| app.id == *id))
            .unwrap_or(automatic.id.as_str())
            .to_owned()
    };
    let name_source_id = resolve(pins.map(|pins| pins.name_source_id.as_str()));
    let icon_source_id = resolve(pins.map(|pins| pins.icon_source_id.as_str()));
    let name_app = members
        .iter()
        .find(|app| app.id == name_source_id)
        .unwrap_or(automatic);
    let icon_app = members
        .iter()
        .find(|app| app.id == icon_source_id)
        .unwrap_or(name_app);
    let name = if name_app.name.is_empty() {
        name_app.id.clone()
    } else {
        name_app.name.clone()
    };
    let icon_file = icon_app
        .icon_file
        .clone()
        .or_else(|| members.iter().find_map(|app| app.icon_file.clone()));

    Some(GroupDisplayIdentity {
        name_source_id,
        icon_source_id,
        name,
        icon_file,
    })
}

/// 读取全部归并组已固定的自动显示来源，按组代表键索引。
async fn list_group_display_pins(pool: &SqlitePool) -> Result<HashMap<String, GroupDisplayPins>> {
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT group_id, name_source_id, icon_source_id FROM app_group_identity")
            .fetch_all(pool)
            .await
            .context("failed to load app group display pins")?;

    Ok(rows
        .into_iter()
        .map(|(group_id, name_source_id, icon_source_id)| {
            (
                group_id,
                GroupDisplayPins {
                    name_source_id,
                    icon_source_id,
                },
            )
        })
        .collect())
}

/// 写入某个组的固定自动显示来源；已有行时覆盖名称和图标来源。
async fn save_group_display_pins(
    pool: &SqlitePool,
    group_id: &str,
    pins: &GroupDisplayPins,
) -> Result<()> {
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO app_group_identity \
             (group_id, name_source_id, icon_source_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT(group_id) DO UPDATE SET name_source_id = excluded.name_source_id, \
         icon_source_id = excluded.icon_source_id, updated_at = excluded.updated_at",
    )
    .bind(group_id)
    .bind(pins.name_source_id.as_str())
    .bind(pins.icon_source_id.as_str())
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .context("failed to save app group display pins")?;
    Ok(())
}

/// 新来源入库后给所属组固定自动显示来源；组已有固定来源或没有成员时不做改动。
async fn pin_new_group_display(pool: &SqlitePool, group_id: &str) -> Result<()> {
    let apps = list_all_apps(pool).await?;
    let members: Vec<ClipboardApp> = apps
        .into_iter()
        .filter(|app| effective_group_key(app) == group_id)
        .collect();
    let Some(representative) = automatic_display_member(&members) else {
        return Ok(());
    };
    let now = Utc::now();
    sqlx::query(
        "INSERT OR IGNORE INTO app_group_identity \
             (group_id, name_source_id, icon_source_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(group_id)
    .bind(representative.id.as_str())
    .bind(representative.id.as_str())
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .context("failed to pin app group display identity")?;
    Ok(())
}

/// 读取全部归并组展示身份，并补齐缺失或已失效（固定成员已不在组内）的显示来源。
pub async fn load_group_display_identities(
    pool: &SqlitePool,
    apps: &[ClipboardApp],
) -> Result<HashMap<String, GroupDisplayIdentity>> {
    let mut pins = list_group_display_pins(pool).await?;
    let mut members_by_group: HashMap<String, Vec<ClipboardApp>> = HashMap::new();
    for app in apps {
        members_by_group
            .entry(effective_group_key(app).to_owned())
            .or_default()
            .push(app.clone());
    }

    let mut identities = HashMap::with_capacity(members_by_group.len());
    for (group_id, members) in members_by_group {
        let stored = pins.remove(&group_id);
        let Some(display) = group_display_identity(&members, stored.as_ref()) else {
            continue;
        };
        let resolved = GroupDisplayPins {
            name_source_id: display.name_source_id.clone(),
            icon_source_id: display.icon_source_id.clone(),
        };
        if stored.as_ref() != Some(&resolved) {
            save_group_display_pins(pool, &group_id, &resolved).await?;
        }
        identities.insert(group_id, display);
    }
    Ok(identities)
}

/// 启动时为尚无固定显示来源的存量归并组补固定一次，返回新增行数。
pub async fn backfill_app_group_identities(pool: &SqlitePool) -> Result<usize> {
    let apps = list_all_apps(pool).await?;
    let existing: HashSet<String> = sqlx::query_scalar("SELECT group_id FROM app_group_identity")
        .fetch_all(pool)
        .await
        .context("failed to load pinned app group identities")?
        .into_iter()
        .collect();
    let mut members_by_group: HashMap<String, Vec<ClipboardApp>> = HashMap::new();
    for app in apps {
        members_by_group
            .entry(effective_group_key(&app).to_owned())
            .or_default()
            .push(app);
    }

    let mut inserted = 0usize;
    for (group_id, members) in members_by_group {
        if existing.contains(&group_id) {
            continue;
        }
        let Some(representative) = automatic_display_member(&members) else {
            continue;
        };
        let now = Utc::now();
        let result = sqlx::query(
            "INSERT OR IGNORE INTO app_group_identity \
                 (group_id, name_source_id, icon_source_id, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&group_id)
        .bind(representative.id.as_str())
        .bind(representative.id.as_str())
        .bind(now)
        .bind(now)
        .execute(pool)
        .await
        .context("failed to backfill app group display identity")?;
        inserted += result.rows_affected() as usize;
    }
    Ok(inserted)
}

/// 把旧组代表键下固定的显示来源迁到新代表键；目标已有行时以迁入组为准。
pub async fn move_group_display(pool: &SqlitePool, from: &str, to: &str) -> Result<()> {
    if from == to {
        return Ok(());
    }
    let mut tx = pool
        .begin()
        .await
        .context("failed to begin group display relocation")?;
    relocate_group_display_tx(&mut tx, from, to).await?;
    tx.commit()
        .await
        .context("failed to commit group display relocation")?;
    Ok(())
}

/// 在已有事务里迁移组显示数据；`to` 已有旧行时先删除再迁入。
async fn relocate_group_display_tx(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    from: &str,
    to: &str,
) -> Result<()> {
    if from == to {
        return Ok(());
    }
    sqlx::query("DELETE FROM app_group_identity WHERE group_id = ?")
        .bind(to)
        .execute(&mut **tx)
        .await
        .context("failed to clear destination group identity pin")?;
    sqlx::query("UPDATE app_group_identity SET group_id = ? WHERE group_id = ?")
        .bind(to)
        .bind(from)
        .execute(&mut **tx)
        .await
        .context("failed to relocate group identity pin")?;
    Ok(())
}

/// 删除没有对应组的残留显示数据（组已彻底清空时调用）。
async fn drop_group_display_tx(
    tx: &mut sqlx::Transaction<'_, Sqlite>,
    group_id: &str,
) -> Result<()> {
    sqlx::query("DELETE FROM app_group_identity WHERE group_id = ?")
        .bind(group_id)
        .execute(&mut **tx)
        .await
        .context("failed to drop stale group identity pin")?;
    Ok(())
}

/// 手动指定某个归并组的显示名称或图标取自哪个成员。
/// 只接受组内成员；非成员或组不存在时不做改动。
pub async fn set_group_display_source(
    pool: &SqlitePool,
    group_id: &str,
    field: GroupDisplayField,
    source_id: &str,
) -> Result<()> {
    let apps = list_all_apps(pool).await?;
    let Some(group) = apps
        .iter()
        .find(|app| app.id == group_id || effective_group_key(app) == group_id)
        .map(|app| effective_group_key(app).to_owned())
    else {
        return Ok(());
    };
    let members: Vec<ClipboardApp> = apps
        .into_iter()
        .filter(|app| effective_group_key(app) == group)
        .collect();
    if !members.iter().any(|app| app.id == source_id) {
        return Ok(());
    }
    let Some(automatic) = automatic_display_member(&members) else {
        return Ok(());
    };
    let mut stored_pins = list_group_display_pins(pool).await?;
    let mut pins = stored_pins
        .remove(&group)
        .unwrap_or_else(|| GroupDisplayPins {
            name_source_id: automatic.id.clone(),
            icon_source_id: automatic.id.clone(),
        });
    match field {
        GroupDisplayField::Name => pins.name_source_id = source_id.to_owned(),
        GroupDisplayField::Icon => pins.icon_source_id = source_id.to_owned(),
    }
    save_group_display_pins(pool, &group, &pins).await
}

/// 把 `ids` 所在的完整归并组并入 `target_id` 所属组；只写 `canonical_id`，不动历史记录。
/// 拖入 `target_id` 本身也会把它所在的组一并接管。
pub async fn merge_into_group(pool: &SqlitePool, target_id: &str, ids: &[String]) -> Result<()> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, canonical_id FROM clipboard_apps")
        .fetch_all(pool)
        .await
        .context("failed to load clipboard apps for merge")?;
    let Some((_, target_canonical)) = rows.iter().find(|(id, _)| id == target_id) else {
        return Ok(());
    };
    let canonical = if target_canonical.is_empty() {
        target_id.to_owned()
    } else {
        target_canonical.clone()
    };

    let mut groups: HashSet<String> = HashSet::new();
    for (id, current) in &rows {
        if ids.contains(id) {
            groups.insert(if current.is_empty() {
                id.clone()
            } else {
                current.clone()
            });
        }
    }
    if groups.is_empty() {
        return Ok(());
    }

    let mut tx = pool
        .begin()
        .await
        .context("failed to begin app merge transaction")?;
    for (id, current) in &rows {
        let group = if current.is_empty() { id } else { current };
        if groups.contains(group) || id == target_id {
            sqlx::query("UPDATE clipboard_apps SET canonical_id = ? WHERE id = ?")
                .bind(canonical.as_str())
                .bind(id)
                .execute(&mut *tx)
                .await
                .context("failed to repoint app canonical_id")?;
        }
    }
    tx.commit()
        .await
        .context("failed to commit app merge transaction")?;
    Ok(())
}

/// 把单个来源应用移入 `target_id` 所属组；若它是原组代表，其余成员改由字典序最小者代表。
/// 与 [`merge_into_group`] 的区别：只移动这一个来源，不带上原组其他成员。
pub async fn move_app_into_group(pool: &SqlitePool, target_id: &str, id: &str) -> Result<()> {
    if id == target_id {
        return Ok(());
    }
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, canonical_id FROM clipboard_apps")
        .fetch_all(pool)
        .await
        .context("failed to load clipboard apps for move")?;
    let Some((_, target_canonical)) = rows.iter().find(|(app_id, _)| app_id == target_id) else {
        return Ok(());
    };
    let target = if target_canonical.is_empty() {
        target_id.to_owned()
    } else {
        target_canonical.clone()
    };
    let Some((_, current)) = rows.iter().find(|(app_id, _)| app_id == id) else {
        return Ok(());
    };
    let source = if current.is_empty() {
        id.to_owned()
    } else {
        current.clone()
    };
    if source == target {
        return Ok(());
    }

    let mut tx = pool
        .begin()
        .await
        .context("failed to begin app move transaction")?;
    if source == id {
        let next = rows
            .iter()
            .filter(|(app_id, canonical)| {
                app_id != id && {
                    let group = if canonical.is_empty() {
                        app_id.as_str()
                    } else {
                        canonical.as_str()
                    };
                    group == source
                }
            })
            .map(|(app_id, _)| app_id.clone())
            .min();
        if let Some(next) = next {
            relocate_group_display_tx(&mut tx, &source, &next).await?;
            sqlx::query(
                "UPDATE clipboard_apps SET canonical_id = ? WHERE canonical_id = ? AND id != ?",
            )
            .bind(next)
            .bind(id)
            .bind(id)
            .execute(&mut *tx)
            .await
            .context("failed to repoint remaining group members")?;
        } else {
            drop_group_display_tx(&mut tx, &source).await?;
        }
    }
    sqlx::query("UPDATE clipboard_apps SET canonical_id = ? WHERE id = ?")
        .bind(target)
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("failed to move app canonical_id")?;
    tx.commit()
        .await
        .context("failed to commit app move transaction")?;
    Ok(())
}

/// 彻底清除来源应用的数据库结果：删除的记录（含需要清理的图片文件名）、
/// 删除的应用行数，以及不再被任何来源应用引用的图标文件名。
#[derive(Debug, Default)]
pub struct PurgedSourceApps {
    pub items: crate::db::items::CleanupOutcome,
    pub removed_apps: u64,
    pub unreferenced_icons: Vec<String>,
}

/// 彻底删除指定来源应用：删除它们的全部历史记录（含收藏与置顶）、应用记录，
/// 为被删代表所在的剩余组员重选代表，并返回不再被引用的图标文件名。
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
        "SELECT id, icon_file, canonical_id FROM clipboard_apps WHERE id IN (",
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

    // 被删的如果是某组代表，剩余组员改由字典序最小者代表，避免悬空 canonical_id。
    let affected_groups: HashSet<String> = deleted_rows
        .iter()
        .map(|(id, _, canonical)| {
            if canonical.is_empty() {
                id.clone()
            } else {
                canonical.clone()
            }
        })
        .collect();
    let remaining: Vec<(String, String)> =
        sqlx::query_as("SELECT id, canonical_id FROM clipboard_apps")
            .fetch_all(&mut *tx)
            .await
            .context("failed to load remaining source apps after purge")?;
    for group in affected_groups {
        if remaining.iter().any(|(id, _)| id == &group) {
            continue;
        }
        let members: Vec<&String> = remaining
            .iter()
            .filter(|(id, canonical)| {
                let effective = if canonical.is_empty() {
                    id.as_str()
                } else {
                    canonical.as_str()
                };
                effective == group
            })
            .map(|(id, _)| id)
            .collect();
        let Some(next) = members.iter().min().map(|id| (*id).clone()) else {
            drop_group_display_tx(&mut tx, &group).await?;
            continue;
        };
        relocate_group_display_tx(&mut tx, &group, &next).await?;
        for member in members {
            sqlx::query("UPDATE clipboard_apps SET canonical_id = ? WHERE id = ?")
                .bind(next.as_str())
                .bind(member.as_str())
                .execute(&mut *tx)
                .await
                .context("failed to repoint remaining group members after purge")?;
        }
    }

    let deleted_icons: HashSet<String> = deleted_rows
        .iter()
        .filter_map(|(_, icon_file, _)| icon_file.clone())
        .collect();
    let mut unreferenced_icons = Vec::new();
    if !deleted_icons.is_empty() {
        let remaining_icons: Vec<(Option<String>,)> = sqlx::query_as(
            "SELECT DISTINCT icon_file FROM clipboard_apps WHERE icon_file IS NOT NULL",
        )
        .fetch_all(&mut *tx)
        .await
        .context("failed to load remaining app icons after purge")?;
        let referenced: HashSet<String> = remaining_icons
            .into_iter()
            .filter_map(|(icon_file,)| icon_file)
            .collect();
        unreferenced_icons = deleted_icons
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

/// 把 `id` 从所属组拆出，自成一组；若它是原代表，剩余成员改由字典序最小者代表。
pub async fn detach_source_app(pool: &SqlitePool, id: &str) -> Result<()> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, canonical_id FROM clipboard_apps")
        .fetch_all(pool)
        .await
        .context("failed to load clipboard apps for detach")?;
    let Some((_, group)) = rows.iter().find(|(app_id, _)| app_id == id) else {
        return Ok(());
    };
    let group = if group.is_empty() {
        id.to_owned()
    } else {
        group.clone()
    };

    let mut tx = pool
        .begin()
        .await
        .context("failed to begin app detach transaction")?;
    if group == id {
        if let Some(next) = rows
            .iter()
            .filter(|(app_id, current)| {
                app_id != id && {
                    let current_group = if current.is_empty() {
                        app_id.as_str()
                    } else {
                        current.as_str()
                    };
                    current_group == group
                }
            })
            .map(|(app_id, _)| app_id.clone())
            .min()
        {
            relocate_group_display_tx(&mut tx, &group, &next).await?;
            sqlx::query("UPDATE clipboard_apps SET canonical_id = ? WHERE canonical_id = ?")
                .bind(next)
                .bind(id)
                .execute(&mut *tx)
                .await
                .context("failed to repoint remaining group members")?;
        }
    }
    sqlx::query("UPDATE clipboard_apps SET canonical_id = ? WHERE id = ?")
        .bind(id)
        .bind(id)
        .execute(&mut *tx)
        .await
        .context("failed to detach app canonical_id")?;
    tx.commit()
        .await
        .context("failed to commit app detach transaction")?;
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
            icon_file: Some(format!("{id}.png")),
            canonical_id: id.to_owned(),
            platform: Platform::Macos,
            created_at: ts,
            updated_at: ts,
        }
    }

    #[tokio::test]
    async fn insert_then_find_roundtrip() {
        let pool = memory_pool().await;
        let app = sample_app("com.example.foo");
        let canonical = upsert_app(&pool, &app).await.unwrap();
        assert_eq!(canonical, app.id);

        let got = find_app_by_id(&pool, &app.id).await.unwrap().unwrap();
        assert_eq!(got.id, app.id);
        assert_eq!(got.canonical_id, app.id);
        assert_eq!(got.name, "name-com.example.foo");
        assert_eq!(got.icon_file.as_deref(), Some("com.example.foo.png"));
    }

    #[tokio::test]
    async fn upsert_refreshes_name_and_icon_but_keeps_created_at_and_canonical() {
        let pool = memory_pool().await;
        let foo = sample_app("com.example.foo");
        let bar = sample_app("com.example.bar");
        upsert_app(&pool, &foo).await.unwrap();
        upsert_app(&pool, &bar).await.unwrap();
        let first = find_app_by_id(&pool, &bar.id).await.unwrap().unwrap();

        let mut app = sample_app("com.example.bar");
        merge_into_group(&pool, &foo.id, &[bar.id.clone()])
            .await
            .unwrap();
        // 手动组保留：同 id 再写改名、换图标不会把归属重算回去。
        app.name = "renamed".to_owned();
        app.icon_file = Some("other.png".to_owned());
        upsert_app(&pool, &app).await.unwrap();

        let after = find_app_by_id(&pool, &app.id).await.unwrap().unwrap();
        assert_eq!(after.name, "renamed");
        assert_eq!(after.icon_file.as_deref(), Some("other.png"));
        assert_eq!(after.canonical_id, "com.example.foo");
        assert_eq!(after.created_at, first.created_at);
        assert!(after.updated_at >= first.updated_at);
    }

    #[tokio::test]
    async fn find_missing_returns_none() {
        let pool = memory_pool().await;
        assert!(find_app_by_id(&pool, "nope").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn new_version_inherits_canonical_family_and_semantic_match() {
        let pool = memory_pool().await;
        let mut old = sample_app(r"C:\A\app-1.0\foo.exe");
        old.name = "Foo".to_owned();
        old.platform = Platform::Windows;
        upsert_app(&pool, &old).await.unwrap();
        let upgraded = ClipboardApp {
            id: r"C:\A\app-2.0\FOO.exe".to_owned(),
            name: "Foo 2".to_owned(),
            icon_file: Some("new.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        assert_eq!(upsert_app(&pool, &upgraded).await.unwrap(), old.id);

        let moved = ClipboardApp {
            id: r"D:\Other\foo.exe".to_owned(),
            name: " foo ".to_owned(),
            icon_file: old.icon_file.clone(),
            platform: Platform::Windows,
            ..sample_app("")
        };
        assert_eq!(upsert_app(&pool, &moved).await.unwrap(), old.id);
    }

    #[tokio::test]
    async fn merge_and_detach_only_change_canonical_id() {
        let pool = memory_pool().await;
        for id in ["a", "b", "c"] {
            upsert_app(&pool, &sample_app(id)).await.unwrap();
        }

        merge_into_group(&pool, "b", &["a".into(), "c".into()])
            .await
            .unwrap();
        assert_eq!(
            canonical_ids(&pool).await,
            [
                ("a".to_owned(), "b".to_owned()),
                ("b".to_owned(), "b".to_owned()),
                ("c".to_owned(), "b".to_owned()),
            ]
        );

        // 拖出组代表：剩余成员改由字典序最小者代表。
        detach_source_app(&pool, "b").await.unwrap();
        assert_eq!(
            canonical_ids(&pool).await,
            [
                ("a".to_owned(), "a".to_owned()),
                ("b".to_owned(), "b".to_owned()),
                ("c".to_owned(), "a".to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn backfill_fills_empty_canonical_ids_once() {
        let pool = memory_pool().await;
        for (id, name, icon) in [
            (r"C:\A\foo.exe", "Foo", "foo.ico"),
            (r"D:\B\foo.exe", "Foo", "foo.ico"),
            (r"E:\C\bar.exe", "Bar", "bar.ico"),
        ] {
            sqlx::query(
                "INSERT INTO clipboard_apps (id, name, icon_file, canonical_id, platform, created_at, updated_at) \
                 VALUES (?, ?, ?, '', 'windows', '2026-01-01T00:00:00+00:00', '2026-01-01T00:00:00+00:00')",
            )
            .bind(id)
            .bind(name)
            .bind(icon)
            .execute(&pool)
            .await
            .unwrap();
        }
        assert_eq!(backfill_app_canonical_ids(&pool).await.unwrap(), 3);
        assert_eq!(backfill_app_canonical_ids(&pool).await.unwrap(), 0);
        assert_eq!(
            canonical_ids(&pool).await,
            [
                (r"C:\A\foo.exe".to_owned(), r"C:\A\foo.exe".to_owned()),
                (r"D:\B\foo.exe".to_owned(), r"C:\A\foo.exe".to_owned()),
                (r"E:\C\bar.exe".to_owned(), r"E:\C\bar.exe".to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn move_app_into_group_only_moves_one_source_and_repoints_old_group() {
        let pool = memory_pool().await;
        for id in ["a", "b", "c", "d"] {
            upsert_app(&pool, &sample_app(id)).await.unwrap();
        }
        merge_into_group(&pool, "a", &["b".into(), "c".into()])
            .await
            .unwrap();

        // 普通成员：只移走它自己，原组不动。
        move_app_into_group(&pool, "d", "b").await.unwrap();
        assert_eq!(
            canonical_ids(&pool).await,
            [
                ("a".to_owned(), "a".to_owned()),
                ("b".to_owned(), "d".to_owned()),
                ("c".to_owned(), "a".to_owned()),
                ("d".to_owned(), "d".to_owned()),
            ]
        );

        // 组代表：剩余成员改由字典序最小者代表。
        move_app_into_group(&pool, "d", "a").await.unwrap();
        assert_eq!(
            canonical_ids(&pool).await,
            [
                ("a".to_owned(), "d".to_owned()),
                ("b".to_owned(), "d".to_owned()),
                ("c".to_owned(), "c".to_owned()),
                ("d".to_owned(), "d".to_owned()),
            ]
        );
    }

    #[tokio::test]
    async fn delete_unreferenced_apps_repoints_group_when_representative_removed() {
        let pool = memory_pool().await;
        upsert_app(&pool, &sample_app("a")).await.unwrap();
        upsert_app(&pool, &sample_app("b")).await.unwrap();
        merge_into_group(&pool, "a", &["b".into()]).await.unwrap();

        let deleted = delete_unreferenced_apps(&pool, &["a".into()])
            .await
            .unwrap();
        assert_eq!(deleted, vec!["a".to_owned()]);
        assert_eq!(
            canonical_ids(&pool).await,
            [("b".to_owned(), "b".to_owned())]
        );
    }

    #[tokio::test]
    async fn purge_deletes_items_apps_and_unreferenced_icons() {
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
        merge_into_group(&pool, "a", &["b".into(), "c".into()])
            .await
            .unwrap();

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
        assert_eq!(purged.unreferenced_icons, vec!["c.ico".to_owned()]);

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
    async fn purge_deleted_representative_repoints_remaining_members() {
        let pool = memory_pool().await;
        for id in ["a", "b", "c"] {
            upsert_app(&pool, &sample_app(id)).await.unwrap();
        }
        merge_into_group(&pool, "a", &["b".into(), "c".into()])
            .await
            .unwrap();

        let purged = purge_source_apps(&pool, &["a".into()]).await.unwrap();
        assert_eq!(purged.removed_apps, 1);
        assert_eq!(
            canonical_ids(&pool).await,
            [
                ("b".to_owned(), "b".to_owned()),
                ("c".to_owned(), "b".to_owned()),
            ]
        );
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
        upsert_app(&pool, &first).await.unwrap();
        let second = ClipboardApp {
            id: r"D://B//pulse.exe".to_owned(),
            name: "pulse".to_owned(),
            icon_file: Some("b.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        // 同名即并：同名不同图标的第二个来源继承第一个的归属。
        assert_eq!(upsert_app(&pool, &second).await.unwrap(), first.id);

        // 可在归并页手动拆出。
        detach_source_app(&pool, &second.id).await.unwrap();
        assert_eq!(
            canonical_ids(&pool).await,
            [
                (first.id.clone(), first.id.clone()),
                (second.id.clone(), second.id.clone()),
            ]
        );
    }

    #[tokio::test]
    async fn representative_prefers_shortest_name_then_icon_then_id() {
        let apps = vec![
            ClipboardApp {
                id: "b".to_owned(),
                name: "WorkBuddy-app".to_owned(),
                ..sample_app("b")
            },
            ClipboardApp {
                id: "a".to_owned(),
                name: "WorkBuddy".to_owned(),
                icon_file: None,
                ..sample_app("a")
            },
            ClipboardApp {
                id: "c".to_owned(),
                name: "WorkBuddy".to_owned(),
                icon_file: Some("c.ico".to_owned()),
                ..sample_app("c")
            },
        ];
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|id| (*id).to_owned()).collect();

        assert_eq!(
            representative_of(&apps, &ids).map(|app| app.id.as_str()),
            Some("c")
        );
        assert_eq!(
            representative_of(&apps, &[]).map(|app| app.id.as_str()),
            None
        );
    }

    #[tokio::test]
    async fn group_display_identity_freezes_at_group_formation() {
        let pool = memory_pool().await;
        let old = ClipboardApp {
            id: r"C://A//app-1.0//pulse.exe".to_owned(),
            name: "Pulse Legacy Beta".to_owned(),
            icon_file: Some("old.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        let new = ClipboardApp {
            id: r"C://A//app-2.0//pulse.exe".to_owned(),
            name: "Pulse".to_owned(),
            icon_file: Some("new.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        upsert_app(&pool, &old).await.unwrap();
        upsert_app(&pool, &new).await.unwrap();
        let apps = list_all_apps(&pool).await.unwrap();
        let displays = load_group_display_identities(&pool, &apps).await.unwrap();
        let display = &displays[&old.id];
        assert_eq!(display.name_source_id, old.id);
        assert_eq!(display.name, "Pulse Legacy Beta");
        assert_eq!(display.icon_source_id, old.id);
        assert_eq!(display.icon_file.as_deref(), Some("old.ico"));

        sqlx::query("DELETE FROM app_group_identity")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(backfill_app_group_identities(&pool).await.unwrap(), 1);
        let apps = list_all_apps(&pool).await.unwrap();
        let displays = load_group_display_identities(&pool, &apps).await.unwrap();
        assert_eq!(displays[&old.id].name, "Pulse Legacy Beta");

        // 固定成员离开组后才重新选择剩余成员。
        detach_source_app(&pool, &old.id).await.unwrap();
        let apps = list_all_apps(&pool).await.unwrap();
        let displays = load_group_display_identities(&pool, &apps).await.unwrap();
        let display = &displays[&new.id];
        assert_eq!(display.name_source_id, new.id);
        assert_eq!(display.name, "Pulse");
        assert_eq!(display.icon_source_id, new.id);
        assert_eq!(display.icon_file.as_deref(), Some("new.ico"));
    }

    #[tokio::test]
    async fn group_display_source_manual_selection_sticks_until_member_leaves() {
        let pool = memory_pool().await;
        let first = ClipboardApp {
            id: r"C://A//pulse.exe".to_owned(),
            name: "Pulse".to_owned(),
            icon_file: Some("a.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        upsert_app(&pool, &first).await.unwrap();
        let second = ClipboardApp {
            id: r"D://B//pulse.exe".to_owned(),
            name: "PULSE".to_owned(),
            icon_file: Some("b.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        upsert_app(&pool, &second).await.unwrap();

        // 手动选择直接写入组固定来源，另一项保持不变。
        set_group_display_source(&pool, &first.id, GroupDisplayField::Name, &second.id)
            .await
            .unwrap();
        let apps = list_all_apps(&pool).await.unwrap();
        let display = load_group_display_identities(&pool, &apps).await.unwrap();
        let display = &display[&first.id];
        assert_eq!(display.name_source_id, second.id);
        assert_eq!(display.name, "PULSE");
        assert_eq!(display.icon_source_id, first.id);
        assert_eq!(display.icon_file.as_deref(), Some("a.ico"));

        // 非成员被忽略，不改当前来源。
        set_group_display_source(&pool, &first.id, GroupDisplayField::Name, "not-a-member")
            .await
            .unwrap();
        let apps = list_all_apps(&pool).await.unwrap();
        let display = load_group_display_identities(&pool, &apps).await.unwrap();
        assert_eq!(display[&first.id].name_source_id, second.id);

        set_group_display_source(&pool, &first.id, GroupDisplayField::Icon, &second.id)
            .await
            .unwrap();
        let apps = list_all_apps(&pool).await.unwrap();
        let display = load_group_display_identities(&pool, &apps).await.unwrap();
        let display = &display[&first.id];
        assert_eq!(display.name_source_id, second.id);
        assert_eq!(display.icon_source_id, second.id);
        assert_eq!(display.icon_file.as_deref(), Some("b.ico"));

        // 后续加入组的成员不改已固定的选择；被选成员离开后才回退到当前自动代表。
        let third = ClipboardApp {
            id: r"E://C//pulse.exe".to_owned(),
            name: "pulse".to_owned(),
            icon_file: Some("c.ico".to_owned()),
            platform: Platform::Windows,
            ..sample_app("")
        };
        upsert_app(&pool, &third).await.unwrap();
        let apps = list_all_apps(&pool).await.unwrap();
        let display = load_group_display_identities(&pool, &apps).await.unwrap();
        assert_eq!(display[&first.id].name_source_id, second.id);

        detach_source_app(&pool, &second.id).await.unwrap();
        let apps = list_all_apps(&pool).await.unwrap();
        let display = load_group_display_identities(&pool, &apps).await.unwrap();
        let display = &display[&first.id];
        assert_eq!(display.name_source_id, first.id);
        assert_eq!(display.icon_source_id, first.id);
    }

    async fn canonical_ids(pool: &SqlitePool) -> Vec<(String, String)> {
        let mut rows: Vec<(String, String)> =
            sqlx::query_as("SELECT id, canonical_id FROM clipboard_apps ORDER BY id")
                .fetch_all(pool)
                .await
                .unwrap();
        rows.sort_by(|left, right| left.0.cmp(&right.0));
        rows
    }
}
