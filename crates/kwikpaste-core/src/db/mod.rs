//! 数据库与仓储层：SQLite 连接、迁移、剪贴板记录与分组/应用/同步状态。
//!
//! 数据契约以 `migrations/*.sql` 为准；本层对外通过 [`models`] 的类型与各仓储函数暴露读写，
//! 业务层（`clipboard`、`ops`、`sync` 等）不直接拼写 SQL。
//!
//! # 记录字段约定（`clipboard_items`）
//!
//! 完整表格与细则见仓库 `docs/data-contract.md`；改字段语义时同步更新该文档与这里。
//!
//! - `kind` 表格式（`text` / `html` / `rtf` / `image` / `files`），`sub_kind` 表语义且是全局集合：
//!   文本类可由纯文本识别 `url` / `cloud` / `email` / `color` / `path`；`image` 恒为 `image`；
//!   `files` 分为多文件 `files`、单目录 `directory`、单文件按扩展名（`image` / `video` / `audio` /
//!   `document` / `archive` / `code` / `executable` / `font` / `design`），其余单文件为 NULL。
//! - 内容字段随 `kind` 取不同含义：`content` 是纯文本 / HTML 源 / RTF 源 / 图片文件名 / 换行路径列表；
//!   `search_text` 是检索与纯文本粘贴用的纯文本（`files` 为文件名列表，`image` 为 NULL）；
//!   `summary` 是列表用纯文本摘要（trim 后最多 256 字符，仅文本类）；`file_types` 仅 `files`
//!   存与路径一一对应的 `d` / `f` 逗号串；`size` 文本类为 `content` 的 UTF-8 字节数、图片为原图
//!   PNG 字节数、`files` 为 NULL。
//! - `updated_at` 只在首次入库、同内容再次采集（入库去重命中）或 `update_on_reuse` 打开时的
//!   历史复用刷新；收藏、置顶、备注、分组、手动排序、正文编辑与恢复都不刷新它。`last_used_at`
//!   记录最近一次使用并按它做自动清理，未使用时等于 `created_at`；`pin_order` / `favorite_order`
//!   只由置顶、收藏与拖动排序维护。
//!
//! # 模块分布
//!
//! - [`items`]：记录 CRUD、去重入库、分页过滤查询、批量删除与清理结果汇总。
//! - [`groups`] / [`apps`] / [`file_icons`]：自定义分组、来源应用、文件类型图标缓存。
//! - [`retention`] / [`overview`]：自动清理选择与历史/存储概览统计。
//! - [`remote`] / [`sync`]：同步状态与元数据记录、同步序号。
//! - [`init`] / [`path`] / [`state`]：迁移与连接池、数据库路径、换库状态。

pub mod apps;
pub mod file_icons;
pub mod groups;
pub mod init;
pub mod items;
pub mod models;
pub mod overview;
pub mod path;
pub mod remote;
pub mod retention;
pub mod state;
pub mod sync;

pub use init::{MIGRATOR, init};
pub use path::db_path;
pub use state::DatabaseState;

#[cfg(test)]
pub(crate) mod test_support {
    use std::str::FromStr;

    use sqlx::SqlitePool;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

    /// 仓储层单测用的内存库连接池：单连接（保证所有查询命中同一个 in-memory DB）+
    /// 开启外键（验证 `ON DELETE SET NULL`）+ 跑完整 `migrations`。
    pub async fn memory_pool() -> SqlitePool {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .expect("valid sqlite url")
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("failed to open in-memory sqlite");

        super::MIGRATOR
            .run(&pool)
            .await
            .expect("failed to run migrations on in-memory sqlite");

        pool
    }
}
