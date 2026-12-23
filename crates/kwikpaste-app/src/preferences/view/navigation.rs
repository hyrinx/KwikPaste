//! 偏好窗口的导航、搜索框及页面间跳转。侧栏展开状态持久化，搜索临时展开不改用户偏好。
use super::*;
use gpui::{Axis, Corners, fill};

/// 侧栏展开、收起时的宽度（rem）。
const SIDEBAR_WIDTH: f32 = 11.875;
const SIDEBAR_COLLAPSED_WIDTH: f32 = 4.;
/// 侧栏二级项比一级项多缩进的量（间距单位）。
const NESTED_NAV_INDENT: f32 = 3.5;

/// 把选项标识混入结构签名（FNV-1a）：同一序列得到同一签名，增删或换项时改变。
fn hash_label(mut hash: u64, label: &str) -> u64 {
    for byte in label.bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash.wrapping_mul(0x0000_0100_0000_01b3)
}

/// 从点击时的实际宽度和滚动位置继续，途中反向不跳到端点。
#[derive(Clone, Copy)]
pub(super) struct SidebarTransition {
    start: Instant,
    openness: f32,
    scroll_y: gpui::Pixels,
}

/// 优先保证父项可见，下面只计入同一屏放得下的子项。
fn last_visible_child(handle: &ScrollHandle, index: usize, children: usize) -> usize {
    let Some(parent) = handle.bounds_for_item(index) else {
        return index;
    };
    let bottom = parent.top() + handle.bounds().size.height;
    (index + 1..=index + children)
        .take_while(|&child| {
            handle
                .bounds_for_item(child)
                .is_some_and(|row| row.bottom() <= bottom)
        })
        .last()
        .unwrap_or(index)
}

/// 悬浮与选中共用的浮起阴影：强度与最初悬浮底色 `fill.subtle` 同档，只留一丝边缘层次。
fn nav_state_shadow(cx: &gpui::App) -> Vec<gpui::BoxShadow> {
    let semantic = theme::semantic(cx);
    let mut shadow = semantic.shadow.card[0].clone();
    shadow.color = shadow.color.alpha(semantic.fill.subtle.a);
    vec![shadow]
}

/// 导航项选中底色过渡与全局平滑滚动档位一致，启用系统减少动画时直接落位。
fn nav_highlight(
    id: gpui::ElementId,
    selected: bool,
    duration: std::time::Duration,
    window: &mut Window,
    cx: &gpui::App,
) -> f32 {
    kwikpaste_ui::motion::toggle(id, selected, duration, window, cx)
}

impl Preferences {
    /// 等菜单布局完成后再定位，避免使用上一次展开状态的行号。
    fn reveal_nav_item(&self, index: usize, children: usize, window: &mut Window) {
        let handle = self.sidebar_scroll.clone();
        window.on_next_frame(move |window, _| {
            handle.scroll_to_item(last_visible_child(&handle, index, children));
            window.refresh();
        });
    }

    /// 宽度、文字、收起按钮和溢出滚动共用同一条缓动曲线。
    fn sidebar_progress(&mut self, window: &mut Window) -> f32 {
        let Some(transition) = self.sidebar_transition else {
            return 1.;
        };
        let t = transition.start.elapsed().as_secs_f32() / theme::motion::SURFACE.as_secs_f32();
        if t >= 1. {
            self.sidebar_transition = None;
            return 1.;
        }

        window.request_animation_frame();
        kwikpaste_ui::motion::ease_in_out(t)
    }

    /// 扩展是列表末组。过渡期间保留子项的占位，只平滑补偿收起后超出的滚动量。
    fn slide_extension_scroll(
        &self,
        index: usize,
        children: usize,
        collapsed: bool,
        progress: f32,
    ) {
        let Some(transition) = self.sidebar_transition else {
            return;
        };
        let handle = &self.sidebar_scroll;
        let last = last_visible_child(handle, index, children);
        let Some(row) = handle.bounds_for_item(last) else {
            return;
        };
        let from = transition.scroll_y;
        let limit = (handle.bounds().bottom() - row.bottom()).min(px(0.));
        let to = if collapsed {
            from.max(limit)
        } else {
            from.min(limit)
        };
        handle.set_offset(gpui::point(px(0.), from + (to - from) * progress));
    }

    /// 列表分栏和搜索至少保留约 20 rem，极窄时只临时收起侧栏。
    pub(super) fn narrow_window(window: &Window) -> bool {
        window.viewport_size().width < rems(SIDEBAR_WIDTH + 20.).to_pixels(window.rem_size())
    }

    fn using_icon_sidebar(&self, window: &Window) -> bool {
        if Self::narrow_window(window) {
            !self.narrow_sidebar_open
        } else {
            self.sidebar_collapsed && !self.search_expanded
        }
    }

    /// 根据侧栏占用后的可用宽度切换窄布局，字号放大时同步调整。
    pub(super) fn compact_page(&self, window: &Window) -> bool {
        let sidebar = if self.using_icon_sidebar(window) {
            SIDEBAR_COLLAPSED_WIDTH
        } else {
            SIDEBAR_WIDTH
        };
        window.viewport_size().width < rems(sidebar + 38.).to_pixels(window.rem_size())
    }

    pub(super) fn render_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let portable = core_host::core(cx).is_some_and(|core| core.paths().is_portable());
        let tabs = schema::tabs(portable);
        // 选中块在同一列内滑动；平滑滚动关闭时直接落位。
        let nav_duration = if self.settings.clipboard.window.smooth_scroll == SmoothScroll::Off {
            std::time::Duration::ZERO
        } else {
            theme::motion::ENTER
        };
        let tokens = theme::semantic(cx);
        let component_tokens = theme::components(cx).preferences;
        let narrow = Self::narrow_window(window);
        if !narrow {
            self.narrow_sidebar_open = false;
        }
        let collapsed = self.using_icon_sidebar(window);
        let searching = !self.search_query.trim().is_empty();
        let progress = self.sidebar_progress(window);
        let target = if collapsed { 0. } else { 1. };
        let openness = self.sidebar_transition.map_or(target, |start| {
            start.openness + (target - start.openness) * progress
        });
        let width = SIDEBAR_COLLAPSED_WIDTH + (SIDEBAR_WIDTH - SIDEBAR_COLLAPSED_WIDTH) * openness;
        let label_opacity = (openness * 2. - 1.).max(0.);
        let show_labels = label_opacity > 0.;
        // 以收起后的可用宽度固定图标列，不随标签、语言和侧栏宽度重新居中。
        let rem_size = window.rem_size();
        let padding = space(3.);
        let rail = rems(SIDEBAR_COLLAPSED_WIDTH).to_pixels(rem_size)
            - padding.to_pixels(rem_size) * 2.
            - px(1.);
        let icon_inset = (rail - rems(1.).to_pixels(rem_size)) * 0.5;
        let button_inset = (rail - theme::control_height::SM.to_pixels(rem_size)) * 0.5;
        let nav_item = |_window: &mut Window,
                        cx: &gpui::App,
                        key: gpui::ElementId,
                        title: gpui::SharedString,
                        icon: PrefIcon,
                        selected: bool,
                        nested: bool| {
            let hover_shadow = nav_state_shadow(cx);

            div()
                .id(key)
                .role(Role::Tab)
                .aria_label(title.clone())
                .aria_selected(selected)
                .tab_index(0)
                .flex()
                .flex_none()
                .items_center()
                .gap(space(2.))
                .w_full()
                .h(rems(2.25))
                .pl(icon_inset)
                .pr(space(2.5))
                .when(i18n::language() == i18n::Language::EnUS, |row| {
                    row.gap(space(1.5)).pr(space(1.))
                })
                .when(nested, |item| {
                    item.pl(icon_inset + space(NESTED_NAV_INDENT).to_pixels(rem_size))
                        .opacity(label_opacity)
                })
                .rounded(theme::radius::LG)
                .kp_text(TextSize::Sm)
                // 选中态的底色由侧栏的滑动块绘制，行内只切换文字与图标颜色。
                .when(selected, |item| item.text_color(tokens.text.primary))
                .when(!selected, |item| {
                    item.text_color(tokens.text.secondary).hover(|style| {
                        style
                            .bg(component_tokens.nav_hover)
                            .shadow(hover_shadow.clone())
                            .text_color(tokens.text.primary)
                    })
                })
                .focus_visible(|style| style.bg(tokens.fill.strong))
                .cursor_pointer()
                .child(icon.view(
                    rems(1.),
                    if selected {
                        tokens.accent.text
                    } else {
                        tokens.text.secondary
                    },
                ))
                // 收起时只留图标，名称放进提示。
                .when(
                    !show_labels || i18n::language() == i18n::Language::EnUS,
                    |item| item.kp_tooltip(title.clone()),
                )
                .when(show_labels, |item| {
                    item.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(!nested, |label| label.opacity(label_opacity))
                            .child(title),
                    )
                })
        };
        let open_extension = self.open_extension(cx).map(|status| status.id);
        // 结构签名：选项序列增删或重排时变化、选中项变化时不变；指示块据此决定是否接续滑动。
        let mut structure: u64 = 0xcbf2_9ce4_8422_2325;
        let mut child_count = 0usize;
        let mut selected_child = None;
        let mut items: Vec<gpui::AnyElement> = Vec::new();
        let reveal =
            self.sidebar_transition.is_none() && std::mem::take(&mut self.reveal_sidebar_tab);
        let mut index = 0;
        let mut group = None;
        for tab in tabs.iter().filter(|tab| tab.id != TabId::About) {
            if group != Some(tab.group) && group.is_some() {
                index += 1;
                // 标题与分隔线共用同一高度，避免收尾时下面整组图标上跳。
                let slot = div().flex_none().h(space(7.5));
                items.push(
                    (if show_labels {
                        slot.pt(space(3.))
                            .px(space(2.5))
                            .kp_text(TextSize::Xs)
                            .text_color(tokens.text.muted)
                            .truncate()
                            .opacity(label_opacity)
                            .child(i18n::t(match tab.group {
                                schema::Group::Clipboard => "preferences:sidebar.clipboard",
                                _ => "preferences:sidebar.services",
                            }))
                    } else {
                        slot.flex()
                            .items_center()
                            .w(rail)
                            .px(space(2.))
                            .opacity(1. - openness * 2.)
                            .child(div().w_full().h(px(1.)).bg(tokens.border.divider))
                    })
                    .into_any_element(),
                );
                structure = hash_label(structure, "#group");
                child_count += 1;
            }
            group = Some(tab.group);
            let id = tab.id;
            let extensions = id == TabId::Extensions;
            let pages = if extensions {
                extensions::installed_pages(cx)
            } else {
                Vec::new()
            };
            let has_submenu = self.extension_nav_open && !pages.is_empty();
            let submenu_open = has_submenu && show_labels;
            if has_submenu && (collapsed || self.tab == TabId::Extensions) {
                let children = if collapsed {
                    0
                } else {
                    pages
                        .iter()
                        .position(|id| Some(id) == open_extension.as_ref())
                        .map_or(pages.len(), |position| position + 1)
                };
                self.slide_extension_scroll(index, children, collapsed, progress);
            }
            // 二级菜单收起时，打开的扩展页由「扩展」本身显示选中。
            let selected =
                !searching && id == self.tab && !(open_extension.is_some() && submenu_open);
            let mut item = nav_item(
                window,
                cx,
                id.key().into(),
                text::tab_title_of(tab),
                tab.icon,
                selected,
                false,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.navigate_to(id, None, window, cx);
            }));
            if !pages.is_empty() && show_labels {
                let child_count = pages.len();
                let label = i18n::t(if submenu_open {
                    "preferences:sidebar.collapseExtensions"
                } else {
                    "preferences:sidebar.expandExtensions"
                });
                item = item.child(
                    div()
                        .id("preferences-extensions-submenu")
                        .role(Role::Button)
                        .aria_label(label)
                        .aria_expanded(submenu_open)
                        .tab_index(0)
                        .focus_visible(|style| style.bg(tokens.fill.strong))
                        .ml_auto()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(rems(1.5))
                        .rounded(theme::radius::SM)
                        .opacity(label_opacity)
                        .text_color(tokens.text.muted)
                        .hover(|style| {
                            style
                                .bg(tokens.fill.default)
                                .text_color(tokens.text.primary)
                        })
                        .child(
                            Icon::new(IconName::ChevronDown)
                                .size(rems(0.875))
                                .when(!submenu_open, |icon| {
                                    icon.rotate(gpui::radians(-std::f32::consts::FRAC_PI_2))
                                }),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.extension_nav_open = !this.extension_nav_open;
                            if this.extension_nav_open {
                                this.reveal_nav_item(index, child_count, window);
                            }
                            cx.notify();
                        })),
                );
            }
            if reveal && selected {
                self.reveal_nav_item(index, if submenu_open { pages.len() } else { 0 }, window);
            }
            if selected {
                selected_child = Some(child_count);
            }
            items.push(item.into_any_element());
            structure = hash_label(structure, id.key());
            child_count += 1;
            index += 1;
            if !has_submenu || (collapsed && self.sidebar_transition.is_none()) {
                continue;
            }
            // 已安装的扩展各占一个二级项，点开是它自己的设置页。
            for extension in pages {
                let selected = !searching && open_extension.as_deref() == Some(extension.as_str());
                if reveal && selected {
                    self.reveal_nav_item(index, 0, window);
                }
                if selected {
                    selected_child = Some(child_count);
                }
                structure = hash_label(structure, extension.as_str());
                child_count += 1;
                index += 1;
                items.push(
                    nav_item(
                        window,
                        cx,
                        gpui::SharedString::from(format!("extension-page-{extension}")).into(),
                        extensions::name(&extension),
                        extensions::icon(&extension),
                        selected,
                        true,
                    )
                    .when(!show_labels, |item| item.invisible())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_extension_page(extension.clone(), window, cx);
                    }))
                    .into_any_element(),
                );
            }
        }
        let nav = kwikpaste_ui::motion::indicator_with_scroll_bounds(
            "preferences-sidebar-selection",
            nav_duration,
            Axis::Vertical,
            structure,
            self.sidebar_scroll.clone(),
            selected_child,
            move |bounds, window, cx| {
                let tokens = theme::components(cx).preferences;
                let accent = theme::semantic(cx).accent.solid;
                let corners = Corners::all(theme::radius::LG.to_pixels(window.rem_size()));
                let shadows = nav_state_shadow(cx);
                window.paint_drop_shadows(bounds, corners, &shadows);
                window.paint_quad(fill(bounds, tokens.nav_hover).corner_radii(corners));
                let bar = gpui::Bounds::new(
                    gpui::point(bounds.left(), bounds.top() + px(8.)),
                    gpui::size(px(3.), (bounds.size.height - px(16.)).max(px(0.))),
                );
                window.paint_quad(fill(bar, accent).corner_radii(Corners::all(px(1.5))));
            },
        )
        .id("preferences-sidebar-nav")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(space(0.5))
        .overflow_y_scroll()
        .track_scroll(&self.sidebar_scroll)
        .children(items);
        let (toggle_icon, toggle_label) = if collapsed {
            (
                PrefIcon::PanelLeftOpen,
                i18n::t("preferences:sidebar.expand"),
            )
        } else {
            (
                PrefIcon::PanelLeftClose,
                i18n::t("preferences:sidebar.collapse"),
            )
        };
        let toggle = kwikpaste_ui::icon_button(
            cx,
            "preferences-sidebar-toggle",
            kwikpaste_ui::Glyph::Path(toggle_icon.path()),
            toggle_label,
            None,
            kwikpaste_ui::IconButtonLook::Text,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.sidebar_transition = (!cx.reduce_motion()).then(|| SidebarTransition {
                start: Instant::now(),
                openness,
                scroll_y: this.sidebar_scroll.offset().y,
            });
            if this.search_expanded {
                this.search_expanded = false;
                this.clear_settings_search(window, cx);
                cx.notify();
                return;
            }
            if Self::narrow_window(window) {
                this.narrow_sidebar_open = !this.narrow_sidebar_open;
                this.reveal_sidebar_tab = true;
                cx.notify();
                return;
            }
            this.sidebar_collapsed = !this.sidebar_collapsed;
            this.reveal_sidebar_tab = true;
            if this.sidebar_collapsed {
                this.clear_settings_search(window, cx);
            }
            this.apply_patch(
                serde_json::json!({
                    "appearance": { "preferencesSidebarCollapsed": this.sidebar_collapsed }
                }),
                cx,
            );
            cx.notify();
        }));

        let brand = div()
            .flex()
            .flex_none()
            .items_center()
            .h(space(8.))
            .gap(space(1.))
            .when(show_labels, |line| {
                line.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .items_center()
                        .window_control_area(WindowControlArea::Drag)
                        .gap(space(1.5))
                        .pl(space(1.))
                        .opacity(label_opacity)
                        .child(img(ImageSource::Image(logo())).size(space(8.)).flex_none())
                        .child(
                            div()
                                .whitespace_nowrap()
                                .kp_text(TextSize::Base)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("KwikPaste"),
                        ),
                )
            })
            .justify_end()
            .child(toggle.mr(button_inset * (1. - openness)));
        let about_selected = !searching && self.tab == TabId::About;
        let about_highlight = nav_highlight(
            "preferences-sidebar-about".into(),
            about_selected,
            theme::motion::MICRO,
            window,
            cx,
        );
        let about = nav_item(
            window,
            cx,
            "sidebar-about".into(),
            text::tab_title(TabId::About),
            PrefIcon::Info,
            about_selected,
            false,
        )
        // 「关于」固定在滚动导航之外，没有滑动块可用，保留与悬浮同款的浮起层和强调条渐入。
        .relative()
        .bg(kwikpaste_ui::motion::mix(
            component_tokens.nav_hover.opacity(0.),
            component_tokens.nav_hover,
            about_highlight,
        ))
        .when(about_highlight > 0., |item| {
            item.shadow(
                nav_state_shadow(cx)
                    .into_iter()
                    .map(|mut shadow| {
                        shadow.color = shadow.color.alpha(shadow.color.a * about_highlight);
                        shadow
                    })
                    .collect(),
            )
            .child(
                div()
                    .absolute()
                    .left(px(0.))
                    .top(px(8.))
                    .w(px(3.))
                    .h(px(20.))
                    .rounded(px(1.5))
                    .bg(theme::semantic(cx).accent.solid)
                    .opacity(about_highlight),
            )
        })
        .when(
            show_labels && i18n::language() == i18n::Language::ZhCN,
            |item| {
                item.child(
                    div()
                        .ml_auto()
                        .kp_text(TextSize::Xs)
                        .text_color(tokens.text.muted)
                        .opacity(label_opacity)
                        .child(env!("CARGO_PKG_VERSION")),
                )
            },
        )
        .on_click(
            cx.listener(|this, _, window, cx| this.navigate_to(TabId::About, None, window, cx)),
        );

        div()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(rems(width))
            .overflow_hidden()
            .px(padding)
            .pb(space(3.))
            .pt(space(if narrow { 2. } else { 4.5 }))
            .gap(space(if narrow { 1.5 } else { 3.5 }))
            .border_r_1()
            .border_color(tokens.border.divider)
            .bg(crate::platform::material::preferences_sidebar_surface(cx))
            .child(brand)
            .child(nav)
            .child(about)
    }
}

impl Preferences {
    /// 跳转先退出搜索，展开目标所在的更多选项，等目标完成布局后滚动到真实设置行。
    pub(super) fn navigate_to(
        &mut self,
        tab: TabId,
        setting_id: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opening = self.tab != tab;
        if self.tab == TabId::Data {
            self.changes.data_offset = self.scroll.offset();
        }
        if opening && tab == TabId::Shortcuts {
            self.refresh_all_apps(cx);
        }
        if opening && self.tab == TabId::Sync {
            self.lan_ui.clear();
            self.abandon_remote_code(cx);
        }
        self.commit_focused_input(window, cx);
        self.tab = tab;
        self.narrow_sidebar_open = false;
        self.reveal_sidebar_tab = true;
        self.extension_page = None;
        self.shortcut_detail = None;
        self.shortcut_conflict = None;
        self.stop_recording(cx);
        self.clear_settings_search(window, cx);
        self.settings_detail = None;
        self.highlighted = None;
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        if let Some(id) = setting_id {
            let portable = core_host::core(cx).is_some_and(|core| core.paths().is_portable());
            if let Some((index, section, setting)) = schema::tabs(portable)
                .iter()
                .find(|page| page.id == tab)
                .and_then(|page| {
                    page.sections
                        .iter()
                        .enumerate()
                        .find_map(|(index, section)| {
                            section
                                .settings
                                .iter()
                                .find(|setting| setting.id == id)
                                .map(|setting| (index, section, setting))
                        })
                })
            {
                match tab {
                    TabId::General => self.general_section = index,
                    TabId::Appearance => self.appearance_section = index,
                    TabId::Window => self.window_section = index,
                    TabId::Symbols => self.symbols_section = index,
                    TabId::Paste => self.paste_section = index,
                    TabId::Organize => self.organize_section = index,
                    TabId::Capture => self.capture_section = index,
                    TabId::Shortcuts => self.shortcut_section = index,
                    TabId::Data => self.data_section = index,
                    TabId::Extensions => self.extensions_section = index,
                    TabId::About => self.about_section = index,
                    _ => {}
                }
                if setting.advanced {
                    self.advanced_expanded.insert(section.id);
                }
                if !matches!(
                    setting.control,
                    Control::LanSync
                        | Control::PanelShortcuts
                        | Control::AutoGroupRules
                        | Control::CustomRules
                        | Control::CaptureOrder
                        | Control::RetentionRules
                ) && id != "ocr.status"
                {
                    self.reveal_target(id, window, cx);
                }
            }
            if id == "ocr.status" {
                self.extension_page = Some("ocr".to_owned());
                self.detail_scroll.set_offset(gpui::point(px(0.), px(0.)));
            }
        }
        if tab == TabId::Data {
            self.refresh_storage_overview(cx);
        }
        if tab == TabId::Extensions {
            self.extension_nav_open = true;
        }
        if tab == TabId::Extensions && opening {
            self.refresh_extensions(window, cx);
            self.refresh_image_text(cx);
        }
        cx.notify();
    }
}
