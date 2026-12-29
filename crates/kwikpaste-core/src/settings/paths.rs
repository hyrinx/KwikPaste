//! 设置项的点分路径，与 `settings.json` 的 camelCase 键一一对应。
//!
//! 宿主收到 [`crate::CoreEvent::SettingsUpdated`] 后用 [`super::SettingsDelta::touches`] 判断要不要重排列表、
//! 重注册快捷键等；路径写成常量，界面各处共用，不在调用处手拼字符串。

/// 离线模式（`General::offline_mode`）。
pub const OFFLINE_MODE: &str = "general.offlineMode";

/// 用户定义的文本正则规则。
pub const CUSTOM_RULES: &str = "clipboard.customRules";

/// 文本摘要最多显示行数（`Display::text_max_lines`）。
pub const TEXT_MAX_LINES: &str = "clipboard.display.textMaxLines";
/// 图片卡片显示高度上限（`Display::image_max_height`）。
pub const IMAGE_MAX_HEIGHT: &str = "clipboard.display.imageMaxHeight";
/// 列表样式：卡片或贴边（`Display::list_style`）。
pub const LIST_STYLE: &str = "clipboard.display.listStyle";
/// 面板布局：单栏或双栏（`Display::layout`）。
pub const LAYOUT: &str = "clipboard.display.layout";
/// 列表疏密（`Display::density`）。
pub const DENSITY: &str = "clipboard.display.density";
/// 自定义疏密下的各项尺寸（`Display::custom_layout`）。
pub const CUSTOM_LAYOUT: &str = "clipboard.display.customLayout";
/// 文件记录最多显示的条目数（`Display::file_max_count`）。
pub const FILE_MAX_COUNT: &str = "clipboard.display.fileMaxCount";
/// 文本记录下方的快捷信息（`Display::quick_snippets`）。
pub const QUICK_SNIPPETS: &str = "clipboard.display.quickSnippets";
/// 快捷信息及预览文字按类型着色（`Display::quick_snippet_colors`）。
pub const QUICK_SNIPPET_COLORS: &str = "clipboard.display.quickSnippetColors";
/// 卡片分类标签的显隐与自定义颜色（`Clipboard::category_tags`）。
pub const CATEGORY_TAGS: &str = "clipboard.categoryTags";
/// 分类标签的自定义颜色（`CategoryTags::colors`）。
pub const CATEGORY_TAGS_COLORS: &str = "clipboard.categoryTags.colors";
/// 分类标签不使用底色的集合（`CategoryTags::plain`）。
pub const CATEGORY_TAGS_PLAIN: &str = "clipboard.categoryTags.plain";
/// 打开剪贴板窗口时回到列表顶部（`Window::scroll_to_top_on_open`）。
pub const SCROLL_TO_TOP_ON_OPEN: &str = "clipboard.window.scrollToTopOnOpen";
/// 打开剪贴板窗口时保持上次的范围、分类与分组选择（`Window::remember_filter_on_open`）。
pub const REMEMBER_FILTER_ON_OPEN: &str = "clipboard.window.rememberFilterOnOpen";
/// 界面动画总开关（`Appearance::motion`）。
pub const MOTION: &str = "appearance.motion";
/// 鼠标键位到动作的统一绑定表（`Content::mouse_bindings`）。
pub const MOUSE_BINDINGS: &str = "clipboard.content.mouseBindings";
/// 历史列表默认排序（`Content::sort`）。
pub const SORT: &str = "clipboard.content.sort";
/// 粘贴图片到桌面或资源管理器时自动作为文件（`Content::paste_image_as_file`）。
pub const PASTE_IMAGE_AS_FILE: &str = "clipboard.content.pasteImageAsFile";

/// 通用。
/// 托盘图标显隐（`General::tray_icon`）。
pub const TRAY_ICON: &str = "general.trayIcon";
/// 托盘单击行为（`General::tray_click`）。
pub const TRAY_CLICK: &str = "general.trayClick";
/// macOS 菜单栏图标显隐（`General::dock_icon`）。
pub const DOCK_ICON: &str = "general.dockIcon";

/// 快捷键。
/// 面板内的按键覆盖（`Shortcuts::panel`）。
pub const SHORTCUTS_PANEL: &str = "shortcuts.panel";
/// 唤起剪贴板窗口（`Shortcuts::open_clipboard`）。
pub const OPEN_CLIPBOARD: &str = "shortcuts.openClipboard";
/// 双击修饰键配置（`DoubleTap`）。
pub const DOUBLE_TAP: &str = "shortcuts.doubleTap";
/// 双击修饰键（`DoubleTap::key`）。
pub const DOUBLE_TAP_KEY: &str = "shortcuts.doubleTap.key";
/// 双击鼠标侧键（`DoubleTap::side`）。
pub const DOUBLE_TAP_SIDE: &str = "shortcuts.doubleTap.side";
/// 用 Win+V 替代系统剪贴板历史（`Shortcuts::win_v`）。
pub const WIN_V: &str = "shortcuts.winV";
/// 纯文本粘贴快捷键（`Shortcuts::paste_plain`）。
pub const SHORTCUTS_PASTE_PLAIN: &str = "shortcuts.pastePlain";
/// 截图 OCR 快捷键（`Shortcuts::screenshot_ocr`）。
pub const SCREENSHOT_OCR: &str = "shortcuts.screenshotOcr";
/// 截图翻译快捷键（`Shortcuts::screenshot_translate`）。
pub const SCREENSHOT_TRANSLATE: &str = "shortcuts.screenshotTranslate";
/// 数字快速粘贴（`QuickPaste`）。
pub const QUICK_PASTE: &str = "shortcuts.quickPaste";
/// 数字快速粘贴修饰键（`QuickPaste::modifiers`）。
pub const QUICK_PASTE_MODIFIERS: &str = "shortcuts.quickPaste.modifiers";
/// 打开偏好设置快捷键（`Shortcuts::open_preference`）。
pub const OPEN_PREFERENCE: &str = "shortcuts.openPreference";
/// 全屏时停用监听（`Shortcuts::pause_in_fullscreen`）。
pub const PAUSE_IN_FULLSCREEN: &str = "shortcuts.pauseInFullscreen";
/// 停用监听的应用列表（`Shortcuts::pause_app_ids`）。
pub const PAUSE_APP_IDS: &str = "shortcuts.pauseAppIds";

/// 外观与符号。
/// 明暗主题（`Appearance::theme`）。
pub const THEME: &str = "appearance.theme";
/// 窗口材质（`Appearance::material`）。
pub const MATERIAL: &str = "appearance.material";
/// 界面语言（`Appearance::language`）。
pub const LANGUAGE: &str = "appearance.language";
/// 文字大小（`Appearance::text_size`）。
pub const TEXT_SIZE: &str = "appearance.textSize";
/// 表情格子描边（`Symbols::emoji.cell_stroke`）。
pub const EMOJI_CELL_STROKE: &str = "symbols.emoji.cellStroke";

/// 窗口。
/// 列表平滑滚动档位（`Window::smooth_scroll`）。
pub const SMOOTH_SCROLL: &str = "clipboard.window.smoothScroll";
/// 窗口打开位置（`Window::position`）。
pub const WINDOW_POSITION: &str = "clipboard.window.position";
/// 打开时选中范围（`Window::select_range_on_open`）。
pub const SELECT_RANGE_ON_OPEN: &str = "clipboard.window.selectRangeOnOpen";
/// 打开时选中的分类（`Window::select_category_on_open`）。
pub const SELECT_CATEGORY_ON_OPEN: &str = "clipboard.window.selectCategoryOnOpen";
/// 打开时选中的自定义分组（`Window::select_group_on_open`）。
pub const SELECT_GROUP_ON_OPEN: &str = "clipboard.window.selectGroupOnOpen";

/// 列表布局。
/// 自定义疏密的条目间距（`CustomLayout::item_gap`）。
pub const CUSTOM_LAYOUT_ITEM_GAP: &str = "clipboard.display.customLayout.itemGap";
/// 自定义疏密的纵向内边距（`CustomLayout::padding_y`）。
pub const CUSTOM_LAYOUT_PADDING_Y: &str = "clipboard.display.customLayout.paddingY";
/// 自定义疏密下显示头部行（`CustomLayout::header_row`）。
pub const CUSTOM_LAYOUT_HEADER_ROW: &str = "clipboard.display.customLayout.headerRow";

/// 内容与鼠标绑定。
/// 卡片悬停快捷动作（`Content::item_actions`）。
pub const ITEM_ACTIONS: &str = "clipboard.content.itemActions";
/// 悬停快捷动作的顺序（`Content::item_action_order`）。
pub const ITEM_ACTION_ORDER: &str = "clipboard.content.itemActionOrder";
/// 复制动作的鼠标键位（`Content::mouse_bindings.copy`）。
pub const MOUSE_BINDING_COPY: &str = "clipboard.content.mouseBindings.copy";
/// 唤起面板动作的鼠标键位（`Content::mouse_bindings.open_clipboard`）。
pub const MOUSE_BINDING_OPEN_CLIPBOARD: &str = "clipboard.content.mouseBindings.openClipboard";
/// 粘贴动作的鼠标键位（`Content::mouse_bindings.paste`）。
pub const MOUSE_BINDING_PASTE: &str = "clipboard.content.mouseBindings.paste";
/// 复制时默认仅纯文本（`Content::copy_plain`）。
pub const COPY_PLAIN: &str = "clipboard.content.copyPlain";
/// 复制后隐藏窗口（`Content::copy_then_hide_window`）。
pub const COPY_THEN_HIDE_WINDOW: &str = "clipboard.content.copyThenHideWindow";
/// 粘贴时默认仅纯文本（`Content::paste_plain`）。
pub const CONTENT_PASTE_PLAIN: &str = "clipboard.content.pastePlain";
/// 粘贴后隐藏窗口（`Content::paste_then_hide_window`）。
pub const PASTE_THEN_HIDE_WINDOW: &str = "clipboard.content.pasteThenHideWindow";
/// 剪贴板清空后恢复上一条历史（`Content::restore_last_on_empty`）。
pub const RESTORE_LAST_ON_EMPTY: &str = "clipboard.content.restoreLastOnEmpty";
/// 粘贴文件为路径（`Content::paste_files_as_path`）。
pub const PASTE_FILES_AS_PATH: &str = "clipboard.content.pasteFilesAsPath";
/// 悬停时显示原内容预览（`Content::show_original_preview`）。
pub const SHOW_ORIGINAL_PREVIEW: &str = "clipboard.content.showOriginalPreview";
/// 重新使用记录时刷新使用时间（`Content::update_on_reuse`）。
pub const UPDATE_ON_REUSE: &str = "clipboard.content.updateOnReuse";
/// 全部视图隐藏收藏项（`Content::hide_favorites_in_all`）。
pub const HIDE_FAVORITES_IN_ALL: &str = "clipboard.content.hideFavoritesInAll";
/// 自动收藏备注记录（`Content::auto_favorite`）。
pub const AUTO_FAVORITE: &str = "clipboard.content.autoFavorite";
/// 删除前确认（`Content::delete_confirm`）。
pub const DELETE_CONFIRM: &str = "clipboard.content.deleteConfirm";
/// 允许删除收藏项（`Content::delete_favorite_items`）。
pub const DELETE_FAVORITE_ITEMS: &str = "clipboard.content.deleteFavoriteItems";
/// 删除收藏项前确认（`Content::delete_favorite_confirm`）。
pub const DELETE_FAVORITE_CONFIRM: &str = "clipboard.content.deleteFavoriteConfirm";
/// 仅在收藏分组允许删除收藏项（`Content::delete_favorite_items_only_in_favorite_group`）。
pub const DELETE_FAVORITE_ITEMS_ONLY_IN_FAVORITE_GROUP: &str =
    "clipboard.content.deleteFavoriteItemsOnlyInFavoriteGroup";
/// 允许删除置顶项（`Content::delete_pinned_items`）。
pub const DELETE_PINNED_ITEMS: &str = "clipboard.content.deletePinnedItems";
/// 删除置顶项前确认（`Content::delete_pinned_confirm`）。
pub const DELETE_PINNED_CONFIRM: &str = "clipboard.content.deletePinnedConfirm";

/// 复制与粘贴提示音。
/// 复制提示音开关（`Feedback::copy_sound`）。
pub const COPY_SOUND: &str = "clipboard.feedback.copySound";
/// 复制提示音自定义文件名（`Feedback::copy_sound_file`）。
pub const COPY_SOUND_FILE: &str = "clipboard.feedback.copySoundFile";
/// 复制提示音导入时的原始路径（`Feedback::copy_sound_source`）。
pub const COPY_SOUND_SOURCE: &str = "clipboard.feedback.copySoundSource";
/// 复制提示音音色（`Feedback::copy_sound_tone`）。
pub const COPY_SOUND_TONE: &str = "clipboard.feedback.copySoundTone";
/// 复制提示音音量（`Feedback::copy_sound_volume`）。
pub const COPY_SOUND_VOLUME: &str = "clipboard.feedback.copySoundVolume";
/// 粘贴提示音开关（`Feedback::paste_sound`）。
pub const PASTE_SOUND: &str = "clipboard.feedback.pasteSound";
/// 粘贴提示音自定义文件名（`Feedback::paste_sound_file`）。
pub const PASTE_SOUND_FILE: &str = "clipboard.feedback.pasteSoundFile";
/// 粘贴提示音导入时的原始路径（`Feedback::paste_sound_source`）。
pub const PASTE_SOUND_SOURCE: &str = "clipboard.feedback.pasteSoundSource";
/// 粘贴提示音音色（`Feedback::paste_sound_tone`）。
pub const PASTE_SOUND_TONE: &str = "clipboard.feedback.pasteSoundTone";
/// 粘贴提示音音量（`Feedback::paste_sound_volume`）。
pub const PASTE_SOUND_VOLUME: &str = "clipboard.feedback.pasteSoundVolume";

/// 搜索与预览。
/// 打开时聚焦搜索框（`Search::default_focus`）。
pub const SEARCH_DEFAULT_FOCUS: &str = "clipboard.search.defaultFocus";
/// 隐藏时清空搜索（`Search::clear_on_hide`）。
pub const SEARCH_CLEAR_ON_HIDE: &str = "clipboard.search.clearOnHide";
/// 悬停预览开关（`Preview::hover_enabled`）。
pub const PREVIEW_HOVER_ENABLED: &str = "clipboard.preview.hoverEnabled";
/// 悬停预览延迟（`Preview::hover_delay_ms`）。
pub const PREVIEW_HOVER_DELAY_MS: &str = "clipboard.preview.hoverDelayMs";
/// 空格预览开关（`Preview::space_enabled`）。
pub const PREVIEW_SPACE_ENABLED: &str = "clipboard.preview.spaceEnabled";
/// 文本预览方式（`Preview::text_view`）。
pub const PREVIEW_TEXT_VIEW: &str = "clipboard.preview.textView";
/// 预览与窗口间距（`Preview::gap`）。
pub const PREVIEW_GAP: &str = "clipboard.preview.gap";

/// 收录与隐私。
/// 收录格式总开关（`Clipboard::capture`）。
pub const CAPTURE: &str = "clipboard.capture";
/// 收录格式优先级（`Capture::order`）。
pub const CAPTURE_ORDER: &str = "clipboard.capture.order";
/// 收录文本大小上限（`Capture::max_text_mb`）。
pub const CAPTURE_MAX_TEXT_MB: &str = "clipboard.capture.maxTextMb";
/// 收录图片大小上限（`Capture::max_image_mb`）。
pub const CAPTURE_MAX_IMAGE_MB: &str = "clipboard.capture.maxImageMb";
/// 换行合并的应用列表（`Capture::merge_lines_app_ids`）。
pub const CAPTURE_MERGE_LINES_APP_IDS: &str = "clipboard.capture.mergeLinesAppIds";
/// 来源排除的应用列表（`Filters::excluded_app_ids`）。
pub const EXCLUDED_APP_IDS: &str = "clipboard.filters.excludedAppIds";
/// 收录敏感内容（`Sensitive::collect_secrets`）。
pub const COLLECT_SECRETS: &str = "clipboard.sensitive.collectSecrets";
/// 脱敏敏感内容（`Sensitive::redact_secrets`）。
pub const REDACT_SECRETS: &str = "clipboard.sensitive.redactSecrets";

/// 分组与历史。
/// 来源自动分组规则（`Clipboard::auto_group_rules`）。
pub const AUTO_GROUP_RULES: &str = "clipboard.autoGroupRules";
/// 历史保留时长（`History::retention`）。
pub const RETENTION: &str = "clipboard.history.retention";
/// 历史保留时长的数量（`Retention::value`）。
pub const RETENTION_VALUE: &str = "clipboard.history.retention.value";
/// 历史保留时长的单位（`Retention::unit`）。
pub const RETENTION_UNIT: &str = "clipboard.history.retention.unit";
/// 历史最大条数（`History::max_count`）。
pub const HISTORY_MAX_COUNT: &str = "clipboard.history.maxCount";
/// 按内容类型清理的规则（`History::rules`）。
pub const HISTORY_RULES: &str = "clipboard.history.rules";
/// 本地存储上限（`History::storage_limit_mb`）。
pub const STORAGE_LIMIT_MB: &str = "clipboard.history.storageLimitMb";
/// 达到存储上限后的动作（`History::storage_limit_action`）。
pub const STORAGE_LIMIT_ACTION: &str = "clipboard.history.storageLimitAction";

/// 偏好页设置项的路径键；每个变体指向 `settings.json` 里一个真实存在的键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingKey {
    AutoFavorite,
    AutoGroupRules,
    Capture,
    CaptureMaxImageMb,
    CaptureMaxTextMb,
    CaptureMergeLinesAppIds,
    CaptureOrder,
    CategoryTags,
    CollectSecrets,
    ContentPastePlain,
    CopyPlain,
    CopySound,
    CopySoundFile,
    CopySoundSource,
    CopySoundTone,
    CopySoundVolume,
    CopyThenHideWindow,
    CustomLayoutHeaderRow,
    CustomLayoutItemGap,
    CustomLayoutPaddingY,
    CustomRules,
    DeleteConfirm,
    DeleteFavoriteConfirm,
    DeleteFavoriteItems,
    DeleteFavoriteItemsOnlyInFavoriteGroup,
    DeletePinnedConfirm,
    DeletePinnedItems,
    Density,
    DockIcon,
    DoubleTapKey,
    DoubleTapSide,
    EmojiCellStroke,
    ExcludedAppIds,
    FileMaxCount,
    HideFavoritesInAll,
    HistoryMaxCount,
    HistoryRules,
    ImageMaxHeight,
    ItemActions,
    Language,
    Layout,
    ListStyle,
    Material,
    Motion,
    MouseBindingCopy,
    MouseBindingPaste,
    OfflineMode,
    OpenClipboard,
    OpenPreference,
    PasteFilesAsPath,
    PasteImageAsFile,
    PasteSound,
    PasteSoundFile,
    PasteSoundSource,
    PasteSoundTone,
    PasteSoundVolume,
    PasteThenHideWindow,
    PauseAppIds,
    PauseInFullscreen,
    PreviewGap,
    PreviewHoverDelayMs,
    PreviewHoverEnabled,
    PreviewSpaceEnabled,
    PreviewTextView,
    QuickPasteModifiers,
    QuickSnippets,
    QuickSnippetColors,
    RedactSecrets,
    RememberFilterOnOpen,
    RestoreLastOnEmpty,
    Retention,
    ScreenshotOcr,
    ScreenshotTranslate,
    ScrollToTopOnOpen,
    SearchClearOnHide,
    SearchDefaultFocus,
    SelectCategoryOnOpen,
    SelectGroupOnOpen,
    SelectRangeOnOpen,
    ShortcutsPastePlain,
    ShowOriginalPreview,
    SmoothScroll,
    Sort,
    StorageLimitAction,
    StorageLimitMb,
    TextMaxLines,
    TextSize,
    Theme,
    TrayClick,
    TrayIcon,
    UpdateOnReuse,
    WindowPosition,
    WinV,
}

impl SettingKey {
    /// 偏好页引用的全部设置键。
    pub const ALL: &[Self] = &[
        Self::AutoFavorite,
        Self::AutoGroupRules,
        Self::Capture,
        Self::CaptureMaxImageMb,
        Self::CaptureMaxTextMb,
        Self::CaptureMergeLinesAppIds,
        Self::CaptureOrder,
        Self::CategoryTags,
        Self::CollectSecrets,
        Self::ContentPastePlain,
        Self::CopyPlain,
        Self::CopySound,
        Self::CopySoundFile,
        Self::CopySoundSource,
        Self::CopySoundTone,
        Self::CopySoundVolume,
        Self::CopyThenHideWindow,
        Self::CustomLayoutHeaderRow,
        Self::CustomLayoutItemGap,
        Self::CustomLayoutPaddingY,
        Self::CustomRules,
        Self::DeleteConfirm,
        Self::DeleteFavoriteConfirm,
        Self::DeleteFavoriteItems,
        Self::DeleteFavoriteItemsOnlyInFavoriteGroup,
        Self::DeletePinnedConfirm,
        Self::DeletePinnedItems,
        Self::Density,
        Self::DockIcon,
        Self::DoubleTapKey,
        Self::DoubleTapSide,
        Self::EmojiCellStroke,
        Self::ExcludedAppIds,
        Self::FileMaxCount,
        Self::HideFavoritesInAll,
        Self::HistoryMaxCount,
        Self::HistoryRules,
        Self::ImageMaxHeight,
        Self::ItemActions,
        Self::Language,
        Self::Layout,
        Self::ListStyle,
        Self::Material,
        Self::Motion,
        Self::MouseBindingCopy,
        Self::MouseBindingPaste,
        Self::OfflineMode,
        Self::OpenClipboard,
        Self::OpenPreference,
        Self::PasteFilesAsPath,
        Self::PasteImageAsFile,
        Self::PasteSound,
        Self::PasteSoundFile,
        Self::PasteSoundSource,
        Self::PasteSoundTone,
        Self::PasteSoundVolume,
        Self::PasteThenHideWindow,
        Self::PauseAppIds,
        Self::PauseInFullscreen,
        Self::PreviewGap,
        Self::PreviewHoverDelayMs,
        Self::PreviewHoverEnabled,
        Self::PreviewSpaceEnabled,
        Self::PreviewTextView,
        Self::QuickPasteModifiers,
        Self::QuickSnippets,
        Self::QuickSnippetColors,
        Self::RedactSecrets,
        Self::RememberFilterOnOpen,
        Self::RestoreLastOnEmpty,
        Self::Retention,
        Self::ScreenshotOcr,
        Self::ScreenshotTranslate,
        Self::ScrollToTopOnOpen,
        Self::SearchClearOnHide,
        Self::SearchDefaultFocus,
        Self::SelectCategoryOnOpen,
        Self::SelectGroupOnOpen,
        Self::SelectRangeOnOpen,
        Self::ShortcutsPastePlain,
        Self::ShowOriginalPreview,
        Self::SmoothScroll,
        Self::Sort,
        Self::StorageLimitAction,
        Self::StorageLimitMb,
        Self::TextMaxLines,
        Self::TextSize,
        Self::Theme,
        Self::TrayClick,
        Self::TrayIcon,
        Self::UpdateOnReuse,
        Self::WindowPosition,
        Self::WinV,
    ];

    /// 对应 `settings.json` 的点分 camelCase 路径。
    pub const fn path(self) -> &'static str {
        match self {
            Self::AutoFavorite => AUTO_FAVORITE,
            Self::AutoGroupRules => AUTO_GROUP_RULES,
            Self::Capture => CAPTURE,
            Self::CaptureMaxImageMb => CAPTURE_MAX_IMAGE_MB,
            Self::CaptureMaxTextMb => CAPTURE_MAX_TEXT_MB,
            Self::CaptureMergeLinesAppIds => CAPTURE_MERGE_LINES_APP_IDS,
            Self::CaptureOrder => CAPTURE_ORDER,
            Self::CategoryTags => CATEGORY_TAGS,
            Self::CollectSecrets => COLLECT_SECRETS,
            Self::ContentPastePlain => CONTENT_PASTE_PLAIN,
            Self::CopyPlain => COPY_PLAIN,
            Self::CopySound => COPY_SOUND,
            Self::CopySoundFile => COPY_SOUND_FILE,
            Self::CopySoundSource => COPY_SOUND_SOURCE,
            Self::CopySoundTone => COPY_SOUND_TONE,
            Self::CopySoundVolume => COPY_SOUND_VOLUME,
            Self::CopyThenHideWindow => COPY_THEN_HIDE_WINDOW,
            Self::CustomLayoutHeaderRow => CUSTOM_LAYOUT_HEADER_ROW,
            Self::CustomLayoutItemGap => CUSTOM_LAYOUT_ITEM_GAP,
            Self::CustomLayoutPaddingY => CUSTOM_LAYOUT_PADDING_Y,
            Self::CustomRules => CUSTOM_RULES,
            Self::DeleteConfirm => DELETE_CONFIRM,
            Self::DeleteFavoriteConfirm => DELETE_FAVORITE_CONFIRM,
            Self::DeleteFavoriteItems => DELETE_FAVORITE_ITEMS,
            Self::DeleteFavoriteItemsOnlyInFavoriteGroup => {
                DELETE_FAVORITE_ITEMS_ONLY_IN_FAVORITE_GROUP
            }
            Self::DeletePinnedConfirm => DELETE_PINNED_CONFIRM,
            Self::DeletePinnedItems => DELETE_PINNED_ITEMS,
            Self::Density => DENSITY,
            Self::DockIcon => DOCK_ICON,
            Self::DoubleTapKey => DOUBLE_TAP_KEY,
            Self::DoubleTapSide => DOUBLE_TAP_SIDE,
            Self::EmojiCellStroke => EMOJI_CELL_STROKE,
            Self::ExcludedAppIds => EXCLUDED_APP_IDS,
            Self::FileMaxCount => FILE_MAX_COUNT,
            Self::HideFavoritesInAll => HIDE_FAVORITES_IN_ALL,
            Self::HistoryMaxCount => HISTORY_MAX_COUNT,
            Self::HistoryRules => HISTORY_RULES,
            Self::ImageMaxHeight => IMAGE_MAX_HEIGHT,
            Self::ItemActions => ITEM_ACTIONS,
            Self::Language => LANGUAGE,
            Self::Layout => LAYOUT,
            Self::ListStyle => LIST_STYLE,
            Self::Material => MATERIAL,
            Self::Motion => MOTION,
            Self::MouseBindingCopy => MOUSE_BINDING_COPY,
            Self::MouseBindingPaste => MOUSE_BINDING_PASTE,
            Self::OfflineMode => OFFLINE_MODE,
            Self::OpenClipboard => OPEN_CLIPBOARD,
            Self::OpenPreference => OPEN_PREFERENCE,
            Self::PasteFilesAsPath => PASTE_FILES_AS_PATH,
            Self::PasteImageAsFile => PASTE_IMAGE_AS_FILE,
            Self::PasteSound => PASTE_SOUND,
            Self::PasteSoundFile => PASTE_SOUND_FILE,
            Self::PasteSoundSource => PASTE_SOUND_SOURCE,
            Self::PasteSoundTone => PASTE_SOUND_TONE,
            Self::PasteSoundVolume => PASTE_SOUND_VOLUME,
            Self::PasteThenHideWindow => PASTE_THEN_HIDE_WINDOW,
            Self::PauseAppIds => PAUSE_APP_IDS,
            Self::PauseInFullscreen => PAUSE_IN_FULLSCREEN,
            Self::PreviewGap => PREVIEW_GAP,
            Self::PreviewHoverDelayMs => PREVIEW_HOVER_DELAY_MS,
            Self::PreviewHoverEnabled => PREVIEW_HOVER_ENABLED,
            Self::PreviewSpaceEnabled => PREVIEW_SPACE_ENABLED,
            Self::PreviewTextView => PREVIEW_TEXT_VIEW,
            Self::QuickPasteModifiers => QUICK_PASTE_MODIFIERS,
            Self::QuickSnippets => QUICK_SNIPPETS,
            Self::QuickSnippetColors => QUICK_SNIPPET_COLORS,
            Self::RedactSecrets => REDACT_SECRETS,
            Self::RememberFilterOnOpen => REMEMBER_FILTER_ON_OPEN,
            Self::RestoreLastOnEmpty => RESTORE_LAST_ON_EMPTY,
            Self::Retention => RETENTION,
            Self::ScreenshotOcr => SCREENSHOT_OCR,
            Self::ScreenshotTranslate => SCREENSHOT_TRANSLATE,
            Self::ScrollToTopOnOpen => SCROLL_TO_TOP_ON_OPEN,
            Self::SearchClearOnHide => SEARCH_CLEAR_ON_HIDE,
            Self::SearchDefaultFocus => SEARCH_DEFAULT_FOCUS,
            Self::SelectCategoryOnOpen => SELECT_CATEGORY_ON_OPEN,
            Self::SelectGroupOnOpen => SELECT_GROUP_ON_OPEN,
            Self::SelectRangeOnOpen => SELECT_RANGE_ON_OPEN,
            Self::ShortcutsPastePlain => SHORTCUTS_PASTE_PLAIN,
            Self::ShowOriginalPreview => SHOW_ORIGINAL_PREVIEW,
            Self::SmoothScroll => SMOOTH_SCROLL,
            Self::Sort => SORT,
            Self::StorageLimitAction => STORAGE_LIMIT_ACTION,
            Self::StorageLimitMb => STORAGE_LIMIT_MB,
            Self::TextMaxLines => TEXT_MAX_LINES,
            Self::TextSize => TEXT_SIZE,
            Self::Theme => THEME,
            Self::TrayClick => TRAY_CLICK,
            Self::TrayIcon => TRAY_ICON,
            Self::UpdateOnReuse => UPDATE_ON_REUSE,
            Self::WindowPosition => WINDOW_POSITION,
            Self::WinV => WIN_V,
        }
    }
}

impl AsRef<str> for SettingKey {
    fn as_ref(&self) -> &str {
        self.path()
    }
}

/// 改了就要重新排版列表的设置。
pub const LIST_LAYOUT: [&str; 8] = [
    LAYOUT,
    TEXT_MAX_LINES,
    IMAGE_MAX_HEIGHT,
    LIST_STYLE,
    DENSITY,
    CUSTOM_LAYOUT,
    FILE_MAX_COUNT,
    QUICK_SNIPPETS,
];

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::settings::{Settings, SettingsDelta};

    const ALL: [&str; 17] = [
        RESTORE_LAST_ON_EMPTY,
        CUSTOM_RULES,
        LAYOUT,
        TEXT_MAX_LINES,
        IMAGE_MAX_HEIGHT,
        LIST_STYLE,
        DENSITY,
        CUSTOM_LAYOUT,
        FILE_MAX_COUNT,
        QUICK_SNIPPETS,
        CATEGORY_TAGS,
        SCROLL_TO_TOP_ON_OPEN,
        REMEMBER_FILTER_ON_OPEN,
        MOTION,
        MOUSE_BINDINGS,
        SORT,
        PASTE_IMAGE_AS_FILE,
    ];

    fn pointer(path: &str) -> String {
        format!("/{}", path.replace('.', "/"))
    }

    /// 按路径建一个只改这一项的 patch，值取默认设置里的原值。
    fn patch_for(path: &str, value: Value) -> Value {
        path.rsplit('.')
            .fold(value, |inner, key| json!({ key: inner }))
    }

    /// 每个路径都对应设置文件里真实存在的键，改到它时 delta 能判断出来，改别处时不会误判。
    #[test]
    fn every_path_names_a_real_setting_and_is_seen_by_the_delta() {
        let defaults = serde_json::to_value(Settings::default()).unwrap();

        for path in ALL {
            let value = defaults
                .pointer(&pointer(path))
                .unwrap_or_else(|| panic!("{path} is not a settings key"))
                .clone();
            let delta = SettingsDelta::from_patch(&patch_for(path, value));

            assert!(delta.touches(path), "{path}");
            for other in ALL.iter().filter(|other| **other != path) {
                assert!(!delta.touches(other), "{path} should not touch {other}");
            }
        }
    }

    #[test]
    fn replacing_the_display_section_touches_every_layout_setting() {
        let delta = SettingsDelta::from_patch(&json!({"clipboard": {"display": null}}));

        for path in LIST_LAYOUT {
            assert!(delta.touches(path), "{path}");
        }
        assert!(!delta.touches(MOUSE_BINDINGS));
        assert!(SettingsDelta::replaced().touches(SCROLL_TO_TOP_ON_OPEN));
    }

    /// 偏好页的每个路径键都指向 `settings.json` 里真实存在的键。
    #[test]
    fn every_schema_path_names_a_real_setting() {
        let defaults = serde_json::to_value(Settings::default()).unwrap();

        for key in SettingKey::ALL {
            let path = key.path();
            assert!(
                defaults.pointer(&pointer(path)).is_some(),
                "{path} is not a settings key"
            );
        }
    }
}
