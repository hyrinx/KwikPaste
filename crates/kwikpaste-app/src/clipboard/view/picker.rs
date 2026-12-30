//! 表情 / 颜文字选择器的宿主侧适配层。
//!
//! 两种视图的路径、事件、分类 ID 与布局类型不同，但主面板对它们的操作（创建、设置、查询、
//! 选中分类、边距、事件分发）完全同构。这里把差异收在一张策略表里，主面板只面对
//! [`PickerPage`] / [`PickerView`] / [`PickerEvent`]。

use std::{path::Path, rc::Rc};

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, SharedString, Subscription,
    Window,
};
use kwikpaste_core::settings::{AutoPaste, EmojiCellStroke, SmoothScroll};
use kwikpaste_emoji::{
    EmojiCategoryId, EmojiEvent, EmojiLayout, EmojiPaths, EmojiView, data::EMOJI_CATEGORIES,
};
use kwikpaste_kaomoji::{
    KaomojiCategoryId, KaomojiEvent, KaomojiLayout, KaomojiPaths, KaomojiView,
    data::KAOMOJI_CATEGORIES,
};

use super::group_bar::GroupBar;

/// 宿主可切换的两种选择器工具。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerPage {
    Emoji,
    Kaomoji,
}

impl PickerPage {
    pub const ALL: [Self; 2] = [Self::Emoji, Self::Kaomoji];

    /// 分类页签的展示顺序，供「←/→」循环使用。
    pub fn categories(self) -> Vec<PickerCategory> {
        match self {
            Self::Emoji => EMOJI_CATEGORIES
                .iter()
                .map(|definition| PickerCategory::Emoji(definition.id))
                .collect(),
            Self::Kaomoji => KAOMOJI_CATEGORIES
                .iter()
                .map(|definition| PickerCategory::Kaomoji(definition.id))
                .collect(),
        }
    }
}

/// 两种选择器的分类 ID，供分组栏与「←/→」循环共用。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerCategory {
    Emoji(EmojiCategoryId),
    Kaomoji(KaomojiCategoryId),
}

impl PickerCategory {
    pub fn page(self) -> PickerPage {
        match self {
            Self::Emoji(_) => PickerPage::Emoji,
            Self::Kaomoji(_) => PickerPage::Kaomoji,
        }
    }
}

/// 两种视图统一后的宿主事件。
#[derive(Clone, Debug)]
pub enum PickerEvent {
    /// 选择条目：写剪贴板并模拟粘贴。
    Paste(SharedString),
    /// 仅复制条目：写剪贴板但不注入粘贴键。
    Copy(SharedString),
    /// 打开偏好设置窗口。
    OpenSettings,
    /// 分类高亮需要跟随同步。
    CategoryChanged,
}

impl From<EmojiEvent> for PickerEvent {
    fn from(event: EmojiEvent) -> Self {
        match event {
            EmojiEvent::PasteEmoji(text) => Self::Paste(text),
            EmojiEvent::CopyEmoji(text) => Self::Copy(text),
            EmojiEvent::OpenSettings => Self::OpenSettings,
            EmojiEvent::CategoryChanged(_) => Self::CategoryChanged,
        }
    }
}

impl From<KaomojiEvent> for PickerEvent {
    fn from(event: KaomojiEvent) -> Self {
        match event {
            KaomojiEvent::PasteKaomoji(text) => Self::Paste(text),
            KaomojiEvent::CopyKaomoji(text) => Self::Copy(text),
            KaomojiEvent::OpenSettings => Self::OpenSettings,
            KaomojiEvent::CategoryChanged(_) => Self::CategoryChanged,
        }
    }
}

/// 两种选择器视图的惰性缓存；进入对应页面时按需构造。
#[derive(Default)]
pub struct PickerSlots {
    emoji: Option<PickerView>,
    kaomoji: Option<PickerView>,
}

impl PickerSlots {
    pub fn get(&self, page: PickerPage) -> Option<&PickerView> {
        match page {
            PickerPage::Emoji => self.emoji.as_ref(),
            PickerPage::Kaomoji => self.kaomoji.as_ref(),
        }
    }

    pub fn slot_mut(&mut self, page: PickerPage) -> &mut Option<PickerView> {
        match page {
            PickerPage::Emoji => &mut self.emoji,
            PickerPage::Kaomoji => &mut self.kaomoji,
        }
    }

    pub fn selected_category(&self, page: PickerPage, cx: &App) -> Option<PickerCategory> {
        self.get(page).map(|view| view.selected_category(cx))
    }

    pub fn apply_settings<C: 'static>(
        &self,
        speed: SmoothScroll,
        auto_paste: AutoPaste,
        cell_stroke: EmojiCellStroke,
        cx: &mut Context<C>,
    ) {
        for page in PickerPage::ALL {
            if let Some(view) = self.get(page) {
                view.apply_settings(speed, auto_paste, cell_stroke, cx);
            }
        }
    }

    pub fn sync_padding<C: 'static>(&self, padding: f32, cx: &mut Context<C>) {
        for page in PickerPage::ALL {
            if let Some(view) = self.get(page) {
                view.set_content_padding_x(padding, cx);
            }
        }
    }

    pub fn clear_queries<C: 'static>(&self, cx: &mut Context<C>) {
        for page in PickerPage::ALL {
            if let Some(view) = self.get(page) {
                view.set_query("", cx);
            }
        }
    }
}

/// 已创建的选择器视图；首次进入对应页面时按需构造。
pub enum PickerView {
    Emoji(Entity<EmojiView>),
    Kaomoji(Entity<KaomojiView>),
}

/// 选择器事件订阅回调。
type PickerEventFn<C> = Rc<dyn Fn(&mut C, PickerEvent, &mut Window, &mut Context<C>)>;

impl PickerView {
    /// 按页面构造视图，路径由宿主的数据目录派生。
    pub fn new<C: 'static>(
        page: PickerPage,
        state_dir: &Path,
        data_dir: &Path,
        window: &mut Window,
        cx: &mut Context<C>,
    ) -> Self {
        match page {
            PickerPage::Emoji => Self::Emoji(cx.new(|cx| {
                EmojiView::new(
                    EmojiPaths {
                        recent: state_dir.join("emoji-recent.json"),
                        favorites: data_dir.join("emoji").join("emoji-favorites.json"),
                        folded: state_dir.join("emoji-folded.json"),
                    },
                    window,
                    cx,
                )
            })),
            PickerPage::Kaomoji => Self::Kaomoji(cx.new(|cx| {
                KaomojiView::new(
                    KaomojiPaths {
                        recent: state_dir.join("kaomoji-recent.json"),
                        favorites: data_dir.join("kaomoji").join("kaomoji-favorites.json"),
                        folded: state_dir.join("kaomoji-folded.json"),
                    },
                    window,
                    cx,
                )
            })),
        }
    }

    /// 订阅统一后的选择器事件。
    pub fn subscribe<C: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<C>,
        on_event: PickerEventFn<C>,
    ) -> Subscription {
        match self {
            Self::Emoji(view) => {
                cx.subscribe_in(view, window, move |panel, _, event, window, cx| {
                    on_event(panel, PickerEvent::from(event.clone()), window, cx);
                })
            }
            Self::Kaomoji(view) => {
                cx.subscribe_in(view, window, move |panel, _, event, window, cx| {
                    on_event(panel, PickerEvent::from(event.clone()), window, cx);
                })
            }
        }
    }

    pub fn selected_category(&self, cx: &App) -> PickerCategory {
        match self {
            Self::Emoji(view) => PickerCategory::Emoji(view.read(cx).selected_category()),
            Self::Kaomoji(view) => PickerCategory::Kaomoji(view.read(cx).selected_category()),
        }
    }

    pub fn select_category<C: 'static>(&self, category: PickerCategory, cx: &mut Context<C>) {
        match (self, category) {
            (Self::Emoji(view), PickerCategory::Emoji(id)) => {
                view.update(cx, |view, cx| view.select_category(id, cx));
            }
            (Self::Kaomoji(view), PickerCategory::Kaomoji(id)) => {
                view.update(cx, |view, cx| view.select_category(id, cx));
            }
            _ => {}
        }
    }

    pub fn set_query<C: 'static>(&self, keyword: &str, cx: &mut Context<C>) {
        match self {
            Self::Emoji(view) => view.update(cx, |view, cx| view.set_query(keyword, cx)),
            Self::Kaomoji(view) => view.update(cx, |view, cx| view.set_query(keyword, cx)),
        }
    }

    pub fn set_panel_layout<C: 'static>(&self, cx: &mut Context<C>) {
        match self {
            Self::Emoji(view) => {
                view.update(cx, |view, cx| view.set_layout(EmojiLayout::Panel, cx))
            }
            Self::Kaomoji(view) => {
                view.update(cx, |view, cx| view.set_layout(KaomojiLayout::Panel, cx))
            }
        }
    }

    pub fn set_content_padding_x<C: 'static>(&self, padding: f32, cx: &mut Context<C>) {
        match self {
            Self::Emoji(view) => {
                view.update(cx, |view, cx| view.set_content_padding_x(padding, cx))
            }
            Self::Kaomoji(view) => {
                view.update(cx, |view, cx| view.set_content_padding_x(padding, cx))
            }
        }
    }

    pub fn apply_settings<C: 'static>(
        &self,
        speed: SmoothScroll,
        auto_paste: AutoPaste,
        cell_stroke: EmojiCellStroke,
        cx: &mut Context<C>,
    ) {
        match self {
            Self::Emoji(view) => view.update(cx, |view, cx| {
                view.set_smooth_scroll(speed, cx);
                view.set_auto_paste(auto_paste, cx);
                view.set_cell_stroke(cell_stroke, cx);
            }),
            Self::Kaomoji(view) => view.update(cx, |view, cx| {
                view.set_smooth_scroll(speed, cx);
                view.set_auto_paste(auto_paste, cx);
            }),
        }
    }

    /// 面板隐藏时归还表情图片；颜文字无图片资源。
    pub fn release_images<C: 'static>(&self, window: &mut Window, cx: &mut Context<C>) {
        if let Self::Emoji(view) = self {
            view.update(cx, |view, cx| view.release_images(window, cx));
        }
    }

    /// 借用视图渲染成任意元素（不消费自身，便于按 enum 分支选择渲染）。
    #[allow(clippy::wrong_self_convention)]
    pub fn into_any_element(&self) -> AnyElement {
        match self {
            Self::Emoji(view) => view.clone().into_any_element(),
            Self::Kaomoji(view) => view.clone().into_any_element(),
        }
    }
}

/// 把当前页面与分类高亮写进一条分组栏的页签状态。
pub fn set_bar_picker(
    bar: &mut GroupBar,
    page: Option<PickerPage>,
    category: Option<PickerCategory>,
    cx: &mut Context<GroupBar>,
) {
    match (page, category) {
        (Some(PickerPage::Emoji), Some(PickerCategory::Emoji(id))) => {
            bar.set_emoji_mode(Some(id), cx)
        }
        (Some(PickerPage::Kaomoji), Some(PickerCategory::Kaomoji(id))) => {
            bar.set_kaomoji_mode(Some(id), cx)
        }
        _ => bar.set_emoji_mode(None, cx),
    }
}
