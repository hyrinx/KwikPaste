//! KwikPaste 的数据契约与业务逻辑，不依赖 GPUI。
//!
//! 与已发布版本共用同一份数据契约：路径布局、迁移文件和序列化格式都已发布，不能随意改动。
//!
//! 运行环境（dev / prod、数据根、系统语言）一律由宿主传入，core 里不出现 `cfg!(dev)`。
//! 宿主经 [`Core`] 使用：[`CoreRuntime`] 建 runtime，[`Core::start`] 启动，[`EventSink`] 收通知。

pub mod app_ids;
pub mod backup;
pub mod clipboard;
pub mod db;
pub mod disk;
pub mod env;
pub mod error;
pub mod events;
pub mod extensions;
pub mod feedback;
pub mod i18n;
pub mod imaging;
pub mod ocr;
pub mod ops;
pub mod paths;
pub mod picker;
pub mod platform;
pub mod portable;
pub mod presenter;
pub mod readable_export;
mod root;
pub mod runtime;
pub mod screenshot;
pub mod settings;
pub mod sound;
pub mod sync;
#[cfg(test)]
mod testing;
pub mod translate;
pub mod wetype;
pub mod window_state;

pub use env::{APP_IDENTIFIER, APP_NAME, AppEnv, AppInfo, CoreOptions};
pub use error::{AppError, Result};
pub use events::{CoreEvent, EventSink, NoopSink};
pub use paths::{CorePaths, StorageLocation, cloud_sync_provider};
pub use root::Core;
pub use runtime::CoreRuntime;

pub use ocr::{OcrStatus, OcrSupport, TextSnippet};
pub use wetype::{WeTypeDevice, WeTypeState};
