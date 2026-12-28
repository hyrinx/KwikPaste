use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, FocusHandle, Global, Hsla, Image,
    ImageSource, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, ParentElement as _,
    Pixels, Rems, Render, Role, ScrollAnchor, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
    WindowControlArea, WindowOptions, div, img, prelude::FluentBuilder as _, px, rems, size,
};
use kwikpaste_core::{
    CoreEvent, StorageLocation, app_ids,
    backup::{self, BackupContainerMode, BackupExportMode, BackupImportStrategy, BackupScope},
    clipboard::TagKind,
    db::overview::{ClearScope, ContentCategory},
    ops::{PreferenceDirectory, StorageOverview},
    readable_export::{ExportFormat, ExportOptions, ExportPreview},
    settings::Settings,
    settings::paths::SettingKey,
    settings::{
        CaptureKind, Content, CopySoundTone, GroupBarEntry, ItemAction, MouseAction, MouseKey,
        RetentionRule, RetentionUnit, SettingsDelta, SmoothScroll,
    },
    sync::LanSyncState,
};
use kwikpaste_ui::{
    Button, Checkbox, ConfirmSpec, DialogSpec, Icon, IconName, Input, KpStyled as _, NumberInput,
    NumberInputState, ScrollArea, Select, SelectOption, SelectState, Slider, SliderState, Switch,
    TextInput, TooltipExt as _, form_dialog,
    theme::{self, SemanticTokens, TextSize, px_rems, radius, space},
    toast::{self, Toast},
};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{
    icons::PrefIcon,
    schema::{self, Control, PermissionKind, Setting, TabId},
    sortable, text, values,
};
use crate::{
    clipboard::{self, source::ClipboardSource, view::image_cache::KpImageCache},
    core_host, i18n,
    platform::{core_events, hotkey},
};

use checklist::normalized_order;
use export::ExportKind;
pub(crate) use import::backup_confirmation_required;
pub(crate) use lifecycle::{bring_window_to_front, logo, recall_window};
pub(super) use lifecycle::{open, open_import};
pub(super) use options::select_options;
use options::*;
use retention_rule::{CaptureOrderDrag, CaptureOrderPreview, reorder_capture_kinds};
pub(crate) use search::search_matches;
pub(super) use shortcut_rules::shortcut_path;
use shortcut_rules::*;
pub(crate) use shortcut_rules::{
    shortcut_conflicts, shortcut_conflicts_with_settings, shortcut_from_keystroke,
    shortcut_recorder_button,
};
pub(super) use source_apps::app_matches_query;
use source_apps::{SourceAppsDialog, add_app_button};
use widgets::*;
pub(super) use widgets::{
    double_tap_controls, double_tap_side_dropdown, row_frame, row_label,
    row_with_shortcut_feedback, shortcut_select_width,
};

mod auto_group;
mod capture;
mod category_tags;
mod checklist;
pub(super) mod choices;
mod cleanup;
mod custom_rules;
mod export;
mod extensions;
mod feedback;
mod group_bar_layout;
mod image_text;
mod import;
mod lan_sync;
mod lifecycle;
mod navigation;
mod ocr_engine;
mod options;
mod overview;
mod remote_sync;
mod retention_rule;
mod screenshot;
mod search;
mod settings_page;
mod shortcut_page;
mod shortcut_rules;
mod source_app_merge;
mod source_apps;
mod state;
mod storage;
mod sync_ui;
mod translate;
mod wetype;
mod widgets;

/// 记录设置行是否在本次键盘操作中刚获得焦点。手动滚动时不抢回视口。
struct RowFocus {
    handle: FocusHandle,
    inside: Cell<bool>,
}

impl RowFocus {
    fn new(cx: &App) -> Rc<Self> {
        Rc::new(Self {
            handle: cx.focus_handle(),
            inside: Cell::new(false),
        })
    }
}

struct Preferences {
    tab: TabId,
    /// 每个分组的更多选项展开状态，仅在此窗口存活期间保留。
    advanced_expanded: std::collections::HashSet<&'static str>,
    /// 每个侧栏分类当前选中的页签下标；同步页由 `remote.view` 决定。
    sections: [usize; TabId::COUNT],
    row_focus: RefCell<std::collections::HashMap<&'static str, Rc<RowFocus>>>,
    /// 各详情复用独立滚动区，返回时主列表的浏览位置不变。
    settings_detail: Option<&'static str>,
    detail_scroll: ScrollHandle,
    highlighted: Option<(&'static str, Instant)>,
    search_query: SharedString,
    search_scroll: ScrollHandle,
    search_selected: usize,
    sidebar_scroll: ScrollHandle,
    reveal_sidebar_tab: bool,
    search_expanded: bool,
    setting_anchors: std::collections::HashMap<&'static str, ScrollAnchor>,
    sidebar_collapsed: bool,
    /// 窄窗里临时展开的导航不写回偏好，选中页面或拉宽窗口时收起。
    narrow_sidebar_open: bool,
    sidebar_transition: Option<navigation::SidebarTransition>,
    settings: Settings,
    window_handle: AnyWindowHandle,
    changes: cleanup::Changes,
    search: TextInput,
    _subscriptions: Vec<Subscription>,
    language: SelectState,
    selects: std::collections::HashMap<&'static str, SelectState>,
    /// 下拉选项文字所用的语言；切换语言后重新填一遍。
    options_language: i18n::Language,
    number_inputs: std::collections::HashMap<&'static str, NumberInputState>,
    sliders: std::collections::HashMap<&'static str, SliderState>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    recording: Option<&'static str>,
    /// 快捷键页打开的二级页（设置项 id）。
    shortcut_detail: Option<&'static str>,
    shortcut_scroll: ScrollHandle,
    /// 正在录制的剪贴板窗口内按键。
    recording_panel: Option<kwikpaste_core::settings::PanelAction>,
    /// 录到的按键已被占用，等用户选择取消或改用到这里。
    shortcut_conflict: Option<shortcut_page::ShortcutConflict>,
    storage_overview: Option<StorageOverview>,
    storage_failed: bool,
    storage_load: Option<gpui::Task<()>>,
    storage_location: Option<StorageLocation>,
    storage_migrating: bool,
    lan_state: Option<LanSyncState>,
    lan_ui: lan_sync::LanUi,
    /// 同一窗口内仅保留一次目录拉取，列表和重试按钮共用加载状态。
    extensions_refreshing: bool,
    /// 展开的扩展说明或模型列表。
    extensions_expanded: std::collections::HashSet<String>,
    /// 侧栏二级菜单打开的扩展页（扩展 id）；只在扩展分类下有值。
    extension_page: Option<String>,
    /// 侧栏「扩展」下的二级菜单是否展开：默认收起，进入扩展分类时展开，箭头随时切换。
    extension_nav_open: bool,
    /// 图片文字识别的计数（采集页状态行），打开窗口和收到 `OcrChanged` 时刷新。
    ocr_status: Option<kwikpaste_core::OcrStatus>,
    ocr_refresh: u64,
    /// 系统的识别能力；只在开着识别时探测。
    ocr_support: Option<kwikpaste_core::OcrSupport>,
    lan_name: TextInput,
    /// 扩展页里翻译设置的控件。
    translate: translate::TranslateControls,
    lan_max_image: NumberInputState,
    /// 同步页顶部的切换和远程同步的控件。
    remote: remote_sync::RemoteControls,
    icons: gpui::Entity<KpImageCache>,
    /// 全部分组：自动归组规则显示分组名用，分组变化时刷新。
    groups: Vec<kwikpaste_core::presenter::ClipboardGroup>,
    /// 自动归组规则行显示应用名用；有规则时打开窗口取一次，编辑规则时更新。
    auto_group_apps: Vec<kwikpaste_core::ops::ClipboardAppView>,
    /// 收录换行合并与来源排除内嵌的应用选择列表（实时进程 + 数据库已知应用）。
    all_apps: Vec<kwikpaste_core::ops::ClipboardAppView>,
    /// 实时检测到的运行中应用；渲染停用规则时再并入 settings 中已勾选的项。
    running_apps: Vec<kwikpaste_core::ops::ClipboardAppView>,
    pause_apps_search: TextInput,
    _pause_apps_search_subscription: Subscription,
    /// 分类标签颜色输入框，按标签种类索引。
    tag_colors: std::collections::HashMap<TagKind, TextInput>,
    /// 「分组」页签的内置与自定义分组双列面板。
    group_bar_layout: Option<gpui::Entity<group_bar_layout::GroupBarLayout>>,
    /// 计划任务状态的缓存快照（开机自启、管理员启动），只在打开窗口与切换开关时刷新，
    /// 渲染路径不再同步拉起 `schtasks`。
    auto_start_registered: bool,
    run_as_admin_registered: bool,
    /// 「来源归并」页的左右两栏数据；默认全部组收起。
    source_app_merge_view: Option<kwikpaste_core::ops::SourceAppMergeView>,
    source_app_merge_loading: bool,
    /// 请求代次：只应用最新一次拉取结果，避免并发查询乱序覆盖。
    source_app_merge_generation: u64,
    /// 上一帧是否停留在该页；每次重新进入都刷新数据（期间可能有新来源入库）。
    source_app_merge_visible: bool,
    source_app_expanded: std::collections::HashSet<String>,
}
impl Preferences {
    /// 当前页签栏的选中下标；同步页的局域网/远程视图也归到同一口径。
    fn current_section(&self) -> usize {
        if self.tab == TabId::Sync {
            usize::from(self.remote.view == remote_sync::SyncView::Remote)
        } else {
            self.sections[self.tab.index()]
        }
    }

    /// 记录指定侧栏分类的页签下标；同步页由 `remote.view` 决定，不写这里。
    fn set_section(&mut self, tab: TabId, index: usize) {
        if tab != TabId::Sync {
            self.sections[tab.index()] = index;
        }
    }
}

impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.relabel_options(window, cx);
        let source_app_merge_active = self.tab == TabId::Data
            && schema::tabs()
                .iter()
                .find(|tab| tab.id == TabId::Data)
                .and_then(|tab| tab.sections.get(self.sections[TabId::Data.index()]))
                .is_some_and(|section| section.id == "sourceAppMerge");
        if source_app_merge_active
            && !self.source_app_merge_loading
            && !self.source_app_merge_visible
        {
            self.refresh_source_app_merges(cx);
        }
        self.source_app_merge_visible = source_app_merge_active;
        div()
            .size_full()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::search_key))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // 下拉框、弹框自己处理的 Esc 不会传到这里；录制快捷键时 Esc 只取消录制，
                // 快捷键二级页里 Esc 先关掉冲突提示，再回到列表。
                if this.search.is_focused(window, cx) || !this.search_query.trim().is_empty() {
                    return;
                }
                if this.recording_panel.is_some() {
                    this.capture_panel_shortcut(event, window, cx);
                    return;
                }
                if this.recording.is_none()
                    && event.keystroke.key.eq_ignore_ascii_case("escape")
                    && !event.keystroke.modifiers.modified()
                {
                    if this.tab == TabId::Sync
                        && match this.remote.view {
                            remote_sync::SyncView::Lan => this.close_lan_panel(window, cx),
                            remote_sync::SyncView::Remote => this.close_remote_panel(window, cx),
                        }
                    {
                        return;
                    }
                    if this.shortcut_conflict.take().is_some() {
                        cx.notify();
                    } else if this.shortcut_detail.is_some()
                        || this.settings_detail.is_some()
                        || this.extension_page.is_some()
                    {
                        this.close_settings_detail(window, cx);
                    } else {
                        if this.prepare_close(window, cx) {
                            // 提交事件要在窗口还在时送达，关窗排在它后面。
                            cx.defer_in(window, |_, window, _| window.remove_window());
                        }
                    }
                    return;
                }
                this.capture_shortcut(event, window, cx);
            }))
            .flex()
            .overflow_hidden()
            .when(
                !crate::platform::material::current(cx).is_translucent(),
                |root| root.bg(theme::semantic(cx).surface.window),
            )
            .text_color(theme::semantic(cx).text.primary)
            .child(self.render_sidebar(window, cx))
            .child(self.render_page(window, cx))
    }
}

#[cfg(test)]
mod tests;
