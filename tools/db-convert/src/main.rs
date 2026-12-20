//! 在旧版（`sub_kind` 同时表示格式与语义）与新版（`kind` 表示格式、`sub_kind` 只表示语义）
//! 剪贴板库结构之间双向转换 `clipboard.db`。
//!
//! 转换的是列里的值，不动表结构：`kind`、`sub_kind` 都是无约束的 TEXT 列，旧版与新版
//! 直接读同一份数据库文件即可。
//!
//! ```text
//! db-convert --from old --to new <db 路径>
//! db-convert --from new --to old <db 路径>
//! ```
//!
//! 写库前会先在数据库同目录备份一份带时间戳的副本。

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use kwikpaste_core::clipboard::detect_text_sub_kind;
use kwikpaste_core::db::models::ClipboardSubKind;
use rusqlite::{Connection, Transaction};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Version {
    Old,
    New,
}

impl Version {
    fn parse(value: &str) -> Result<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "old" | "v1" | "legacy" => Ok(Self::Old),
            "new" | "v2" => Ok(Self::New),
            other => bail!("未知的版本 `{other}`，只支持 old / new"),
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("错误: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (from, to, db_path) = parse_args(&args)?;

    if from == to {
        println!("无需转换：源与目标版本相同");
        return Ok(());
    }

    let report = convert(&db_path, from, to)?;
    println!("{report}");
    Ok(())
}

fn parse_args(args: &[String]) -> Result<(Version, Version, PathBuf)> {
    let mut from = None;
    let mut to = None;
    let mut path = None;
    let mut index = 0;

    while index < args.len() {
        match args[index].as_str() {
            "--from" => {
                index += 1;
                let value = args.get(index).context("--from 缺少参数")?;
                from = Some(Version::parse(value)?);
            }
            "--to" => {
                index += 1;
                let value = args.get(index).context("--to 缺少参数")?;
                to = Some(Version::parse(value)?);
            }
            "--help" | "-h" => {
                print_usage();
                std::process::exit(0);
            }
            other if other.starts_with("--") => bail!("未知参数 `{other}`"),
            other => {
                if path.is_some() {
                    bail!("只能指定一个数据库路径");
                }
                path = Some(PathBuf::from(other));
            }
        }
        index += 1;
    }

    let from = from.context("缺少 --from old|new")?;
    let to = to.context("缺少 --to old|new")?;
    let path = path.context("缺少数据库文件路径")?;
    if !path.exists() {
        bail!("数据库文件不存在: {}", path.display());
    }

    Ok((from, to, path))
}

fn print_usage() {
    println!(
        "用法: db-convert --from old|new --to old|new <数据库文件>\n\
         \n\
         旧版: kind=text|image|files，sub_kind=rtf|html|url|email|color|path\n\
         新版: kind=text|html|rtf|image|files，sub_kind=url|email|color|path"
    );
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Report {
    backup: PathBuf,
    rows_converted: usize,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "转换完成：记录 {} 条；备份位于 {}",
            self.rows_converted,
            self.backup.display()
        )
    }
}

/// 备份数据库后，按方向改写 `clipboard_items` 里的类型列。
fn convert(path: &Path, from: Version, to: Version) -> Result<Report> {
    let backup = backup_database(path)?;

    let mut connection =
        Connection::open(path).with_context(|| format!("无法打开数据库 {}", path.display()))?;
    connection.execute_batch("PRAGMA foreign_keys = OFF;")?;

    let rows_converted = {
        let transaction = connection.transaction()?;
        let converted = match (from, to) {
            (Version::Old, Version::New) => old_to_new(&transaction)?,
            (Version::New, Version::Old) => new_to_old(&transaction)?,
            _ => 0,
        };
        transaction.commit()?;
        converted
    };

    Ok(Report {
        backup,
        rows_converted,
    })
}

/// 在数据库同目录复制一份带时间戳的副本，避免转换出问题时无法回退。
fn backup_database(path: &Path) -> Result<PathBuf> {
    let directory = path.parent().context("数据库路径没有父目录")?;
    let file_name = path
        .file_name()
        .context("数据库路径没有文件名")?
        .to_string_lossy();
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let backup = directory.join(format!("{file_name}.{stamp}.bak"));

    std::fs::copy(path, &backup)
        .with_context(|| format!("备份数据库到 {} 失败", backup.display()))?;
    Ok(backup)
}

/// `ClipboardSubKind` 的线格式值与数据库 `sub_kind` 列一致（小写）。
fn sub_kind_text(kind: ClipboardSubKind) -> &'static str {
    match kind {
        ClipboardSubKind::Cloud => "cloud",
        ClipboardSubKind::Url => "url",
        ClipboardSubKind::Email => "email",
        ClipboardSubKind::Color => "color",
        ClipboardSubKind::Path => "path",
        ClipboardSubKind::Image => "image",
        ClipboardSubKind::Video => "video",
        ClipboardSubKind::Audio => "audio",
        ClipboardSubKind::Document => "document",
        ClipboardSubKind::Archive => "archive",
        ClipboardSubKind::Code => "code",
        ClipboardSubKind::Executable => "executable",
        ClipboardSubKind::Font => "font",
        ClipboardSubKind::Design => "design",
        ClipboardSubKind::Files => "files",
        ClipboardSubKind::Directory => "directory",
    }
}

/// 旧 → 新：`sub_kind=html/rtf` 的行把格式提到 `kind`，再从完整纯文本重新检测语义。
fn old_to_new(transaction: &Transaction<'_>) -> Result<usize> {
    let rows: Vec<(String, String, String, Option<String>)> = {
        let mut select = transaction.prepare(
            "SELECT id, sub_kind, content, search_text FROM clipboard_items \
             WHERE kind = 'text' AND sub_kind IN ('html', 'rtf')",
        )?;
        let mapped = select.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?;
        mapped.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut update =
        transaction.prepare("UPDATE clipboard_items SET kind = ?1, sub_kind = ?2 WHERE id = ?3")?;
    let mut converted = 0;

    for (id, sub_kind, content, search_text) in rows {
        if sub_kind != "html" && sub_kind != "rtf" {
            bail!("记录 {id} 的 sub_kind 不是富文本: {sub_kind}");
        }
        let plain = search_text.as_deref().unwrap_or(&content);
        let semantic = detect_text_sub_kind(plain).map(|kind| sub_kind_text(kind).to_owned());
        update.execute(rusqlite::params![sub_kind, semantic, id])?;
        converted += 1;
    }

    Ok(converted)
}

/// 新 → 旧：`kind=html/rtf` 折回 `kind=text` 并把格式写回 `sub_kind`。
///
/// 富文本上挂的语义（如 HTML 链接的 url）在旧结构时里无处安放，只能回退成格式标记。
fn new_to_old(transaction: &Transaction<'_>) -> Result<usize> {
    let converted = transaction.execute(
        "UPDATE clipboard_items SET kind = 'text', sub_kind = kind \
         WHERE kind IN ('html', 'rtf')",
        [],
    )?;
    Ok(converted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use tempfile::tempdir;

    /// 建一份最小的 `clipboard_items` 表（列与 0001 迁移一致），供双向转换测试。
    fn seed(path: &Path) {
        let connection = Connection::open(path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE clipboard_items (\
                    id TEXT PRIMARY KEY, kind TEXT NOT NULL, sub_kind TEXT, content TEXT NOT NULL, \
                    content_hash TEXT NOT NULL, search_text TEXT, summary TEXT, \
                    created_at TEXT NOT NULL, updated_at TEXT NOT NULL);",
            )
            .unwrap();
        for (id, kind, sub_kind, content, search_text) in [
            (
                "html-link",
                "text",
                Some("html"),
                "<a href=\"https://x.com\">x</a>",
                "https://x.com",
            ),
            (
                "rtf-note",
                "text",
                Some("rtf"),
                "{\\rtf1 hello}",
                "hello world",
            ),
            (
                "plain-url",
                "text",
                Some("url"),
                "https://plain.example",
                "https://plain.example",
            ),
            ("plain-email", "text", Some("email"), "a@b.com", "a@b.com"),
            ("plain-text", "text", None, "just text", "just text"),
        ] {
            connection
                .execute(
                    "INSERT INTO clipboard_items (id, kind, sub_kind, content, content_hash, search_text, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, '2026-01-01', '2026-01-01')",
                    params![id, kind, sub_kind, content, format!("hash-{id}"), search_text],
                )
                .unwrap();
        }
    }

    fn row(path: &Path, id: &str) -> (String, Option<String>) {
        let connection = Connection::open(path).unwrap();
        connection
            .query_row(
                "SELECT kind, sub_kind FROM clipboard_items WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
    }

    fn count(path: &Path) -> i64 {
        let connection = Connection::open(path).unwrap();
        connection
            .query_row("SELECT COUNT(*) FROM clipboard_items", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn old_to_new_moves_format_to_kind_and_recovers_semantics() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("clipboard.db");
        seed(&path);

        let report = convert(&path, Version::Old, Version::New).unwrap();
        assert_eq!(report.rows_converted, 2);
        assert!(report.backup.exists());

        assert_eq!(row(&path, "html-link"), ("html".into(), Some("url".into())));
        assert_eq!(row(&path, "rtf-note"), ("rtf".into(), None));
        assert_eq!(row(&path, "plain-url"), ("text".into(), Some("url".into())));
        assert_eq!(
            row(&path, "plain-email"),
            ("text".into(), Some("email".into()))
        );
        assert_eq!(row(&path, "plain-text"), ("text".into(), None));
        assert_eq!(count(&path), 5);
    }

    #[test]
    fn new_to_old_folds_rich_text_back_to_sub_kind() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("clipboard.db");
        seed(&path);
        convert(&path, Version::Old, Version::New).unwrap();

        let report = convert(&path, Version::New, Version::Old).unwrap();
        assert_eq!(report.rows_converted, 2);

        assert_eq!(
            row(&path, "html-link"),
            ("text".into(), Some("html".into()))
        );
        assert_eq!(row(&path, "rtf-note"), ("text".into(), Some("rtf".into())));
        assert_eq!(row(&path, "plain-url"), ("text".into(), Some("url".into())));
        assert_eq!(count(&path), 5);
    }

    #[test]
    fn long_text_link_is_detected_from_full_search_text() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("clipboard.db");
        seed(&path);

        // sub_kind=html 且 search_text 是完整长链接：即使 summary 截断过，也要判成 url。
        let connection = Connection::open(&path).unwrap();
        connection
            .execute(
                "UPDATE clipboard_items SET search_text = ?1 WHERE id = 'html-link'",
                params![format!("https://example.com/{}", "a".repeat(300))],
            )
            .unwrap();
        drop(connection);

        convert(&path, Version::Old, Version::New).unwrap();
        assert_eq!(row(&path, "html-link").1.as_deref(), Some("url"));
    }

    #[test]
    fn missing_file_is_rejected() {
        let dir = tempdir().unwrap();
        let missing = dir.path().join("nope.db");
        assert!(convert(&missing, Version::Old, Version::New).is_err());
    }
}
