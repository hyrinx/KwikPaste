//! 偏好页「数据概览」的聚合查询：按内容类别、来源应用、分组和日期统计历史记录，
//! 以及按同一套范围批量清理。只读统计不改动记录；清理时收藏与置顶始终保留。

use std::collections::HashMap;

use anyhow::Context;
use chrono::{DateTime, Days, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use crate::db::items::{CleanupOutcome, DeletedRow, absorb_deleted};
use crate::db::models::{ClipboardApp, ClipboardKind, ClipboardSubKind};
use crate::error::Result;

/// 采集趋势覆盖的天数（含今天）。
pub const DAILY_TREND_DAYS: u32 = 30;

/// 数据概览里的内容类别：文本按识别出的子类型拆开，图片、视频、文档、文件各成一类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContentCategory {
    Text,
    Html,
    Rtf,
    Url,
    /// 网盘分享链接（百度 / 夸克 / 123 云盘 / Google Drive 等）。
    Cloud,
    Email,
    Color,
    Path,
    Image,
    Video,
    Document,
    Files,
}

impl ContentCategory {
    pub const ALL: [Self; 12] = [
        Self::Text,
        Self::Html,
        Self::Rtf,
        Self::Url,
        Self::Cloud,
        Self::Email,
        Self::Color,
        Self::Path,
        Self::Image,
        Self::Video,
        Self::Document,
        Self::Files,
    ];

    fn from_kind(kind: ClipboardKind, sub_kind: Option<ClipboardSubKind>) -> Self {
        match sub_kind {
            Some(ClipboardSubKind::Cloud) => Self::Cloud,
            Some(ClipboardSubKind::Url) => Self::Url,
            Some(ClipboardSubKind::Email) => Self::Email,
            Some(ClipboardSubKind::Color) => Self::Color,
            Some(ClipboardSubKind::Path) => Self::Path,
            // 图片记录与单文件图片都写 sub_kind='image'；多文件（files）、单目录（directory）与
            // 未细分的单文件（NULL）都归 Files，与 sql_condition 一致。
            Some(ClipboardSubKind::Image) => Self::Image,
            Some(ClipboardSubKind::Video) => Self::Video,
            Some(ClipboardSubKind::Document) => Self::Document,
            Some(
                ClipboardSubKind::Files
                | ClipboardSubKind::Directory
                | ClipboardSubKind::Audio
                | ClipboardSubKind::Archive
                | ClipboardSubKind::Code
                | ClipboardSubKind::Executable
                | ClipboardSubKind::Font
                | ClipboardSubKind::Design,
            ) => Self::Files,
            None => match kind {
                ClipboardKind::Text => Self::Text,
                ClipboardKind::Html => Self::Html,
                ClipboardKind::Rtf => Self::Rtf,
                ClipboardKind::Image => Self::Image,
                ClipboardKind::Files => Self::Files,
            },
        }
    }

    /// 匹配该类别的 SQL 条件，与 [`Self::from_kind`] 的归类一一对应。
    /// 语义类别不限 kind，这样 HTML/RTF 里的链接与纯文本链接合并统计。
    pub(crate) fn sql_condition(self) -> &'static str {
        match self {
            Self::Text => "kind = 'text' AND sub_kind IS NULL",
            Self::Html => "kind = 'html' AND sub_kind IS NULL",
            Self::Rtf => "kind = 'rtf' AND sub_kind IS NULL",
            Self::Url => "sub_kind = 'url'",
            Self::Cloud => "sub_kind = 'cloud'",
            Self::Email => "sub_kind = 'email'",
            Self::Color => "sub_kind = 'color'",
            Self::Path => "sub_kind = 'path'",
            Self::Image => "sub_kind = 'image'",
            Self::Video => "kind = 'files' AND sub_kind = 'video'",
            Self::Document => "kind = 'files' AND sub_kind = 'document'",
            Self::Files => {
                "kind = 'files' AND (sub_kind IS NULL OR sub_kind IN ('files', 'directory', 'audio', 'archive', 'code', 'executable', 'font', 'design'))"
            }
        }
    }
}

/// 批量清理的范围；收藏与置顶记录不在任何范围内。
#[derive(Debug, Clone, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ClearScope {
    Category {
        category: ContentCategory,
    },
    /// 一个来源应用的记录；路径带版本号的应用（见 [`app_family_key`]）各版本的 id 都在这里。
    SourceApp {
        app_ids: Vec<String>,
    },
    /// 没有记录到来源应用的条目。
    UnknownSource,
}

/// 全部历史记录的计数汇总。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemTotals {
    pub total: u64,
    pub favorites: u64,
    pub pinned: u64,
    pub noted: u64,
    pub sensitive: u64,
    pub grouped: u64,
    /// 去重命中与复制 / 粘贴复用累计的次数，即 `use_count` 超出首次采集的部分。
    pub reuses: u64,
}

/// 单个内容类别的条数与内容大小。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryStat {
    pub category: ContentCategory,
    pub count: u64,
    /// 文本按入库内容的 UTF-8 字节、图片按原图字节、文件按路径串字节计。
    pub bytes: u64,
    /// 不是收藏也不是置顶、可以被批量清理的条数。
    pub removable: u64,
}

/// 单个来源组的记录数；`group_id = None` 汇总未取到来源应用的记录。
/// 同一归并组的各安装版本合并成一项，名称与图标取该组固定的显示快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceAppStat {
    /// 来源组 id；未知来源为 `None`。
    pub group_id: Option<String>,
    /// 合并进来的全部版本的 id，清理时整组删除；未知来源为空。
    pub app_ids: Vec<String>,
    pub name: Option<String>,
    #[serde(skip)]
    pub icon_file: Option<String>,
    /// 命令层用 `AppIconStore` 解析出的图标绝对路径。
    pub icon_path: Option<String>,
    pub count: u64,
    pub bytes: u64,
    pub removable: u64,
}

/// 单个自定义分组的记录数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupStat {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub is_hidden: bool,
    pub count: u64,
}

/// 某个本地日期新采集的记录数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyCount {
    pub date: NaiveDate,
    pub count: u64,
}

/// 历史记录维度的数据概览。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryOverview {
    pub totals: ItemTotals,
    /// 固定按 [`ContentCategory::ALL`] 顺序，包含条数为 0 的类别。
    pub categories: Vec<CategoryStat>,
    /// 最近 [`DAILY_TREND_DAYS`] 天，按日期升序、缺失日期补 0，最后一项是今天。
    pub daily: Vec<DailyCount>,
    pub source_apps: Vec<SourceAppStat>,
    pub groups: Vec<GroupStat>,
    /// 最早一条记录的本地日期；没有记录时为 `None`。
    pub oldest_date: Option<NaiveDate>,
}

/// 汇总历史记录的全部统计维度；日期按 `tz` 所在时区的自然日划分。
/// 来源应用按 `clipboard_apps.group_id` 聚合，显示取组表固定的名称与图标快照。
pub async fn load_history_overview<Tz: TimeZone>(
    pool: &SqlitePool,
    now: DateTime<Utc>,
    tz: &Tz,
) -> Result<HistoryOverview> {
    let today = now.with_timezone(tz).date_naive();
    let (totals, oldest) = load_totals(pool).await?;
    let source_apps = load_source_apps(pool).await?;

    Ok(HistoryOverview {
        totals,
        categories: load_categories(pool).await?,
        daily: load_daily(pool, today, DAILY_TREND_DAYS, tz).await?,
        source_apps,
        groups: load_groups(pool).await?,
        oldest_date: oldest.map(|created_at| created_at.with_timezone(tz).date_naive()),
    })
}

/// 清理指定范围内的普通记录，返回删除行数与被删图片文件名。
pub async fn clear_scope(pool: &SqlitePool, scope: &ClearScope) -> Result<CleanupOutcome> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(
        "DELETE FROM clipboard_items WHERE is_favorite = 0 AND is_pinned = 0 AND ",
    );
    match scope {
        ClearScope::Category { category } => {
            qb.push(category.sql_condition());
        }
        ClearScope::SourceApp { app_ids } if app_ids.is_empty() => {
            qb.push("0");
        }
        ClearScope::SourceApp { app_ids } => {
            qb.push("source_app_id IN (");
            let mut ids = qb.separated(", ");
            for app_id in app_ids {
                ids.push_bind(app_id.clone());
            }
            qb.push(")");
        }
        ClearScope::UnknownSource => {
            qb.push("source_app_id IS NULL");
        }
    }
    qb.push(" RETURNING kind, content, size");

    let rows = qb
        .build_query_as::<DeletedRow>()
        .fetch_all(pool)
        .await
        .context("failed to clear clipboard items in scope")?;

    let mut outcome = CleanupOutcome::default();
    absorb_deleted(&mut outcome, rows);
    Ok(outcome)
}

async fn load_totals(pool: &SqlitePool) -> Result<(ItemTotals, Option<DateTime<Utc>>)> {
    let (total, favorites, pinned, noted, sensitive, grouped, reuses, oldest): (
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT COUNT(*), \
             COALESCE(SUM(is_favorite), 0), \
             COALESCE(SUM(is_pinned), 0), \
             COALESCE(SUM(CASE WHEN note IS NOT NULL AND note <> '' THEN 1 ELSE 0 END), 0), \
             COALESCE(SUM(is_sensitive), 0), \
             COALESCE(SUM(CASE WHEN group_id IS NOT NULL THEN 1 ELSE 0 END), 0), \
             COALESCE(SUM(MAX(use_count - 1, 0)), 0), \
             MIN(created_at) \
         FROM clipboard_items",
    )
    .fetch_one(pool)
    .await
    .context("failed to count clipboard items")?;

    let totals = ItemTotals {
        total: non_negative(total),
        favorites: non_negative(favorites),
        pinned: non_negative(pinned),
        noted: non_negative(noted),
        sensitive: non_negative(sensitive),
        grouped: non_negative(grouped),
        reuses: non_negative(reuses),
    };
    let oldest = oldest
        .as_deref()
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc));

    Ok((totals, oldest))
}

async fn load_categories(pool: &SqlitePool) -> Result<Vec<CategoryStat>> {
    // 文本与图片入库时都写了 size；只有文件记录没有，才退回路径串的字节数。
    let rows: Vec<(ClipboardKind, Option<ClipboardSubKind>, i64, i64, i64)> = sqlx::query_as(
        "SELECT kind, sub_kind, COUNT(*), \
             COALESCE(SUM(COALESCE(size, length(CAST(content AS BLOB)))), 0), \
             COALESCE(SUM(CASE WHEN is_favorite = 0 AND is_pinned = 0 THEN 1 ELSE 0 END), 0) \
         FROM clipboard_items \
         GROUP BY kind, sub_kind",
    )
    .fetch_all(pool)
    .await
    .context("failed to group clipboard items by category")?;

    let mut by_category: HashMap<ContentCategory, CategoryStat> = HashMap::new();
    for (kind, sub_kind, count, bytes, removable) in rows {
        let category = ContentCategory::from_kind(kind, sub_kind);
        let stat = by_category
            .entry(category)
            .or_insert_with(|| empty_category(category));
        stat.count += non_negative(count);
        stat.bytes += non_negative(bytes);
        stat.removable += non_negative(removable);
    }

    Ok(ContentCategory::ALL
        .iter()
        .map(|category| {
            by_category
                .remove(category)
                .unwrap_or_else(|| empty_category(*category))
        })
        .collect())
}

fn empty_category(category: ContentCategory) -> CategoryStat {
    CategoryStat {
        category,
        count: 0,
        bytes: 0,
        removable: 0,
    }
}

#[derive(Default)]
struct SourceAccum {
    count: u64,
    bytes: u64,
    removable: u64,
    source_ids: Vec<String>,
}

/// 来源应用统计按归并组聚合，组名与图标取组表固定的显示快照。
async fn load_source_apps(pool: &SqlitePool) -> Result<Vec<SourceAppStat>> {
    let rows: Vec<(Option<String>, i64, i64, i64)> = sqlx::query_as(
        "SELECT source_app_id, COUNT(*), \
             COALESCE(SUM(COALESCE(size, 0)), 0), \
             COALESCE(SUM(CASE WHEN is_favorite = 0 AND is_pinned = 0 THEN 1 ELSE 0 END), 0) \
         FROM clipboard_items \
         GROUP BY source_app_id",
    )
    .fetch_all(pool)
    .await
    .context("failed to group clipboard items by source app")?;

    let apps = crate::db::apps::list_all_apps(pool).await?;
    let groups = crate::db::apps::list_all_app_groups(pool).await?;
    let groups_by_id: HashMap<String, crate::db::models::ClipboardAppGroup> = groups
        .into_iter()
        .map(|group| (group.id.clone(), group))
        .collect();
    let mut group_by_app: HashMap<String, String> = HashMap::with_capacity(apps.len());
    let mut members_by_group: HashMap<String, Vec<ClipboardApp>> = HashMap::new();
    for app in &apps {
        let key = if app.group_id.is_empty() {
            app.id.clone()
        } else {
            app.group_id.clone()
        };
        group_by_app.insert(app.id.clone(), key.clone());
        members_by_group.entry(key).or_default().push(app.clone());
    }

    let mut grouped: HashMap<String, SourceAccum> = HashMap::new();
    let mut unknown: Option<(u64, u64, u64)> = None;
    for (app_id, count, bytes, removable) in rows {
        let count = non_negative(count);
        let bytes = non_negative(bytes);
        let removable = non_negative(removable);
        let Some(app_id) = app_id else {
            unknown = Some((count, bytes, removable));
            continue;
        };
        let key = group_by_app
            .get(&app_id)
            .cloned()
            .unwrap_or_else(|| app_id.clone());
        let accum = grouped.entry(key).or_default();
        accum.count += count;
        accum.bytes += bytes;
        accum.removable += removable;
        accum.source_ids.push(app_id);
    }

    let mut stats = Vec::with_capacity(grouped.len() + usize::from(unknown.is_some()));
    for (key, accum) in grouped {
        let members = members_by_group.get(&key);
        let mut app_ids: Vec<String> = members
            .map(|members| members.iter().map(|app| app.id.clone()).collect())
            .unwrap_or_default();
        for id in accum.source_ids {
            if !app_ids.iter().any(|existing| existing == &id) {
                app_ids.push(id);
            }
        }
        let (name, icon_file) = match groups_by_id.get(&key) {
            Some(group) => (Some(group.name.clone()), group.icon_file.clone()),
            None => members
                .and_then(|members| members.first())
                .map(|app| {
                    let name = if app.name.is_empty() {
                        app.id.clone()
                    } else {
                        app.name.clone()
                    };
                    (Some(name), app.icon_file.clone())
                })
                .unwrap_or((None, None)),
        };
        stats.push(SourceAppStat {
            group_id: Some(key),
            app_ids,
            name,
            icon_file,
            icon_path: None,
            count: accum.count,
            bytes: accum.bytes,
            removable: accum.removable,
        });
    }
    if let Some((count, bytes, removable)) = unknown {
        stats.push(SourceAppStat {
            group_id: None,
            app_ids: Vec::new(),
            name: None,
            icon_file: None,
            icon_path: None,
            count,
            bytes,
            removable,
        });
    }
    stats.sort_by_cached_key(|stat| {
        (
            std::cmp::Reverse(stat.count),
            stat.name.as_deref().unwrap_or_default().to_lowercase(),
        )
    });

    Ok(stats)
}

async fn load_groups(pool: &SqlitePool) -> Result<Vec<GroupStat>> {
    let rows: Vec<(String, String, String, bool, i64)> = sqlx::query_as(
        "SELECT clipboard_groups.id, clipboard_groups.name, clipboard_groups.icon, \
             clipboard_groups.is_hidden, COUNT(clipboard_items.id) \
         FROM clipboard_groups \
         LEFT JOIN clipboard_items ON clipboard_items.group_id = clipboard_groups.id \
         GROUP BY clipboard_groups.id \
         ORDER BY clipboard_groups.sort_order ASC, clipboard_groups.created_at ASC",
    )
    .fetch_all(pool)
    .await
    .context("failed to count clipboard items by group")?;

    Ok(rows
        .into_iter()
        .map(|(id, name, icon, is_hidden, count)| GroupStat {
            id,
            name,
            icon,
            is_hidden,
            count: non_negative(count),
        })
        .collect())
}

async fn load_daily<Tz: TimeZone>(
    pool: &SqlitePool,
    today: NaiveDate,
    days: u32,
    tz: &Tz,
) -> Result<Vec<DailyCount>> {
    let first_day = today - Days::new(u64::from(days.saturating_sub(1)));
    // 任意时区的本地零点都晚于前一天的 UTC 零点，多取的几小时在分桶时丢掉，省去处理夏令时的本地零点。
    let since = Utc.from_utc_datetime(&(first_day - Days::new(1)).and_time(NaiveTime::MIN));
    let created: Vec<DateTime<Utc>> =
        sqlx::query_scalar("SELECT created_at FROM clipboard_items WHERE created_at >= ?")
            .bind(since)
            .fetch_all(pool)
            .await
            .context("failed to list recent clipboard item timestamps")?;

    Ok(bucket_daily(&created, first_day, days, tz))
}

/// 按 `tz` 的自然日把采集时间分桶，返回从 `first_day` 起连续 `days` 天的计数。
fn bucket_daily<Tz: TimeZone>(
    created: &[DateTime<Utc>],
    first_day: NaiveDate,
    days: u32,
    tz: &Tz,
) -> Vec<DailyCount> {
    let mut counts = vec![0_u64; days as usize];
    for created_at in created {
        let day = created_at.with_timezone(tz).date_naive();
        let Ok(offset) = usize::try_from((day - first_day).num_days()) else {
            continue;
        };
        if let Some(count) = counts.get_mut(offset) {
            *count += 1;
        }
    }

    counts
        .into_iter()
        .zip(first_day.iter_days())
        .map(|(count, date)| DailyCount { date, count })
        .collect()
}

fn non_negative(value: i64) -> u64 {
    value.max(0) as u64
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;

    use super::*;
    use crate::db::models::Platform;
    use crate::db::test_support::memory_pool;

    struct Row<'a> {
        id: &'a str,
        kind: &'a str,
        sub_kind: Option<&'a str>,
        size: Option<i64>,
        source_app_id: Option<&'a str>,
        is_favorite: bool,
        use_count: i64,
        created_at: &'a str,
    }

    impl<'a> Row<'a> {
        fn text(id: &'a str) -> Self {
            Self {
                id,
                kind: "text",
                sub_kind: None,
                size: Some(10),
                source_app_id: None,
                is_favorite: false,
                use_count: 1,
                created_at: "2026-09-20T08:00:00+00:00",
            }
        }
    }

    /// 与 `db::items::insert_item` 一样，图片记录缺省补上子类型；文件记录的空值表示未细分的单文件。
    fn normalized_sub_kind<'a>(kind: &'a str, sub_kind: Option<&'a str>) -> Option<&'a str> {
        match (kind, sub_kind) {
            ("image", None) => Some("image"),
            (_, sub_kind) => sub_kind,
        }
    }

    async fn insert(pool: &SqlitePool, row: Row<'_>) {
        sqlx::query(
            "INSERT INTO clipboard_items \
                 (id, kind, sub_kind, source_app_id, content, content_hash, size, use_count, \
                  is_favorite, platform, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'windows', ?, ?)",
        )
        .bind(row.id)
        .bind(row.kind)
        .bind(normalized_sub_kind(row.kind, row.sub_kind))
        .bind(row.source_app_id)
        .bind(format!("{}.png", row.id))
        .bind(row.id)
        .bind(row.size)
        .bind(row.use_count)
        .bind(row.is_favorite)
        .bind(row.created_at)
        .bind(row.created_at)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn insert_app(pool: &SqlitePool, id: &str, name: &str) {
        let ts = DateTime::UNIX_EPOCH;
        crate::db::apps::upsert_app(
            pool,
            &ClipboardApp {
                group_id: String::new(),
                id: id.to_owned(),
                name: name.to_owned(),
                icon_file: None,
                platform: Platform::Windows,
                created_at: ts,
                updated_at: ts,
            },
        )
        .await
        .unwrap();
    }

    fn category(overview: &HistoryOverview, category: ContentCategory) -> &CategoryStat {
        overview
            .categories
            .iter()
            .find(|stat| stat.category == category)
            .unwrap()
    }

    fn date(value: &str) -> NaiveDate {
        NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap()
    }

    #[tokio::test]
    async fn overview_splits_categories_and_counts_reuses() {
        let pool = memory_pool().await;
        insert(&pool, Row::text("plain")).await;
        insert(
            &pool,
            Row {
                sub_kind: Some("url"),
                use_count: 4,
                ..Row::text("link")
            },
        )
        .await;
        insert(
            &pool,
            Row {
                kind: "image",
                size: Some(2048),
                is_favorite: true,
                created_at: "2026-09-01T00:00:00+00:00",
                ..Row::text("img")
            },
        )
        .await;
        insert(
            &pool,
            Row {
                kind: "files",
                size: None,
                ..Row::text("f")
            },
        )
        .await;

        let now = DateTime::parse_from_rfc3339("2026-09-25T10:00:00+00:00")
            .unwrap()
            .with_timezone(&Utc);
        let overview = load_history_overview(&pool, now, &Utc).await.unwrap();

        assert_eq!(overview.totals.total, 4);
        assert_eq!(overview.totals.favorites, 1);
        assert_eq!(overview.totals.reuses, 3);
        assert_eq!(overview.oldest_date, Some(date("2026-09-01")));
        assert_eq!(overview.categories.len(), ContentCategory::ALL.len());
        assert_eq!(category(&overview, ContentCategory::Text).count, 1);
        assert_eq!(category(&overview, ContentCategory::Url).count, 1);
        assert_eq!(category(&overview, ContentCategory::Html).count, 0);

        let image = category(&overview, ContentCategory::Image);
        assert_eq!((image.count, image.bytes, image.removable), (1, 2048, 0));
        // 文件记录没有 size，按路径串 "f.png" 的字节数计。
        assert_eq!(category(&overview, ContentCategory::Files).bytes, 5);
    }

    #[tokio::test]
    async fn overview_splits_document_files_from_other_files() {
        let pool = memory_pool().await;
        insert(
            &pool,
            Row {
                kind: "files",
                sub_kind: Some("document"),
                ..Row::text("report")
            },
        )
        .await;
        insert(
            &pool,
            Row {
                kind: "files",
                ..Row::text("archive")
            },
        )
        .await;

        let overview = load_history_overview(&pool, Utc::now(), &Utc)
            .await
            .unwrap();

        assert_eq!(category(&overview, ContentCategory::Document).count, 1);
        assert_eq!(category(&overview, ContentCategory::Files).count, 1);
    }

    #[tokio::test]
    async fn overview_ranks_all_source_apps() {
        let pool = memory_pool().await;
        for index in 0..8 {
            let app_id = format!("app-{index}");
            insert_app(&pool, &app_id, &format!("App {index}")).await;
            for copy in 0..=index {
                let id = format!("{app_id}-{copy}");
                insert(
                    &pool,
                    Row {
                        source_app_id: Some(&app_id),
                        ..Row::text(&id)
                    },
                )
                .await;
            }
        }
        insert(&pool, Row::text("unknown")).await;

        let now = Utc::now();
        let overview = load_history_overview(&pool, now, &Utc).await.unwrap();

        assert_eq!(overview.source_apps.len(), 9);
        assert!(overview.source_apps[0].group_id.is_some());
        assert_eq!(overview.source_apps[0].app_ids, vec!["app-7"]);
        assert_eq!(overview.source_apps[0].name.as_deref(), Some("App 7"));
        assert_eq!(overview.source_apps[0].count, 8);
        assert_eq!(overview.source_apps[1].count, 7);
        let unknown = overview
            .source_apps
            .iter()
            .find(|stat| stat.group_id.is_none())
            .unwrap();
        assert_eq!(unknown.count, 1);
    }

    #[tokio::test]
    async fn clear_scope_keeps_favorites_and_pinned() {
        let pool = memory_pool().await;
        insert(&pool, Row::text("plain")).await;
        insert(
            &pool,
            Row {
                is_favorite: true,
                ..Row::text("kept")
            },
        )
        .await;
        insert(
            &pool,
            Row {
                kind: "image",
                ..Row::text("img")
            },
        )
        .await;

        let outcome = clear_scope(
            &pool,
            &ClearScope::Category {
                category: ContentCategory::Text,
            },
        )
        .await
        .unwrap();
        assert_eq!(outcome.removed, 1);
        assert!(outcome.image_files.is_empty());

        let outcome = clear_scope(&pool, &ClearScope::SourceApp { app_ids: vec![] })
            .await
            .unwrap();
        assert_eq!(outcome.removed, 0);

        let outcome = clear_scope(&pool, &ClearScope::UnknownSource)
            .await
            .unwrap();
        assert_eq!(outcome.removed, 1);
        assert_eq!(outcome.image_files, vec!["img.png".to_owned()]);

        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 1);
    }

    #[test]
    fn clear_scope_deserializes_from_frontend_shape() {
        let scope: ClearScope =
            serde_json::from_str(r#"{"type":"category","category":"image"}"#).unwrap();
        assert!(matches!(
            scope,
            ClearScope::Category {
                category: ContentCategory::Image
            }
        ));

        let scope: ClearScope =
            serde_json::from_str(r#"{"type":"sourceApp","appIds":["C:\\a.exe"]}"#).unwrap();
        assert!(
            matches!(scope, ClearScope::SourceApp { ref app_ids } if app_ids == &["C:\\a.exe"])
        );

        let scope: ClearScope = serde_json::from_str(r#"{"type":"unknownSource"}"#).unwrap();
        assert!(matches!(scope, ClearScope::UnknownSource));
    }

    #[tokio::test]
    async fn overview_merges_versions_of_one_app() {
        let pool = memory_pool().await;
        let old = "C:\\Program Files\\WindowsApps\\OpenAI.Codex_26.930.2377.0_x64__2p2nqsd0c76g0\\app\\ChatGPT.exe";
        let new = "C:\\Program Files\\WindowsApps\\OpenAI.Codex_26.930.3930.0_x64__2p2nqsd0c76g0\\app\\ChatGPT.exe";
        insert_app(&pool, old, "ChatGPT old").await;
        insert_app(&pool, new, "ChatGPT").await;
        insert_app(&pool, "C:\\Windows\\explorer.exe", "explorer").await;
        for (id, app, created_at) in [
            ("a", old, "2026-09-01T00:00:00+00:00"),
            ("b", old, "2026-09-02T00:00:00+00:00"),
            ("c", new, "2026-09-20T00:00:00+00:00"),
            (
                "d",
                "C:\\Windows\\explorer.exe",
                "2026-09-21T00:00:00+00:00",
            ),
            (
                "e",
                "C:\\Windows\\explorer.exe",
                "2026-09-21T00:00:00+00:00",
            ),
        ] {
            insert(
                &pool,
                Row {
                    source_app_id: Some(app),
                    created_at,
                    ..Row::text(id)
                },
            )
            .await;
        }

        let overview = load_history_overview(&pool, Utc::now(), &Utc)
            .await
            .unwrap();

        assert_eq!(overview.source_apps.len(), 2);
        let chatgpt = &overview.source_apps[0];
        assert_eq!(chatgpt.count, 3);
        // 组显示在首次成组时固定，后续加入名称更短的版本不改已固定的名称。
        assert!(chatgpt.group_id.is_some());
        assert_eq!(chatgpt.name.as_deref(), Some("ChatGPT old"));
        let mut ids = chatgpt.app_ids.clone();
        ids.sort();
        assert_eq!(ids, vec![old.to_owned(), new.to_owned()]);

        let outcome = clear_scope(
            &pool,
            &ClearScope::SourceApp {
                app_ids: chatgpt.app_ids.clone(),
            },
        )
        .await
        .unwrap();
        assert_eq!(outcome.removed, 3);
    }

    #[test]
    fn bucket_daily_uses_local_calendar_days() {
        let tz = FixedOffset::east_opt(8 * 3600).unwrap();
        let at = |value: &str| {
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Utc)
        };
        let created = [
            // UTC 9/22 16:30 在东八区已是 9/23。
            at("2026-09-22T16:30:00+00:00"),
            at("2026-09-23T01:00:00+00:00"),
            at("2026-09-25T15:59:00+00:00"),
            // 早于统计窗口，丢弃。
            at("2026-09-21T15:00:00+00:00"),
        ];

        let daily = bucket_daily(&created, date("2026-09-23"), 3, &tz);

        assert_eq!(
            daily,
            vec![
                DailyCount {
                    date: date("2026-09-23"),
                    count: 2
                },
                DailyCount {
                    date: date("2026-09-24"),
                    count: 0
                },
                DailyCount {
                    date: date("2026-09-25"),
                    count: 1
                },
            ]
        );
    }
}
