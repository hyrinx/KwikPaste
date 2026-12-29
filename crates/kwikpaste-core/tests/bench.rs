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
    ClipboardPayload, ImageStore, TextPayload, build_item_with_settings,
};
use kwikpaste_core::db::items::{delete_items, query_items_page, upsert_item};
use kwikpaste_core::db::models::{
    ClipboardGroupFilter, ClipboardItemQuery, ClipboardItemSort, ClipboardKind, ClipboardSubKind,
};
use kwikpaste_core::db::overview::load_history_overview;
use kwikpaste_core::db::remote::history_item_ids;
use kwikpaste_core::settings::{Capture, Sensitive};
use kwikpaste_core::{
    AppEnv, AppInfo, Core, CoreOptions, CorePaths, CoreRuntime, EventSink, NoopSink,
};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

async fn open(path: &str) -> SqlitePool {
    SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .expect("open db")
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// 测一组耗时：分 `rounds` 轮、每轮跑 `iters` 次，每轮取最快一次；
/// 返回（所有轮最小, 轮最小值的中位数, 轮最小值中的最慢），单位毫秒。
/// 多轮中位数用来抵消机器负载/温度造成的偶然波动。
async fn bench_stats<F, Fut>(f: F) -> (f64, f64, f64)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let rounds = env_usize("BENCH_ROUNDS", 5);
    let iters = env_usize("BENCH_ITERS", 10);
    let mut best_per_round = Vec::with_capacity(rounds);
    let mut f = f;
    for _ in 0..rounds {
        let mut best = u128::MAX;
        for _ in 0..iters {
            let t = Instant::now();
            f().await;
            let us = t.elapsed().as_micros();
            if us < best {
                best = us;
            }
        }
        best_per_round.push(best);
    }
    best_per_round.sort_unstable();
    let min = best_per_round[0] as f64 / 1000.0;
    let median = best_per_round[rounds / 2] as f64 / 1000.0;
    let max = best_per_round[rounds - 1] as f64 / 1000.0;
    (min, median, max)
}

async fn bench_page(pool: &SqlitePool, label: &str, name: &str, q: &ClipboardItemQuery) {
    let (page, total) = query_items_page(pool, q).await.expect("query");
    let rows = page.len();
    let (min, median, max) = bench_stats(|| async {
        let _ = query_items_page(pool, q).await.expect("query");
    })
    .await;
    println!(
        "[{label}] {name:26} rows={rows:<3} total={total:<5} min={min:.3}ms median={median:.3}ms max={max:.3}ms"
    );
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

    // 2. 组合筛选
    let combos: Vec<(&str, ClipboardItemQuery)> = vec![
        (
            "sub_kinds=[url]",
            ClipboardItemQuery {
                sub_kinds: vec![ClipboardSubKind::Url],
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

    // 4b. 稀有词 / 极短词（走 LIKE）/ 多词（trigram 为 AND）/ 长词
    for kw in ["xq9z", "a", "ab", "https example", "a b", "clip", "http"] {
        let q = ClipboardItemQuery {
            keyword: Some(kw.to_owned()),
            ..base.clone()
        };
        bench_page(pool, label, &format!("fts '{kw}'"), &q).await;
    }

    // 5. 多子类型集合 + keyword；分组/关键字 × 深分页
    let text_sub_kinds = vec![
        ClipboardSubKind::Url,
        ClipboardSubKind::Email,
        ClipboardSubKind::Color,
        ClipboardSubKind::Path,
    ];
    for (name, q) in [
        (
            "sub_kinds=[url,email,color,path]",
            ClipboardItemQuery {
                sub_kinds: text_sub_kinds.clone(),
                ..base.clone()
            },
        ),
        (
            "sub_kinds=[url,email,color,path]+kw",
            ClipboardItemQuery {
                sub_kinds: text_sub_kinds.clone(),
                keyword: Some("https".to_owned()),
                ..base.clone()
            },
        ),
        (
            "text+deep offset 2000",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Text),
                offset: 2000,
                ..base.clone()
            },
        ),
        (
            "text+kw+deep offset 2000",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Text),
                keyword: Some("https".to_owned()),
                offset: 2000,
                ..base.clone()
            },
        ),
        (
            "image+deep offset 2000",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Image),
                offset: 2000,
                ..base.clone()
            },
        ),
        (
            "link+deep offset 2000",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Link),
                offset: 2000,
                ..base.clone()
            },
        ),
        (
            "files+deep offset 2000",
            ClipboardItemQuery {
                group: Some(ClipboardGroupFilter::Files),
                offset: 2000,
                ..base.clone()
            },
        ),
    ] {
        bench_page(pool, label, name, &q).await;
    }
}

/// 清理/去重/大文本：每个 case 都在库副本上执行，绝不改传入的 `DB_OLD` 文件。
/// 单独运行：`DB_OLD=<库副本> cargo test -p kwikpaste-core --test bench --release bench_cleanup -- --nocapture`
#[tokio::test]
async fn bench_cleanup() {
    let Ok(db) = std::env::var("DB_OLD") else {
        eprintln!("DB_OLD not set; skipping");
        return;
    };
    let label = std::env::var("BENCH_LABEL").unwrap_or_else(|_| "new".into());
    bench_cleanup_run(db, label).await;
}

/// 输出报告的调色板一致，写在这里避免重复。
fn bench_report(label: &str, name: &str, extra: &str) {
    println!("[{label}] {name} {extra}");
}

async fn bench_cleanup_run(db: String, label: String) {
    // 1. 自动清理 + 清空：在独立线程里起 core（tokio runtime 不能在 async context 里 drop），
    //    走 `Core::run_cleanup_now` 完整流程（读设置、规则、条数、存储占用）。
    {
        let db = db.clone();
        let label = label.clone();
        std::thread::spawn(move || {
            let core_tmp = std::env::temp_dir().join("kwikpaste-bench-cleanup-core");
            let _ = std::fs::remove_dir_all(&core_tmp);
            let db_dir = core_tmp.join("dev").join("db");
            std::fs::create_dir_all(&db_dir).expect("db dir");
            std::fs::copy(&db, db_dir.join("clipboard.db")).expect("copy db");
            for suffix in ["-wal", "-shm"] {
                let mut src_side = std::path::PathBuf::from(&db);
                src_side.set_file_name(format!("clipboard.db{suffix}"));
                let mut dst_side = db_dir.join("clipboard.db");
                dst_side.set_file_name(format!("clipboard.db{suffix}"));
                if src_side.exists() {
                    let _ = std::fs::copy(&src_side, &dst_side);
                }
            }
            let paths = CorePaths::new(AppEnv::Dev, core_tmp.clone(), core_tmp.join("logs"), None);
            let rt = CoreRuntime::new().expect("runtime");
            let info = AppInfo {
                name: "KwikPaste",
                identifier: "bench-cleanup",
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
                .block_on(Core::start(
                    info,
                    paths,
                    CoreOptions::default(),
                    sink,
                    handle,
                ))
                .expect("start core");
            let before = runtime.block_on(core.diagnostic_item_count()).unwrap_or(-1);
            let t = Instant::now();
            let report = runtime.block_on(core.run_cleanup_now()).expect("cleanup");
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let after = runtime.block_on(core.diagnostic_item_count()).unwrap_or(-1);
            println!(
                "[{label}] run_cleanup_now (settings) before={before} after={after} removed={} expired={} over_count={} over_storage={} ms={ms:.3}ms",
                report.removed, report.expired, report.over_count, report.over_storage
            );

            // 清空（保留收藏与置顶），走同一个 core。
            let t = Instant::now();
            let removed = runtime
                .block_on(core.clear_items(false, false))
                .expect("clear");
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let after = runtime.block_on(core.diagnostic_item_count()).unwrap_or(-1);
            println!("[{label}] clear keep fav/pin     removed={removed} rows_after={after} ms={ms:.3}ms");

            drop(core);
            drop(runtime);
            drop(rt);
            let _ = std::fs::remove_dir_all(&core_tmp);
        })
        .join()
        .expect("cleanup thread");
    }

    // 2. 批量删除 100 / 1000 条（id 来自当前列表前 N 条）。
    for n in [100_usize, 1000] {
        let (tmp, pool) = copy_db(&db, "cleanup-batch").await;
        let q = ClipboardItemQuery {
            limit: n as i64,
            ..ClipboardItemQuery::default()
        };
        let (items, _) = query_items_page(&pool, &q).await.expect("page");
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let t = Instant::now();
        let outcome = delete_items(&pool, &ids, true, true)
            .await
            .expect("delete items");
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        bench_report(
            &label,
            &format!("delete_items {n:<4} rows"),
            &format!("removed={} ms={ms:.3}ms", outcome.removed),
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    // 3. SQL 层清空（脱离 core）：对照 `clear_items` 本身的开销并查看释放页。
    let (tmp, pool) = copy_db(&db, "cleanup-clear").await;
    let before = count_items(&pool).await;
    let t = Instant::now();
    let outcome = kwikpaste_core::db::items::clear_items(&pool, false, false)
        .await
        .expect("clear");
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let after = count_items(&pool).await;
    bench_report(
        &label,
        "clear_items sql",
        &format!(
            "before={before} after={after} removed={} ms={ms:.3}ms",
            outcome.removed
        ),
    );
    let page = kwikpaste_core::db::items::reusable_page_bytes(&pool)
        .await
        .expect("freelist bytes");
    bench_report(
        &label,
        "reusable pages after clear",
        &format!("{page} bytes"),
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// 复制库文件到独立临时目录（连同 WAL/SHM），返回目录与已打开的池。
async fn copy_db(db_path: &str, tag: &str) -> (std::path::PathBuf, SqlitePool) {
    let tmp = std::env::temp_dir().join(format!("kwikpaste-bench-{tag}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("bench tmp dir");
    let dst = tmp.join("clipboard.db");
    std::fs::copy(db_path, &dst).expect("copy db");
    for suffix in ["-wal", "-shm"] {
        let mut src_side = std::path::PathBuf::from(db_path);
        src_side.set_file_name(format!("clipboard.db{suffix}"));
        let mut dst_side = dst.clone();
        dst_side.set_file_name(format!("clipboard.db{suffix}"));
        if src_side.exists() {
            let _ = std::fs::copy(&src_side, &dst_side);
        }
    }
    let pool = open(dst.to_str().expect("utf8 path")).await;
    (tmp, pool)
}

async fn count_items(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM clipboard_items")
        .fetch_one(pool)
        .await
        .unwrap_or(-1)
}

/// 去重 / 插入热点：在独立临时库上比较「同一内容重复入库（hash 命中、use_count++）」
/// 与「全新内容插入」两条路径。单独运行：
/// `DB_OLD=<库副本> cargo test -p kwikpaste-core --test bench --release bench_upsert_dedup -- --nocapture`
#[tokio::test]
async fn bench_upsert_dedup() {
    let Ok(db) = std::env::var("DB_OLD") else {
        eprintln!("DB_OLD not set; skipping");
        return;
    };
    let label = std::env::var("BENCH_LABEL").unwrap_or_else(|_| "new".into());
    bench_upsert_run(&db, &label).await;
}

async fn bench_upsert_run(db: &str, label: &str) {
    let (tmp, pool) = copy_db(db, "upsert").await;
    let q = ClipboardItemQuery {
        limit: 200,
        ..ClipboardItemQuery::default()
    };
    let (items, _) = query_items_page(&pool, &q).await.expect("page");
    let items = &items[..items.len().min(200)];

    let rounds = env_usize("BENCH_ROUNDS", 5);
    let summarize = |ms: &mut Vec<f64>| -> (f64, f64, f64) {
        ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let len = ms.len();
        (ms[len / 2], ms[0], ms[len - 1])
    };

    let mut dup_ms = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let t = Instant::now();
        for item in items {
            let r = upsert_item(&pool, item).await.expect("upsert dup");
            assert!(r.deduplicated);
        }
        dup_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (med, min, max) = summarize(&mut dup_ms);
    bench_report(
        label,
        "upsert 200 dup hits",
        &format!("median={med:.3}ms min={min:.3}ms max={max:.3}ms (hash hit + use_count++)"),
    );

    let dup_item = items[0].clone();
    let mut new_ms = Vec::with_capacity(rounds);
    for round in 0..rounds {
        let t = Instant::now();
        for i in 0..200 {
            let mut item = dup_item.clone();
            let stamp = Utc::now().timestamp_nanos_opt().unwrap_or(0);
            item.id = format!("bench-new-{round}-{i}-{stamp}");
            item.content = format!("bench fresh content {round}-{i}-{stamp}");
            item.content_hash =
                kwikpaste_core::db::items::content_hash(ClipboardKind::Text, &item.content);
            item.search_text = Some(item.content.clone());
            let r = upsert_item(&pool, &item).await.expect("upsert new");
            assert!(!r.deduplicated);
        }
        new_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (med, min, max) = summarize(&mut new_ms);
    bench_report(
        label,
        "upsert 200 new rows",
        &format!("median={med:.3}ms min={min:.3}ms max={max:.3}ms (insert path)"),
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// 大文本：10MB 纯文本与长 HTML/RTF 在 list_items（presenter）与 preview_payload 的耗时。
#[test]
fn bench_large_text() {
    let Ok(db) = std::env::var("DB_OLD") else {
        eprintln!("DB_OLD not set; skipping");
        return;
    };
    let label = std::env::var("BENCH_LABEL").unwrap_or_else(|_| "new".into());
    bench_large_text_run(&db, &label);
}

fn bench_large_text_run(db: &str, label: &str) {
    let db = db.to_owned();
    let label = label.to_owned();
    std::thread::spawn(move || {
        let tmp = std::env::temp_dir().join("kwikpaste-bench-large");
        let _ = std::fs::remove_dir_all(&tmp);
        let db_dir = tmp.join("dev").join("db");
        std::fs::create_dir_all(&db_dir).expect("db dir");
        std::fs::copy(&db, db_dir.join("clipboard.db")).expect("copy db");
        let paths = CorePaths::new(AppEnv::Dev, tmp.clone(), tmp.join("logs"), None);
        let store_paths = paths.clone();
        let rt = CoreRuntime::new().expect("runtime");
        let info = AppInfo {
            name: "KwikPaste",
            identifier: "bench-large",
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
            .block_on(Core::start(
                info,
                paths,
                CoreOptions::default(),
                sink,
                handle,
            ))
            .expect("start core");
        let store = ImageStore::new(&store_paths).expect("image store");
        let capture = Capture {
            max_text_mb: 16,
            ..Capture::default()
        };
        let sensitive = Sensitive::default();
        let rules = CompiledRules::default();

        let big_text = "lorem ipsum dolor sit amet ".repeat(10 * 1024 * 1024 / 27);
        let big_html = format!(
            "<html><body>{}</body></html>",
            "<p style=\"color:red\">hello <b>world</b></p>".repeat(120_000)
        );
        let big_rtf = format!(
            "{{\\rtf1 {}",
            "\\b hello \\i world\\i0 \\b0 ".repeat(90_000)
        );
        let payloads = [
            (
                "10MB text",
                ClipboardPayload::Text(TextPayload {
                    text: big_text,
                    html: None,
                    rtf: None,
                }),
            ),
            (
                "4MB html",
                ClipboardPayload::Text(TextPayload {
                    text: "plain html repr".to_owned(),
                    html: Some(big_html),
                    rtf: None,
                }),
            ),
            (
                "4MB rtf",
                ClipboardPayload::Text(TextPayload {
                    text: "plain rtf repr".to_owned(),
                    html: None,
                    rtf: Some(big_rtf),
                }),
            ),
        ];
        let mut ids = Vec::new();
        for (name, payload) in &payloads {
            let t = Instant::now();
            let item =
                build_item_with_settings(&store, payload, &capture, &sensitive, false, &rules)
                    .expect("build")
                    .expect("some item");
            let build_ms = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let r = runtime
                .block_on(core.store_item(item, None))
                .expect("store");
            let store_ms = t.elapsed().as_secs_f64() * 1000.0;
            bench_report(
                &label,
                name,
                &format!("build={build_ms:.3}ms store={store_ms:.3}ms id={}", r.id),
            );
            ids.push(r.id);
        }
        for ((name, _), id) in payloads.iter().zip(ids.iter()) {
            let q = ClipboardItemQuery {
                limit: 30,
                ..ClipboardItemQuery::default()
            };
            let t = Instant::now();
            let _ = runtime.block_on(core.list_items(q)).expect("list");
            let list_ms = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let _ = runtime.block_on(core.preview_payload(id)).expect("preview");
            let prev_ms = t.elapsed().as_secs_f64() * 1000.0;
            bench_report(
                &label,
                name,
                &format!("list={list_ms:.3}ms preview={prev_ms:.3}ms"),
            );
        }
        drop(core);
        drop(runtime);
        drop(rt);
        let _ = std::fs::remove_dir_all(&tmp);
    })
    .join()
    .expect("large text thread");
}

async fn bench_overview_and_remote(pool: &SqlitePool, label: &str) {
    let (min, median, max) = bench_stats(|| async {
        let _ = load_history_overview(pool, Utc::now(), &Local)
            .await
            .expect("overview");
    })
    .await;
    println!(
        "[{label}] overview                  min={min:.3}ms median={median:.3}ms max={max:.3}ms"
    );

    let ids = history_item_ids(pool, true, true, true)
        .await
        .expect("history ids");
    let (min, median, max) = bench_stats(|| async {
        let _ = history_item_ids(pool, true, true, true)
            .await
            .expect("history ids");
    })
    .await;
    println!(
        "[{label}] remote history ids        rows={} min={min:.3}ms median={median:.3}ms max={max:.3}ms",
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
        let rounds = env_usize("BENCH_ROUNDS", 5);
        let mut best_per_round = Vec::with_capacity(rounds);
        for _ in 0..rounds {
            let t = Instant::now();
            for payload in items {
                let _ =
                    build_item_with_settings(&store, payload, &capture, &sensitive, false, &rules)
                        .expect("build item");
            }
            best_per_round.push(t.elapsed().as_micros());
        }
        best_per_round.sort_unstable();
        let min = best_per_round[0] as f64 / 1000.0;
        let median = best_per_round[rounds / 2] as f64 / 1000.0;
        let max = best_per_round[rounds - 1] as f64 / 1000.0;
        println!("[{label}] {name:26} min={min:.3}ms median={median:.3}ms max={max:.3}ms");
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
            .block_on(Core::start(
                info,
                paths,
                CoreOptions::default(),
                sink,
                handle,
            ))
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
            let (min, median, max) = runtime.block_on(bench_stats(|| async {
                let _ = core.list_items(q.clone()).await.expect("list");
            }));
            println!(
                "[{label}] {name:26} rows={n:<3} min={min:.3}ms median={median:.3}ms max={max:.3}ms"
            );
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
    // 清理/去重/大文本各自还有单独的测试入口（bench_cleanup / bench_upsert_dedup /
    // bench_large_text），它们自带 DB_OLD 与临时副本，可以直接单独跑。
}

/// 列表组页基准：在库副本上补齐 OCR 文本与译文并安装扩展，测一页列表补齐 OCR / 译文的开销。
/// 单独运行：`DB_OLD=<库副本> cargo test -p kwikpaste-core --test bench --release bench_attach -- --nocapture`
#[tokio::test]
async fn bench_attach() {
    let Ok(db) = std::env::var("DB_OLD") else {
        eprintln!("DB_OLD not set; skipping");
        return;
    };
    let label = std::env::var("BENCH_LABEL").unwrap_or_else(|_| "new".into());
    std::thread::spawn(move || {
        let tmp = std::env::temp_dir().join("kwikpaste-bench-attach");
        let _ = std::fs::remove_dir_all(&tmp);
        let db_dir = tmp.join("dev").join("db");
        std::fs::create_dir_all(&db_dir).expect("db dir");
        let copy = db_dir.join("clipboard.db");
        std::fs::copy(&db, &copy).expect("copy db");
        let staged_ocr = tmp.join("ocr-staged");
        let staged_translate = tmp.join("translate-staged");
        std::fs::write(&staged_ocr, b"stub").expect("write ocr stub");
        std::fs::write(&staged_translate, b"stub").expect("write translate stub");

        let paths = CorePaths::new(AppEnv::Dev, tmp.clone(), tmp.join("logs"), None);
        let rt = CoreRuntime::new().expect("runtime");
        let info = AppInfo {
            name: "KwikPaste",
            identifier: "bench-attach",
            version: semver::Version::new(2, 0, 0),
            env: AppEnv::Dev,
        };
        let sink: Arc<dyn EventSink> = Arc::new(NoopSink);
        let handle = rt.handle();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("bench runtime");

        let pool = runtime.block_on(open(copy.to_str().expect("utf8 path")));
        runtime.block_on(async {
            sqlx::query(
                "INSERT OR REPLACE INTO image_texts(item_id, status, text, language, attempts, created_at, updated_at) \
                 SELECT id, 'done', 'English words in screenshot 截图识别', NULL, 1, created_at, created_at \
                 FROM clipboard_items WHERE kind = 'image'",
            )
            .execute(&pool)
            .await
            .expect("seed image texts");
            sqlx::query(
                "INSERT OR REPLACE INTO item_translations(item_id, source_hash, text, source_lang, target_lang, provider, created_at, updated_at) \
                 SELECT id, content_hash, '译文预览内容', 'en', 'zh-Hans', 'bench', created_at, created_at \
                 FROM clipboard_items WHERE kind IN ('text', 'html')",
            )
            .execute(&pool)
            .await
            .expect("seed translations");
            pool.close().await;
        });

        let core = runtime
            .block_on(Core::start(
                info,
                paths,
                CoreOptions::default(),
                sink,
                handle,
            ))
            .expect("start core");
        runtime
            .block_on(core.install_extension(
                "ocr",
                "1.0.0",
                kwikpaste_core::extensions::OCR_PROTOCOL,
                &staged_ocr,
            ))
            .expect("install ocr");
        runtime
            .block_on(core.install_extension(
                "translate",
                "1.0.0",
                kwikpaste_core::extensions::TRANSLATE_PROTOCOL,
                &staged_translate,
            ))
            .expect("install translate");

        for (name, group, keyword) in [
            ("attach list All", ClipboardGroupFilter::All, None),
            ("attach list Image", ClipboardGroupFilter::Image, None),
            (
                "attach list Image+kw",
                ClipboardGroupFilter::Image,
                Some("English"),
            ),
            ("attach list Text", ClipboardGroupFilter::Text, None),
        ] {
            let q = ClipboardItemQuery {
                group: Some(group),
                keyword: keyword.map(str::to_owned),
                limit: 30,
                ..ClipboardItemQuery::default()
            };
            let rows = runtime
                .block_on(core.list_items(q.clone()))
                .expect("list")
                .list
                .len();
            let (min, median, max) = runtime.block_on(bench_stats(|| async {
                let _ = core.list_items(q.clone()).await.expect("list");
            }));
            println!(
                "[{label}] {name:26} rows={rows:<3} min={min:.3}ms median={median:.3}ms max={max:.3}ms"
            );
        }
        drop(core);
        drop(runtime);
        drop(rt);
        let _ = std::fs::remove_dir_all(&tmp);
    })
    .join()
    .expect("attach bench thread");
}

/// 多选合并基准：在库副本上选「文本」分类前 N 条合并，测 `Core::merge_selection`。
/// 单独运行：`DB_OLD=<库副本> cargo test -p kwikpaste-core --test bench --release bench_selection -- --nocapture`
#[tokio::test]
async fn bench_selection() {
    let Ok(db) = std::env::var("DB_OLD") else {
        eprintln!("DB_OLD not set; skipping");
        return;
    };
    let label = std::env::var("BENCH_LABEL").unwrap_or_else(|_| "new".into());
    let n = env_usize("BENCH_SELECT", 300);
    std::thread::spawn(move || {
        let tmp = std::env::temp_dir().join("kwikpaste-bench-selection");
        let _ = std::fs::remove_dir_all(&tmp);
        let db_dir = tmp.join("dev").join("db");
        std::fs::create_dir_all(&db_dir).expect("db dir");
        std::fs::copy(&db, db_dir.join("clipboard.db")).expect("copy db");
        let paths = CorePaths::new(AppEnv::Dev, tmp.clone(), tmp.join("logs"), None);
        let rt = CoreRuntime::new().expect("runtime");
        let info = AppInfo {
            name: "KwikPaste",
            identifier: "bench-selection",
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
            .block_on(Core::start(
                info,
                paths,
                CoreOptions::default(),
                sink,
                handle,
            ))
            .expect("start core");

        let q = ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::Text),
            limit: n as i64,
            ..ClipboardItemQuery::default()
        };
        let ids: Vec<String> = runtime
            .block_on(core.list_items(q.clone()))
            .expect("list")
            .list
            .into_iter()
            .map(|view| view.item.id)
            .collect();
        let (min, median, max) = runtime.block_on(bench_stats(|| async {
            let _ = core
                .merge_selection(ids.clone(), q.clone())
                .await
                .expect("merge");
        }));
        println!(
            "[{label}] merge_selection n={} min={min:.3}ms median={median:.3}ms max={max:.3}ms",
            ids.len()
        );
        drop(core);
        drop(runtime);
        drop(rt);
        let _ = std::fs::remove_dir_all(&tmp);
    })
    .join()
    .expect("selection bench thread");
}

/// 把转换好的新库跑一遍 `db::init`（应用 0013 索引迁移），供基准使用。
/// 运行：SRC_DB=<转换后的库> OUT_DB=<目标> cargo test -p kwikpaste-core --test bench -- prepare_init_db --nocapture
#[tokio::test]
async fn prepare_init_db() {
    let Ok(src) = std::env::var("SRC_DB") else {
        eprintln!("SRC_DB not set; skipping");
        return;
    };
    let out = std::env::var("OUT_DB").expect("OUT_DB");
    let out_path = std::path::PathBuf::from(&out);
    let tmp = out_path.parent().expect("out parent").to_path_buf();
    let db_dir = tmp.join("dev").join("db");
    std::fs::create_dir_all(&db_dir).expect("db dir");
    std::fs::copy(&src, db_dir.join("clipboard.db")).expect("copy");
    let paths = kwikpaste_core::CorePaths::new(
        kwikpaste_core::AppEnv::Dev,
        tmp.clone(),
        tmp.join("logs"),
        None,
    );
    let pool = kwikpaste_core::db::init(&paths, 1).await.expect("init db");
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    println!(
        "new db at {}: {total} rows",
        db_dir.join("clipboard.db").display()
    );
}
