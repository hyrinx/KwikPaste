//! 把角色化色板和语义 token 显式映射到 gpui-component `ThemeColor` 的全部槽位。
//!
//! 逐项覆盖 `ThemeColor::default()` 而不是只改几项：升级 gpui-component 时需对照
//! `theme_color.rs` 核对新增槽位，不会悄悄漏出 shadcn 的黑白默认色。

use gpui::{Hsla, transparent_black};
use gpui_component::ThemeColor;

use super::{palette::Palette, semantic::SemanticTokens};

/// 按当前 palette 与语义 token 生成 gpui-component 的颜色表。
pub fn theme_color(p: &Palette, s: &SemanticTokens) -> ThemeColor {
    let c = |color: Hsla| -> Hsla { color };
    let transparent = transparent_black();

    let mut color = ThemeColor::default();
    // 菜单项、下拉选项的悬停与键盘选中：浮层上要比列表悬停重一档才看得出。
    color.accent = c(p.items.selected.hsla());
    color.accent_foreground = c(s.text.primary);
    color.accordion = c(s.surface.panel);
    color.background = c(s.surface.panel);
    // 浮层、对话框描边：antd 浮层本身无描边，取最浅的 `colorBorderSecondary`。
    color.border = c(s.border.subtle);
    // 默认按钮：只有描边、没有底色，放在面板、卡片、对话框或系统材质上都不会比背景更深；
    // 悬停叠一层填充色（gpui-component 只能改底色，不能像 antd 那样改描边和字色）。
    color.button = transparent;
    color.button_active = c(s.fill.default);
    color.button_foreground = c(s.text.primary);
    color.button_hover = c(s.fill.subtle);
    color.button_danger = c(s.status.danger.solid);
    color.button_danger_active = c(s.status.danger.active);
    color.button_danger_foreground = c(s.text.on_accent);
    color.button_danger_hover = c(s.status.danger.hover);
    color.button_info = c(s.status.info.solid);
    color.button_info_active = c(s.status.info.active);
    color.button_info_foreground = c(s.text.on_accent);
    color.button_info_hover = c(s.status.info.hover);
    color.button_primary = c(s.accent.solid);
    color.button_primary_active = c(s.accent.active);
    color.button_primary_foreground = c(s.text.on_accent);
    color.button_primary_hover = c(s.accent.hover);
    color.button_secondary = c(s.fill.subtle);
    color.button_secondary_active = c(s.fill.strong);
    color.button_secondary_foreground = c(s.text.primary);
    color.button_secondary_hover = c(s.fill.default);
    color.button_success = c(s.status.success.solid);
    color.button_success_active = c(s.status.success.active);
    color.button_success_foreground = c(s.text.on_accent);
    color.button_success_hover = c(s.status.success.hover);
    color.button_warning = c(s.status.warning.solid);
    color.button_warning_active = c(s.status.warning.active);
    color.button_warning_foreground = c(s.text.on_accent);
    color.button_warning_hover = c(s.status.warning.hover);
    color.group_box = c(s.fill.faint);
    color.group_box_foreground = c(s.text.primary);
    color.caret = c(s.text.primary);
    color.chart_1 = c(p.extras.blue_6.hsla());
    color.chart_2 = c(p.extras.cyan_6.hsla());
    color.chart_3 = c(p.extras.green_6.hsla());
    color.chart_4 = c(p.extras.orange_6.hsla());
    color.chart_5 = c(p.extras.purple_6.hsla());
    color.chart_bullish = c(p.extras.green_6.hsla());
    color.chart_bearish = c(p.extras.red_6.hsla());
    color.chart_grid = c(s.border.divider);
    color.danger = c(s.status.danger.solid);
    color.danger_active = c(s.status.danger.active);
    color.danger_foreground = c(s.text.on_accent);
    color.danger_hover = c(s.status.danger.hover);
    color.description_list_label = c(s.fill.faint);
    color.description_list_label_foreground = c(s.text.secondary);
    color.drag_border = c(s.accent.solid);
    color.drop_target = c(s.accent.subtle);
    color.foreground = c(s.text.primary);
    color.info = c(s.status.info.solid);
    color.info_active = c(s.status.info.active);
    color.info_foreground = c(s.text.on_accent);
    color.info_hover = c(s.status.info.hover);
    // 输入框、选择器、默认按钮的描边：antd `colorBorder`。
    color.input = c(s.border.default);
    color.link = c(s.accent.text);
    color.link_active = c(s.accent.text_active);
    color.link_hover = c(s.accent.text_hover);
    color.list = c(s.surface.panel);
    color.list_active = c(p.items.selected.hsla());
    color.list_active_border = c(s.accent.solid);
    color.list_even = c(s.fill.faint);
    color.list_head = c(s.fill.faint);
    color.list_hover = c(p.items.hover.hsla());
    // 搜索命中片段：与强调色文字同一色，避免默认蓝在深色主题里偏亮。
    color.list_highlight_foreground = c(s.accent.text);
    // 骨架、Kbd 底色。
    color.muted = c(s.fill.default);
    // gpui-component 拿它画占位符、禁用字和次要说明，取居中的 `colorTextTertiary`。
    color.muted_foreground = c(s.text.muted);
    color.popover = c(s.surface.overlay);
    color.popover_foreground = c(s.text.primary);
    color.primary = c(s.accent.solid);
    color.primary_active = c(s.accent.active);
    color.primary_foreground = c(s.text.on_accent);
    color.primary_hover = c(s.accent.hover);
    color.progress_bar = c(s.accent.solid);
    // 聚焦与展开时的边框：比常态描边深一档的中性色，不用主色（光晕在 `apply` 里关掉）。
    color.ring = c(s.text.faint);
    color.scrollbar = transparent;
    // 1.x OverlayScrollbars 的滑块：quaternary，悬停 tertiary。
    color.scrollbar_thumb = c(s.text.faint);
    color.scrollbar_thumb_hover = c(s.text.muted);
    color.secondary = c(s.fill.subtle);
    color.secondary_active = c(s.fill.strong);
    color.secondary_foreground = c(s.text.primary);
    color.secondary_hover = c(s.fill.default);
    color.selection = c(p.items.selected_hover.hsla());
    color.sidebar = c(s.surface.window);
    color.sidebar_accent = c(p.items.hover.hsla());
    color.sidebar_accent_foreground = c(s.text.primary);
    color.sidebar_border = c(s.border.subtle);
    color.sidebar_foreground = c(s.text.primary);
    color.sidebar_primary = c(s.accent.solid);
    color.sidebar_primary_foreground = c(s.text.on_accent);
    color.skeleton = c(s.fill.default);
    // antd Slider：轨道 `colorPrimaryBorder`，手柄 `colorBgElevated`。
    color.slider_bar = c(s.accent.border);
    color.slider_thumb = c(s.surface.raised);
    color.success = c(s.status.success.solid);
    color.success_foreground = c(s.text.on_accent);
    color.success_hover = c(s.status.success.hover);
    color.success_active = c(s.status.success.active);
    // antd Switch：关闭时轨道 `colorTextQuaternary`，手柄 `colorWhite`。
    color.switch = c(s.text.faint);
    color.switch_thumb = c(s.white);
    // antd Segmented：轨道 `colorBgLayout`，选中项 `colorBgElevated`，未选中字色 `colorTextSecondary`。
    color.tab = transparent;
    color.tab_active = c(s.surface.raised);
    color.tab_active_foreground = c(s.text.primary);
    color.tab_bar = c(s.surface.panel);
    color.tab_bar_segmented = c(s.surface.window);
    color.tab_foreground = c(s.text.secondary);
    color.table = c(s.surface.panel);
    color.table_active = c(p.items.selected.hsla());
    color.table_active_border = c(s.accent.solid);
    color.table_even = c(s.fill.faint);
    color.table_head = c(s.fill.faint);
    color.table_head_foreground = c(s.text.primary);
    color.table_foot = c(s.fill.faint);
    color.table_foot_foreground = c(s.text.primary);
    color.table_hover = c(s.fill.faint);
    color.table_row_border = c(s.border.subtle);
    color.title_bar = c(s.surface.panel);
    color.title_bar_border = c(s.border.subtle);
    color.status_bar = c(s.surface.panel);
    color.status_bar_border = c(s.border.subtle);
    color.warning = c(s.status.warning.solid);
    color.warning_active = c(s.status.warning.active);
    color.warning_hover = c(s.status.warning.hover);
    color.warning_foreground = c(s.text.on_accent);
    // 弹窗遮罩：antd `colorBgMask`。
    color.overlay = c(s.surface.mask);
    color.window_border = c(s.border.default);
    color.red = c(p.extras.red_6.hsla());
    color.red_light = c(p.extras.red_1.hsla());
    color.green = c(p.extras.green_6.hsla());
    color.green_light = c(p.extras.green_1.hsla());
    color.blue = c(p.extras.blue_6.hsla());
    color.blue_light = c(p.extras.blue_1.hsla());
    color.yellow = c(p.extras.yellow_6.hsla());
    color.yellow_light = c(p.extras.yellow_1.hsla());
    color.magenta = c(p.extras.magenta_6.hsla());
    color.magenta_light = c(p.extras.magenta_1.hsla());
    color.cyan = c(p.extras.cyan_6.hsla());
    color.cyan_light = c(p.extras.cyan_1.hsla());

    color
}
