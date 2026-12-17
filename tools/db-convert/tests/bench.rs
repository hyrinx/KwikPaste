//! 在真实数据库副本上对比重构前后的分类查询与计数性能。
//! 运行：DB_OLD=... DB_NEW=... cargo test -p kwikpaste-db-convert --test bench -- --nocapture

use std::time::Instant;

use kwikpaste_core::db::items::query_items_page;
use kwikpaste_core::db::models::{ClipboardGroupFilter, ClipboardItemQuery};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;

async fn open(path: &str) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .expect("open db")
}

async fn time_pages(pool: &SqlitePool, label: &str, group: ClipboardGroupFilter) {
    let q = ClipboardItemQuery {
        group: Some(group),
        limit: 30,
        offset: 0,
        ..ClipboardItemQuery::default()
    };
    let mut best = u128::MAX;
    let mut total = 0i64;
    for _ in 0..10 {
        let t = Instant::now();
        let (_, n) = query_items_page(pool, &q).await.expect("query");
        let ms = t.elapsed().as_micros();
        total = n;
        if ms < best {
            best = ms;
        }
    }
    println!(
        "[{label}] {:?}: total={total} first-page best={:.2}ms",
        group,
        best as f64 / 1000.0
    );
}

#[tokio::test]
async fn bench_category_queries() {
    let Ok(old) = std::env::var("DB_OLD") else {
        eprintln!("DB_OLD not set; skipping");
        return;
    };
    let new = std::env::var("DB_NEW").expect("DB_NEW");

    let old_pool = open(&old).await;
    let new_pool = open(&new).await;

    for (label, pool) in [("old", &old_pool), ("new", &new_pool)] {
        time_pages(pool, label, ClipboardGroupFilter::All).await;
        time_pages(pool, label, ClipboardGroupFilter::Text).await;
        time_pages(pool, label, ClipboardGroupFilter::Link).await;
    }

    // FTS 关键字
    for (label, pool) in [("old", &old_pool), ("new", &new_pool)] {
        let q = ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::All),
            keyword: Some("https".to_owned()),
            limit: 30,
            ..ClipboardItemQuery::default()
        };
        let t = Instant::now();
        let (_, n) = query_items_page(pool, &q).await.expect("fts");
        println!(
            "[{label}] fts 'https': total={n} in {:.2}ms",
            t.elapsed().as_micros() as f64 / 1000.0
        );
    }
}
