//! file_type_icons 表：按文件类型缓存 icon，避免重复抽取系统 icon。
//!
//! cache_key 生成规则见 `clipboard::icon::get_icon_cache_key`。

use std::collections::HashMap;

use chrono::Utc;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use super::models::Platform;
use crate::error::Result;

/// 查询指定 cache_key 的 icon 文件名。
pub async fn get_icon(
    pool: &SqlitePool,
    cache_key: &str,
    platform: Platform,
) -> Result<Option<String>> {
    let row = sqlx::query_as::<_, (String,)>(
        "SELECT icon_file FROM file_type_icons WHERE cache_key = ? AND platform = ?",
    )
    .bind(cache_key)
    .bind(platform)
    .fetch_optional(pool)
    .await
    .map_err(|e| {
        log::error!("query file_type_icons failed: {e}");
        anyhow::anyhow!("{e}")
    })?;
    Ok(row.map(|r| r.0))
}

/// 一次查出多个 cache_key 的 icon 文件名，避免逐条走数据库；未命中的 key 不在返回表里。
pub async fn get_icons(
    pool: &SqlitePool,
    cache_keys: &[String],
    platform: Platform,
) -> Result<HashMap<String, String>> {
    let mut icons = HashMap::with_capacity(cache_keys.len());
    for chunk in cache_keys.chunks(500) {
        let mut qb: QueryBuilder<Sqlite> =
            QueryBuilder::new("SELECT cache_key, icon_file FROM file_type_icons WHERE platform = ");
        qb.push_bind(platform);
        qb.push(" AND cache_key IN (");
        let mut keys = qb.separated(", ");
        for key in chunk {
            keys.push_bind(key.clone());
        }
        qb.push(")");
        let rows: Vec<(String, String)> =
            qb.build_query_as().fetch_all(pool).await.map_err(|e| {
                log::error!("query file_type_icons failed: {e}");
                anyhow::anyhow!("{e}")
            })?;
        icons.extend(rows);
    }
    Ok(icons)
}

/// upsert：插入或更新 icon 记录。
pub async fn upsert_icon(
    pool: &SqlitePool,
    cache_key: &str,
    platform: Platform,
    icon_file: &str,
) -> Result<()> {
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO file_type_icons (cache_key, platform, icon_file, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (cache_key, platform) DO UPDATE SET
             icon_file = excluded.icon_file,
             updated_at = excluded.updated_at",
    )
    .bind(cache_key)
    .bind(platform)
    .bind(icon_file)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await
    .map_err(|e| {
        log::error!("upsert file_type_icons failed: {e}");
        anyhow::anyhow!("{e}")
    })?;
    Ok(())
}
