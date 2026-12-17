//! 新版数据库上的分类/组合查询、排序分页、统计、写入与展示基准。
//! 运行：DB_OLD=<库副本> cargo test -p kwikpaste-core --test bench -- --nocapture
//!
//! 与 `bench/legacy-baseline` 分支的同名测试同口径：case 名与输出格式一致；
//! 旧分支没有 `kinds` 字段等新功能，其对应 case 在旧分支用等价旧语义。

use std::sync::Arc;
use std::time::Instant;

use chrono::{Local, Utc};
use kwikpaste_core::clipboard::rules::CompiledRules;
use kwikpaste_core::clipboard::{
    build_item_with_settings, ClipboardPayload, ImageStore, TextPayload,
};
use kwikpaste_core::db::items::query_items_page;
use kwikpaste_core::db::models::{
    ClipboardGroupFilter, ClipboardItemQuery, ClipboardItemSort, ClipboardKind, ClipboardSubKind,
};
use kwikpaste_core::db::overview::load_history_overview;
use kwikpaste_core::db::remote::history_item_ids;
use kwikpaste_core::settings::{Capture, Sensitive};
use kwikpaste_core::{
    AppEnv, AppInfo, Core, CoreOptions, CorePaths, CoreRuntime, EventSink, NoopSink,
};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;

async fn open(path: &str) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .expect("open db")
}

/// 重复跑 `n` 次取最快一次（毫秒）。
async fn best_ms<F, Fut>(n: usize, mut f: F) -> f64
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let mut best = u128::MAX;
    for _ in 0..n {
        let t = Instant::now();
        f().await;
        let us = t.elapsed().as_micros();
        if us < best {
            best = us;
        }
    }
    best as f64 / 1000.0
}

async fn bench_page(pool: &SqlitePool, label: &str, name: &str, q: &ClipboardItemQuery) {
    let (page, total) = query_items_page(pool, q).await.expect("query");
    let rows = page.len();
    let ms = best_ms(10, || async {
        let _ = query_items_page(pool, q).await.expect("query");
    })
    .await;
    println!("[{label}] {name:26} rows={rows:<3} total={total:<5} best={ms:.3}ms");
}

async fn run_query_cases(pool: &SqlitePool, label: &str) {
    let base = ClipboardItemQuery {
        limit: 30,
        ..ClipboardItemQuery::default()
    };

    // 1. 五个分类首页
    for (name, group) in [
        ("cat All", ClipboardGroupFilter::All),
        ("cat Text", ClipboardGroupFilter::Text),
        ("cat Link", ClipboardGroupFilter::Link),
        ("cat Image", ClipboardGroupFilter::Image),
        ("cat Files", ClipboardGroupFilter::Files),
    ] {
        bench_page(
            pool,
            label,
            name,
            &ClipboardItemQuery {
                group: Some(group),
                ..base.clone()
            },
        )
        .await;
    }

    // 2. 组合筛选（kinds 维度是本次新增）
    let combos: Vec<(&str, ClipboardItemQuery)> = vec![
        (
            "sub_kinds=[url]",
            ClipboardItemQuery {
                sub_kinds: vec![ClipboardSubKind::Url],
                ..base.clone()
            },
        ),
        (
            "kinds=[html,rtf]",
            ClipboardItemQuery {
                kinds: vec![ClipboardKind::Html, ClipboardKind::Rtf],
                ..base.clone()
            },
        ),
        (
            "kinds OR sub_kinds",
            ClipboardItemQuery {
                sub_kinds: vec![ClipboardSubKind::Url],
                kinds: vec![ClipboardKind::Html],
                ..base.clone()
            },
        ),
        (
            "link+favorite",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Link),
                favorite: Some(true),
                ..base.clone()
            },
        ),
        (
            "text+keyword",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Text),
                keyword: Some("https".to_owned()),
                ..base.clone()
            },
        ),
    ];
    for (name, q) in &combos {
        bench_page(pool, label, name, q).await;
    }

    // 3. 排序变体与深分页
    for (name, sort, offset) in [
        ("sort CreatedAt", ClipboardItemSort::CreatedAt, 0),
        ("sort UseCount", ClipboardItemSort::UseCount, 0),
        ("deep offset 2000", ClipboardItemSort::UpdatedAt, 2000),
    ] {
        let q = ClipboardItemQuery {
            sort,
            offset,
            ..base.clone()
        };
        bench_page(pool, label, name, &q).await;
    }

    // 4. FTS 关键字（无过滤）
    let q = ClipboardItemQuery {
        keyword: Some("https".to_owned()),
        ..base.clone()
    };
    bench_page(pool, label, "fts 'https'", &q).await;
}

async fn bench_overview_and_remote(pool: &SqlitePool, label: &str) {
    let ms = best_ms(10, || async {
        let _ = load_history_overview(pool, Utc::now(), &Local)
            .await
            .expect("overview");
    })
    .await;
    println!("[{label}] overview                  best={ms:.3}ms");

    let ids = history_item_ids(pool, true, true, true)
        .await
        .expect("history ids");
    let ms = best_ms(10, || async {
        let _ = history_item_ids(pool, true, true, true)
            .await
            .expect("history ids");
    })
    .await;
    println!(
        "[{label}] remote history ids        rows={} best={ms:.3}ms",
        ids.len()
    );
}

/// 写入路径：HTML 带链接的条目（新代码多做一次 detect_text_sub_kind）。
fn bench_ingest(label: &str) {
    let tmp = std::env::temp_dir().join("kwikpaste-bench-ingest");
    let _ = std::fs::remove_dir_all(&tmp);
    let paths = CorePaths::new(AppEnv::Dev, tmp.clone(), tmp.join("logs"), None);
    let store = ImageStore::new(&paths).expect("image store");
    let capture = Capture::default();
    let sensitive = Sensitive::default();
    let rules = CompiledRules::default();

    let html_items: Vec<ClipboardPayload> = (0..200)
        .map(|i| {
            ClipboardPayload::Text(TextPayload {
                text: format!("https://example.com/article/{i}"),
                html: Some(format!(
                    "<html><body><a href=\"https://example.com/article/{i}\">article {i}</a></body></html>"
                )),
                rtf: None,
            })
        })
        .collect();
    let plain_items: Vec<ClipboardPayload> = (0..200)
        .map(|i| {
            ClipboardPayload::Text(TextPayload {
                text: format!("plain text {i}"),
                html: None,
                rtf: None,
            })
        })
        .collect();

    for (name, items) in [
        ("ingest 200 html links", &html_items),
        ("ingest 200 plain", &plain_items),
    ] {
        let t = Instant::now();
        for payload in items {
            let _ = build_item_with_settings(&store, payload, &capture, &sensitive, false, &rules)
                .expect("build item");
        }
        println!(
            "[{label}] {name:26} best={:.3}ms",
            t.elapsed().as_micros() as f64 / 1000.0
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// 展示层：`Core::list_items` 走 presenter（含 compute_available_actions 的旧重复检测）。
/// 在独立线程里创建/释放 `CoreRuntime`：tokio 的 runtime 不能在 async context 里 drop。
fn bench_presenter(db_path: &str, label: &str) {
    let db_path = db_path.to_owned();
    let label = label.to_owned();
    std::thread::spawn(move || {
        let tmp = std::env::temp_dir().join("kwikpaste-bench-core");
        let _ = std::fs::remove_dir_all(&tmp);
        let db_dir = tmp.join("dev").join("db");
        std::fs::create_dir_all(&db_dir).expect("db dir");
        std::fs::copy(&db_path, db_dir.join("clipboard.db")).expect("copy db");
        let paths = CorePaths::new(AppEnv::Dev, tmp.clone(), tmp.join("logs"), None);
        let rt = CoreRuntime::new().expect("runtime");
        let info = AppInfo {
            name: "KwikPaste",
            identifier: "bench",
            version: semver::Version::new(2, 0, 0),
            env: AppEnv::Dev,
        };
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
        let handle = rt.handle();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("bench runtime");
        let core = runtime
            .block_on(Core::start(info, paths, CoreOptions::default(), sink, handle))
            .expect("start core");

        for (name, group) in [
            ("present list All", ClipboardGroupFilter::All),
            ("present list Text", ClipboardGroupFilter::Text),
            ("present list Link", ClipboardGroupFilter::Link),
        ] {
            let q = ClipboardItemQuery {
                group: Some(group),
                limit: 30,
                ..ClipboardItemQuery::default()
            };
            let n = runtime
                .block_on(core.list_items(q.clone()))
                .expect("list")
                .list
                .len();
            let ms = runtime.block_on(best_ms(5, || async {
                let _ = core.list_items(q.clone()).await.expect("list");
            }));
            println!("[{label}] {name:26} rows={n:<3} best={ms:.3}ms");
        }
        drop(core);
        drop(runtime);
        drop(rt);
        let _ = std::fs::remove_dir_all(&tmp);
    })
    .join()
    .expect("presenter bench thread");
}

#[tokio::test]
async fn bench_all() {
    let Ok(db) = std::env::var("DB_OLD") else {
        eprintln!("DB_OLD not set; skipping");
        return;
    };
    let label = std::env::var("BENCH_LABEL").unwrap_or_else(|_| "new".into());
    let pool = open(&db).await;

    run_query_cases(&pool, &label).await;
    bench_overview_and_remote(&pool, &label).await;
    bench_ingest(&label);
    bench_presenter(&db, &label);
}
