use std::collections::HashMap;

use anyhow::Context;
use blake3::Hasher;
use chrono::Utc;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use crate::db::models::{
    ClipboardGroupFilter, ClipboardItem, ClipboardItemQuery, ClipboardItemRef, ClipboardItemSort,
    ClipboardKind, ClipboardSubKind,
};
use crate::error::Result;

const SELECT_ITEM: &str = "SELECT id, kind, sub_kind, group_id, source_app_id, content, \
     content_hash, search_text, summary, file_types, size, width, height, use_count, is_favorite, is_pinned, \
     is_sensitive, platform, note, created_at, updated_at, origin_device_id, sync_key, \
     original_content IS NOT NULL AS has_original FROM clipboard_items";

/// 列表/单条刷新场景的精简 SELECT：text 类型条目的 `content` 与 `search_text` 一律置空，
/// 由前端用 `summary` 渲染。HTML/RTF/长纯文本可能很大（用户复制整段文档），
/// 整段过 IPC + 进 DOM 是这条链路最昂贵的一环；image/files 的 content 是
/// 文件名 / 路径列表，保留原值。预览/写回走 [`find_item_by_id`] 拿完整 content。
///
/// LEFT JOIN `clipboard_apps` 顺带把来源应用名 / 图标文件名带回，前端直接渲染，
/// 不再额外发 list_clipboard_apps + get_clipboard_app_icon_path 请求。
const LIST_SELECT_ITEM: &str = "SELECT clipboard_items.id, clipboard_items.kind, \
     clipboard_items.sub_kind, clipboard_items.group_id, clipboard_items.source_app_id, \
     CASE WHEN clipboard_items.kind IN ('text', 'html', 'rtf') THEN '' ELSE clipboard_items.content END AS content, \
     clipboard_items.content_hash, \
     CASE WHEN clipboard_items.kind IN ('text', 'html', 'rtf') THEN NULL ELSE clipboard_items.search_text END AS search_text, \
     clipboard_items.summary, clipboard_items.file_types, clipboard_items.size, \
     clipboard_items.width, clipboard_items.height, clipboard_items.use_count, \
     clipboard_items.is_favorite, clipboard_items.is_pinned, \
     clipboard_items.is_sensitive, \
     clipboard_items.platform, clipboard_items.note, \
     clipboard_items.created_at, clipboard_items.updated_at, clipboard_items.origin_device_id, clipboard_items.sync_key, \
     clipboard_items.original_content IS NOT NULL AS has_original, \
     clipboard_apps.name AS source_app_name, \
     clipboard_apps.icon_file AS source_app_icon_file \
     FROM clipboard_items \
     LEFT JOIN clipboard_apps ON clipboard_apps.id = clipboard_items.source_app_id";

/// 入库去重的结果：`id` 为生效行的主键（命中时是已有行，未命中时是新插入行），
/// `deduplicated` 表示是否命中了已有内容（命中则更新已有记录，不插入新行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertResult {
    pub id: String,
    pub deduplicated: bool,
}

/// 可手动排序的本地分区。Favorite 只包含未置顶收藏，置顶收藏始终由 Pinned 分区决定位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReorderSection {
    Pinned,
    Favorite,
}

/// 相对于全局分区顺序的插入位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReorderAnchor {
    Before(String),
    After(String),
}

/// 计算去重指纹：`blake3("<kind>:<content>")`。
/// 加 `kind` 前缀，避免 text 与 files 恰好同串内容被误判为重复。
/// text 直接哈希内容串即可；image/files 的 `content` 是落盘引用/路径，
/// 调用方持有原始字节时可改为对原始内容字节哈希后写入 `content_hash`。
pub fn content_hash(kind: ClipboardKind, content: &str) -> String {
    let mut hasher = Hasher::new();
    hasher.update(kind_tag(kind).as_bytes());
    hasher.update(b":");
    hasher.update(content.as_bytes());
    hasher.finalize().to_hex().to_string()
}

fn kind_tag(kind: ClipboardKind) -> &'static str {
    match kind {
        ClipboardKind::Text | ClipboardKind::Html | ClipboardKind::Rtf => "text",
        ClipboardKind::Image => "image",
        ClipboardKind::Files => "files",
    }
}

/// 入库主入口：按 `item.content_hash` 去重。
/// 命中已有记录 → 复用 [`increment_item_use_count`] 累加并刷新 `updated_at`，不插入新行；
/// 同时补齐未分组记录的分组，保留已有分组；不存在的目标分组按未分组处理。
/// 未命中 → 调用 [`insert_item`] 插入。返回生效行 id 与是否去重。
pub async fn upsert_item(pool: &SqlitePool, item: &ClipboardItem) -> Result<UpsertResult> {
    if let Some(existing) = find_item_by_content_hash(pool, &item.content_hash).await? {
        increment_item_use_count(pool, &existing).await?;
        if let Some(group_id) = item.group_id.as_deref() {
            sqlx::query(
                "UPDATE clipboard_items
                 SET group_id = (SELECT id FROM clipboard_groups WHERE id = ?)
                 WHERE id = ? AND group_id IS NULL",
            )
            .bind(group_id)
            .bind(&existing)
            .execute(pool)
            .await
            .context("failed to group recopied item")?;
        }
        // 规则新增后再次复制同一内容，也要收紧敏感标记；不清除历史敏感状态。
        if item.is_sensitive {
            sqlx::query(
                "UPDATE clipboard_items SET is_sensitive = 1 WHERE id = ? AND is_sensitive = 0",
            )
            .bind(&existing)
            .execute(pool)
            .await
            .context("failed to mark recopied item sensitive")?;
        }
        return Ok(UpsertResult {
            id: existing,
            deduplicated: true,
        });
    }

    insert_item(pool, item).await?;
    Ok(UpsertResult {
        id: item.id.clone(),
        deduplicated: false,
    })
}

/// 按内容哈希只读取最新记录的 ID，避免去重时加载完整正文和搜索文本。
pub async fn find_item_by_content_hash(pool: &SqlitePool, hash: &str) -> Result<Option<String>> {
    let id = sqlx::query_scalar::<_, String>(
        "SELECT id FROM clipboard_items WHERE content_hash = ? ORDER BY created_at DESC LIMIT 1",
    )
    .bind(hash)
    .fetch_optional(pool)
    .await
    .context("failed to find clipboard item by content_hash")?;
    Ok(id)
}

/// 图片记录恒有 `sub_kind = image`（历史或导入数据缺失时补齐）；文件记录的空值表示未细分的单文件，原样保留。
fn normalized_sub_kind(
    kind: ClipboardKind,
    sub_kind: Option<ClipboardSubKind>,
) -> Option<ClipboardSubKind> {
    match (kind, sub_kind) {
        (ClipboardKind::Image, None) => Some(ClipboardSubKind::Image),
        (_, sub_kind) => sub_kind,
    }
}

/// 插入一条剪贴板记录（不做去重；去重请走 [`upsert_item`]）。最后使用时间取 `updated_at`。
pub async fn insert_item(pool: &SqlitePool, item: &ClipboardItem) -> Result<()> {
    let sub_kind = normalized_sub_kind(item.kind, item.sub_kind);

    sqlx::query(
        "INSERT INTO clipboard_items \
         (id, kind, sub_kind, group_id, source_app_id, content, content_hash, search_text, \
          summary, file_types, size, width, height, use_count, is_favorite, is_pinned, favorite_order, pin_order, is_sensitive, platform, note, \
          created_at, updated_at, last_used_at, origin_device_id, sync_key) \
         VALUES (?, ?, ?, (SELECT id FROM clipboard_groups WHERE id = ?), ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
                 CASE WHEN ? THEN 1 + COALESCE((SELECT MAX(favorite_order) FROM clipboard_items), 0) END,
                 CASE WHEN ? THEN 1 + COALESCE((SELECT MAX(pin_order) FROM clipboard_items), 0) END,
                 ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(item.id.as_str())
    .bind(item.kind)
    .bind(sub_kind)
    .bind(item.group_id.as_deref())
    .bind(item.source_app_id.as_deref())
    .bind(item.content.as_str())
    .bind(item.content_hash.as_str())
    .bind(item.search_text.as_deref())
    .bind(item.summary.as_deref())
    .bind(item.file_types.as_deref())
    .bind(item.size)
    .bind(item.width)
    .bind(item.height)
    .bind(item.use_count)
    .bind(item.is_favorite)
    .bind(item.is_pinned)
    .bind(item.is_favorite)
    .bind(item.is_pinned)
    .bind(item.is_sensitive)
    .bind(item.platform)
    .bind(item.note.as_deref())
    .bind(item.created_at)
    .bind(item.updated_at)
    .bind(item.updated_at)
    .bind(item.origin_device_id.as_deref())
    .bind(item.sync_key.as_deref())
    .execute(pool)
    .await
    .context("failed to insert clipboard item")?;
    Ok(())
}

/// 仅返回项的轻量查询：生产路径走 [`query_items_page`]（顺带返回 total），
/// 本函数留给单元测试做断言。
#[cfg(test)]
pub async fn query_items(pool: &SqlitePool, q: &ClipboardItemQuery) -> Result<Vec<ClipboardItem>> {
    fetch_items(pool, q, KeywordFilter::from_keyword(q.keyword.as_deref())).await
}

/// 列表 + 总数一次返回，供命令层组装 [`ClipboardItemPage`]：
/// 一次 IPC 拿到「本页项 / 当前过滤下的总数 / 是否还有下一页」。
/// `keyword` 按字符长度分流：≥3 走 FTS5（trigram 分词），1–2 走 `LIKE '%kw%'`
/// （兜底短词；trigram 索引最短 3 字符，对 1–2 字符词永远 0 命中）。
pub async fn query_items_page(
    pool: &SqlitePool,
    q: &ClipboardItemQuery,
) -> Result<(Vec<ClipboardItem>, i64)> {
    let keyword = KeywordFilter::from_keyword(q.keyword.as_deref());
    let items = fetch_items(pool, q, keyword.clone()).await?;
    let total = if q.offset == 0 && (items.len() as i64) < q.limit {
        items.len() as i64
    } else {
        fetch_items_count(pool, q, keyword).await?
    };
    Ok((items, total))
}

/// 按剪贴板窗口「全部」视图的顺序（置顶在前，其余按 `sort`）取第 `offset` 条（从 0 起）的 id，
/// `favorite` 与列表使用同一收藏过滤条件，超出历史条数时返回 `None`。
pub async fn find_item_id_at(
    pool: &SqlitePool,
    sort: ClipboardItemSort,
    offset: i64,
    favorite: Option<bool>,
) -> Result<Option<String>> {
    let query = ClipboardItemQuery {
        group: Some(ClipboardGroupFilter::All),
        favorite,
        sort,
        limit: 1,
        offset,
        ..ClipboardItemQuery::default()
    };
    let items = fetch_items(pool, &query, KeywordFilter::None).await?;

    Ok(items.into_iter().next().map(|item| item.id))
}

/// 取最近收录或重新使用的一条完整记录，供剪贴板被清空后恢复内容使用。
/// 先按 `updated_at` 索引取最大值，同时间戳再退到 `rowid` 最大的一条；已删除的记录不会再被恢复。
pub async fn find_latest_item(pool: &SqlitePool) -> Result<Option<ClipboardItem>> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT_ITEM);
    qb.push(
        " WHERE updated_at = (SELECT MAX(updated_at) FROM clipboard_items) \
         ORDER BY rowid DESC LIMIT 1",
    );

    let item = qb
        .build_query_as::<ClipboardItem>()
        .fetch_optional(pool)
        .await
        .context("failed to find latest clipboard item")?;
    Ok(item)
}

/// 按 `id` 查找单条记录，不存在时返回 `None`。
pub async fn find_item_by_id(pool: &SqlitePool, id: &str) -> Result<Option<ClipboardItem>> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT_ITEM);
    qb.push(" WHERE id = ").push_bind(id.to_owned());

    let item = qb
        .build_query_as::<ClipboardItem>()
        .fetch_optional(pool)
        .await
        .context("failed to find clipboard item by id")?;
    Ok(item)
}

/// 按 `id` 查找单条记录的「列表视图」副本——与 [`fetch_items`] 走同款 [`LIST_SELECT_ITEM`] 裁剪：
/// text 类型条目的 `content` / `search_text` 一律置空，由前端用 `summary` 渲染。
/// 供前端响应 `clipboard://updated` 事件时按 id 拉取使用，避免事件驱动刷新整页 refetch
/// 时回传整段 HTML/RTF。需要完整 `content` 的写回 / 预览路径请走 [`find_item_by_id`]。
pub async fn find_item_for_list_by_id(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<ClipboardItem>> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(LIST_SELECT_ITEM);
    qb.push(" WHERE clipboard_items.id = ")
        .push_bind(id.to_owned());

    let item = qb
        .build_query_as::<ClipboardItem>()
        .fetch_optional(pool)
        .await
        .context("failed to find clipboard item (list view) by id")?;
    Ok(item)
}

/// 翻转 `is_favorite`（收藏 / 取消收藏），返回翻转后的新状态。
pub async fn toggle_item_favorite(pool: &SqlitePool, id: &str) -> Result<bool> {
    let new_value: bool = sqlx::query_scalar(
        "UPDATE clipboard_items
         SET is_favorite = NOT is_favorite,
             favorite_order = CASE WHEN is_favorite THEN NULL
                 ELSE 1 + COALESCE((SELECT MAX(favorite_order) FROM clipboard_items), 0) END
         WHERE id = ? RETURNING is_favorite",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .context("failed to toggle clipboard item favorite")?;
    Ok(new_value)
}

/// 幂等地将 `is_favorite` 置为 true（已收藏的无变化）。auto-favorite 场景用。
pub async fn mark_item_favorite(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query(
        "UPDATE clipboard_items
         SET is_favorite = 1,
             favorite_order = CASE WHEN is_favorite AND favorite_order IS NOT NULL THEN favorite_order
                 ELSE 1 + COALESCE((SELECT MAX(favorite_order) FROM clipboard_items), 0) END
         WHERE id = ?",
    )
    .bind(id)
    .execute(pool)
    .await
    .context("failed to mark clipboard item favorite")?;
    Ok(())
}

/// 把收藏设成 `favorite`（远程同步收到的元数据用）：已收藏的保留手动排序，取消时清掉。
pub async fn set_item_favorite(pool: &SqlitePool, id: &str, favorite: bool) -> Result<()> {
    sqlx::query(
        "UPDATE clipboard_items
         SET favorite_order = CASE WHEN ? THEN
                 CASE WHEN is_favorite AND favorite_order IS NOT NULL THEN favorite_order
                     ELSE 1 + COALESCE((SELECT MAX(favorite_order) FROM clipboard_items), 0) END
             END,
             is_favorite = ?
         WHERE id = ?",
    )
    .bind(favorite)
    .bind(favorite)
    .bind(id)
    .execute(pool)
    .await
    .context("failed to set clipboard item favorite")?;
    Ok(())
}

/// 把置顶设成 `pinned`（远程同步收到的元数据用）：已置顶的保留手动排序，取消时清掉。
pub async fn set_item_pinned(pool: &SqlitePool, id: &str, pinned: bool) -> Result<()> {
    sqlx::query(
        "UPDATE clipboard_items
         SET pin_order = CASE WHEN ? THEN
                 CASE WHEN is_pinned AND pin_order IS NOT NULL THEN pin_order
                     ELSE 1 + COALESCE((SELECT MAX(pin_order) FROM clipboard_items), 0) END
             END,
             is_pinned = ?
         WHERE id = ?",
    )
    .bind(pinned)
    .bind(pinned)
    .bind(id)
    .execute(pool)
    .await
    .context("failed to set clipboard item pinned")?;
    Ok(())
}

/// 翻转 `is_pinned`（置顶 / 取消置顶），返回翻转后的新状态。
pub async fn toggle_item_pinned(pool: &SqlitePool, id: &str) -> Result<bool> {
    let new_value: bool = sqlx::query_scalar(
        "UPDATE clipboard_items
         SET is_pinned = NOT is_pinned,
             pin_order = CASE WHEN is_pinned THEN NULL
                 ELSE 1 + COALESCE((SELECT MAX(pin_order) FROM clipboard_items), 0) END
         WHERE id = ? RETURNING is_pinned",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .context("failed to toggle clipboard item pinned")?;
    Ok(new_value)
}

/// 在一个手动排序分区内把 `id` 放到 `anchor` 指定记录之前或之后。
/// 过滤视图只显示分区的子集，因此这里始终按全局分区顺序重排并整体重新编号。
pub async fn reorder_item(
    pool: &SqlitePool,
    section: ReorderSection,
    id: &str,
    anchor: ReorderAnchor,
) -> Result<()> {
    let (anchor_id, position) = match &anchor {
        ReorderAnchor::Before(anchor) => (anchor.as_str(), ReorderAnchor::Before(anchor.clone())),
        ReorderAnchor::After(anchor) => (anchor.as_str(), ReorderAnchor::After(anchor.clone())),
    };
    let (select_sql, update_sql) = match section {
        ReorderSection::Pinned => (
            "SELECT id FROM clipboard_items WHERE is_pinned = 1 ORDER BY pin_order DESC, updated_at DESC, created_at DESC",
            "UPDATE clipboard_items SET pin_order = ? WHERE id = ?",
        ),
        ReorderSection::Favorite => (
            "SELECT id FROM clipboard_items WHERE is_favorite = 1 AND is_pinned = 0 ORDER BY favorite_order DESC, updated_at DESC, created_at DESC",
            "UPDATE clipboard_items SET favorite_order = ? WHERE id = ?",
        ),
    };
    let mut tx = pool
        .begin()
        .await
        .context("failed to begin item reorder transaction")?;
    let mut ids: Vec<String> = sqlx::query_scalar(select_sql)
        .fetch_all(&mut *tx)
        .await
        .context("failed to read item reorder section")?;
    let Some(source_ix) = ids.iter().position(|candidate| candidate == id) else {
        return Err(anyhow::anyhow!("item to reorder is not in the requested section").into());
    };
    if ids
        .iter()
        .position(|candidate| candidate == anchor_id)
        .is_none()
    {
        return Err(anyhow::anyhow!("reorder anchor is not in the requested section").into());
    }
    if id == anchor_id {
        return Ok(());
    }

    let source = ids.remove(source_ix);
    let mut insert_ix = ids
        .iter()
        .position(|candidate| candidate == anchor_id)
        .ok_or_else(|| anyhow::anyhow!("reorder anchor is not in the requested section"))?;
    if matches!(position, ReorderAnchor::After(_)) {
        insert_ix += 1;
    }
    ids.insert(insert_ix, source);

    for (ix, item_id) in ids.iter().enumerate() {
        let rank = i64::try_from(ids.len() - ix).unwrap_or(1);
        sqlx::query(update_sql)
            .bind(rank)
            .bind(item_id)
            .execute(&mut *tx)
            .await
            .context("failed to write item reorder")?;
    }
    tx.commit()
        .await
        .context("failed to commit item reorder transaction")?;
    Ok(())
}

/// 更新备注，传 `None` 清空备注。
pub async fn update_item_note(pool: &SqlitePool, id: &str, note: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE clipboard_items SET note = ? WHERE id = ?")
        .bind(note)
        .bind(id)
        .execute(pool)
        .await
        .context("failed to update clipboard item note")?;
    Ok(())
}

/// 首次编辑时保留被覆盖字段；后续编辑不覆盖原文，不刷新复用时间、同步序号或排序元数据。
pub async fn update_item_text_content(pool: &SqlitePool, item: &ClipboardItem) -> Result<()> {
    let result = sqlx::query(
        "UPDATE clipboard_items SET original_content = COALESCE(original_content, \
         json_object('content', content, 'content_hash', content_hash, 'search_text', search_text, \
                     'summary', summary, 'size', size, 'sub_kind', sub_kind, 'kind', kind, \
                     'file_types', file_types, 'width', width, 'height', height)), \
         content = ?, content_hash = ?, search_text = ?, kind = ?, \
         summary = ?, size = ?, sub_kind = ?, file_types = ?, width = ?, height = ? \
         WHERE id = ? AND kind IN ('text', 'html', 'rtf')",
    )
    .bind(&item.content)
    .bind(&item.content_hash)
    .bind(&item.search_text)
    .bind(item.kind)
    .bind(&item.summary)
    .bind(item.size)
    .bind(item.sub_kind)
    .bind(&item.file_types)
    .bind(item.width)
    .bind(item.height)
    .bind(&item.id)
    .execute(pool)
    .await
    .context("failed to update clipboard item content")?;
    if result.rows_affected() == 0 {
        return Err(crate::error::AppError::Clipboard(
            "Text record no longer exists".to_owned(),
        ));
    }
    Ok(())
}

/// 原子恢复首次编辑前的字段并清除快照，FTS 由现有触发器更新。
/// 与编辑一致，允许重复哈希，保留各条记录；后续采集仍复用创建时间最新的记录。
pub async fn restore_item_original_content(pool: &SqlitePool, id: &str) -> Result<()> {
    let result = sqlx::query(
        "UPDATE clipboard_items SET content = json_extract(original_content, '$.content'), \
         content_hash = json_extract(original_content, '$.content_hash'), \
         search_text = json_extract(original_content, '$.search_text'), \
         summary = json_extract(original_content, '$.summary'), \
         size = json_extract(original_content, '$.size'), \
         sub_kind = json_extract(original_content, '$.sub_kind'), \
         kind = COALESCE(json_extract(original_content, '$.kind'), kind), \
         file_types = json_extract(original_content, '$.file_types'), \
         width = json_extract(original_content, '$.width'), \
         height = json_extract(original_content, '$.height'), original_content = NULL \
         WHERE id = ? AND original_content IS NOT NULL",
    )
    .bind(id)
    .execute(pool)
    .await
    .context("failed to restore clipboard item original content")?;
    if result.rows_affected() == 0 {
        return Err(crate::error::AppError::Clipboard(
            "No original content to restore".to_owned(),
        ));
    }
    Ok(())
}

/// 更新条目所属分组；不刷新 `updated_at`，避免污染最近使用排序。
pub async fn update_item_group(pool: &SqlitePool, id: &str, group_id: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE clipboard_items SET group_id = ? WHERE id = ?")
        .bind(group_id)
        .bind(id)
        .execute(pool)
        .await
        .context("failed to update clipboard item group")?;
    Ok(())
}

/// `use_count + 1` 并刷新 `updated_at` 与最后使用时间（命中去重时复用）。
pub async fn increment_item_use_count(pool: &SqlitePool, id: &str) -> Result<()> {
    let now = Utc::now();
    sqlx::query(
        "UPDATE clipboard_items SET use_count = use_count + 1, updated_at = ?, last_used_at = ? \
         WHERE id = ?",
    )
    .bind(now)
    .bind(now)
    .bind(id)
    .execute(pool)
    .await
    .context("failed to increment clipboard item use_count")?;
    Ok(())
}

/// 只刷新最后使用时间：「复用时更新」关闭时从历史复制 / 粘贴也算用过，
/// 自动清理据此判断，列表排序与使用次数保持不变。
pub async fn touch_item_last_used(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("UPDATE clipboard_items SET last_used_at = ? WHERE id = ?")
        .bind(Utc::now())
        .bind(id)
        .execute(pool)
        .await
        .context("failed to touch clipboard item last used time")?;
    Ok(())
}

/// 删除单条记录。若删除的是图片记录，返回其落盘文件名（`<hash>.png`），供调用方删图；
/// 否则返回 `None`。记录不存在时也返回 `None`。
///
/// image 去重指纹源自 PNG 字节、落盘文件名即字节哈希，故库里同图至多一行，
/// 删行后该文件必为孤儿，调用方可直接删，无需引用计数。
pub async fn delete_item(pool: &SqlitePool, id: &str) -> Result<Option<String>> {
    let row = sqlx::query_as::<_, (ClipboardKind, String)>(
        "DELETE FROM clipboard_items WHERE id = ? RETURNING kind, content",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .context("failed to delete clipboard item")?;
    Ok(row.and_then(|(kind, content)| image_file_name(kind, content)))
}

/// 取被删行里需要连带删除的图片文件名：kind 为 image 时 `content` 即文件名，否则 `None`。
fn image_file_name(kind: ClipboardKind, content: String) -> Option<String> {
    (kind == ClipboardKind::Image).then_some(content)
}

/// 批量删除单条 `DELETE` 最多绑定的 id 数，远低于 SQLite 的绑定变量上限。
const DELETE_BATCH_SIZE: usize = 500;

/// 没有被收藏或置顶的文件记录的 id 与路径串（换行分隔），供清理缓存时判断文件是否还在。
pub async fn unprotected_file_items(pool: &SqlitePool) -> Result<Vec<(String, String)>> {
    Ok(sqlx::query_as(
        "SELECT id, content FROM clipboard_items \
         WHERE kind = 'files' AND is_favorite = 0 AND is_pinned = 0",
    )
    .fetch_all(pool)
    .await
    .context("failed to list file items")?)
}

/// 按 id 批量删除，返回删除行数与被删图片文件名（供调用方删图）；不存在的 id 忽略。
/// 所有分批在同一事务里完成，中途失败时一条都不删。
/// 收藏 / 置顶保护在删除语句里按最新标记检查，选中或扫描之后才受保护的记录不会被删。
pub async fn delete_items(
    pool: &SqlitePool,
    ids: &[String],
    delete_favorites: bool,
    delete_pinned: bool,
) -> Result<CleanupOutcome> {
    let mut outcome = CleanupOutcome::default();
    if ids.is_empty() {
        return Ok(outcome);
    }

    let mut tx = pool
        .begin()
        .await
        .context("failed to begin delete clipboard items transaction")?;
    for chunk in ids.chunks(DELETE_BATCH_SIZE) {
        let mut qb: QueryBuilder<Sqlite> =
            QueryBuilder::new("DELETE FROM clipboard_items WHERE id IN (");
        let mut separated = qb.separated(", ");
        for id in chunk {
            separated.push_bind(id.as_str());
        }
        qb.push(")");
        if !delete_favorites {
            qb.push(" AND is_favorite = 0");
        }
        if !delete_pinned {
            qb.push(" AND is_pinned = 0");
        }
        qb.push(" RETURNING kind, content, size");

        let rows = qb
            .build_query_as::<DeletedRow>()
            .fetch_all(&mut *tx)
            .await
            .context("failed to delete clipboard items")?;
        absorb_deleted(&mut outcome, rows);
    }
    tx.commit()
        .await
        .context("failed to commit delete clipboard items transaction")?;

    Ok(outcome)
}

/// 按列表同款过滤与排序（置顶在前）取出全部匹配记录的 id 与收藏 / 置顶标记，忽略分页参数。
/// 供列表多选的全选与区间选择使用：只取三列，几万条也只是一次轻量查询。
pub async fn list_item_refs(
    pool: &SqlitePool,
    q: &ClipboardItemQuery,
) -> Result<Vec<ClipboardItemRef>> {
    let keyword = KeywordFilter::from_keyword(q.keyword.as_deref());
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
        "SELECT clipboard_items.id, clipboard_items.is_favorite, clipboard_items.is_pinned \
         FROM clipboard_items WHERE 1 = 1",
    );
    push_filter_and_order(&mut qb, q, &keyword);

    let refs = qb
        .build_query_as::<ClipboardItemRef>()
        .fetch_all(pool)
        .await
        .context("failed to list clipboard item refs")?;
    Ok(refs)
}

/// 按当前视图顺序读取选中记录的全文。`json_each` 只占一个绑定参数，跨页全选也能一次排序去重。
pub(crate) async fn selected_items(
    pool: &SqlitePool,
    q: &ClipboardItemQuery,
    ids: &[String],
) -> Result<Vec<ClipboardItem>> {
    let mut qb = QueryBuilder::<Sqlite>::new(SELECT_ITEM);
    qb.push(" WHERE id IN (SELECT value FROM json_each(")
        .push_bind(serde_json::to_string(ids).context("failed to serialize selected ids")?)
        .push("))");
    push_filter_and_order(
        &mut qb,
        q,
        &KeywordFilter::from_keyword(q.keyword.as_deref()),
    );

    Ok(qb
        .build_query_as()
        .fetch_all(pool)
        .await
        .context("failed to read selected items")?)
}

/// 一批删除的结果：删除行数、其中图片记录的落盘文件名（供调用方删图），
/// 以及非图片记录的内容字节数（图片的实际占用由调用方按落盘文件统计）。
#[derive(Debug, Default)]
pub struct CleanupOutcome {
    pub removed: u64,
    pub image_files: Vec<String>,
    pub content_bytes: u64,
}

impl CleanupOutcome {
    /// 合并另一批删除结果。
    pub fn merge(&mut self, other: CleanupOutcome) {
        self.removed += other.removed;
        self.image_files.extend(other.image_files);
        self.content_bytes += other.content_bytes;
    }
}

/// SQLite 空闲页占用的字节数。删行只会把页挂回空闲列表、不缩小数据库文件，
/// 这部分会被后续写入复用，按存储上限计量时应当扣除。
pub async fn reusable_page_bytes(pool: &SqlitePool) -> Result<u64> {
    let (bytes,): (i64,) = sqlx::query_as(
        "SELECT (SELECT freelist_count FROM pragma_freelist_count()) \
              * (SELECT page_size FROM pragma_page_size())",
    )
    .fetch_one(pool)
    .await
    .context("failed to read sqlite free pages")?;

    Ok(bytes.max(0) as u64)
}

/// 删除语句 `RETURNING kind, content, size` 返回的一行。
pub(crate) type DeletedRow = (ClipboardKind, String, Option<i64>);

/// 把一批被删行计入 outcome：累加行数与非图片内容字节，并收集其中的图片文件名。
pub(crate) fn absorb_deleted(outcome: &mut CleanupOutcome, rows: Vec<DeletedRow>) {
    outcome.removed += rows.len() as u64;
    for (kind, content, size) in rows {
        match image_file_name(kind, content) {
            Some(file_name) => outcome.image_files.push(file_name),
            None => outcome.content_bytes += size.map_or(0, |size| size.max(0) as u64),
        }
    }
}

/// 清空记录，返回删除行数与被删图片文件名；未显式删除的收藏 / 置顶项会保留。
pub async fn clear_items(
    pool: &SqlitePool,
    delete_favorites: bool,
    delete_pinned: bool,
) -> Result<CleanupOutcome> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("DELETE FROM clipboard_items");

    let mut has_condition = false;
    if !delete_favorites {
        qb.push(" WHERE is_favorite = 0");
        has_condition = true;
    }
    if !delete_pinned {
        qb.push(if has_condition { " AND " } else { " WHERE " });
        qb.push("is_pinned = 0");
    }
    qb.push(" RETURNING kind, content, size");

    let rows = qb
        .build_query_as::<DeletedRow>()
        .fetch_all(pool)
        .await
        .context("failed to clear clipboard items")?;

    let mut outcome = CleanupOutcome::default();
    absorb_deleted(&mut outcome, rows);
    Ok(outcome)
}

/// 关键词过滤分流：≥3 字符走 FTS5（trigram），1–2 字符走 LIKE 兜底，空 / 仅空白不过滤。
#[derive(Debug, Clone, PartialEq, Eq)]
enum KeywordFilter {
    None,
    /// `clipboard_items_fts MATCH ?` 的表达式，已含前缀通配。
    Fts(String),
    /// 已转义 `% _ \` 的关键词；下游统一拼成 `%<kw>%` 多列模糊匹配。
    Like(String),
}

impl KeywordFilter {
    /// 按字符数（非字节）判定走 FTS 还是 LIKE。CJK 一个字符也算 1，
    /// 与 trigram 的 3 字符门槛保持一致。
    ///
    /// 注意：门槛按**每个空白分词**判定，而非整串字符数。trigram 索引对 <3 字符的
    /// token 永远 0 命中，而 FTS5 表达式里多 token 之间默认是 AND —— 只要有一个短词，
    /// 整条表达式就被拖成 0 结果（例如 `a b` 会生成 `"a"* "b"*`，二者皆 <3 字符）。
    /// 因此仅当所有分词均 ≥3 字符时才走 FTS，否则降级到 LIKE 兜底。
    fn from_keyword(keyword: Option<&str>) -> Self {
        let Some(trimmed) = keyword.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::None;
        };

        let fts_viable = trimmed
            .split_whitespace()
            .all(|token| token.chars().count() >= 3);

        if fts_viable && let Some(expr) = build_fts_expr(trimmed) {
            return Self::Fts(expr);
        }

        Self::Like(escape_like(trimmed))
    }
}

/// 把用户关键词拆成 FTS5 前缀匹配表达式（如 `foo bar` -> `"foo"* "bar"*`）。
/// 双引号包裹 + 转义，避免关键词中的 FTS5 语法字符被当作运算符。空白关键词返回 `None`。
fn build_fts_expr(keyword: &str) -> Option<String> {
    let expr = keyword
        .split_whitespace()
        .map(|token| format!("\"{}\"*", token.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ");

    (!expr.is_empty()).then_some(expr)
}

/// 转义 LIKE 的特殊字符（`\ % _`），配合 SQL 端 `ESCAPE '\\'`。
fn escape_like(keyword: &str) -> String {
    let mut out = String::with_capacity(keyword.len());
    for ch in keyword.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// 按 [`push_list_query`] 取一页列表项。
async fn fetch_items(
    pool: &SqlitePool,
    q: &ClipboardItemQuery,
    keyword: KeywordFilter,
) -> Result<Vec<ClipboardItem>> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("");
    push_list_query(&mut qb, q, &keyword);

    let items = qb
        .build_query_as::<ClipboardItem>()
        .fetch_all(pool)
        .await
        .context("failed to query clipboard items")?;
    Ok(items)
}

/// 每页 30 行时，前几页直接查比额外排序一次更快，跳过约 300 行后再延迟回表。
const DEFERRED_PAGE_OFFSET: i64 = 300;

/// 拼装列表查询：过滤（含可选关键词匹配） + 排序（置顶恒前置） + 分页。
/// 排序列与 `0003_list_sort_indexes`、`0007_manual_order` 的复合索引一一对应，改 ORDER BY 时同步改索引。
/// 所有 bind 均传入拥有所有权/Copy 的值，避免 `QueryBuilder` 借用 `q` 引发的生命周期问题。
fn push_list_query(qb: &mut QueryBuilder<Sqlite>, q: &ClipboardItemQuery, keyword: &KeywordFilter) {
    let deep = q.offset >= DEFERRED_PAGE_OFFSET;
    qb.push(LIST_SELECT_ITEM);
    if deep {
        qb.push(" WHERE clipboard_items.rowid IN (SELECT rowid FROM clipboard_items");
    }
    qb.push(" WHERE 1 = 1");
    push_filter_and_order(qb, q, keyword);
    qb.push(" LIMIT ").push_bind(q.limit);
    qb.push(" OFFSET ").push_bind(q.offset);
    if deep {
        // IN 不保留子查询的顺序，按同一规则排列本页。
        qb.push(")");
        push_order_clause(qb, q);
    }
}

/// 列表、全选和合并选区共用过滤与排序，只有列表再追加分页。
fn push_filter_and_order(
    qb: &mut QueryBuilder<Sqlite>,
    q: &ClipboardItemQuery,
    keyword: &KeywordFilter,
) {
    push_filter_clauses(qb, q, keyword);
    push_order_clause(qb, q);
}

/// 与 `0003_list_sort_indexes`、`0007_manual_order` 中的索引一致：置顶与收藏的手动顺序优先。
fn push_order_clause(qb: &mut QueryBuilder<Sqlite>, q: &ClipboardItemQuery) {
    qb.push(" ORDER BY clipboard_items.is_pinned DESC, clipboard_items.pin_order DESC, ");
    if q.group == Some(ClipboardGroupFilter::Favorite) || q.favorite == Some(true) {
        qb.push("clipboard_items.favorite_order DESC, ");
    }
    match q.sort {
        ClipboardItemSort::CreatedAt => {
            qb.push("clipboard_items.created_at DESC");
        }
        ClipboardItemSort::UpdatedAt => {
            qb.push("clipboard_items.updated_at DESC, clipboard_items.created_at DESC");
        }
        ClipboardItemSort::UseCount => {
            qb.push("clipboard_items.use_count DESC, clipboard_items.created_at DESC");
        }
    }
    // 排序值相同时沿用列表索引的行号顺序，避免按 id 查选区时改成主键顺序。
    qb.push(", clipboard_items.rowid");
}

/// 统计满足同样过滤条件的总条数（不参与排序 / 分页），与 [`fetch_items`] 共用 [`push_filter_clauses`]。
async fn fetch_items_count(
    pool: &SqlitePool,
    q: &ClipboardItemQuery,
    keyword: KeywordFilter,
) -> Result<i64> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("SELECT COUNT(*) FROM clipboard_items");
    qb.push(" WHERE 1 = 1");
    push_filter_clauses(&mut qb, q, &keyword);

    let row: (i64,) = qb
        .build_query_as()
        .fetch_one(pool)
        .await
        .context("failed to count filtered clipboard items")?;
    Ok(row.0)
}

/// 把当前查询的过滤条件追加到 `qb`（不含 ORDER BY / LIMIT / OFFSET），供列表查询与计数共用。
fn push_filter_clauses(
    qb: &mut QueryBuilder<Sqlite>,
    q: &ClipboardItemQuery,
    keyword: &KeywordFilter,
) {
    if *keyword != KeywordFilter::None {
        qb.push(" AND (");
        match keyword {
            KeywordFilter::Fts(expr) => {
                qb.push("clipboard_items.rowid IN (SELECT rowid FROM clipboard_items_fts WHERE clipboard_items_fts MATCH ")
                    .push_bind(expr.clone()).push(")");
            }
            KeywordFilter::Like(kw) => {
                let pattern = format!("%{kw}%");
                qb.push("clipboard_items.search_text LIKE ")
                    .push_bind(pattern.clone())
                    .push(" ESCAPE '\\' OR clipboard_items.note LIKE ")
                    .push_bind(pattern)
                    .push(" ESCAPE '\\'");
            }
            KeywordFilter::None => {}
        }
        if q.ocr_enabled {
            qb.push(" OR ");
            push_ocr_match(qb, keyword);
        }
        qb.push(")");
    }
    // 文本类（text/html/rtf）的过滤条件按有无关键字选写法：
    // - 无关键字：NOT IN 能按排序索引顺序扫描（0.02ms），IN 会退化成 kind 索引 + 临时排序（≈39ms）；
    // - 有关键字：IN 才能让优化器走 kind 索引（≈23ms），NOT IN 会变成 rowid 扫描 + 临时排序（≈600ms）。
    let text_kind_clause = if *keyword != KeywordFilter::None {
        "clipboard_items.kind IN ('text', 'html', 'rtf')"
    } else {
        "clipboard_items.kind NOT IN ('image', 'files')"
    };

    // group（UI Tab）覆盖显式 kind；为 None 时回退到显式 kind（单测使用）。
    // 收藏可与分类叠加，所以显式 favorite 在各 Tab 下都生效。
    let effective_kind: Option<&str> = match q.group {
        Some(ClipboardGroupFilter::All) => None,
        Some(ClipboardGroupFilter::Text) => Some(text_kind_clause),
        Some(ClipboardGroupFilter::Image) => {
            // 图片记录与单文件图片都在入库时写了 sub_kind='image'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Image);
            None
        }
        Some(ClipboardGroupFilter::Files) => {
            // 文件分组只包含多文件（files）、单目录（directory）与未细分的单文件（NULL）；
            // 图片 / 视频 / 文档及各细分单文件子类型按 sub_kind 互斥，由各自分类查询。
            const FILE_GROUP_SUB_KINDS: [ClipboardSubKind; 2] = [
                ClipboardSubKind::Files,
                ClipboardSubKind::Directory,
            ];
            qb.push(" AND clipboard_items.kind = 'files' AND (clipboard_items.sub_kind IS NULL OR clipboard_items.sub_kind IN (");
            for (index, sub_kind) in FILE_GROUP_SUB_KINDS.into_iter().enumerate() {
                if index > 0 {
                    qb.push(", ");
                }
                qb.push_bind(sub_kind);
            }
            qb.push("))");
            None
        }
        Some(ClipboardGroupFilter::Audio) => {
            // 音频文件与单文件图片同一套：入库时写 sub_kind='audio'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Audio);
            None
        }
        Some(ClipboardGroupFilter::Archive) => {
            // 压缩包文件与单文件图片同一套：入库时写 sub_kind='archive'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Archive);
            None
        }
        Some(ClipboardGroupFilter::Code) => {
            // 代码文件与单文件图片同一套：入库时写 sub_kind='code'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Code);
            None
        }
        Some(ClipboardGroupFilter::Executable) => {
            // 可执行程序文件与单文件图片同一套：入库时写 sub_kind='executable'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Executable);
            None
        }
        Some(ClipboardGroupFilter::Font) => {
            // 字体文件与单文件图片同一套：入库时写 sub_kind='font'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Font);
            None
        }
        Some(ClipboardGroupFilter::Design) => {
            // 设计稿文件与单文件图片同一套：入库时写 sub_kind='design'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Design);
            None
        }
        Some(ClipboardGroupFilter::Video) => {
            // 视频文件与单文件图片同一套：入库时写 sub_kind='video'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Video);
            None
        }
        Some(ClipboardGroupFilter::Document) => {
            // 文档文件与单文件图片同一套：入库时写 sub_kind='document'，按语义值走 sub_kind 索引。
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Document);
            None
        }
        Some(ClipboardGroupFilter::Link) => {
            // 网盘分享链接（cloud）同时也是链接，两个子类型都归「链接」分组。
            qb.push(" AND clipboard_items.sub_kind IN (")
                .push_bind(ClipboardSubKind::Url)
                .push(", ")
                .push_bind(ClipboardSubKind::Cloud)
                .push(")");
            Some(text_kind_clause)
        }
        Some(ClipboardGroupFilter::Color) => {
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Color);
            Some(text_kind_clause)
        }
        Some(ClipboardGroupFilter::Path) => {
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Path);
            Some(text_kind_clause)
        }
        Some(ClipboardGroupFilter::Cloud) => {
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Cloud);
            Some(text_kind_clause)
        }
        Some(ClipboardGroupFilter::Email) => {
            qb.push(" AND clipboard_items.sub_kind = ")
                .push_bind(ClipboardSubKind::Email);
            Some(text_kind_clause)
        }
        Some(ClipboardGroupFilter::Favorite) => None,
        None => match q.kind {
            Some(ClipboardKind::Image) => Some("clipboard_items.kind = 'image'"),
            Some(ClipboardKind::Files) => Some("clipboard_items.kind = 'files'"),
            Some(ClipboardKind::Text | ClipboardKind::Html | ClipboardKind::Rtf) => {
                Some(text_kind_clause)
            }
            None => None,
        },
    };
    let effective_favorite = match q.group {
        Some(ClipboardGroupFilter::Favorite) => Some(true),
        _ => q.favorite,
    };
    if let Some(kind) = effective_kind {
        qb.push(" AND ").push(kind);
    }
    if let Some(group_id) = &q.group_id {
        qb.push(" AND clipboard_items.group_id = ")
            .push_bind(group_id.clone());
    }
    if let Some(favorite) = effective_favorite {
        qb.push(" AND clipboard_items.is_favorite = ")
            .push_bind(favorite);
    }
    if let Some(pinned) = q.pinned {
        qb.push(" AND clipboard_items.is_pinned = ")
            .push_bind(pinned);
    }
    if !q.source_app_ids.is_empty() {
        qb.push(" AND clipboard_items.source_app_id IN (");
        let mut ids = qb.separated(", ");
        for id in &q.source_app_ids {
            ids.push_bind(id.clone());
        }
        qb.push(")");
    }
    if !q.sub_kinds.is_empty() {
        qb.push(" AND clipboard_items.sub_kind IN (");
        let mut kinds = qb.separated(", ");
        for kind in &q.sub_kinds {
            kinds.push_bind(*kind);
        }
        qb.push(")");
    }
    if !q.created_days.is_empty() {
        qb.push(" AND (");
        let mut first = true;
        for (start, end) in &q.created_days {
            if !first {
                qb.push(" OR ");
            }
            qb.push("(clipboard_items.created_at >= ")
                .push_bind(*start)
                .push(" AND clipboard_items.created_at < ")
                .push_bind(*end)
                .push(")");
            first = false;
        }
        qb.push(")");
    }
}

/// OCR 匹配作为非相关子查询，FTS 一次求命中集合后用 item_id 主键关联。
fn push_ocr_match(qb: &mut QueryBuilder<Sqlite>, keyword: &KeywordFilter) {
    qb.push("clipboard_items.kind = 'image' AND clipboard_items.id IN (SELECT item_id FROM image_texts WHERE status = 'done' AND ");
    match keyword {
        KeywordFilter::Fts(expr) => {
            qb.push("rowid IN (SELECT rowid FROM image_texts_fts WHERE image_texts_fts MATCH ")
                .push_bind(expr.clone())
                .push(")");
        }
        KeywordFilter::Like(kw) => {
            qb.push("text LIKE ")
                .push_bind(format!("%{kw}%"))
                .push(" ESCAPE '\\'");
        }
        KeywordFilter::None => {
            qb.push("0");
        }
    }
    qb.push(")");
}

/// 只返回本页有识别文字的图片，命中关键词时才取正文。`CROSS JOIN` 让 SQLite
/// 从这一页的 id 查主键，避免从 status 索引遍历全部已识别的图片。
pub(crate) async fn list_image_texts(
    pool: &SqlitePool,
    ids: &[&str],
    keyword: Option<&str>,
) -> Result<HashMap<String, Option<String>>> {
    let mut qb = QueryBuilder::<Sqlite>::new("SELECT item_id, CASE WHEN ");
    match KeywordFilter::from_keyword(keyword) {
        KeywordFilter::Fts(expr) => {
            qb.push("image_texts.rowid IN (SELECT rowid FROM image_texts_fts WHERE image_texts_fts MATCH ")
                .push_bind(expr)
                .push(")");
        }
        KeywordFilter::Like(kw) => {
            qb.push("text LIKE ")
                .push_bind(format!("%{kw}%"))
                .push(" ESCAPE '\\'");
        }
        KeywordFilter::None => {
            qb.push("0");
        }
    }

    qb.push(" THEN text END FROM json_each(")
        .push_bind(serde_json::to_string(ids).context("failed to serialize image ids")?)
        .push(
            ") AS page CROSS JOIN image_texts ON item_id = page.value \
             WHERE status = 'done' AND text <> ''",
        );

    let rows = qb
        .build_query_as::<(String, Option<String>)>()
        .fetch_all(pool)
        .await
        .context("failed to read image text for list")?;
    Ok(rows.into_iter().collect())
}

#[cfg(test)]
mod tests;
