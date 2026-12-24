# 数据契约：`clipboard_items` 字段含义与 `updated_at` 刷新规则

本文约定剪贴板记录各字段在不同 `kind` / `sub_kind` 下的实际含义，以及时间字段的刷新规则。
表结构以 `crates/kwikpaste-core/migrations/*.sql` 为准；读写入口在 `crates/kwikpaste-core/src/db/`，
字段赋值主要来自 `clipboard/ingest.rs`、`clipboard/persist.rs`、`db/items.rs`、`ops/items.rs`、
`backup.rs` 与 `sync/remote/entries.rs`。改动这些语义时同步更新本文与 `db/mod.rs` 的模块文档。

## 一、`kind` 与 `sub_kind`

`kind` 表示格式，`sub_kind` 表示语义；二者独立，`sub_kind` 是全局集合，不绑定某个大类。

| `kind` | 含义 | `sub_kind` |
| --- | --- | --- |
| `text` | 纯文本 | `url` / `cloud` / `email` / `color` / `path`（由纯文本识别），其余为 NULL |
| `html` | HTML 富文本 | 沿用纯文本识别结果（`url` / `cloud` / `email` / `color` / `path`），其余为 NULL |
| `rtf` | RTF 富文本 | 同上 |
| `image` | 剪贴板图片 | 恒为 `image`（写入时兜底补齐） |
| `files` | 文件 / 目录路径列表 | 多路径为 `files`；单目录为 `directory`；单文件按扩展名分为 `image` / `video` / `audio` / `document` / `archive` / `code` / `executable` / `font` / `design`；其余单文件为 NULL |

说明：

- 文本子类型只在采集时从纯文本识别，不解析 HTML / RTF 源；富文本的 `kind` 仍表示格式。
- 文件子类型的唯一判定在 `clipboard/file_category.rs::FileCategory::of_path`（目录由调用方单列）。
- 「文件」分类包含 `kind = 'files'` 且 `sub_kind` 为 NULL 或 `files` / `directory` / 音频 / 压缩包 /
  代码 / 可执行 / 字体 / 设计文件；图片、视频、文档单文件各自归对应分类。
- 存量数据的 `sub_kind` 由迁移 `0014`–`0018` 回填，新写入由 `ingest.rs` 直接计算。

## 二、内容字段的实际含义

| `kind` | `content` | `search_text` | `summary` | `file_types` | `size` |
| --- | --- | --- | --- | --- | --- |
| `text` | 纯文本原文（前后空白原样保留） | 与 `content` 同串 | trim 后最多 256 个字符；空白为 NULL | NULL | `content` 的 UTF-8 字节数 |
| `html` | HTML 源原文（未解析） | OS 同时提供的纯文本表示 | 基于纯文本截断，规则同 `text` | NULL | `content`（HTML 源）的 UTF-8 字节数 |
| `rtf` | RTF 源原文（未解析） | OS 同时提供的纯文本表示 | 基于纯文本截断，规则同 `text` | NULL | `content`（RTF 源）的 UTF-8 字节数 |
| `image` | 原图落盘文件名 `<blake3>.png`（内容寻址，位于图片存储分片目录） | NULL | NULL | NULL | 原图 PNG 字节数（不含缩略图） |
| `files` | 绝对路径以 `\n` 连接，顺序与复制时一致 | 各路径文件名（basename）以 `\n` 连接 | NULL | 与路径一一对应的 `d`（目录）/ `f`（文件），逗号分隔，如 `d,f,f` | NULL |

其他相关字段：

- `content_hash`：`blake3("<格式族>:<content>")`。`text` / `html` / `rtf` 共用 `text` 前缀；`text`
  按 trim 后的文本计算，`html` / `rtf` / `image` / `files` 按 `content` 原样计算。入库去重、
  写回回环抑制与同步 itemKey 都依赖它。
- `width` / `height`：仅 `image` 存原图像素尺寸，其余为 NULL；文本正文编辑重建为 `text` 后清空。
- `summary` 只供列表卡片渲染；`search_text` 与 `note` 构成 FTS5（trigram）索引，并用于纯文本粘贴。
  `search_text` / `note` 变化由触发器维护索引，其余字段不参与全文检索。
- 列表与单条刷新查询（`db::items::LIST_SELECT_ITEM`）会把 `text` / `html` / `rtf` 的 `content`
  置为空串、`search_text` 置为 NULL，只带 `summary` 给界面；完整正文经 `find_item_by_id` 读取。
- `is_sensitive` 只标记命中隐私规则且被收录的记录；是否脱敏由设置与展示层决定，存储保持原文。
- `note` 为可空备注，不参与去重；删除分组时 `group_id` 置 NULL，删除应用记录时 `source_app_id`
  置 NULL，都不会级联删除记录。

## 三、`updated_at` 刷新矩阵

| 操作 | `updated_at` | `last_used_at` | `use_count` | 事件 |
| --- | --- | --- | --- | --- |
| 新记录首次入库 | 入库时间 | 同 `updated_at` | 1 | `ClipboardUpserted { deduplicated: false }` |
| 相同内容再次被采集（入库去重命中） | 当前时间 | 当前时间 | +1 | `ClipboardUpserted { deduplicated: true }` |
| 从历史复制 / 粘贴，`clipboard.content.update_on_reuse = true` | 当前时间 | 当前时间 | +1 | `ClipboardUpserted { deduplicated: true }` |
| 从历史复制 / 粘贴，`update_on_reuse = false`（默认） | 不变 | 当前时间 | 不变 | 无 |
| 收藏 / 置顶 / 备注 / 分组 / 正文编辑 / 恢复原文 | 不变 | 不变 | 不变 | `ItemMetaChanged` |
| 置顶 / 收藏分区内拖动排序 | 不变 | 不变 | 不变 | `ReorderChanged` |
| 远程同步收到的记录 | 补齐时取对端 `capturedAt`（不晚于当前时间）同时写入 `created_at` 与 `updated_at`；实时条目用入库时间 | 同 `updated_at` | 1 | 宿主整体重载 |
| 远程同步收到的元数据（收藏 / 置顶 / 备注） | 不变 | 不变 | 不变 | `ItemMetaChanged` |
| 导入备份 | 保留备份里的值 | 保留备份里的值，缺失时回落 `updated_at` | 保留备份值 | `ClipboardReloaded` |
| 删除 / 清理 | 行已删除 | — | — | `ClipboardCleaned` 或调用方本地移除 |

要点：

- `updated_at` 表示「最近一次采集或复用（按设置）」，也是默认列表排序（`updatedAtDesc`）的依据。
  收藏、置顶、备注、分组、手动顺序与正文编辑都不刷新它，避免元数据操作打乱最近使用排序。
- `last_used_at` 表示「最近一次被使用」，未使用过的记录等于 `created_at`。自动清理的保留时长、
  按条数淘汰的先后与「未使用」判定都按它计算，与 `updated_at` 解耦。
- `pin_order` / `favorite_order` 单独保存置顶、未置顶收藏的手动顺序，只在置顶 / 收藏状态变化或拖动
  排序时改写；置顶优先于收藏，且不刷新上述任何时间字段。
- `created_at` 首次入库后不变；备份导入与同步补齐保留原记录时间。
- 表必须有 `created_at` / `updated_at`（`TEXT NOT NULL`）；其他表同理，元数据更新不改剪贴板记录的
  `updated_at`。

## 四、查询与存储约定

- 默认排序 `updatedAtDesc` 按 `updated_at DESC, created_at DESC`；置顶记录始终排在普通记录之前，
  置顶内部按 `pin_order DESC`，未置顶收藏按 `favorite_order DESC`。
- 关键词搜索：达到 3 个字符走 FTS5 trigram，1–2 个字符走 `LIKE` 兜底。
- 图片原图与缩略图不存数据库，只存 `content` 里的文件名；按内容哈希分片落盘。同图至多一行依赖
  内容哈希去重，删除记录后对应文件直接回收，无需引用计数。
- 已发布迁移不回改；新增 schema 变更必须新增 migration 并登记校验和（见 `AGENTS.md` 与 `db/init.rs`）。
