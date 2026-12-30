use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
#[sqlx(rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum ClipboardKind {
    Text,
    Html,
    Rtf,
    Image,
    Files,
}

impl ClipboardKind {
    /// 文本类记录（纯文本 / HTML / RTF）：内容以字符串形式存于 `content`。
    pub fn is_text(self) -> bool {
        matches!(self, Self::Text | Self::Html | Self::Rtf)
    }

    /// 富文本记录：需要按源格式渲染 / 写回。
    pub fn is_rich(self) -> bool {
        matches!(self, Self::Html | Self::Rtf)
    }
}

/// 语义子类型；格式（HTML / RTF）由 [`ClipboardKind`] 表示。
/// 文本用 cloud（网盘分享链接）/url/email/color/path；`Image` / `Video` / `Document` 标记图片记录以及「只复制了一个图片 / 视频 / 文档文件」的文件记录，
/// `Files` 标记多文件记录，`Directory` 标记单个目录记录；其他单文件保持为空，留给后续扩展。
/// 「文件」分组包含 `files`、`directory` 与这些空值文件记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
#[sqlx(rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum ClipboardSubKind {
    /// 网盘分享链接（文本里含百度 / 夸克 / 123 云盘 / Google Drive 等分享链接）。
    Cloud,
    Url,
    Email,
    Color,
    Path,
    Image,
    Video,
    Audio,
    Document,
    Archive,
    Code,
    Executable,
    Font,
    Design,
    /// 多文件记录（`kind = 'files'` 且复制了多个路径）。
    Files,
    /// 单个目录记录（`kind = 'files'` 且唯一路径是目录）。
    Directory,
}

impl ClipboardSubKind {
    /// 数据库 `sub_kind` 列的线格式（小写），用于迁移旧数据时写回。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cloud => "cloud",
            Self::Url => "url",
            Self::Email => "email",
            Self::Color => "color",
            Self::Path => "path",
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Document => "document",
            Self::Archive => "archive",
            Self::Code => "code",
            Self::Executable => "executable",
            Self::Font => "font",
            Self::Design => "design",
            Self::Files => "files",
            Self::Directory => "directory",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
#[sqlx(rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Macos,
    Windows,
}

/// 一条剪贴板记录的数据库行（含列表查询 JOIN 出的来源应用名与图标文件名）。
/// 列表卡片要的附加字段在展示层的 `ClipboardItemView` 里。
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardItem {
    pub id: String,
    pub kind: ClipboardKind,
    pub sub_kind: Option<ClipboardSubKind>,
    pub group_id: Option<String>,
    /// 复制时的来源应用 id（macOS = bundle id，Windows = 可执行文件绝对路径）；
    /// 监听 / 命令链路若未能取到前台应用则为 `None`。引用 `clipboard_apps(id)`，
    /// 删除应用记录时置 NULL，不会级联删条目。
    pub source_app_id: Option<String>,
    pub content: String,
    /// 查询时只读取快照是否存在，供 presenter 计算恢复动作；不把快照或此内部标记传出。
    #[sqlx(default)]
    #[serde(skip)]
    pub has_original: bool,
    /// 去重指纹：`blake3(kind:content)`，由 `db::items::content_hash` 计算并在入库前比对。
    pub content_hash: String,
    pub search_text: Option<String>,
    /// 列表渲染用的纯文本摘要（trim 后最多 256 字符，见 `clipboard::SUMMARY_MAX_CHARS`）。
    /// HTML/RTF 也只存纯文本截断（来源是 OS 同时提供的纯文本，不解析富文本）；Image/Files 为 `None`。
    /// 完整内容仍在 `content`，预览/写回时再读。
    pub summary: Option<String>,
    /// Files 类型专用：紧凑格式记录每个路径的类型，如 "d,f,f" 表示 [dir, file, file]。
    /// d=directory, f=file。用于删除文件后仍能准确显示 icon。
    pub file_types: Option<String>,
    pub size: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub use_count: i64,
    pub is_favorite: bool,
    pub is_pinned: bool,
    /// 命中敏感内容规则且被收录的条目；展示是否脱敏由当前设置决定。
    pub is_sensitive: bool,
    pub platform: Platform,
    pub note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// 局域网同步收到的记录所来自的设备 id；本机采集的记录为 `None`。
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_device_id: Option<String>,

    /// 远程同步收到的记录记来源设备的 itemKey（`kind:content_hash`，图片压缩后本机指纹会变）；
    /// 本机采集的记录为 `None`，itemKey 就是自己的 `kind:content_hash`。
    #[sqlx(default)]
    #[serde(skip)]
    pub sync_key: Option<String>,

    /// 来源应用名称。仅 list 查询通过 LEFT JOIN `clipboard_apps` 填充；
    /// 单条 `SELECT_ITEM` 路径与 `INSERT` 不读不写，`#[sqlx(default)]` 保证缺列时为 `None`。
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app_name: Option<String>,
    /// 来源应用图标文件名（`<hash>.png`）。同 [`source_app_name`] 由 list 查询补齐，
    /// 展示层据此解析为绝对路径（`ClipboardItemView::source_app_icon_path`）。
    #[sqlx(default)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app_icon_file: Option<String>,
}

/// 列表多选用的轻量记录：只带 id 与决定能否删除的收藏 / 置顶标记。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardItemRef {
    pub id: String,
    pub is_favorite: bool,
    pub is_pinned: bool,
}

/// 剪贴板来源应用（macOS bundle id / Windows exe 路径作主键），
/// 名称与图标按 id 去重共享，单条剪贴板记录通过 `source_app_id` 引用。
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardApp {
    pub id: String,
    pub name: String,
    /// `app-icons/<hash>.ico` 形式的文件名（无分片目录前缀）；无图标则 `None`。
    pub icon_file: Option<String>,
    /// 所属来源归并组的独立 id；有成员成组时生成，组空即删除组行。
    pub group_id: String,
    pub platform: Platform,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 来源归并组：成员应用通过 `ClipboardApp::group_id` 指向它。
/// 显示名称与图标在成组时快照固定，之后只有用户手动修改才变化。
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardAppGroup {
    pub id: String,
    pub name: String,
    pub icon_file: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardGroup {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub is_hidden: bool,
    pub sort_order: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardItemSort {
    #[serde(rename = "createdAtDesc")]
    CreatedAt,
    #[default]
    #[serde(rename = "updatedAtDesc")]
    UpdatedAt,
    #[serde(rename = "useCountDesc")]
    UseCount,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClipboardItemQuery {
    /// 宿主调用 Core 查询时由设置快照覆盖，不接受外部 JSON 控制。
    #[serde(skip)]
    pub ocr_enabled: bool,
    pub kind: Option<ClipboardKind>,
    pub group_id: Option<String>,
    pub favorite: Option<bool>,
    pub pinned: Option<bool>,
    /// 列表顶部 Tab 过滤（前端只需传这一个；Rust 侧翻译成 kind / favorite）。
    /// 显式设置时覆盖 `kind`，`favorite` 仍与之叠加；为 None 时走显式 `kind`（保留给单测）。
    pub group: Option<ClipboardGroupFilter>,
    pub keyword: Option<String>,
    /// 来源应用 id（同一应用的各安装版本都要列上）；空表示不限。
    pub source_app_ids: Vec<String>,
    /// 子类型（语义维度）；空表示不限。
    pub sub_kinds: Vec<ClipboardSubKind>,
    /// 只要落在这些半开区间 [start, end) 内任意一段的创建时间的记录；空表示不限。
    pub created_days: Vec<(DateTime<Utc>, DateTime<Utc>)>,
    pub sort: ClipboardItemSort,
    pub limit: i64,
    pub offset: i64,
}

/// 列表顶部分组 Tab：UI 概念，与 `ClipboardGroup`（用户自建分组）不同。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardGroupFilter {
    All,
    Text,
    /// 颜色文本（`sub_kind = color`）。
    Color,
    /// 本地路径文本（`sub_kind = path`）。
    Path,
    Image,
    Files,
    /// 音频文件（单文件音频记录，`sub_kind = audio`）。
    Audio,
    /// 压缩包文件（单文件压缩包记录，`sub_kind = archive`）。
    Archive,
    /// 代码文件（单文件代码记录，`sub_kind = code`）。
    Code,
    /// 可执行程序文件（单文件可执行记录，`sub_kind = executable`）。
    Executable,
    /// 字体文件（单文件字体记录，`sub_kind = font`）。
    Font,
    /// 设计稿文件（单文件设计稿记录，`sub_kind = design`）。
    Design,
    /// 网址文本（`sub_kind = url` 或 `cloud`；网盘分享也属于链接）。
    Link,
    /// 网盘分享链接（`sub_kind = cloud`）。
    Cloud,
    /// 视频文件（单文件视频记录，`sub_kind = video`）。
    Video,
    /// 文档文件（单文件文档记录，`sub_kind = document`）。
    Document,
    /// 邮箱地址文本（`sub_kind = email`）。
    Email,
    Favorite,
}

impl ClipboardGroupFilter {
    /// 分组栏的内置分类（收藏与「全部」不是分类）对应的分组筛选项；
    /// 唯一事实来源，宿主与偏好页都从这里取，不各自维护一份枚举表。
    /// 顺序与 `GroupBarEntry::ALL` 去掉「收藏」一致。
    pub const CATEGORIES: [Self; 16] = [
        Self::Text,
        Self::Color,
        Self::Path,
        Self::Image,
        Self::Files,
        Self::Audio,
        Self::Archive,
        Self::Code,
        Self::Executable,
        Self::Font,
        Self::Design,
        Self::Link,
        Self::Cloud,
        Self::Video,
        Self::Document,
        Self::Email,
    ];
}

impl Default for ClipboardItemQuery {
    fn default() -> Self {
        Self {
            ocr_enabled: false,
            kind: None,
            group_id: None,
            favorite: None,
            pinned: None,
            group: None,
            keyword: None,
            source_app_ids: Vec::new(),
            sub_kinds: Vec::new(),
            created_days: Vec::new(),
            sort: ClipboardItemSort::UpdatedAt,
            limit: 20,
            offset: 0,
        }
    }
}
