use super::*;
use crate::db::groups::insert_group;
use crate::db::models::{ClipboardGroup, ClipboardKind, ClipboardSubKind, Platform};
use crate::db::test_support::memory_pool;
use chrono::DateTime;

fn sample_item(id: &str) -> ClipboardItem {
    let ts = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let content = format!("content-{id}");
    ClipboardItem {
        id: id.to_owned(),
        kind: ClipboardKind::Text,
        sub_kind: None,
        group_id: None,
        source_app_id: None,
        content_hash: content_hash(ClipboardKind::Text, &content),
        content,
        search_text: None,
        summary: None,
        file_types: None,
        size: None,
        width: None,
        height: None,
        use_count: 1,
        is_favorite: false,
        is_pinned: false,
        is_sensitive: false,
        platform: Platform::Macos,
        note: None,
        created_at: ts,
        updated_at: ts,
        has_original: false,
        origin_device_id: None,
        sync_key: None,
        source_app_name: None,
        source_app_icon_file: None,
    }
}

fn ids(items: &[ClipboardItem]) -> Vec<&str> {
    items.iter().map(|item| item.id.as_str()).collect()
}

#[tokio::test]
async fn item_id_at_follows_list_order_with_pinned_first() {
    let pool = memory_pool().await;
    let oldest = sample_item("oldest");
    let mut middle = sample_item("middle");
    middle.created_at = oldest.created_at + chrono::Duration::seconds(1);
    middle.updated_at = middle.created_at;
    let mut newest = sample_item("newest");
    newest.created_at = oldest.created_at + chrono::Duration::seconds(2);
    newest.updated_at = newest.created_at;
    let mut pinned = sample_item("pinned");
    pinned.is_pinned = true;
    for item in [&oldest, &middle, &newest, &pinned] {
        insert_item(&pool, item).await.unwrap();
    }

    let mut ordered = Vec::new();
    for offset in 0..5 {
        ordered.push(
            find_item_id_at(&pool, ClipboardItemSort::UpdatedAt, offset, None)
                .await
                .unwrap(),
        );
    }

    assert_eq!(
        ordered,
        vec![
            Some("pinned".to_owned()),
            Some("newest".to_owned()),
            Some("middle".to_owned()),
            Some("oldest".to_owned()),
            None,
        ]
    );
}

#[tokio::test]
async fn dedup_lookup_returns_latest_id_and_none_for_missing() {
    let pool = memory_pool().await;
    let older = sample_item("older");
    let mut newer = older.clone();
    newer.id = "newer".to_owned();
    newer.created_at = older.created_at + chrono::Duration::seconds(1);
    insert_item(&pool, &older).await.unwrap();
    insert_item(&pool, &newer).await.unwrap();

    assert_eq!(
        find_item_by_content_hash(&pool, &older.content_hash)
            .await
            .unwrap(),
        Some(newer.id)
    );
    assert!(
        find_item_by_content_hash(&pool, "missing")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn dedup_preserves_large_payload_and_metadata() {
    let pool = memory_pool().await;
    let mut first = sample_item("first");
    first.content = "x".repeat(1024 * 1024);
    first.content_hash = content_hash(first.kind, &first.content);
    first.search_text = Some(first.content.clone());
    first.is_sensitive = true;
    first.is_favorite = true;
    first.is_pinned = true;
    first.note = Some("keep".to_owned());
    insert_item(&pool, &first).await.unwrap();
    let mut duplicate = first.clone();
    duplicate.id = "duplicate".to_owned();
    duplicate.is_sensitive = false;
    duplicate.is_favorite = false;
    duplicate.is_pinned = false;
    duplicate.note = None;

    let result = upsert_item(&pool, &duplicate).await.unwrap();
    let saved = find_item_by_id(&pool, &first.id).await.unwrap().unwrap();

    assert!(result.deduplicated);
    assert_eq!(result.id, first.id);
    assert_eq!(saved.use_count, first.use_count + 1);
    assert!(saved.updated_at > first.updated_at);
    assert_eq!(saved.created_at, first.created_at);
    assert_eq!(saved.content, first.content);
    assert_eq!(saved.search_text, first.search_text);
    assert_eq!(saved.is_sensitive, first.is_sensitive);
    assert_eq!(saved.is_favorite, first.is_favorite);
    assert_eq!(saved.is_pinned, first.is_pinned);
    assert_eq!(saved.note, first.note);
    assert!(
        find_item_by_id(&pool, &duplicate.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn insert_and_find_by_id_roundtrip() {
    let pool = memory_pool().await;
    insert_item(&pool, &sample_item("a")).await.unwrap();

    let found = find_item_by_id(&pool, "a")
        .await
        .unwrap()
        .expect("item should exist");
    assert_eq!(found.id, "a");
    assert_eq!(found.content, "content-a");
    assert_eq!(found.kind, ClipboardKind::Text);
    assert_eq!(found.use_count, 1);

    assert!(find_item_by_id(&pool, "missing").await.unwrap().is_none());
}

#[tokio::test]
async fn upsert_inserts_when_content_is_new() {
    let pool = memory_pool().await;
    let result = upsert_item(&pool, &sample_item("a")).await.unwrap();
    assert_eq!(
        result,
        UpsertResult {
            id: "a".to_owned(),
            deduplicated: false,
        }
    );
    assert_eq!(
        find_item_by_id(&pool, "a")
            .await
            .unwrap()
            .unwrap()
            .use_count,
        1
    );
}

#[tokio::test]
async fn upsert_dedups_same_content_bumping_use_count() {
    let pool = memory_pool().await;
    let first = sample_item("first");
    upsert_item(&pool, &first).await.unwrap();

    // 不同 id，但内容相同 → content_hash 相同 → 命中去重，不插入新行。
    let mut dup = sample_item("second");
    dup.content = first.content.clone();
    dup.content_hash = first.content_hash.clone();
    let result = upsert_item(&pool, &dup).await.unwrap();

    assert_eq!(
        result,
        UpsertResult {
            id: "first".to_owned(),
            deduplicated: true,
        }
    );
    // 仍只有一行，且命中行 use_count 累加到 2。
    let all = query_items(&pool, &ClipboardItemQuery::default())
        .await
        .unwrap();
    assert_eq!(ids(&all), ["first"]);
    assert_eq!(all[0].use_count, 2);
    assert!(find_item_by_id(&pool, "second").await.unwrap().is_none());
}

#[tokio::test]
async fn upsert_keeps_distinct_content_separate() {
    let pool = memory_pool().await;
    upsert_item(&pool, &sample_item("a")).await.unwrap();
    upsert_item(&pool, &sample_item("b")).await.unwrap();

    let all = query_items(&pool, &ClipboardItemQuery::default())
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
}

#[test]
fn query_default_sorts_by_updated_at() {
    assert_eq!(
        ClipboardItemQuery::default().sort,
        ClipboardItemSort::UpdatedAt
    );
}

#[test]
fn content_hash_is_stable_and_kind_scoped() {
    // 同 kind 同内容 → 同哈希（稳定、可去重）。
    assert_eq!(
        content_hash(ClipboardKind::Text, "hello"),
        content_hash(ClipboardKind::Text, "hello")
    );
    // 内容不同 → 哈希不同。
    assert_ne!(
        content_hash(ClipboardKind::Text, "hello"),
        content_hash(ClipboardKind::Text, "world")
    );
    // 内容相同但 kind 不同 → 哈希不同（kind 前缀隔离）。
    assert_ne!(
        content_hash(ClipboardKind::Text, "same"),
        content_hash(ClipboardKind::Files, "same")
    );
}

#[tokio::test]
async fn query_filters_by_kind() {
    let pool = memory_pool().await;
    let mut text = sample_item("text");
    text.kind = ClipboardKind::Text;
    let mut image = sample_item("image");
    image.kind = ClipboardKind::Image;
    insert_item(&pool, &text).await.unwrap();
    insert_item(&pool, &image).await.unwrap();

    let q = ClipboardItemQuery {
        kind: Some(ClipboardKind::Image),
        ..Default::default()
    };
    assert_eq!(ids(&query_items(&pool, &q).await.unwrap()), ["image"]);
}

#[tokio::test]
async fn image_group_includes_single_image_files() {
    let pool = memory_pool().await;
    let mut image = sample_item("image");
    image.kind = ClipboardKind::Image;
    image.sub_kind = Some(ClipboardSubKind::Image);
    insert_item(&pool, &image).await.unwrap();
    for (id, content, sub_kind) in [
        (
            "photo",
            "C:////pics////a.PNG",
            Some(ClipboardSubKind::Image),
        ),
        ("many", "C:////pics////a.png//nC:////pics////b.png", None),
        ("doc", "C:////docs////a.txt", None),
    ] {
        let mut files = sample_item(id);
        files.kind = ClipboardKind::Files;
        files.sub_kind = sub_kind;
        files.content = content.to_owned();
        files.content_hash = content_hash(ClipboardKind::Files, content);
        insert_item(&pool, &files).await.unwrap();
    }

    let q = |group| ClipboardItemQuery {
        group: Some(group),
        ..Default::default()
    };
    let images = query_items(&pool, &q(ClipboardGroupFilter::Image))
        .await
        .unwrap();
    let mut image_ids = ids(&images);
    image_ids.sort_unstable();
    assert_eq!(image_ids, ["image", "photo"]);
    let files = query_items(&pool, &q(ClipboardGroupFilter::Files))
        .await
        .unwrap();
    let mut file_ids = ids(&files);
    file_ids.sort_unstable();
    assert_eq!(file_ids, ["doc", "many"]);
}

#[tokio::test]
async fn document_group_includes_only_document_files() {
    let pool = memory_pool().await;
    for (id, sub_kind) in [
        ("report", Some(ClipboardSubKind::Document)),
        ("clip", Some(ClipboardSubKind::Video)),
        ("other", None),
    ] {
        let mut item = sample_item(id);
        item.kind = ClipboardKind::Files;
        item.sub_kind = sub_kind;
        insert_item(&pool, &item).await.unwrap();
    }

    let documents = query_items(
        &pool,
        &ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::Document),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&documents), ["report"]);
}

#[tokio::test]
async fn cloud_group_lists_only_cloud_and_link_group_keeps_them() {
    let pool = memory_pool().await;
    for (id, sub_kind) in [
        ("cloud", Some(ClipboardSubKind::Cloud)),
        ("url", Some(ClipboardSubKind::Url)),
        ("mail", Some(ClipboardSubKind::Email)),
        ("plain", None),
    ] {
        let mut item = sample_item(id);
        item.kind = ClipboardKind::Text;
        item.sub_kind = sub_kind;
        insert_item(&pool, &item).await.unwrap();
    }

    let q = |group| ClipboardItemQuery {
        group: Some(group),
        ..Default::default()
    };
    let cloud = query_items(&pool, &q(ClipboardGroupFilter::Cloud))
        .await
        .unwrap();
    assert_eq!(ids(&cloud), ["cloud"]);

    let link = query_items(&pool, &q(ClipboardGroupFilter::Link))
        .await
        .unwrap();
    let mut link_ids = ids(&link);
    link_ids.sort_unstable();
    assert_eq!(link_ids, ["cloud", "url"]);
}

#[tokio::test]
async fn favorite_combines_with_category_tab() {
    let pool = memory_pool().await;
    let mut text_fav = sample_item("text-fav");
    text_fav.is_favorite = true;
    let mut image_fav = sample_item("image-fav");
    image_fav.kind = ClipboardKind::Image;
    image_fav.sub_kind = Some(ClipboardSubKind::Image);
    image_fav.is_favorite = true;
    let mut image_plain = sample_item("image-plain");
    image_plain.kind = ClipboardKind::Image;
    image_plain.sub_kind = Some(ClipboardSubKind::Image);
    for item in [&text_fav, &image_fav, &image_plain] {
        insert_item(&pool, item).await.unwrap();
    }

    let favorite_images = query_items(
        &pool,
        &ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::Image),
            favorite: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&favorite_images), ["image-fav"]);
}

#[tokio::test]
async fn query_filters_by_favorite_and_pinned() {
    let pool = memory_pool().await;
    let plain = sample_item("plain");
    let mut fav = sample_item("fav");
    fav.is_favorite = true;
    let mut pin = sample_item("pin");
    pin.is_pinned = true;
    for item in [&plain, &fav, &pin] {
        insert_item(&pool, item).await.unwrap();
    }

    let favs = query_items(
        &pool,
        &ClipboardItemQuery {
            favorite: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&favs), ["fav"]);

    let pins = query_items(
        &pool,
        &ClipboardItemQuery {
            pinned: Some(true),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&pins), ["pin"]);
}

#[tokio::test]
async fn query_filters_by_source_app_sub_kind_and_creation_time() {
    let pool = memory_pool().await;
    let old = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let new = old + chrono::Duration::days(2);
    for id in ["app-a", "app-b"] {
        crate::db::apps::upsert_app(
            &pool,
            &crate::db::models::ClipboardApp {
                group_id: String::new(),
                id: id.to_owned(),
                name: id.to_owned(),
                icon_file: None,
                platform: Platform::Windows,
                created_at: old,
                updated_at: old,
            },
        )
        .await
        .unwrap();
    }
    let mut link = sample_item("link");
    link.source_app_id = Some("app-a".to_owned());
    link.sub_kind = Some(ClipboardSubKind::Url);
    let mut mail = sample_item("mail");
    mail.source_app_id = Some("app-b".to_owned());
    mail.sub_kind = Some(ClipboardSubKind::Email);
    mail.created_at = new;
    mail.updated_at = new;
    for item in [&link, &mail, &sample_item("plain")] {
        insert_item(&pool, item).await.unwrap();
    }

    let query = |q: ClipboardItemQuery| {
        let pool = pool.clone();
        async move { ids(&query_items(&pool, &q).await.unwrap()).join(",") }
    };
    assert_eq!(
        query(ClipboardItemQuery {
            source_app_ids: vec!["app-a".to_owned()],
            ..Default::default()
        })
        .await,
        "link"
    );
    assert_eq!(
        query(ClipboardItemQuery {
            sub_kinds: vec![ClipboardSubKind::Email, ClipboardSubKind::Color],
            ..Default::default()
        })
        .await,
        "mail"
    );
    assert_eq!(
        query(ClipboardItemQuery {
            created_days: vec![(
                old + chrono::Duration::days(1),
                old + chrono::Duration::days(3),
            )],
            ..Default::default()
        })
        .await,
        "mail"
    );
    assert_eq!(
        query(ClipboardItemQuery {
            source_app_ids: vec!["app-a".to_owned()],
            created_days: vec![(old - chrono::Duration::days(1), new)],
            ..Default::default()
        })
        .await,
        "link",
        "end is exclusive"
    );
    assert_eq!(
        query(ClipboardItemQuery {
            created_days: vec![(old - chrono::Duration::days(1), old)],
            ..Default::default()
        })
        .await,
        "",
        "records created exactly at the end are excluded"
    );
    assert_eq!(
        query(ClipboardItemQuery {
            created_days: vec![
                (
                    old - chrono::Duration::days(1),
                    old + chrono::Duration::seconds(1)
                ),
                (
                    new - chrono::Duration::seconds(1),
                    new + chrono::Duration::seconds(1)
                ),
            ],
            ..Default::default()
        })
        .await
        .split(',')
        .map(str::to_owned)
        .collect::<std::collections::BTreeSet<_>>(),
        ["link", "mail", "plain"]
            .into_iter()
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>(),
        "multiple ranges match any selected day"
    );
    assert_eq!(
        query(ClipboardItemQuery {
            source_app_ids: vec!["app-a".to_owned()],
            sub_kinds: vec![ClipboardSubKind::Email],
            ..Default::default()
        })
        .await,
        "",
        "conditions combine with AND"
    );
    assert_eq!(
        query(ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::Link),
            ..Default::default()
        })
        .await,
        "link"
    );
    assert_eq!(
        query(ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::Link),
            sub_kinds: vec![ClipboardSubKind::Email],
            ..Default::default()
        })
        .await,
        "",
        "the link group combines with search filters with AND"
    );

    let apps = crate::db::apps::list_history_apps(&pool).await.unwrap();
    let apps: Vec<&str> = apps.iter().map(|app| app.id.as_str()).collect();
    assert_eq!(apps, ["app-b", "app-a"], "most recently copied first");
}

#[tokio::test]
async fn query_filters_by_group() {
    let pool = memory_pool().await;
    let group = ClipboardGroup {
        id: "g1".to_owned(),
        name: "G1".to_owned(),
        icon: "i-lets-icons:folder".to_owned(),
        is_hidden: false,
        sort_order: 0,
        created_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        updated_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
    };
    insert_group(&pool, &group).await.unwrap();

    let mut grouped = sample_item("grouped");
    grouped.group_id = Some("g1".to_owned());
    insert_item(&pool, &grouped).await.unwrap();
    insert_item(&pool, &sample_item("ungrouped")).await.unwrap();

    let q = ClipboardItemQuery {
        group_id: Some("g1".to_owned()),
        ..Default::default()
    };
    assert_eq!(ids(&query_items(&pool, &q).await.unwrap()), ["grouped"]);
}

#[tokio::test]
async fn update_item_group_does_not_refresh_updated_at() {
    let pool = memory_pool().await;
    let group = ClipboardGroup {
        id: "g1".to_owned(),
        name: "G1".to_owned(),
        icon: "i-lets-icons:folder".to_owned(),
        is_hidden: false,
        sort_order: 0,
        created_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        updated_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
    };
    insert_group(&pool, &group).await.unwrap();

    let item = sample_item("item");
    let original_updated_at = item.updated_at;
    insert_item(&pool, &item).await.unwrap();

    update_item_group(&pool, "item", Some("g1")).await.unwrap();

    let moved = find_item_by_id(&pool, "item").await.unwrap().unwrap();
    assert_eq!(moved.group_id, Some("g1".to_owned()));
    assert_eq!(moved.updated_at, original_updated_at);
}

#[tokio::test]
async fn query_orders_pinned_first_then_by_sort() {
    let pool = memory_pool().await;
    let mut a = sample_item("a");
    a.created_at = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    a.updated_at = DateTime::from_timestamp(1_700_000_010, 0).unwrap();
    a.use_count = 9;
    let mut b = sample_item("b");
    b.created_at = DateTime::from_timestamp(1_700_000_010, 0).unwrap();
    b.updated_at = DateTime::from_timestamp(1_700_000_020, 0).unwrap();
    b.is_pinned = true;
    b.use_count = 1;
    let mut c = sample_item("c");
    c.created_at = DateTime::from_timestamp(1_700_000_020, 0).unwrap();
    c.updated_at = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    c.use_count = 5;
    for item in [&a, &b, &c] {
        insert_item(&pool, item).await.unwrap();
    }

    // 置顶项 b 恒前置；其余按时间倒序 c(20) > a(0)。
    let by_time = query_items(
        &pool,
        &ClipboardItemQuery {
            sort: ClipboardItemSort::CreatedAt,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&by_time), ["b", "c", "a"]);

    // 置顶项 b 恒前置；其余按更新时间倒序 a(10) > c(0)。
    let by_updated = query_items(
        &pool,
        &ClipboardItemQuery {
            sort: ClipboardItemSort::UpdatedAt,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&by_updated), ["b", "a", "c"]);

    // 置顶项 b 恒前置；其余按使用次数倒序 a(9) > c(5)。
    let by_use = query_items(
        &pool,
        &ClipboardItemQuery {
            sort: ClipboardItemSort::UseCount,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&by_use), ["b", "a", "c"]);
}

#[tokio::test]
async fn manual_orders_assign_top_clear_and_reorder() {
    let pool = memory_pool().await;
    for id in ["a", "b", "c"] {
        insert_item(&pool, &sample_item(id)).await.unwrap();
    }
    assert!(toggle_item_pinned(&pool, "a").await.unwrap());
    assert!(toggle_item_pinned(&pool, "b").await.unwrap());
    let pin_orders: Vec<(String, i64)> = sqlx::query_as(
        "SELECT id, pin_order FROM clipboard_items WHERE is_pinned = 1 ORDER BY pin_order DESC",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        pin_orders
            .iter()
            .map(|row| row.0.as_str())
            .collect::<Vec<_>>(),
        ["b", "a"]
    );

    reorder_item(
        &pool,
        ReorderSection::Pinned,
        "a",
        ReorderAnchor::Before("b".to_owned()),
    )
    .await
    .unwrap();
    let q = ClipboardItemQuery {
        group: Some(ClipboardGroupFilter::All),
        ..Default::default()
    };
    assert_eq!(ids(&query_items(&pool, &q).await.unwrap()), ["a", "b", "c"]);
    toggle_item_pinned(&pool, "a").await.unwrap();
    assert!(
        sqlx::query_scalar::<_, Option<i64>>(
            "SELECT pin_order FROM clipboard_items WHERE id = 'a'"
        )
        .fetch_one(&pool)
        .await
        .unwrap()
        .is_none()
    );
    toggle_item_pinned(&pool, "b").await.unwrap();

    assert!(toggle_item_favorite(&pool, "a").await.unwrap());
    assert!(toggle_item_favorite(&pool, "b").await.unwrap());
    reorder_item(
        &pool,
        ReorderSection::Favorite,
        "a",
        ReorderAnchor::After("b".to_owned()),
    )
    .await
    .unwrap();
    let favorite = query_items(
        &pool,
        &ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::Favorite),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&favorite), ["b", "a"]);
}

#[tokio::test]
async fn query_paginates_with_limit_and_offset() {
    let pool = memory_pool().await;
    for n in 0..5i64 {
        let mut item = sample_item(&format!("id{n}"));
        item.created_at = DateTime::from_timestamp(1_700_000_000 + n, 0).unwrap();
        insert_item(&pool, &item).await.unwrap();
    }

    let page = |limit, offset| ClipboardItemQuery {
        limit,
        offset,
        ..Default::default()
    };
    // created_at 倒序：id4, id3, id2, id1, id0
    assert_eq!(
        ids(&query_items(&pool, &page(2, 0)).await.unwrap()),
        ["id4", "id3"]
    );
    assert_eq!(
        ids(&query_items(&pool, &page(2, 2)).await.unwrap()),
        ["id2", "id1"]
    );
    assert_eq!(
        ids(&query_items(&pool, &page(2, 4)).await.unwrap()),
        ["id0"]
    );
}

#[tokio::test]
async fn search_fts_matches_prefix_across_columns() {
    let pool = memory_pool().await;
    let mut a = sample_item("a");
    a.content = "hello rustacean".to_owned();
    a.search_text = Some("hello rustacean".to_owned());
    let mut b = sample_item("b");
    b.content = "goodbye world".to_owned();
    b.search_text = Some("searchable token".to_owned());
    let mut c = sample_item("c");
    c.content = "plain".to_owned();
    c.note = Some("annotated".to_owned());
    for item in [&a, &b, &c] {
        insert_item(&pool, item).await.unwrap();
    }

    let search = |kw: &str| ClipboardItemQuery {
        keyword: Some(kw.to_owned()),
        ..Default::default()
    };
    assert_eq!(
        ids(&query_items(&pool, &search("rust")).await.unwrap()),
        ["a"]
    );
    assert_eq!(
        ids(&query_items(&pool, &search("token")).await.unwrap()),
        ["b"]
    );
    assert_eq!(
        ids(&query_items(&pool, &search("annot")).await.unwrap()),
        ["c"]
    );
    assert!(query_items(&pool, &search("zzz")).await.unwrap().is_empty());
}

#[tokio::test]
async fn search_fts_still_applies_filters() {
    let pool = memory_pool().await;
    let mut x = sample_item("x");
    x.content = "shared text".to_owned();
    x.search_text = Some("shared text".to_owned());
    x.is_favorite = true;
    let mut y = sample_item("y");
    y.content = "shared note".to_owned();
    y.search_text = Some("shared note".to_owned());
    insert_item(&pool, &x).await.unwrap();
    insert_item(&pool, &y).await.unwrap();

    let q = ClipboardItemQuery {
        keyword: Some("shared".to_owned()),
        favorite: Some(true),
        ..Default::default()
    };
    assert_eq!(ids(&query_items(&pool, &q).await.unwrap()), ["x"]);
}

#[tokio::test]
async fn toggle_favorite_and_pinned_flip_flags() {
    let pool = memory_pool().await;
    insert_item(&pool, &sample_item("a")).await.unwrap();

    toggle_item_favorite(&pool, "a").await.unwrap();
    assert!(
        find_item_by_id(&pool, "a")
            .await
            .unwrap()
            .unwrap()
            .is_favorite
    );
    toggle_item_favorite(&pool, "a").await.unwrap();
    assert!(
        !find_item_by_id(&pool, "a")
            .await
            .unwrap()
            .unwrap()
            .is_favorite
    );

    toggle_item_pinned(&pool, "a").await.unwrap();
    assert!(
        find_item_by_id(&pool, "a")
            .await
            .unwrap()
            .unwrap()
            .is_pinned
    );
    toggle_item_pinned(&pool, "a").await.unwrap();
    assert!(
        !find_item_by_id(&pool, "a")
            .await
            .unwrap()
            .unwrap()
            .is_pinned
    );
}

#[tokio::test]
async fn update_note_sets_and_clears() {
    let pool = memory_pool().await;
    insert_item(&pool, &sample_item("a")).await.unwrap();

    update_item_note(&pool, "a", Some("my note")).await.unwrap();
    assert_eq!(
        find_item_by_id(&pool, "a")
            .await
            .unwrap()
            .unwrap()
            .note
            .as_deref(),
        Some("my note")
    );

    update_item_note(&pool, "a", None).await.unwrap();
    assert_eq!(
        find_item_by_id(&pool, "a").await.unwrap().unwrap().note,
        None
    );
}

#[tokio::test]
async fn increment_use_count_bumps_count_and_updated_at() {
    let pool = memory_pool().await;
    let item = sample_item("a");
    let original_updated_at = item.updated_at;
    insert_item(&pool, &item).await.unwrap();

    increment_item_use_count(&pool, "a").await.unwrap();

    let after = find_item_by_id(&pool, "a").await.unwrap().unwrap();
    assert_eq!(after.use_count, 2);
    assert!(after.updated_at > original_updated_at);
}

async fn last_used_at(pool: &SqlitePool, id: &str) -> chrono::DateTime<Utc> {
    sqlx::query_scalar("SELECT last_used_at FROM clipboard_items WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn last_used_time_starts_at_capture_and_follows_reuse() {
    let pool = memory_pool().await;
    let item = sample_item("a");
    insert_item(&pool, &item).await.unwrap();
    assert_eq!(last_used_at(&pool, "a").await, item.updated_at);

    increment_item_use_count(&pool, "a").await.unwrap();
    let reused = find_item_by_id(&pool, "a").await.unwrap().unwrap();
    assert_eq!(last_used_at(&pool, "a").await, reused.updated_at);

    // 只记使用时间：列表排序用的 updated_at 与使用次数不变。
    touch_item_last_used(&pool, "a").await.unwrap();
    let touched = find_item_by_id(&pool, "a").await.unwrap().unwrap();
    assert!(last_used_at(&pool, "a").await > reused.updated_at);
    assert_eq!(touched.updated_at, reused.updated_at);
    assert_eq!(touched.use_count, reused.use_count);
}

#[tokio::test]
async fn delete_item_removes_row() {
    let pool = memory_pool().await;
    insert_item(&pool, &sample_item("a")).await.unwrap();

    // 文本行删除：无图片文件名返回。
    assert_eq!(delete_item(&pool, "a").await.unwrap(), None);
    assert!(find_item_by_id(&pool, "a").await.unwrap().is_none());

    // 记录不存在：同样返回 None，不报错。
    assert_eq!(delete_item(&pool, "missing").await.unwrap(), None);
}

#[tokio::test]
async fn delete_image_item_returns_file_name() {
    let pool = memory_pool().await;
    let mut img = sample_item("img");
    img.kind = ClipboardKind::Image;
    img.content = "deadbeef.png".to_owned();
    img.content_hash = content_hash(ClipboardKind::Image, "deadbeef.png");
    insert_item(&pool, &img).await.unwrap();

    // 图片行删除：返回落盘文件名供调用方删图。
    assert_eq!(
        delete_item(&pool, "img").await.unwrap().as_deref(),
        Some("deadbeef.png")
    );
    assert!(find_item_by_id(&pool, "img").await.unwrap().is_none());
}

#[tokio::test]
async fn cache_delete_rechecks_protection_after_candidate_scan() {
    let pool = memory_pool().await;
    for id in ["missing", "favorite", "pinned"] {
        let mut item = sample_item(id);
        item.kind = ClipboardKind::Files;
        insert_item(&pool, &item).await.unwrap();
    }
    let candidates = unprotected_file_items(&pool).await.unwrap();
    let ids: Vec<_> = candidates.into_iter().map(|(id, _)| id).collect();
    mark_item_favorite(&pool, "favorite").await.unwrap();
    toggle_item_pinned(&pool, "pinned").await.unwrap();

    let outcome = delete_items(&pool, &ids, false, false).await.unwrap();

    assert_eq!(outcome.removed, 1);
    assert!(find_item_by_id(&pool, "missing").await.unwrap().is_none());
    for id in ["favorite", "pinned"] {
        assert!(find_item_by_id(&pool, id).await.unwrap().is_some());
    }
}

#[tokio::test]
async fn delete_items_returns_count_and_ignores_empty() {
    let pool = memory_pool().await;
    for id in ["a", "b", "c"] {
        insert_item(&pool, &sample_item(id)).await.unwrap();
    }
    let mut img = sample_item("img");
    img.kind = ClipboardKind::Image;
    img.content = "deadbeef.png".to_owned();
    img.content_hash = content_hash(ClipboardKind::Image, "deadbeef.png");
    insert_item(&pool, &img).await.unwrap();

    assert_eq!(
        delete_items(&pool, &[], true, true).await.unwrap().removed,
        0
    );

    let outcome = delete_items(
        &pool,
        &[
            "a".to_owned(),
            "img".to_owned(),
            "b".to_owned(),
            "missing".to_owned(),
        ],
        true,
        true,
    )
    .await
    .unwrap();
    assert_eq!(outcome.removed, 3);
    assert_eq!(outcome.image_files, ["deadbeef.png"]);
    assert_eq!(
        ids(&query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap()),
        ["c"]
    );
}

#[tokio::test]
async fn batch_delete_checks_current_protection_and_returns_only_deleted_images() {
    let pool = memory_pool().await;
    let ids: Vec<String> = ["plain", "pinned", "favorite", "both"]
        .map(str::to_owned)
        .into();
    for id in &ids {
        let mut item = sample_item(id);
        item.kind = ClipboardKind::Image;
        item.content = format!("{id}.png");
        item.content_hash = content_hash(item.kind, &item.content);
        insert_item(&pool, &item).await.unwrap();
    }
    sqlx::query("UPDATE clipboard_items SET is_pinned = id IN ('pinned', 'both'), is_favorite = id IN ('favorite', 'both')")
            .execute(&pool).await.unwrap();
    let outcome = delete_items(&pool, &ids, false, false).await.unwrap();
    assert_eq!(outcome.removed, 1);
    assert_eq!(outcome.image_files, ["plain.png"]);
    let outcome = delete_items(&pool, &ids, true, false).await.unwrap();
    assert_eq!(outcome.image_files, ["favorite.png"]);
    let outcome = delete_items(&pool, &ids, false, true).await.unwrap();
    assert_eq!(outcome.image_files, ["pinned.png"]);
    assert!(find_item_by_id(&pool, "both").await.unwrap().is_some());
    let outcome = delete_items(&pool, &ids, true, true).await.unwrap();
    assert_eq!(outcome.image_files, ["both.png"]);
}

#[tokio::test]
async fn delete_items_spans_several_batches() {
    let pool = memory_pool().await;
    let all: Vec<String> = (0..DELETE_BATCH_SIZE + 3)
        .map(|index| format!("item-{index}"))
        .collect();
    for id in &all {
        insert_item(&pool, &sample_item(id)).await.unwrap();
    }

    let outcome = delete_items(&pool, &all[1..], true, true).await.unwrap();
    assert_eq!(outcome.removed, (all.len() - 1) as u64);
    assert_eq!(
        ids(&query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap()),
        ["item-0"]
    );
}

#[tokio::test]
async fn list_item_refs_follows_list_filters_and_order() {
    let pool = memory_pool().await;
    let mut a = sample_item("a");
    a.created_at = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    a.is_favorite = true;
    let mut b = sample_item("b");
    b.created_at = DateTime::from_timestamp(1_700_000_010, 0).unwrap();
    b.is_pinned = true;
    let mut c = sample_item("c");
    c.created_at = DateTime::from_timestamp(1_700_000_020, 0).unwrap();
    let mut img = sample_item("img");
    img.kind = ClipboardKind::Image;
    img.created_at = DateTime::from_timestamp(1_700_000_030, 0).unwrap();
    for item in [&a, &b, &c, &img] {
        insert_item(&pool, item).await.unwrap();
    }

    // 分页参数不影响结果：置顶 b 在前，其余按创建时间倒序。
    let refs = list_item_refs(
        &pool,
        &ClipboardItemQuery {
            sort: ClipboardItemSort::CreatedAt,
            limit: 1,
            offset: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let ref_ids: Vec<&str> = refs.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(ref_ids, ["b", "img", "c", "a"]);
    assert!(refs[0].is_pinned && !refs[0].is_favorite);
    assert!(refs[3].is_favorite && !refs[3].is_pinned);

    let text_refs = list_item_refs(
        &pool,
        &ClipboardItemQuery {
            kind: Some(ClipboardKind::Text),
            sort: ClipboardItemSort::CreatedAt,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let text_ids: Vec<&str> = text_refs.iter().map(|item| item.id.as_str()).collect();
    assert_eq!(text_ids, ["b", "c", "a"]);
}

#[tokio::test]
async fn selected_items_filter_deduplicate_and_keep_manual_order_across_pages() {
    let pool = memory_pool().await;
    for id in ["z", "a", "not-selected", "filtered"] {
        let mut item = sample_item(id);
        item.search_text = Some("included".into());
        item.is_favorite = id != "filtered";
        insert_item(&pool, &item).await.unwrap();
    }

    let q = ClipboardItemQuery {
        group: Some(ClipboardGroupFilter::Favorite),
        keyword: Some("included".into()),
        limit: 1,
        offset: 2,
        ..Default::default()
    };
    let selected = ["a", "filtered", "z", "a", "missing"].map(String::from);
    let rows = selected_items(&pool, &q, &selected).await.unwrap();
    assert_eq!(ids(&rows), ["a", "z"]);
    assert_eq!(rows[0].content, "content-a");

    // 切回全部，时间戳相同的记录须与列表顺序一致。
    let all = ClipboardItemQuery::default();
    let rows = selected_items(&pool, &all, &selected[..3]).await.unwrap();
    assert_eq!(ids(&rows), ["z", "a", "filtered"]);
}

#[tokio::test]
async fn later_pages_keep_filtered_order_and_total() {
    let pool = memory_pool().await;
    let count = 2 * DEFERRED_PAGE_OFFSET + 10;
    for n in 0..count {
        let mut item = sample_item(&format!("id{n}"));
        item.is_pinned = n % 5 == 0;
        item.is_favorite = n % 3 != 0;
        item.use_count = n % 4;
        item.search_text = Some(if n % 2 == 0 { "match" } else { "other" }.to_owned());
        insert_item(&pool, &item).await.unwrap();
    }

    for q in [
        ClipboardItemQuery::default(),
        ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::Favorite),
            ..Default::default()
        },
        ClipboardItemQuery {
            keyword: Some("match".into()),
            sort: ClipboardItemSort::UseCount,
            ..Default::default()
        },
    ] {
        let all = list_item_refs(&pool, &q).await.unwrap();
        for offset in [
            DEFERRED_PAGE_OFFSET - 1,
            DEFERRED_PAGE_OFFSET,
            all.len() as i64 - 1,
            count,
        ] {
            let page = ClipboardItemQuery {
                offset,
                limit: 3,
                ..q.clone()
            };
            let (items, total) = query_items_page(&pool, &page).await.unwrap();
            let expected: Vec<_> = all
                .iter()
                .skip(offset as usize)
                .take(3)
                .map(|item| item.id.as_str())
                .collect();
            assert_eq!(ids(&items), expected);
            assert_eq!(total, all.len() as i64);
        }
    }
}

#[tokio::test]
async fn clear_items_optionally_keeps_favorites_and_pinned() {
    let pool = memory_pool().await;
    let mut fav = sample_item("fav");
    fav.is_favorite = true;
    fav.created_at = DateTime::from_timestamp(1_700_000_001, 0).unwrap();
    insert_item(&pool, &fav).await.unwrap();
    let mut pin = sample_item("pin");
    pin.is_pinned = true;
    pin.created_at = DateTime::from_timestamp(1_700_000_002, 0).unwrap();
    insert_item(&pool, &pin).await.unwrap();
    let mut both = sample_item("both");
    both.is_favorite = true;
    both.is_pinned = true;
    both.created_at = DateTime::from_timestamp(1_700_000_003, 0).unwrap();
    insert_item(&pool, &both).await.unwrap();
    let mut plain = sample_item("plain");
    plain.created_at = DateTime::from_timestamp(1_700_000_004, 0).unwrap();
    insert_item(&pool, &plain).await.unwrap();

    assert_eq!(clear_items(&pool, false, false).await.unwrap().removed, 1);
    assert_eq!(
        ids(&query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap()),
        ["both", "pin", "fav"]
    );

    assert_eq!(clear_items(&pool, true, false).await.unwrap().removed, 1);
    assert_eq!(
        ids(&query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap()),
        ["both", "pin"]
    );

    assert_eq!(clear_items(&pool, true, true).await.unwrap().removed, 2);
    assert!(
        query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn deleted_rows_count_as_reusable_page_bytes() {
    let pool = memory_pool().await;
    for n in 0..40 {
        let mut it = sample_item(&format!("big{n}"));
        it.content = format!("{n}-{}", "x".repeat(16 * 1024));
        it.content_hash = content_hash(ClipboardKind::Text, &it.content);
        insert_item(&pool, &it).await.unwrap();
    }
    let before = reusable_page_bytes(&pool).await.unwrap();

    clear_items(&pool, true, true).await.unwrap();

    // 删掉约 640 KB 文本后，文件不缩小但空闲页至少覆盖这部分正文。
    let after = reusable_page_bytes(&pool).await.unwrap();
    assert!(
        after >= before + 40 * 16 * 1024,
        "before={before} after={after}"
    );
}

#[test]
fn keyword_filter_classifies_by_char_length() {
    assert_eq!(KeywordFilter::from_keyword(None), KeywordFilter::None);
    assert_eq!(
        KeywordFilter::from_keyword(Some("   ")),
        KeywordFilter::None
    );

    // 1–2 字符走 LIKE（含 CJK）。
    assert_eq!(
        KeywordFilter::from_keyword(Some("a")),
        KeywordFilter::Like("a".to_owned())
    );
    assert_eq!(
        KeywordFilter::from_keyword(Some("中文")),
        KeywordFilter::Like("中文".to_owned())
    );

    // ≥3 字符走 FTS。
    assert_eq!(
        KeywordFilter::from_keyword(Some("foo")),
        KeywordFilter::Fts("\"foo\"*".to_owned())
    );
    assert_eq!(
        KeywordFilter::from_keyword(Some("foo bar")),
        KeywordFilter::Fts("\"foo\"* \"bar\"*".to_owned())
    );
    assert_eq!(
        KeywordFilter::from_keyword(Some("a\"b")),
        KeywordFilter::Fts("\"a\"\"b\"*".to_owned())
    );
}

#[test]
fn keyword_filter_drops_multi_token_short_words_to_like() {
    // 整串 ≥3 字符，但每个空白分词都 <3 字符：trigram 对 <3 字符 token 永远 0 命中，
    // 且 FTS5 多 token 默认 AND，整条表达式会被任一短词拖成 0 结果 → 必须降级 LIKE。
    assert_eq!(
        KeywordFilter::from_keyword(Some("a b")),
        KeywordFilter::Like("a b".to_owned())
    );
    assert_eq!(
        KeywordFilter::from_keyword(Some("ab cd")),
        KeywordFilter::Like("ab cd".to_owned())
    );
    // 混合长度：只要有一个分词 <3 字符，整条 FTS 表达式就会被拖成 0 命中 → LIKE。
    assert_eq!(
        KeywordFilter::from_keyword(Some("foo b")),
        KeywordFilter::Like("foo b".to_owned())
    );
    // 所有分词均 ≥3 字符仍走 FTS（回归保障，语义不变）。
    assert_eq!(
        KeywordFilter::from_keyword(Some("foo bar baz")),
        KeywordFilter::Fts("\"foo\"* \"bar\"* \"baz\"*".to_owned())
    );
}

#[tokio::test]
async fn multi_token_short_keyword_falls_back_to_like() {
    let pool = memory_pool().await;
    let mut item = sample_item("short");
    item.content = "ab cd ef".to_owned();
    item.content_hash = content_hash(ClipboardKind::Text, &item.content);
    item.search_text = Some("ab cd ef".to_owned());
    insert_item(&pool, &item).await.unwrap();

    let q = ClipboardItemQuery {
        keyword: Some("ab cd".to_owned()),
        ..Default::default()
    };

    // 旧逻辑按整串字符数（5 ≥ 3）判走 FTS：`"ab"* "cd"*`，两个 token 均 <3 字符，
    // trigram 返回 0 行 → 搜不到刚插入的记录。现按分词长度降级 LIKE `%ab cd%`，命中。
    let found = query_items(&pool, &q).await.unwrap();
    assert_eq!(ids(&found), ["short"]);
}

#[test]
fn escape_like_escapes_special_chars() {
    assert_eq!(escape_like("100%"), "100\\%");
    assert_eq!(escape_like("a_b"), "a\\_b");
    assert_eq!(escape_like("c:\\path"), "c:\\\\path");
}

/// 同一连接上的累计行变更数（含触发器与 FTS5 影子表写入）；memory_pool 为单连接。
async fn total_changes(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT total_changes()")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// FTS5 integrity-check；rank = 1 时额外对照外部内容表 clipboard_items 校验索引。
async fn fts_integrity_check(pool: &SqlitePool) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO clipboard_items_fts(clipboard_items_fts, rank) \
             VALUES('integrity-check', 1)",
    )
    .execute(pool)
    .await
    .map(|_| ())
}

/// 先跑 integrity-check，再逐个关键词（均 ≥3 字符，走 FTS）断言命中的条目 id。
async fn assert_fts_state(
    pool: &SqlitePool,
    step: &str,
    expected: &std::collections::BTreeMap<&str, Vec<&str>>,
) {
    if let Err(err) = fts_integrity_check(pool).await {
        panic!("{step}: FTS integrity-check failed: {err}");
    }
    for (&keyword, want) in expected {
        let query = ClipboardItemQuery {
            keyword: Some(keyword.to_owned()),
            ..Default::default()
        };
        let found = query_items(pool, &query).await.unwrap();
        let mut got = ids(&found);
        got.sort_unstable();
        assert_eq!(&got, want, "{step}: keyword {keyword}");
    }
}

/// 升级前的旧表还没有后来新增的列，列表查询跑不了；直接用 FTS 表按同样的表达式核对。
async fn assert_legacy_fts_state(
    pool: &SqlitePool,
    step: &str,
    expected: &std::collections::BTreeMap<&str, Vec<&str>>,
) {
    if let Err(err) = fts_integrity_check(pool).await {
        panic!("{step}: FTS integrity-check failed: {err}");
    }
    for (&keyword, want) in expected {
        let expr = build_fts_expr(keyword).unwrap();
        let mut got: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM clipboard_items WHERE rowid IN \
                 (SELECT rowid FROM clipboard_items_fts WHERE clipboard_items_fts MATCH ?)",
        )
        .bind(expr)
        .fetch_all(pool)
        .await
        .unwrap();
        got.sort_unstable();
        assert_eq!(&got, want, "{step}: keyword {keyword}");
    }
}

#[tokio::test]
async fn non_text_updates_do_not_rewrite_fts_index() {
    let pool = memory_pool().await;
    let group = ClipboardGroup {
        id: "g1".to_owned(),
        name: "G1".to_owned(),
        icon: "i-lets-icons:folder".to_owned(),
        is_hidden: false,
        sort_order: 0,
        created_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        updated_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
    };
    insert_group(&pool, &group).await.unwrap();
    let mut item = sample_item("a");
    item.search_text = Some("searchable text".to_owned());
    item.note = Some("original note".to_owned());
    insert_item(&pool, &item).await.unwrap();

    // 只写非索引列：total_changes 增量应恰好是被更新的 1 行，没有 FTS 删除 / 重建写入。
    let before = total_changes(&pool).await;
    increment_item_use_count(&pool, "a").await.unwrap();
    let delta = total_changes(&pool).await - before;
    assert_eq!(delta, 1, "increment_item_use_count");

    let before = total_changes(&pool).await;
    assert!(toggle_item_favorite(&pool, "a").await.unwrap());
    let delta = total_changes(&pool).await - before;
    assert_eq!(delta, 1, "toggle_item_favorite");

    let before = total_changes(&pool).await;
    mark_item_favorite(&pool, "a").await.unwrap();
    let delta = total_changes(&pool).await - before;
    assert_eq!(delta, 1, "mark_item_favorite");

    let before = total_changes(&pool).await;
    assert!(toggle_item_pinned(&pool, "a").await.unwrap());
    let delta = total_changes(&pool).await - before;
    assert_eq!(delta, 1, "toggle_item_pinned");

    let before = total_changes(&pool).await;
    update_item_group(&pool, "a", Some("g1")).await.unwrap();
    let delta = total_changes(&pool).await - before;
    assert_eq!(delta, 1, "update_item_group");

    // 备注是索引列：仍要先删除旧 FTS 条目再写入新条目。
    let before = total_changes(&pool).await;
    update_item_note(&pool, "a", Some("memo")).await.unwrap();
    let delta = total_changes(&pool).await - before;
    assert!(delta > 1, "update_item_note changed only {delta} rows");
}

#[tokio::test]
async fn fts_index_stays_consistent_across_item_mutations() {
    let pool = memory_pool().await;
    let group = ClipboardGroup {
        id: "g1".to_owned(),
        name: "G1".to_owned(),
        icon: "i-lets-icons:folder".to_owned(),
        is_hidden: false,
        sort_order: 0,
        created_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        updated_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
    };
    insert_group(&pool, &group).await.unwrap();
    // 检索词互不为子串（trigram 按子串匹配）；created_at 各不相同，按条数清理的结果确定。
    let rows = [
        ("a", "orchid", None),
        ("b", "falcon", Some("harbor")),
        ("c", "cobalt", None),
        ("d", "glacier", None),
        ("e", "meadow", Some("lantern")),
        ("f", "lantern", None),
    ];
    for ((id, search_text, note), secs) in rows.into_iter().zip(1_700_000_001..) {
        let mut item = sample_item(id);
        item.search_text = Some(search_text.to_owned());
        item.note = note.map(str::to_owned);
        item.created_at = DateTime::from_timestamp(secs, 0).unwrap();
        item.updated_at = item.created_at;
        insert_item(&pool, &item).await.unwrap();
    }
    let mut expected = std::collections::BTreeMap::from([
        ("orchid", vec!["a"]),
        ("falcon", vec!["b"]),
        ("harbor", vec!["b"]),
        ("cobalt", vec!["c"]),
        ("glacier", vec!["d"]),
        ("meadow", vec!["e"]),
        ("lantern", vec!["e", "f"]),
        ("walrus", vec![]),
        ("zephyr", vec![]),
    ]);
    assert_fts_state(&pool, "seed", &expected).await;

    // 非索引列更新不改变检索结果。
    increment_item_use_count(&pool, "a").await.unwrap();
    assert_fts_state(&pool, "increment_item_use_count", &expected).await;
    assert!(toggle_item_favorite(&pool, "a").await.unwrap());
    assert_fts_state(&pool, "toggle_item_favorite", &expected).await;
    mark_item_favorite(&pool, "b").await.unwrap();
    assert_fts_state(&pool, "mark_item_favorite", &expected).await;
    assert!(toggle_item_pinned(&pool, "c").await.unwrap());
    assert_fts_state(&pool, "toggle_item_pinned", &expected).await;
    update_item_group(&pool, "d", Some("g1")).await.unwrap();
    assert_fts_state(&pool, "update_item_group", &expected).await;

    update_item_note(&pool, "b", Some("walrus")).await.unwrap();
    expected.insert("harbor", vec![]);
    expected.insert("walrus", vec!["b"]);
    assert_fts_state(&pool, "update_item_note set", &expected).await;

    update_item_note(&pool, "b", None).await.unwrap();
    expected.insert("walrus", vec![]);
    assert_fts_state(&pool, "update_item_note clear", &expected).await;

    // 当前没有生产路径改写 search_text；直接 SQL 覆盖触发器合约。
    sqlx::query("UPDATE clipboard_items SET search_text = ? WHERE id = ?")
        .bind("zephyr")
        .bind("c")
        .execute(&pool)
        .await
        .unwrap();
    expected.insert("cobalt", vec![]);
    expected.insert("zephyr", vec!["c"]);
    assert_fts_state(&pool, "raw search_text update", &expected).await;

    assert_eq!(delete_item(&pool, "d").await.unwrap(), None);
    expected.insert("glacier", vec![]);
    assert_fts_state(&pool, "delete_item", &expected).await;

    // a、b 已收藏，c 已置顶，e 有备注；自动清理只删普通记录 f。
    let everything = crate::db::retention::AgePlan {
        rules: Vec::new(),
        fallback_cutoff: Some(DateTime::from_timestamp(1_900_000_000, 0).unwrap()),
    };
    let cleanup =
        crate::db::retention::delete_expired(&mut pool.acquire().await.unwrap(), &everything)
            .await
            .unwrap();
    assert_eq!(cleanup.removed, 1);
    expected.insert("lantern", vec!["e"]);
    assert_fts_state(&pool, "retention cleanup", &expected).await;

    assert_eq!(clear_items(&pool, false, false).await.unwrap().removed, 1);
    expected.insert("meadow", vec![]);
    expected.insert("lantern", vec![]);
    assert_fts_state(&pool, "clear_items keep favorite/pinned", &expected).await;

    assert_eq!(clear_items(&pool, true, true).await.unwrap().removed, 3);
    expected.insert("orchid", vec![]);
    expected.insert("falcon", vec![]);
    expected.insert("zephyr", vec![]);
    assert_fts_state(&pool, "clear_items all", &expected).await;
}

#[tokio::test]
async fn fts_update_trigger_upgrade_keeps_index_consistent() {
    let migrations = tempfile::tempdir().unwrap();
    std::fs::write(
        migrations.path().join("0001_init.sql"),
        include_str!("../../../migrations/0001_init.sql"),
    )
    .unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate::Migrator::new(migrations.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();

    // 旧库：在 AFTER UPDATE 触发器下写入、改写备注并更新非索引列。
    // 旧表结构还没有 last_used_at，写入与计数只能按当时的列来。
    for (id, search_text, note) in [("a", "quartz", Some("amber")), ("b", "velvet", None)] {
        sqlx::query(
            "INSERT INTO clipboard_items \
                 (id, kind, content, content_hash, search_text, use_count, platform, note, \
                  created_at, updated_at) \
                 VALUES (?, 'text', ?, ?, ?, 1, 'macos', ?, ?, ?)",
        )
        .bind(id)
        .bind(format!("content-{id}"))
        .bind(id)
        .bind(search_text)
        .bind(note)
        .bind("2026-01-01T00:00:00+00:00")
        .bind(format!(
            "2026-01-0{}T00:00:00+00:00",
            if id == "a" { 2 } else { 3 }
        ))
        .execute(&pool)
        .await
        .unwrap();
    }
    update_item_note(&pool, "a", Some("tundra")).await.unwrap();
    update_item_note(&pool, "b", Some("amber")).await.unwrap();
    sqlx::query("UPDATE clipboard_items SET use_count = use_count + 1 WHERE id = 'a'")
        .execute(&pool)
        .await
        .unwrap();
    // 旧 schema 还没有 favorite_order；这里必须用旧库可执行的原始 SQL，
    // 而不是调用依赖 0007 列的现行 toggle_item_favorite。
    sqlx::query("UPDATE clipboard_items SET is_favorite = NOT is_favorite WHERE id = 'b'")
        .execute(&pool)
        .await
        .unwrap();
    let mut expected = std::collections::BTreeMap::from([
        ("quartz", vec!["a"]),
        ("tundra", vec!["a"]),
        ("velvet", vec!["b"]),
        ("amber", vec!["b"]),
        ("zircon", vec![]),
    ]);
    assert_legacy_fts_state(&pool, "before upgrade", &expected).await;

    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    let trigger: String = sqlx::query_scalar(
        "SELECT sql FROM sqlite_master \
             WHERE type = 'trigger' AND name = 'clipboard_items_au'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        trigger.contains("AFTER UPDATE OF search_text, note ON clipboard_items"),
        "clipboard_items_au is not limited to indexed columns: {trigger}"
    );
    // 旧触发器维护的索引本来一致，升级无需 rebuild，检索结果不变。
    assert_fts_state(&pool, "after upgrade", &expected).await;
    // 升级前的记录以 updated_at 作为最后使用时间。
    let last_used: Vec<(String, String)> =
        sqlx::query_as("SELECT id, last_used_at FROM clipboard_items ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        last_used,
        [
            ("a".to_owned(), "2026-01-02T00:00:00+00:00".to_owned()),
            ("b".to_owned(), "2026-01-03T00:00:00+00:00".to_owned()),
        ]
    );

    // 升级后继续变更：非索引列只改 1 行，备注、search_text 与删除仍保持一致。
    let before = total_changes(&pool).await;
    increment_item_use_count(&pool, "b").await.unwrap();
    let delta = total_changes(&pool).await - before;
    assert_eq!(delta, 1, "increment_item_use_count after upgrade");
    assert_fts_state(&pool, "upgraded increment_item_use_count", &expected).await;

    update_item_note(&pool, "a", None).await.unwrap();
    expected.insert("tundra", vec![]);
    assert_fts_state(&pool, "upgraded update_item_note clear", &expected).await;

    sqlx::query("UPDATE clipboard_items SET search_text = ? WHERE id = ?")
        .bind("zircon")
        .bind("b")
        .execute(&pool)
        .await
        .unwrap();
    expected.insert("velvet", vec![]);
    expected.insert("zircon", vec!["b"]);
    assert_fts_state(&pool, "upgraded raw search_text update", &expected).await;

    assert_eq!(delete_item(&pool, "a").await.unwrap(), None);
    expected.insert("quartz", vec![]);
    assert_fts_state(&pool, "upgraded delete_item", &expected).await;
}

#[tokio::test]
async fn fts_integrity_check_detects_unsynced_index() {
    let pool = memory_pool().await;
    let mut item = sample_item("a");
    item.search_text = Some("original words".to_owned());
    insert_item(&pool, &item).await.unwrap();
    fts_integrity_check(&pool).await.unwrap();

    // 负向对照：去掉更新触发器后改写 search_text，索引与内容表不再一致，检查必须报错。
    sqlx::query("DROP TRIGGER clipboard_items_au")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE clipboard_items SET search_text = ? WHERE id = ?")
        .bind("replaced words")
        .bind("a")
        .execute(&pool)
        .await
        .unwrap();

    let err = fts_integrity_check(&pool).await.unwrap_err();
    assert!(matches!(err, sqlx::Error::Database(_)), "{err}");
}

/// 返回 `EXPLAIN QUERY PLAN` 的 detail 列，逐行一个计划节点。
async fn query_plan(pool: &SqlitePool, q: &ClipboardItemQuery) -> Vec<String> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("EXPLAIN QUERY PLAN ");
    push_list_query(
        &mut qb,
        q,
        &KeywordFilter::from_keyword(q.keyword.as_deref()),
    );
    let rows: Vec<(i64, i64, i64, String)> = qb.build_query_as().fetch_all(pool).await.unwrap();
    rows.into_iter().map(|row| row.3).collect()
}

#[tokio::test]
async fn ocr_query_plan_uses_fts_and_unified_predicate_on_large_history() {
    let pool = memory_pool().await;
    sqlx::query("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<20000) INSERT INTO clipboard_items(id,kind,content,content_hash,platform,created_at,updated_at) SELECT printf('plan-%d',x),CASE WHEN x%4=0 THEN 'image' ELSE 'text' END, 'fixture.png',printf('hash-%d',x),'windows','2026-10-09T00:00:00Z','2026-10-09T00:00:00Z' FROM n")
            .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO image_texts(item_id,status,text,attempts,created_at,updated_at) SELECT id,'done','中文识别 English words',1,created_at,created_at FROM clipboard_items WHERE kind='image'")
            .execute(&pool).await.unwrap();
    let q = ClipboardItemQuery {
        ocr_enabled: true,
        keyword: Some("English".into()),
        ..Default::default()
    };
    let mut qb = QueryBuilder::<Sqlite>::new("EXPLAIN QUERY PLAN ");
    push_list_query(
        &mut qb,
        &q,
        &KeywordFilter::from_keyword(q.keyword.as_deref()),
    );
    let rows: Vec<(i64, i64, i64, String)> = qb.build_query_as().fetch_all(&pool).await.unwrap();
    let plan = rows
        .iter()
        .map(|row| row.3.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    println!("OCR 20k/5k query plan:\n{plan}");
    assert!(plan.contains("VIRTUAL TABLE INDEX"), "{plan}");
    assert!(!plan.contains("CORRELATED"), "{plan}");
    let (rows, total) = query_items_page(&pool, &q).await.unwrap();
    assert_eq!(rows.len(), 20);
    assert_eq!(total, 5000);
    assert_eq!(list_item_refs(&pool, &q).await.unwrap().len(), 5000);
}

#[tokio::test]
async fn list_queries_walk_sort_indexes() {
    let pool = memory_pool().await;
    let cases = [
        (
            "all",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::All),
                ..ClipboardItemQuery::default()
            },
            "idx_clipboard_items_pinned_updated_manual",
        ),
        (
            "created sort",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::All),
                sort: ClipboardItemSort::CreatedAt,
                ..ClipboardItemQuery::default()
            },
            "idx_clipboard_items_pinned_created_manual",
        ),
        // 无关键字时文本分类走 NOT IN，可沿 pinned_updated 索引顺序扫描、无临时排序。
        (
            "text tab",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Text),
                ..ClipboardItemQuery::default()
            },
            "idx_clipboard_items_pinned_updated_manual",
        ),
        // 带关键字时改用 IN 等值集合，让优化器能走 kind 索引（否则 rowid 扫描 + 临时排序）。
        (
            "text tab + keyword",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Text),
                keyword: Some("https".to_owned()),
                ..ClipboardItemQuery::default()
            },
            "idx_clipboard_items_kind_pinned_updated_manual",
        ),
        (
            "files tab",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Files),
                ..ClipboardItemQuery::default()
            },
            "idx_clipboard_items_kind_pinned_updated_manual",
        ),
        (
            "custom group",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::All),
                group_id: Some("g1".to_owned()),
                ..ClipboardItemQuery::default()
            },
            "idx_clipboard_items_group_pinned_updated_manual",
        ),
        (
            "favorite tab",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Favorite),
                ..ClipboardItemQuery::default()
            },
            "idx_clipboard_items_favorite_manual_updated",
        ),
    ];

    for (label, q, index) in cases {
        let plan = query_plan(&pool, &q).await;
        let uses_expected_index = plan.iter().any(|step| {
            let mut previous = "";
            step.split_whitespace().any(|token| {
                let matched = previous == "INDEX" && token == index;
                previous = token;
                matched
            })
        });
        assert!(
            uses_expected_index,
            "{label}: expected {index}, got {plan:?}"
        );
        // 带关键字 + IN 等值集合会多一次临时排序，换来避免 rowid 全扫；关键字场景允许。
        if !label.contains("keyword") {
            assert!(
                !plan.iter().any(|step| step.contains("TEMP B-TREE")),
                "{label}: list query sorts in a temp b-tree: {plan:?}"
            );
        }

        let page = ClipboardItemQuery {
            offset: 45_000,
            ..q
        };
        let plan = query_plan(&pool, &page).await.join("\n");
        assert!(
            plan.contains(index),
            "{label}: deep page plan does not use {index}: {plan}"
        );
    }
}
