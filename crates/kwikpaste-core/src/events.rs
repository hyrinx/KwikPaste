//! core 通知宿主的事件。
//!
//! core 发出的领域事件；宿主收到后自行决定刷新哪些界面、执行哪些系统级副作用。

use std::sync::Arc;

use crate::clipboard::CleanupStatus;
use crate::db::models::ClipboardKind;
use crate::settings::{Settings, SettingsDelta};

/// 接收 [`CoreEvent`] 的出口。任意线程都可能调用，实现不得阻塞（转发到 channel 即可）。
pub trait EventSink: Send + Sync + 'static {
    fn emit(&self, event: CoreEvent);
}

impl<F> EventSink for F
where
    F: Fn(CoreEvent) + Send + Sync + 'static,
{
    fn emit(&self, event: CoreEvent) {
        self(event);
    }
}

/// 丢弃所有事件，供不关心通知的宿主与测试使用。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopSink;

impl EventSink for NoopSink {
    fn emit(&self, _event: CoreEvent) {}
}

/// 单条记录元数据或可编辑正文的变化类型，随 [`CoreEvent::ItemMetaChanged`] 发出。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemMetaChange {
    /// 收藏状态变成 `bool`。
    Favorite(bool),
    /// 置顶状态变成 `bool`；置顶影响的排序由列表按当前视图重取。
    Pinned(bool),
    /// 备注写入或清空；`auto_favorited` 为真表示同时按“备注自动收藏”设为了收藏。
    Note {
        note: Option<String>,
        auto_favorited: bool,
    },
    /// 移入 / 移出自定义分组；`None` 表示回到未分组。
    Group(Option<String>),
    /// 正文被编辑或恢复原文，列表该记录的内容字段需要重取。
    Content,
}

#[non_exhaustive]
#[derive(Debug, Clone)]
pub enum CoreEvent {
    ExtensionsChanged,
    /// 微信输入法的进程、配对、设备或错误状态变化。
    WeTypeChanged,
    /// 图片文字识别状态变化；后台进度最多每秒两次，按需识别落库后立即通知。
    OcrChanged,
    /// 一条记录的翻译开始、完成或失败了，列表和预览据此刷新这条记录；
    /// `None` 表示不止一条（清除译文、自动队列因失败清空）。
    TranslationChanged {
        id: Option<String>,
    },
    /// 一条记录入库或命中已有内容。
    ClipboardUpserted {
        id: String,
        kind: ClipboardKind,
        deduplicated: bool,
        /// 新记录要归入的自定义分组（自动分组规则命中时），正在看这个分组的列表据此刷新。
        /// 复用已有记录时为 `None`。
        group_id: Option<String>,
    },
    /// 一条记录的元数据或可编辑正文变了（收藏、置顶、备注、分组、正文编辑 / 恢复）。
    /// 列表按 `id` 就地补丁或移出，不重拉整页；新入库与复用仍只由 [`CoreEvent::ClipboardUpserted`] 通知。
    ItemMetaChanged {
        id: String,
        change: ItemMetaChange,
    },
    /// 置顶或收藏分区的手动顺序变了（拖动排序）。
    /// 列表只需重取当前范围，不清理选中、不当作整体重载。
    ReorderChanged,
    /// 自动或手动清理删掉了记录，列表需要整体刷新。
    ClipboardCleaned {
        removed: u64,
    },
    /// 设置已落盘。`delta` 说明这次改了哪些部分，宿主据此重注册快捷键、
    /// 重建托盘、切换材质、同步自启等。
    SettingsUpdated {
        settings: Arc<Settings>,
        delta: SettingsDelta,
    },
    /// 清理状态变化。
    CleanupStatus(CleanupStatus),
    /// 自定义分组增删改或排序变了，分组栏需要重新拉取。
    GroupsUpdated,
    /// 历史数据整体换了一份：切换存储位置、导入备份。
    /// 列表、分组栏、来源应用都要重新拉取。
    ClipboardReloaded,
    /// 局域网同步状态变了（启停、设备上下线、配对码、附近设备），
    /// 偏好页需要时用 [`crate::Core::lan_sync_state`] 重新取。
    LanSyncChanged,
    /// 远程同步状态变了（启停、连接状态、设备、配对码、额度、历史上传进度、最近同步时间），
    /// 偏好页需要时用 [`crate::Core::remote_sync_state`] 重新取。
    RemoteSyncChanged,
    /// 别的设备用本机配对码配对成功。
    LanDevicePaired {
        name: String,
    },
    /// 截图扩展要贴到屏幕的 PNG；`original` 是译图对应的原图。
    PinImage {
        image: Arc<[u8]>,
        original: Option<Arc<[u8]>>,
    },
    /// 截图扩展一块屏都没截到；`permission` 为真表示 macOS 没有屏幕录制权限。
    ScreenshotCaptureFailed {
        permission: bool,
    },
}
