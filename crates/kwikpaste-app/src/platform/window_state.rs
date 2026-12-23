//! 面板几何存档：`Core::window_state()` 里的 `clipboard` 项。
//!
//! - 隐藏时保存：外框左上角（逻辑像素）、内容区尺寸（逻辑像素）和所在显示器的缩放。
//! - 显示时按设置 `clipboard.window.position` 摆放：跟随光标、居中，或「记住位置」时回到存档位置
//!   （存档位置已不在任何显示器上时居中到光标所在显示器）。尺寸取存档，但不小于
//!   当前文本缩放下的默认尺寸。

use gpui::App;
use kwikpaste_core::settings::{ListLayout, WindowPosition};
use kwikpaste_core::window_state::WindowGeometry;

use crate::core_host;

/// 面板在窗口存档里的 label。
pub const PANEL_LABEL: &str = "clipboard";

/// 一次显示要用的摆放方式与存档几何。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelLayout {
    pub position: WindowPosition,
    pub saved: Option<WindowGeometry>,
}

impl Default for PanelLayout {
    fn default() -> Self {
        Self {
            position: WindowPosition::FollowCursor,
            saved: None,
        }
    }
}

/// 当前设置下的摆放方式与面板的存档几何。
pub fn layout(cx: &App) -> PanelLayout {
    let Some(core) = core_host::core(cx) else {
        return PanelLayout::default();
    };

    PanelLayout {
        position: core.settings().clipboard.window.position,
        saved: core.window_state().get(PANEL_LABEL),
    }
}

/// 切换布局时增减一栏的宽度（乘文本缩放），保留位置与高度，并夹到新布局的最小宽度。
pub fn shift_layout_width(
    mut geometry: WindowGeometry,
    old: ListLayout,
    new: ListLayout,
    text_scale: f64,
) -> WindowGeometry {
    let column = super::panel::panel_default_size(new).0 - super::panel::panel_default_size(old).0;
    let min = super::panel::panel_min_size(new).0;
    geometry.width = (geometry.width + column * text_scale).max(min * text_scale);
    geometry
}

/// 在后台保存面板的几何，失败只记日志。
pub fn save(cx: &App, geometry: WindowGeometry) {
    let Some(core) = core_host::core(cx).cloned() else {
        return;
    };
    cx.background_executor()
        .spawn(async move {
            if let Err(err) = core.window_state().save(PANEL_LABEL, geometry) {
                log::warn!("the panel geometry could not be saved: {err}");
            }
        })
        .detach();
}
