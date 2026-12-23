//! 偏好窗口的内容区。列表、搜索、详情的滚动位置相互独立。
use super::*;
use gpui::{AnyElement, fill, point};

/// 页签文字按 `Sm` 字号排出来的宽度，用来判断页签栏是否需要渐隐提示。
fn tab_label_width(label: &str, window: &Window) -> f32 {
    let run = gpui::TextRun {
        len: label.len(),
        font: window.text_style().font(),
        ..gpui::TextRun::default()
    };

    window
        .text_system()
        .layout_line(
            label,
            TextSize::Sm.font_size().to_pixels(window.rem_size()),
            &[run],
            None,
        )
        .width
        .as_f32()
}

/// 页签栏文字总宽是否超过 header 留给页签的空间，超出时才需要右侧渐隐提示。
fn tabs_need_fade(
    labels: impl IntoIterator<Item = SharedString>,
    inset: gpui::Pixels,
    window: &Window,
) -> bool {
    let rem = window.rem_size();
    let gap = space(6.).to_pixels(rem).as_f32();
    let labels: Vec<_> = labels.into_iter().collect();
    let content: f32 = labels
        .iter()
        .map(|label| tab_label_width(label, window))
        .sum::<f32>()
        + gap * labels.len().saturating_sub(1) as f32;

    let available = window.viewport_size().width.as_f32()
        - inset.as_f32() * 2.
        - space(2.).to_pixels(rem).as_f32()
        - rems(16.).to_pixels(rem).as_f32();

    content > available
}

impl Preferences {
    /// 当前页签栏的选中下标；同步页的局域网/远程视图也归到同一口径。
    fn current_section(&self) -> usize {
        match self.tab {
            TabId::General => self.general_section,
            TabId::Appearance => self.appearance_section,
            TabId::Window => self.window_section,
            TabId::Symbols => self.symbols_section,
            TabId::Paste => self.paste_section,
            TabId::Organize => self.organize_section,
            TabId::Capture => self.capture_section,
            TabId::Shortcuts => self.shortcut_section,
            TabId::Extensions => self.extensions_section,
            TabId::About => self.about_section,
            TabId::Sync => usize::from(self.remote.view == remote_sync::SyncView::Remote),
            TabId::Data => self.data_section,
        }
    }

    /// 规则编辑、优先级和空间分析都从原位置进入，详情里不再嵌套一层列表。
    pub(super) fn open_settings_detail(
        &mut self,
        id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_focused_input(window, cx);
        self.settings_detail = Some(id);
        self.detail_scroll.set_offset(gpui::point(px(0.), px(0.)));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn close_settings_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_focused_input(window, cx);
        if self.shortcut_detail.is_some() {
            self.close_shortcut_detail(cx);
            window.focus(&self.focus, cx);
            return;
        }
        self.settings_detail = None;
        if self.extension_page.take().is_some() {
            self.reveal_sidebar_tab = true;
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// 切换结果时保留进入搜索前的页面状态，只有选中结果才实际导航。
    pub(super) fn render_page(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let portable = core_host::core(cx).is_some_and(|core| core.paths().is_portable());
        let tab = schema::tabs(portable).iter().find(|tab| tab.id == self.tab);
        let searching = !self.search_query.trim().is_empty();
        let inline_search = Self::narrow_window(window)
            && (self.search_expanded || searching || self.search.is_focused(window, cx));
        let inset = if Self::narrow_window(window) {
            px(12.)
        } else if self.compact_page(window) {
            space(5.).to_pixels(window.rem_size())
        } else {
            space(8.).to_pixels(window.rem_size())
        };
        let tokens = theme::semantic(cx);
        let mut blocks = Vec::new();
        let mut header_tabs = None;
        let mut tabs_fade = false;
        let mut back = false;
        let mut result_count = None;
        let mut scroll = &self.scroll;
        if searching {
            scroll = &self.search_scroll;
            let (count, rows) = self.render_search_results(window, cx);
            result_count = (count > 0).then_some(count);
            blocks = rows;
        } else if let Some(id) = self.shortcut_detail {
            scroll = &self.shortcut_scroll;
            back = true;
            blocks.push(self.render_shortcut_detail(id, cx));
        } else if let Some(status) = self.open_extension(cx) {
            back = true;
            scroll = &self.detail_scroll;
            blocks.extend(self.render_extension_page(&status, cx));
        } else if let Some(tab) = tab {
            let detail = self.settings_detail.and_then(|id| {
                tab.sections
                    .iter()
                    .flat_map(|section| &section.settings)
                    .find(|setting| setting.id == id)
            });
            if let Some(setting) = detail {
                back = true;
                scroll = &self.detail_scroll;
                let description = text::setting_description(setting);
                let mut body = div().flex().flex_col().gap(space(3.));
                if !description.is_empty() && !matches!(setting.control, Control::StorageOverview) {
                    body = body.child(
                        div()
                            .kp_text(TextSize::Sm)
                            .text_color(tokens.text.secondary)
                            .child(description),
                    );
                }
                blocks.push(
                    body.child(self.with_save_feedback(
                        setting,
                        self.render_setting(setting, true, window, cx),
                        cx,
                    ))
                    .into_any_element(),
                );
            } else if matches!(
                self.tab,
                TabId::General
                    | TabId::Appearance
                    | TabId::Window
                    | TabId::Symbols
                    | TabId::Paste
                    | TabId::Organize
                    | TabId::Capture
                    | TabId::Shortcuts
                    | TabId::Data
                    | TabId::Extensions
                    | TabId::About
            ) {
                let current = self.current_section();
                tabs_fade =
                    tabs_need_fade(tab.sections.iter().map(text::section_title), inset, window);
                header_tabs = Some(self.section_tabs(tab, current, cx));
                if let Some(section) = tab.sections.get(current) {
                    blocks.extend(self.render_section(section, false, window, cx));
                }
            } else {
                if self.tab == TabId::Sync {
                    tabs_fade = tabs_need_fade(
                        [
                            i18n::t("preferences:remoteSync.views.lan"),
                            i18n::t("preferences:remoteSync.views.remote"),
                        ],
                        inset,
                        window,
                    );
                    header_tabs = Some(self.sync_tabs(cx));
                }
                blocks.extend(tab.sections.iter().filter_map(|section| {
                    self.render_section(section, tab.sections.len() > 1, window, cx)
                }));
            }
        }

        let content = ScrollArea::new("preferences-scroll", scroll)
            .when(searching, |area| area.direct_children())
            .flex()
            .flex_col()
            .px(inset)
            .pt(space(1.))
            .pb(space(6.))
            .gap(if searching {
                space(0.)
            } else if matches!(
                self.tab,
                TabId::General
                    | TabId::Appearance
                    | TabId::Window
                    | TabId::Symbols
                    | TabId::Paste
                    | TabId::Organize
                    | TabId::Capture
                    | TabId::Extensions
                    | TabId::About
            ) {
                space(3.5)
            } else {
                space(6.)
            })
            .children(blocks);
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .h(rems(if kwikpaste_ui::DRAWS_TITLE_BAR {
                3.25
            } else {
                4.5
            }))
            .px(inset)
            .gap(space(2.))
            .when(inline_search, |header| {
                header.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::sidebar_search(&self.search)),
                )
            })
            .when(back && !inline_search, |header| {
                let parent = self
                    .shortcut_detail
                    .and_then(|_| self.open_extension(cx))
                    .map(|status| extensions::name(&status.id))
                    .unwrap_or_else(|| text::tab_title(self.tab));
                let label = i18n::t_args("preferences:navigation.back", &[("page", &parent)]);
                header.child(
                    kwikpaste_ui::icon_button(
                        cx,
                        "preferences-detail-back",
                        kwikpaste_ui::Glyph::Path(PrefIcon::ArrowLeft.path()),
                        label,
                        None,
                        kwikpaste_ui::IconButtonLook::Text,
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_settings_detail(window, cx)),
                    ),
                )
            })
            .when(!inline_search, |header| {
                if let Some(tabs) = header_tabs {
                    let surface = crate::platform::material::preferences_surface(cx);
                    header.child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(tabs)
                            .when(tabs_fade, |tabs_row| {
                                tabs_row.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .right_0()
                                        .w(space(8.))
                                        .bg(gpui::linear_gradient(
                                            90.,
                                            gpui::linear_color_stop(surface.opacity(0.), 0.),
                                            gpui::linear_color_stop(surface, 1.),
                                        )),
                                )
                            }),
                    )
                } else {
                    header
                }
            })
            .when_some(result_count.filter(|_| !inline_search), |header, count| {
                header.child(
                    div()
                        .kp_text(TextSize::Xs)
                        .text_color(tokens.text.secondary)
                        .child(i18n::t_args(
                            "preferences:search.count",
                            &[("count", &count.to_string())],
                        )),
                )
            })
            .when(!inline_search, |header| {
                header.child(
                    div()
                        .ml_auto()
                        .min_w_0()
                        .child(Input::sidebar_search(&self.search).width(rems(16.))),
                )
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(crate::platform::material::preferences_surface(cx))
            .child(kwikpaste_ui::TitleBar::new())
            .child(header)
            .child(div().flex_1().min_h_0().overflow_hidden().child(content))
    }

    /// 除同步外的页面，子页面都使用同一种导航。
    fn section_tabs(&self, tab: &schema::Tab, current: usize, cx: &mut Context<Self>) -> gpui::Div {
        self.page_tabs(
            tab.sections
                .iter()
                .map(|section| (section.id, text::section_title(section))),
            current,
            cx,
        )
    }

    pub(super) fn page_tabs(
        &self,
        tabs: impl IntoIterator<Item = (&'static str, SharedString)>,
        current: usize,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let tabs: Vec<(&'static str, SharedString)> = tabs.into_iter().collect();
        let tokens = theme::semantic(cx);
        // 「选中」页签下方一条 accent 指示块，在页签之间平滑滑动；长行程用入场时长，
        // 平滑滚动关闭时直接落位。
        let selected = (current < tabs.len()).then_some(current);
        let duration = if self.settings.clipboard.window.smooth_scroll == SmoothScroll::Off {
            std::time::Duration::ZERO
        } else {
            theme::motion::ENTER
        };
        kwikpaste_ui::motion::indicator_with_duration(
            "preferences-page-tabs",
            duration,
            move |_, _, _| selected,
            move |bounds, window, cx| {
                let accent = theme::semantic(cx).accent.solid;
                let indicator = Bounds::from_corners(
                    point(bounds.left(), bounds.bottom() - px(3.)),
                    point(bounds.right(), bounds.bottom()),
                );
                window
                    .paint_quad(fill(indicator, accent).corner_radii(gpui::Corners::all(px(1.5))));
            },
        )
        .flex()
        .flex_nowrap()
        .items_center()
        .gap_x(space(6.))
        .border_b_1()
        .border_color(tokens.border.divider)
        .children(tabs.into_iter().enumerate().map(|(index, (id, label))| {
            let selected = index == current;
            div()
                .id(format!("preferences-page-tab-{id}"))
                .role(Role::Tab)
                .aria_label(label.clone())
                .aria_selected(selected)
                .tab_index(0)
                .flex()
                .flex_none()
                .whitespace_nowrap()
                .items_center()
                .h(space(10.))
                .kp_text(TextSize::Sm)
                .text_color(tokens.text.secondary)
                .cursor_pointer()
                .when(selected, |item| {
                    item.text_color(tokens.text.primary)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .hover(|style| style.text_color(tokens.text.primary))
                .focus_visible(|style| style.text_color(tokens.accent.text))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.current_section() == index {
                        return;
                    }
                    this.commit_focused_input(window, cx);
                    this.stop_recording(cx);
                    match this.tab {
                        TabId::General => {
                            this.general_section = index;
                        }
                        TabId::Appearance => {
                            this.appearance_section = index;
                        }
                        TabId::Window => {
                            this.window_section = index;
                        }
                        TabId::Symbols => {
                            this.symbols_section = index;
                        }
                        TabId::Paste => {
                            this.paste_section = index;
                        }
                        TabId::Organize => {
                            this.organize_section = index;
                        }
                        TabId::Capture => {
                            this.capture_section = index;
                        }
                        TabId::Shortcuts => {
                            this.shortcut_section = index;
                        }
                        TabId::Data => {
                            this.data_section = index;
                        }
                        TabId::Extensions => {
                            this.extensions_section = index;
                        }
                        TabId::About => {
                            this.about_section = index;
                        }
                        TabId::Sync => this.set_sync_view(
                            if index == 0 {
                                remote_sync::SyncView::Lan
                            } else {
                                remote_sync::SyncView::Remote
                            },
                            cx,
                        ),
                    }
                    this.highlighted = None;
                    this.scroll.set_offset(gpui::point(px(0.), px(0.)));
                    cx.notify();
                }))
        }))
    }

    /// 高级项就近展开，目标锚点放在实际设置行上，避免从搜索返回时滚到分组顶部。
    fn render_section(
        &self,
        section: &schema::Section,
        show_title: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tokens = theme::semantic(cx);
        let expanded = self.advanced_expanded.contains(section.id);
        let mut visible = Vec::new();
        let mut advanced = false;
        for setting in &section.settings {
            if !self.setting_available(setting, cx) {
                continue;
            }
            if setting.id == "shortcuts.doubleTapSide" {
                continue;
            }
            if setting.id != "appearance.headerRow" && setting.is_collapsed(&self.settings) {
                continue;
            }
            if setting.advanced {
                advanced = true;
                if !expanded {
                    continue;
                }
            }
            visible.push(setting);
        }
        if visible.is_empty() && !advanced {
            return None;
        }
        // 自带页签或多个分组的页面自己画边界，避免在设置组里再嵌套一整页。
        if let [setting] = visible.as_slice() {
            match setting.control {
                Control::LanSync => return Some(self.render_sync_page(cx)),
                Control::Extensions => return Some(self.render_extensions(cx)),
                Control::PanelShortcuts => return Some(self.render_panel_shortcuts(cx)),
                Control::StorageOverview => {
                    return Some(self.render_storage_overview(window, cx));
                }
                _ => {}
            }
        }
        let mut title = section_heading(
            &text::tab_title(self.tab),
            text::section_title(section),
            false,
            show_title,
        );
        if visible.len() == 1
            && title.as_ref()
                == visible
                    .first()
                    .map(|setting| text::setting_title(setting))
                    .as_ref()
        {
            title = None;
        }
        let mut rows = Vec::new();
        let mut blocks = Vec::new();
        // 展开后按钮保持原位，用户可以在同一处收起。
        for setting in visible {
            // 同一页签里进入下一组时先收束上一张卡片，再用组名作新卡片标题。
            let group = match setting.id {
                "appearance.textMaxLines" => Some(i18n::t("preferences:navigation.cardLimits")),
                "shortcuts.screenshot" => Some(extensions::name("screenshot")),
                "history.retention" => Some(i18n::t("preferences:navigation.dataGroups.retention")),
                "localData.storageLimit" => {
                    Some(i18n::t("preferences:navigation.dataGroups.storage"))
                }
                "localData.clearHistory" => {
                    Some(i18n::t("preferences:navigation.dataGroups.danger"))
                }
                _ => None,
            };
            if let Some(group) = group {
                if !rows.is_empty() {
                    blocks.push(section_block(
                        title.take(),
                        None,
                        std::mem::take(&mut rows),
                        tokens,
                    ));
                }
                title = Some(group);
            }
            let first = rows.is_empty() || (advanced && setting.advanced);
            if advanced && setting.advanced {
                rows.push(self.more_options(section, expanded, cx));
                advanced = false;
            }
            let row = match setting.control {
                Control::Switch
                    if setting.id == "appearance.headerRow"
                        && setting.is_collapsed(&self.settings) =>
                {
                    self.density_hint(setting, cx)
                }
                Control::StorageOverview => self.render_storage_overview(window, cx),
                Control::CaptureOrder
                | Control::CustomRules
                | Control::AutoGroupRules
                | Control::RetentionRules => self.detail_link(setting, first, cx),
                _ => self.render_setting(setting, first, window, cx),
            };
            let id = setting.id;
            let row = self.with_save_feedback(setting, row, cx);
            let row = self.target_row(id, row, cx);
            rows.push(
                if (setting.advanced || setting.indented) && !Self::narrow_window(window) {
                    div().pl(space(5.)).child(row).into_any_element()
                } else {
                    row
                },
            );
        }
        if advanced {
            rows.push(self.more_options(section, expanded, cx));
        }
        if !rows.is_empty() || blocks.is_empty() {
            blocks.push(section_block(title, None, rows, tokens));
        }
        if blocks.len() == 1 {
            return blocks.pop();
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(space(5.))
                .children(blocks)
                .into_any_element(),
        )
    }

    /// 密度由预设控制时在原位置解锁，显式切换后继续使用已有自定义尺寸。
    fn density_hint(&self, setting: &Setting, cx: &mut Context<Self>) -> AnyElement {
        let tokens = theme::semantic(cx);
        let density = match self.settings.clipboard.display.density {
            kwikpaste_core::settings::ListDensity::Comfortable => "comfortable",
            kwikpaste_core::settings::ListDensity::Compact => "compact",
            _ => "standard",
        };
        let name = i18n::t(&format!(
            "preferences:schema.settings.appearance.listDensity.options.{density}"
        ));
        let description = i18n::t_args("preferences:navigation.headerHint", &[("density", &name)]);
        let button = Button::new(
            "appearance-density-hint",
            i18n::t("preferences:navigation.customDensity"),
        )
        .link()
        .on_click(cx.listener(|this, _, _, cx| {
            this.update("clipboard.display.density", json!("custom"), cx)
        }));
        setting_row(
            true,
            text::setting_title(setting),
            description,
            Some(button.into_any_element()),
            tokens,
        )
    }

    /// 把较长的编辑列表放到二级页，在入口处显示已有规则数量。
    fn detail_link(&self, setting: &Setting, first: bool, cx: &mut Context<Self>) -> AnyElement {
        let tokens = theme::semantic(cx);
        let id = setting.id;
        let title = text::setting_title(setting);
        let clipboard = &self.settings.clipboard;
        let count = match setting.control {
            Control::CustomRules => Some(clipboard.custom_rules.len()),
            Control::AutoGroupRules => Some(clipboard.auto_group_rules.len()),
            Control::RetentionRules => Some(clipboard.history.rules.len()),
            _ => None,
        };
        let summary = match count {
            Some(0) => i18n::t("preferences:navigation.off"),
            Some(n) => i18n::t_args("preferences:navigation.rules", &[("count", &n.to_string())]),
            None => i18n::t("preferences:navigation.details"),
        };
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(format!("{title} {summary}"))
            .tab_index(0)
            .mx(space(-2.))
            .px(space(2.))
            .rounded(theme::radius::MD)
            .cursor_pointer()
            .hover(|style| style.bg(tokens.fill.faint))
            .focus_visible(|style| style.bg(tokens.accent.subtle))
            .child(
                row_frame(first, tokens)
                    .flex_wrap()
                    .gap_y(space(2.))
                    .child(
                        row_label(title, text::setting_description(setting), tokens)
                            .flex_basis(rems(10.)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .ml_auto()
                            .items_center()
                            .gap(space(1.5))
                            .kp_text(TextSize::Sm)
                            .text_color(tokens.text.secondary)
                            .child(summary)
                            .child(PrefIcon::ChevronRight.view(rems(1.), tokens.text.muted)),
                    ),
            )
            .on_click(
                cx.listener(move |this, _, window, cx| this.open_settings_detail(id, window, cx)),
            )
            .into_any_element()
    }

    fn more_options(
        &self,
        section: &schema::Section,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tokens = theme::semantic(cx);
        let id = section.id;
        let label = match id {
            "window" | "capture" => i18n::t(&format!("preferences:navigation.options.{id}")),
            _ => i18n::t_args(
                "preferences:navigation.more",
                &[("section", &text::section_title(section))],
            ),
        };
        div()
            .id(SharedString::from(format!("preferences-more-{id}")))
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_expanded(expanded)
            .tab_index(0)
            .flex()
            .items_center()
            .gap(space(1.5))
            .min_h(space(11.))
            .py(space(2.))
            .border_t_1()
            .border_color(tokens.border.divider)
            .kp_text(TextSize::Sm)
            .cursor_pointer()
            .text_color(tokens.text.secondary)
            .when(expanded, |item| {
                item.font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(tokens.text.primary)
            })
            .hover(|style| style.text_color(tokens.text.primary))
            .focus_visible(|style| style.text_color(tokens.accent.text))
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(rems(0.875))
                    .when(!expanded, |icon| {
                        icon.rotate(gpui::radians(-std::f32::consts::FRAC_PI_2))
                    }),
            )
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.commit_focused_input(window, cx);
                if !this.advanced_expanded.remove(id) {
                    this.advanced_expanded.insert(id);
                }
                cx.notify();
            }))
            .into_any_element()
    }
}

impl Preferences {
    /// 未安装的扩展不在设置页和搜索结果中占位。
    pub(super) fn setting_available(&self, setting: &Setting, cx: &App) -> bool {
        if setting.id == "ocr.status"
            && (!extensions::ocr_installed(cx) || !self.image_text_row_visible())
        {
            return false;
        }
        if setting.id.starts_with("shortcuts.screenshot") && !extensions::screenshot_enabled(cx) {
            return false;
        }
        true
    }

    pub(super) fn render_setting(
        &self,
        setting: &Setting,
        first: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if setting.id == "ocr.status" {
            return self.render_image_text_status(first, cx);
        }
        let title = text::setting_title(setting);
        if matches!(setting.control, Control::CategoryTags) {
            return div()
                .w_full()
                .py(space(2.))
                .child(self.render_category_tags(window, cx))
                .into_any_element();
        }
        if matches!(setting.control, Control::GroupBarLayout) {
            return div()
                .w_full()
                .py(space(2.))
                .when_some(self.group_bar_layout.clone(), |content, layout| {
                    content.child(layout)
                })
                .into_any_element();
        }
        if setting.id == "localData.dataDirectory" {
            let tokens = theme::semantic(cx);
            let location = self.storage_location.as_ref();
            let description = match location {
                _ if self.storage_migrating => {
                    i18n::t("preferences:storageLocation.migrating").to_string()
                }
                Some(location) if location.is_custom => format!(
                    "{} · {}",
                    i18n::t("preferences:storageLocation.custom"),
                    location.current_path
                ),
                Some(location) => location.current_path.clone(),
                None => text::setting_description(setting).to_string(),
            };
            let warning = location
                .and_then(|location| location.unavailable_custom_path.as_deref())
                .map(|path| {
                    div()
                        .kp_text(TextSize::Xs)
                        .text_color(tokens.status.warning.solid)
                        .child(i18n::t_args(
                            "preferences:storageLocation.unavailable",
                            &[("path", path)],
                        ))
                });
            return row_frame(first, tokens)
                .flex_wrap()
                .gap_y(space(2.))
                .child(
                    row_label(title, description.into(), tokens)
                        .flex_basis(rems(15.))
                        .when_some(warning, |label, warning| label.child(warning)),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_end()
                        .child(self.render_storage_actions(cx)),
                )
                .into_any_element();
        }
        let mut description = text::setting_description(setting);
        if setting.id == "history.cleanupStatus" {
            description = self.cleanup_description(description, cx);
        }
        if matches!(
            setting.control,
            Control::Permission(PermissionKind::RunAsAdministrator)
        ) {
            let status = if crate::platform::autostart::running_as_admin() {
                "statusElevated"
            } else {
                "statusNormal"
            };
            description = format!(
                "{description} {}",
                i18n::t(&format!(
                    "preferences:schema.settings.permissions.runAsAdministrator.{status}"
                ))
            )
            .into();
        }
        if setting.id == "about.checkUpdates" {
            let version = format!("v{}", env!("CARGO_PKG_VERSION"));
            let portable = core_host::core(cx).is_some_and(|core| core.paths().is_portable());
            description = if portable {
                format!("{version} · {}", i18n::t("preferences:about.portable")).into()
            } else {
                version.into()
            };
        }
        let path = setting.path;
        let settings_json = values::to_json(&self.settings);
        let value = path.and_then(|path| values::get(&settings_json, path).cloned());
        let choice = path.and_then(|path| values::get_choice(&settings_json, path));
        let disabled = setting.is_disabled(&self.settings)
            || (self.changes.busy()
                && path.is_some_and(|p| p.path().starts_with("clipboard.history.")));
        let control = match setting.control {
            Control::Switch => {
                let configured = value
                    .as_ref()
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let checked = if setting.id == "control.autoStart" {
                    crate::platform::autostart::autostart_registered().unwrap_or(configured)
                } else {
                    configured
                };
                let id = setting.id;
                let entity = cx.entity().downgrade();
                Switch::new(id)
                    .accessibility_label(title.clone())
                    .checked(checked)
                    .on_change(move |checked, _, cx| {
                        if let Some(path) = path {
                            let _ = entity.update(cx, |this, cx| {
                                this.update(path.path(), json!(checked), cx);
                            });
                        }
                    })
                    .into_any_element()
            }
            Control::Segmented(options) => choices::segmented(
                setting.id,
                title.clone(),
                text::options(setting),
                choice.as_deref(),
                disabled,
                self.choice_handler(path, matches!(options, schema::Options::Numbers(_)), cx),
                cx,
            ),
            Control::Tiles(kind)
                if !matches!(
                    kind,
                    schema::TilesKind::WindowPosition | schema::TilesKind::EmojiCellStroke
                ) =>
            {
                choices::segmented(
                    setting.id,
                    title.clone(),
                    text::options(setting),
                    choice.as_deref(),
                    disabled,
                    self.choice_handler(path, false, cx),
                    cx,
                )
            }
            Control::Tiles(kind) => choices::tiles(
                kind,
                setting.id,
                title.clone(),
                choice.as_deref(),
                self.choice_handler(path, false, cx),
                cx,
            ),
            Control::Select(_) | Control::GroupSelect => {
                if let Some(state) = self.selects.get(setting.id) {
                    Select::new(state)
                        .when(matches!(setting.control, Control::GroupSelect), |select| {
                            select.placeholder(startup_group_label("missingGroup"))
                        })
                        .width(shortcut_select_width(setting.id))
                        .disabled(disabled)
                        .accessibility_label(title.clone())
                        .into_any_element()
                } else {
                    div().into_any_element()
                }
            }
            Control::Slider { .. } => {
                if let Some(state) = self.sliders.get(setting.id) {
                    div()
                        .flex()
                        .max_w_full()
                        .items_center()
                        .gap(space(3.))
                        .child(
                            Slider::new(state)
                                .width(CONTROL_WIDTH)
                                .disabled(disabled)
                                .accessibility_label(title.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(rems(3.))
                                .text_right()
                                .child(format!("{}%", state.value(cx))),
                        )
                        .into_any_element()
                } else {
                    div().into_any_element()
                }
            }
            Control::Number { suffix, .. } => {
                if let Some(state) = self.number_inputs.get(setting.id) {
                    NumberInput::new(state)
                        .width(CONTROL_WIDTH)
                        .when_some(suffix, |input, suffix| {
                            input.suffix(text::number_suffix(suffix))
                        })
                        .disabled(disabled)
                        .accessibility_label(title.clone())
                        .into_any_element()
                } else {
                    div().into_any_element()
                }
            }
            Control::ShortcutRecorder => {
                let current = value
                    .as_ref()
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let recording = self.recording == Some(setting.id);
                let id = setting.id;
                shortcut_recorder_button(id, current, &self.settings, recording, cx)
                    .accessibility_label(title.clone())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.begin_recording(id, window, cx);
                    }))
                    .into_any_element()
            }
            Control::Permission(PermissionKind::RunAsAdministrator) => {
                let entity = cx.entity().downgrade();
                Switch::new("run-as-admin")
                    .accessibility_label(title.clone())
                    .checked(self.settings.general.run_as_admin)
                    .on_change(move |checked, window, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            if checked {
                                this.confirm_run_as_admin(window, cx);
                            } else {
                                this.update("general.runAsAdmin", json!(false), cx);
                            }
                        });
                    })
                    .into_any_element()
            }
            #[cfg(target_os = "macos")]
            Control::Permission(
                kind @ (PermissionKind::Accessibility | PermissionKind::FullDiskAccess),
            ) => Button::new(
                format!("permission-{}", setting.id),
                i18n::t("common:actions.open"),
            )
            .accessibility_label(title.clone())
            .on_click(move |_, _, _| {
                let opened = if kind == PermissionKind::FullDiskAccess {
                    kwikpaste_os::mac::permissions::open_full_disk_access_settings()
                } else {
                    kwikpaste_os::mac::permissions::open_accessibility_settings()
                };
                if let Err(error) = opened {
                    log::warn!("macOS privacy settings could not be opened: {error}");
                }
            })
            .into_any_element(),
            Control::StorageOverview => self.render_storage_overview(window, cx),
            Control::CaptureKinds => self.render_capture_kinds(value, cx),
            Control::CaptureOrder => self.render_capture_order(cx),
            Control::Retention => self.render_retention(cx),
            Control::RetentionRules => self.render_retention_rules(cx),
            Control::CustomRules => self.render_custom_rules(cx),
            Control::AutoGroupRules => self.render_auto_group_rules(cx),
            Control::CategoryTags => self.render_category_tags(window, cx),
            Control::PanelShortcuts => self.render_panel_shortcuts(cx),
            Control::AppExclusion => self.render_app_exclusion(setting.id, value, window, cx),
            Control::Action { danger } => self.render_action(setting.id, danger, cx),
            _ => self.render_action(setting.id, false, cx),
        };
        let control = if setting.id == "shortcuts.doubleTap" {
            match self.selects.get("shortcuts.doubleTapSide") {
                Some(state) => double_tap_controls(double_tap_side_dropdown(state), control),
                None => control,
            }
        } else {
            control
        };
        if self.settings_detail == Some(setting.id) {
            return control;
        }
        let tokens = theme::semantic(cx);
        let full_width = match setting.control {
            Control::Tiles(
                schema::TilesKind::WindowPosition | schema::TilesKind::EmojiCellStroke,
            ) => true,
            // 应用选择内嵌整块应用选择器，与其它自定义规则行一样占满整行。
            Control::AppExclusion => true,
            Control::Tiles(_)
            | Control::Segmented(_)
            | Control::Slider { .. }
            | Control::Retention => self.compact_page(window),
            _ => setting.control.full_width(),
        };
        // 字号放大时窄列容不下固定宽度输入框，标签至少保留 10 rem，再让输入框换行。
        let can_wrap = !full_width
            && matches!(
                setting.control,
                Control::Number { .. }
                    | Control::Select(_)
                    | Control::GroupSelect
                    | Control::ShortcutRecorder
            );
        let label = row_label(title, description, tokens)
            .when(full_width, |label| label.w_full())
            .when(can_wrap, |label| label.flex_basis(rems(10.)))
            .into_any_element();
        let row = row_frame(first, tokens)
            .when(can_wrap, |row| row.flex_wrap().gap_y(space(2.)))
            .when(full_width, |row| {
                row.flex_col().items_start().gap(space(3.))
            })
            .when(
                setting.parent.is_some() && setting.id != "appearance.headerRow",
                |row| {
                    row.when(!Self::narrow_window(window), |row| row.ml(space(5.)))
                        .min_h(space(12.))
                        .py(space(2.))
                },
            )
            .child(label)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .max_w_full()
                    .when(full_width, |wrapper| wrapper.w_full().justify_start())
                    .child(control),
            )
            .into_any_element();
        row_with_shortcut_feedback(row, setting, &self.settings, self.recording, cx)
    }
}
