//! 在旧版数据库副本上量分类查询与计数的基线耗时。
//! 运行：DB_OLD=... cargo test -p kwikpaste-core --test bench -- --nocapture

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
        "[{label}] {:?}: total={total} first-page best={:.3}ms",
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
    let pool = open(&old).await;

    time_pages(&pool, "old", ClipboardGroupFilter::All).await;
    time_pages(&pool, "old", ClipboardGroupFilter::Text).await;
    time_pages(&pool, "old", ClipboardGroupFilter::Link).await;
    time_pages(&pool, "old", ClipboardGroupFilter::Image).await;
    time_pages(&pool, "old", ClipboardGroupFilter::Files).await;

    let q = ClipboardItemQuery {
        group: Some(ClipboardGroupFilter::All),
        keyword: Some("https".to_owned()),
        limit: 30,
        ..ClipboardItemQuery::default()
    };
    let t = Instant::now();
    let (_, n) = query_items_page(&pool, &q).await.expect("fts");
    println!(
        "[old] fts 'https': total={n} in {:.3}ms",
        t.elapsed().as_micros() as f64 / 1000.0
    );
}
