//! 偏好窗口的构造、设置同步与单字段写回。

use super::lifecycle::{initial_section, initial_tab};
use super::*;

impl Preferences {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = core_host::core(cx).map_or_else(Settings::default, |core| core.settings());
        let icons = cx.new(|_| KpImageCache::with_capacity(128));
        let search = TextInput::new(i18n::t("preferences:search.placeholder"), window, cx);
        let search_subscription = search.on_event_in(window, cx, |this, event, _, cx| {
            use kwikpaste_ui::TextInputEvent;
            match event {
                TextInputEvent::Change(value) => {
                    if this.tab == TabId::Sync
                        && this.search_query.trim().is_empty()
                        && !value.trim().is_empty()
                    {
                        this.lan_ui.clear();
                        this.abandon_remote_code(cx);
                    }
                    this.search_query = value;
                    this.search_selected = 0;
                    this.search_scroll.set_offset(gpui::point(px(0.), px(0.)));
                }
                TextInputEvent::Focus => {
                    this.stop_recording(cx);
                    this.shortcut_conflict = None;
                }
                TextInputEvent::Blur => {
                    if this.search_query.trim().is_empty() {
                        this.search_expanded = false;
                    }
                }
            }
            cx.notify();
        });
        let language_value = settings.appearance.language;
        let language = SelectState::new(
            vec![
                SelectOption::new(
                    "zh-CN",
                    i18n::t("preferences:schema.settings.appearance.language.options.zh-CN"),
                ),
                SelectOption::new("en-US", "English"),
            ],
            Some(language_value.tag()),
            window,
            cx,
        );
        let language_sub = language.on_change(cx, |this, value, cx| {
            if let Some(value) = value {
                this.update(paths::LANGUAGE, json!(value.as_ref()), cx);
            }
        });
        let lan_name = TextInput::new(
            i18n::t("preferences:schema.settings.sync.lan.deviceName.placeholder"),
            window,
            cx,
        );
        lan_name.set_value(settings.sync.lan.device_name.clone(), window, cx);
        // 设备名改名会通知局域网对端，所以和数字框一样只在失焦或回车时保存。
        let lan_name_sub = lan_name.on_commit(window, cx, |this, value, _, cx| {
            if value.as_ref() != this.settings.sync.lan.device_name {
                this.update("sync.lan.deviceName", json!(value.to_string()), cx);
            }
        });
        let lan_max_image = NumberInputState::new(
            u64::from(settings.sync.lan.max_image_mb),
            kwikpaste_core::settings::LAN_SYNC_MAX_IMAGE_MB_MIN.into(),
            kwikpaste_core::settings::LAN_SYNC_MAX_IMAGE_MB_MAX.into(),
            window,
            cx,
        );
        let lan_max_image_sub = lan_max_image.on_commit(window, cx, |this, value, _, cx| {
            this.update("sync.lan.maxImageMb", json!(value), cx);
        });
        let storage_location = core_host::core(cx).and_then(|core| core.storage_location().ok());
        let mut selects = std::collections::HashMap::new();
        let mut number_inputs = std::collections::HashMap::new();
        let mut sliders = std::collections::HashMap::new();
        let mut setting_subscriptions = Vec::new();
        let row_focus = std::collections::HashMap::new();
        let settings_json = values::to_json(&settings);
        for tab in schema::tabs() {
            for section in &tab.sections {
                for setting in &section.settings {
                    match setting.control {
                        Control::Select(kind) => {
                            let numeric = matches!(kind, schema::Options::Numbers(_));
                            let selected = values::get_choice(&settings_json, setting.path_str());
                            let options = mouse_binding_options(setting, &settings)
                                .unwrap_or_else(|| select_options(setting));
                            let state = SelectState::new(options, selected.as_deref(), window, cx);
                            let path = setting.path;
                            let setting_id = setting.id;
                            let binding_action = binding_action_of(setting.id);
                            let subscription =
                                state.on_change_in(window, cx, move |this, value, window, cx| {
                                    if let (Some(path), Some(value)) = (path, value) {
                                        // 鼠标绑定点到被其它动作占用的键位：不改绑定，直接跳到占用者。
                                        if let Some(self_action) = binding_action {
                                            let key = mouse_key_from_value(&value);
                                            if let Some(owner) =
                                                mouse_key_owner(key, self_action, &this.settings)
                                            {
                                                let target = binding_action_target(owner);
                                                let current = values::get_choice(
                                                    &values::to_json(&this.settings),
                                                    path,
                                                )
                                                .unwrap_or_default();
                                                cx.defer_in(window, move |this, window, cx| {
                                                    if let Some(state) =
                                                        this.selects.get(setting_id)
                                                    {
                                                        state.set_value(&current, window, cx);
                                                    }
                                                    if let Some((tab, target)) = target {
                                                        this.navigate_to(
                                                            tab,
                                                            Some(target),
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                });
                                                cx.notify();
                                                return;
                                            }
                                        }
                                        this.apply_patch(
                                            values::choice_patch(path, &value, numeric),
                                            cx,
                                        );
                                    }
                                });
                            setting_subscriptions.push(subscription);
                            selects.insert(setting.id, state);
                        }
                        Control::Slider { min, max } => {
                            let value = values::get_u64(&settings_json, setting.path_str())
                                .clamp(u64::from(min), u64::from(max))
                                as u8;
                            let state = SliderState::new(value, min, max, cx);
                            let path = setting.path;
                            setting_subscriptions.push(state.on_change(cx, |_, cx| cx.notify()));
                            setting_subscriptions.push(state.on_commit(
                                cx,
                                move |this, value, cx| {
                                    if let Some(path) = path {
                                        this.update(path.path(), json!(value), cx);
                                    }
                                },
                            ));
                            sliders.insert(setting.id, state);
                        }
                        Control::Number { min, max, .. } => {
                            let value = values::get(&settings_json, setting.path_str())
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(min);
                            let mut state = NumberInputState::new(value, min, max, window, cx);
                            if setting.id == "history.maxCount" {
                                state = state.with_zero_placeholder(
                                    i18n::t("preferences:controls.unlimited"),
                                    window,
                                    cx,
                                );
                            }
                            let path = setting.path;
                            let subscription =
                                state.on_commit(window, cx, move |this, value, _, cx| {
                                    if let Some(path) = path {
                                        this.update(path.path(), json!(value), cx);
                                    }
                                });
                            setting_subscriptions.push(subscription);
                            number_inputs.insert(setting.id, state);
                        }
                        _ => {}
                    }
                }
            }
        }
        let mut tag_colors = std::collections::HashMap::new();
        for kind in TagKind::ALL {
            let input = TextInput::new(
                i18n::t("preferences:schema.settings.appearance.categoryTags.colorPlaceholder"),
                window,
                cx,
            );
            if let Some(color) = settings.clipboard.category_tags.color(kind) {
                input.set_value(color.to_owned(), window, cx);
            }
            let subscription = input.on_commit(window, cx, move |this, value, window, cx| {
                this.commit_tag_color(kind, value.as_ref(), window, cx);
            });
            setting_subscriptions.push(subscription);
            tag_colors.insert(kind, input);
        }
        let retention_value = NumberInputState::new(
            u64::from(settings.clipboard.history.retention.value),
            0,
            u64::from(u32::MAX),
            window,
            cx,
        );
        let retention_value_sub = retention_value.on_commit(window, cx, |this, value, _, cx| {
            this.change_retention(Some(value as u32), None, cx);
        });
        number_inputs.insert("history.retention.value", retention_value);
        let retention_unit = match settings.clipboard.history.retention.unit {
            kwikpaste_core::settings::RetentionUnit::Minutes => "minutes",
            kwikpaste_core::settings::RetentionUnit::Hours => "hours",
            kwikpaste_core::settings::RetentionUnit::Days => "days",
            kwikpaste_core::settings::RetentionUnit::Weeks => "weeks",
            kwikpaste_core::settings::RetentionUnit::Months => "months",
            kwikpaste_core::settings::RetentionUnit::Forever => "forever",
        };
        let retention_unit_state =
            SelectState::new(retention_unit_options(), Some(retention_unit), window, cx);
        let retention_unit_sub =
            retention_unit_state.on_change_in(window, cx, |this, value, _, cx| {
                if let Some(value) = value {
                    this.change_retention(None, Some(retention_unit_from_key(&value)), cx);
                }
            });
        selects.insert("history.retention.unit", retention_unit_state);
        // 材质切换后窗口重套背板，分层底色也要跟着重画；选项显示的仍是用户的设置值。
        let material_subscription =
            cx.observe_global::<crate::platform::material::WindowMaterial>(|_, cx| cx.notify());
        let hotkey_status_subscription =
            cx.observe_global::<hotkey::RegistrationStatus>(|_, cx| cx.notify());
        // 截图验收（只在自测里）：`KP_PREFERENCES_DEMO` 为 rule / export / export-readable / apps
        // 时打开对应的弹框。
        // 弹框挂在窗口的 Root 上，要等 `open_window` 装好 Root 之后才能弹。
        if crate::selftest::active()
            && let Ok(demo) = std::env::var("KP_PREFERENCES_DEMO")
        {
            cx.spawn_in(window, async move |this, cx| {
                let _ = this.update_in(cx, |this, window, cx| match demo.as_str() {
                    "rule" => this.add_retention_rule(window, cx),
                    "export" => this.open_export(ExportKind::Backup, window, cx),
                    "export-readable" => this.open_export(ExportKind::Readable, window, cx),
                    "apps" => this.open_source_apps(window, cx),
                    other => log::warn!("unknown preferences demo {other}"),
                });
            })
            .detach();
        }
        let lan_state = core_host::core(cx).map(|core| core.lan_sync_state());
        let (translate, translate_subscriptions) =
            translate::TranslateControls::new(&settings, window, cx);
        let (remote, remote_subscriptions) =
            remote_sync::RemoteControls::new(&settings, window, cx);
        let subscriptions: Vec<Subscription> = core_events(cx)
            .map(|events| {
                cx.subscribe_in(&events, window, |this, _, event: &CoreEvent, window, cx| {
                    if let CoreEvent::SettingsUpdated { delta, .. } = event {
                        this.sync_settings(delta, window, cx);
                    }
                    if matches!(
                        event,
                        CoreEvent::GroupsUpdated | CoreEvent::ClipboardReloaded
                    ) {
                        this.refresh_groups(window, cx);
                    }
                    if matches!(
                        event,
                        CoreEvent::LanSyncChanged | CoreEvent::LanDevicePaired { .. }
                    ) && let Some(core) = core_host::core(cx)
                    {
                        let state = core.lan_sync_state();
                        if matches!(event, CoreEvent::LanDevicePaired { .. }) {
                            this.lan_ui.paired();
                        }
                        if !state.running && this.lan_state.as_ref().is_some_and(|old| old.running)
                        {
                            this.lan_ui.clear();
                        }
                        this.lan_state = Some(state);
                        cx.notify();
                    }
                    if matches!(event, CoreEvent::RemoteSyncChanged)
                        && let Some(core) = core_host::core(cx)
                    {
                        this.remote.state = Some(core.remote_sync_state());
                        cx.notify();
                    }
                    if matches!(event, CoreEvent::WeTypeChanged) && this.tab == TabId::Extensions {
                        cx.notify();
                    }
                    // 扩展生命周期变化会使缓存的能力状态失效，并刷新识别状态。
                    if matches!(event, CoreEvent::ExtensionsChanged) {
                        this.ocr_support = None;
                        this.ocr_refresh = this.ocr_refresh.wrapping_add(1);
                        this.translate.reload_ai(window, cx);
                        cx.notify();
                    }
                    if this.tab == TabId::Extensions
                        && matches!(event, CoreEvent::OcrChanged | CoreEvent::ExtensionsChanged)
                    {
                        this.refresh_image_text(cx);
                    }
                    // 停在数据概览页时，新采集、清理和分组变化都实时反映到统计上。
                    if matches!(event, CoreEvent::ClipboardReloaded) {
                        this.storage_location =
                            core_host::core(cx).and_then(|core| core.storage_location().ok());
                        this.icons.update(cx, |icons, cx| icons.clear(None, cx));
                        cx.notify();
                    }
                    if this.tab == TabId::Data && matches!(event, CoreEvent::CleanupStatus(_)) {
                        cx.notify();
                    }
                    if this.tab == TabId::Data
                        && matches!(
                            event,
                            CoreEvent::ClipboardUpserted { .. }
                                | CoreEvent::ItemMetaChanged { .. }
                                | CoreEvent::ClipboardCleaned { .. }
                                | CoreEvent::ClipboardReloaded
                                | CoreEvent::GroupsUpdated
                        )
                    {
                        this.refresh_storage_overview(cx);
                    }
                })
            })
            .into_iter()
            .chain([
                search_subscription,
                language_sub,
                lan_name_sub,
                lan_max_image_sub,
                retention_value_sub,
                retention_unit_sub,
                material_subscription,
                hotkey_status_subscription,
            ])
            .chain(setting_subscriptions)
            .chain(translate_subscriptions)
            .chain(remote_subscriptions)
            .collect();
        let mut subscriptions = subscriptions;
        subscriptions.push(cx.observe(&icons, |_, _, cx| cx.notify()));
        if let Some(state) = cx
            .try_global::<crate::platform::updater::ExtensionStateHost>()
            .map(|host| host.0.clone())
        {
            subscriptions.push(cx.observe(&state, |_, _, cx| cx.notify()));
        }
        // 窗口一打开就有焦点，Esc 不用先点一下界面就能关窗。
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // 录制时按键只送到根节点：切到别的应用或焦点移到别的控件，就结束录制、恢复全局热键。
        let was_active = std::rc::Rc::new(std::cell::Cell::new(window.is_window_active()));
        subscriptions.push(
            cx.observe_window_activation(window, move |this, window, cx| {
                let active = window.is_window_active();
                if !active {
                    this.stop_recording(cx);
                } else if !was_active.replace(true) {
                    // 最小化或切走后再回到窗口：清掉归并页缓存让它按当前数据库重拉，避免显示空列表。
                    this.source_app_merge_view = None;
                    this.source_app_merge_visible = false;
                    cx.notify();
                }
                was_active.set(active);
            }),
        );
        subscriptions.push(cx.on_blur(&focus, window, |this, _, cx| this.stop_recording(cx)));

        let view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |this, cx| this.prepare_close(window, cx))
                .unwrap_or(true)
        });
        let scroll = ScrollHandle::new();
        let setting_anchors = schema::tabs()
            .iter()
            .flat_map(|tab| &tab.sections)
            .flat_map(|section| &section.settings)
            .map(|setting| (setting.id, ScrollAnchor::for_handle(scroll.clone())))
            .collect();
        let tab = initial_tab();
        let group_bar_layout = core_host::core(cx).cloned().map(|core| {
            let source: Arc<dyn ClipboardSource> =
                Arc::new(clipboard::source::core_source::CoreSource::new(core));
            let enabled = settings.clipboard.window.group_bar.clone();
            group_bar_layout::GroupBarLayout::new(
                normalized_order(&enabled, &GroupBarEntry::ALL),
                enabled,
                source,
                cx.weak_entity(),
                cx,
            )
        });
        let mut sections = [0; TabId::COUNT];
        sections[tab.index()] = initial_section();
        let mut preferences = Self {
            tab,
            sections,
            advanced_expanded: Default::default(),
            row_focus: RefCell::new(row_focus),
            settings_detail: None,
            detail_scroll: ScrollHandle::new(),
            highlighted: None,
            search_query: SharedString::default(),
            search_scroll: ScrollHandle::new(),
            search_selected: 0,
            sidebar_scroll: ScrollHandle::new(),
            reveal_sidebar_tab: true,
            search_expanded: false,
            setting_anchors,
            sidebar_collapsed: settings.appearance.preferences_sidebar_collapsed,
            narrow_sidebar_open: false,
            sidebar_transition: None,
            settings,
            window_handle: window.window_handle(),
            changes: cleanup::Changes::default(),
            search,
            _subscriptions: subscriptions,
            language,
            selects,
            options_language: i18n::language(),
            number_inputs,
            sliders,
            scroll,
            focus,
            recording: None,
            shortcut_detail: None,
            shortcut_scroll: ScrollHandle::new(),
            recording_panel: None,
            shortcut_conflict: None,
            storage_overview: None,
            storage_failed: false,
            storage_load: None,
            storage_location,
            storage_migrating: false,
            lan_state,
            lan_ui: lan_sync::LanUi::default(),
            extensions_expanded: Default::default(),
            extension_page: None,
            extension_nav_open: tab == TabId::Extensions,
            ocr_status: None,
            ocr_refresh: 0,
            ocr_support: None,
            lan_name,
            translate,
            lan_max_image,
            remote,
            icons,
            groups: Vec::new(),
            auto_group_apps: Vec::new(),
            all_apps: Vec::new(),
            running_apps: Vec::new(),
            tag_colors,
            group_bar_layout,
            auto_start_registered: false,
            run_as_admin_registered: false,
            source_app_merge_view: None,
            source_app_merge_loading: false,
            source_app_merge_generation: 0,
            source_app_merge_visible: false,
            source_app_expanded: Default::default(),
        };
        preferences.refresh_groups(window, cx);
        preferences.refresh_auto_group_apps(window, cx);
        preferences.refresh_all_apps(cx);
        preferences.refresh_autostart_state(cx);
        preferences
    }

    /// 分组增删、改名或导入后刷新分组列表（自动归组规则显示分组名用）。
    pub(super) fn refresh_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let groups = match core.list_groups().await {
                Ok(groups) => groups,
                Err(error) => {
                    log::warn!("groups could not be loaded: {error:#}");
                    return;
                }
            };
            let _ = this.update_in(cx, |this, _window, cx| {
                this.groups = groups;
                cx.notify();
            });
        })
        .detach();
    }

    /// 后台读取计划任务状态并刷新两个开关，避免打开偏好页时同步拉起 `schtasks` 卡顿。
    pub(super) fn refresh_autostart_state(&mut self, cx: &mut Context<Self>) {
        crate::platform::autostart::registered_state_async(
            cx,
            |(auto_start, run_as_admin), this, cx| {
                this.auto_start_registered = auto_start;
                this.run_as_admin_registered = run_as_admin;
                cx.notify();
            },
        );
    }

    /// 把刚查到的系统任务状态写入缓存并重绘。
    pub(super) fn apply_autostart_state(
        &mut self,
        cx: &mut App,
        (auto_start, run_as_admin): (bool, bool),
    ) {
        self.auto_start_registered = auto_start;
        self.run_as_admin_registered = run_as_admin;
        cx.refresh_windows();
    }

    /// 当前归并归属快照，供偏好页各处应用 id 比较共用。
    pub(super) fn app_canonical(&self, cx: &App) -> app_ids::AppCanonical {
        core_host::core(cx)
            .map(|core| core.app_canonical())
            .unwrap_or_default()
    }

    /// 全量已知应用只用来给已勾选但未运行的应用补名称与图标；候选列表由运行中应用加已保存选择组成。
    pub(super) fn refresh_all_apps(&self, cx: &mut Context<Self>) {
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let (all, running) =
                futures::future::join(core.list_all_apps(), core.list_running_apps()).await;
            let all = match all {
                Ok(apps) => apps,
                Err(error) => {
                    log::warn!("could not load known apps: {error:#}");
                    return;
                }
            };
            let running = match running {
                Ok(apps) => apps,
                Err(error) => {
                    log::warn!("could not load running apps: {error:#}");
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.all_apps = all;
                this.running_apps = running;
                cx.notify();
            });
        })
        .detach();
    }

    /// 切换界面语言后，下拉选项与占位文字换成新语言（选中值不变）。
    pub(super) fn relabel_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let language = i18n::language();
        if self.options_language == language {
            return;
        }
        self.options_language = language;
        for setting in schema::tabs()
            .iter()
            .flat_map(|tab| &tab.sections)
            .flat_map(|section| &section.settings)
        {
            if let (Control::Select(_), Some(state)) =
                (setting.control, self.selects.get(setting.id))
            {
                let options = mouse_binding_options(setting, &self.settings)
                    .unwrap_or_else(|| select_options(setting));
                state.set_options(options, window, cx);
            }
        }
        if let Some(state) = self.selects.get("history.retention.unit") {
            state.set_options(retention_unit_options(), window, cx);
        }
        self.search
            .set_placeholder(i18n::t("preferences:search.placeholder"), window, cx);
        if let Some(state) = self.number_inputs.get("history.maxCount") {
            state.set_placeholder(i18n::t("preferences:controls.unlimited"), window, cx);
        }
        self.lan_name.set_placeholder(
            i18n::t("preferences:schema.settings.sync.lan.deviceName.placeholder"),
            window,
            cx,
        );
        self.translate.relabel(&self.settings, window, cx);
        self.remote.relabel(window, cx);
    }

    /// 导入或其它入口更新设置后，同步快照及独立持有状态的控件；下拉、数字框和滑块只同步这次改到的。
    /// 分组列表由 `GroupsUpdated` 单独刷新。
    pub(super) fn sync_settings(
        &mut self,
        delta: &SettingsDelta,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(core) = core_host::core(cx) else {
            return;
        };
        self.settings = core.settings();
        let settings = values::to_json(&self.settings);
        for setting in schema::tabs()
            .iter()
            .flat_map(|tab| &tab.sections)
            .flat_map(|section| &section.settings)
        {
            let Some(path) = setting.path.filter(|key| delta.touches(key.path())) else {
                continue;
            };
            if let Some(state) = self.selects.get(setting.id)
                && let Some(value) = values::get_choice(&settings, path)
            {
                state.set_value(&value, window, cx);
            }
            if let Some(state) = self.number_inputs.get(setting.id) {
                state.set_value(values::get_u64(&settings, path), window, cx);
            }
            if let Some(state) = self.sliders.get(setting.id) {
                state.set_value(values::get_u64(&settings, path).min(100) as u8, window, cx);
            }
        }
        if delta.touches(paths::MOUSE_BINDINGS) {
            for setting in schema::tabs()
                .iter()
                .flat_map(|tab| &tab.sections)
                .flat_map(|section| &section.settings)
                .filter(|setting| setting.id.starts_with("binding."))
            {
                if let (Control::Select(_), Some(state)) =
                    (setting.control, self.selects.get(setting.id))
                {
                    let options = mouse_binding_options(setting, &self.settings)
                        .unwrap_or_else(|| select_options(setting));
                    state.set_options(options, window, cx);
                }
            }
        }
        if let Some(value) = values::get_choice(&settings, paths::LANGUAGE) {
            self.language.set_value(&value, window, cx);
        }
        // 输入框里还没提交的内容只在这次改到它时才被覆盖。
        if delta.touches("sync.lan.deviceName")
            && self.lan_name.value(cx).as_ref() != self.settings.sync.lan.device_name
        {
            self.lan_name
                .set_value(self.settings.sync.lan.device_name.clone(), window, cx);
        }
        if delta.touches("sync.lan.maxImageMb") {
            self.lan_max_image.set_value(
                u64::from(self.settings.sync.lan.max_image_mb),
                window,
                cx,
            );
        }
        self.sidebar_collapsed = self.settings.appearance.preferences_sidebar_collapsed;
        if delta.touches(paths::RETENTION) {
            self.sync_retention(window, cx);
        }
        if delta.touches(paths::CATEGORY_TAGS) {
            for (kind, input) in &self.tag_colors {
                input.set_value(
                    self.settings
                        .clipboard
                        .category_tags
                        .color(*kind)
                        .unwrap_or("")
                        .to_owned(),
                    window,
                    cx,
                );
            }
        }
        if delta.touches("extensions.translate") {
            self.translate.sync(&self.settings, window, cx);
        }
        self.remote.sync(&self.settings, delta, window, cx);
        cx.notify();
    }

    /// 取消保留策略编辑或外部更新后，两个控件都回到已保存的值。
    pub(super) fn sync_retention(&self, window: &mut Window, cx: &mut Context<Self>) {
        let retention = &self.settings.clipboard.history.retention;
        if let Some(state) = self.number_inputs.get("history.retention.value") {
            state.set_value(u64::from(retention.value), window, cx);
        }
        if let Some(state) = self.selects.get("history.retention.unit") {
            state.set_value(retention_unit_key(retention.unit), window, cx);
        }
    }

    /// 值和单位各自提交，预演前合并成一份候选设置。
    pub(super) fn change_retention(
        &mut self,
        value: Option<u32>,
        unit: Option<RetentionUnit>,
        cx: &mut Context<Self>,
    ) {
        if let Some(value) = value {
            self.update(paths::RETENTION_VALUE, json!(value), cx);
        }
        if let Some(unit) = unit {
            self.update(paths::RETENTION_UNIT, json!(unit), cx);
        }
    }

    pub(super) fn update(
        &mut self,
        path: &'static str,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let mut patch = values::patch(path, value.clone());
        if path == paths::DENSITY
            && value == "custom"
            && let Some(seed) = values::custom_density_seed(&self.settings)
        {
            patch = values::merge(patch, seed);
        }
        self.apply_patch(patch, cx);
    }

    /// 关窗前提交正在编辑的数字框、设备名和翻译的 AI 接口：它们只在失焦或回车时保存，
    /// 移除窗口不会再发失焦。
    pub(super) fn commit_focused_input(&self, window: &Window, cx: &mut App) {
        for state in self.number_inputs.values().chain([&self.lan_max_image]) {
            state.commit_if_focused(window, cx);
        }
        self.lan_name.commit_if_focused(window, cx);
        for input in self.tag_colors.values() {
            input.commit_if_focused(window, cx);
        }
        self.translate.commit_if_focused(window, cx);
        self.remote.commit_if_focused(window, cx);
    }

    /// 分段与磁贴选定后写回设置；换音色时顺带试听，点已选中的音色也再响一次。
    pub(super) fn choice_handler(
        &self,
        path: Option<SettingKey>,
        numeric: bool,
        cx: &Context<Self>,
    ) -> choices::OnSelect {
        let entity = cx.entity().downgrade();
        Rc::new(move |value, _, cx| {
            let Some(path) = path else {
                return;
            };
            let paste = path == SettingKey::PasteSoundTone;
            if value == "custom" && (paste || path == SettingKey::CopySoundTone) {
                let _ = entity.update(cx, |this, cx| this.select_custom_sound(paste, cx));
                return;
            }
            let _ = entity.update(cx, |this, cx| {
                if path == SettingKey::CopySoundTone
                    && let Ok(tone) = serde_json::from_value(json!(value))
                {
                    this.preview_copy_sound(tone, cx);
                }
                if paste && let Ok(tone) = serde_json::from_value(json!(value)) {
                    this.preview_paste_sound(tone, cx);
                }
                if numeric {
                    this.apply_patch(values::choice_patch(path, value, true), cx);
                } else {
                    // 走 `update`：切到自定义密度时要带上当前档位的间距作起点。
                    this.update(path.path(), json!(value), cx);
                }
            });
        })
    }

    /// 当前配置指向的自定义 WAV 路径；拒绝带目录的文件名，与 core 播放时的校验一致。
    pub(super) fn custom_sound_path(&self, paste: bool, cx: &App) -> Option<std::path::PathBuf> {
        let file = if paste {
            self.settings.clipboard.feedback.paste_sound_file.as_deref()
        } else {
            self.settings.clipboard.feedback.copy_sound_file.as_deref()
        }?;
        let path = std::path::Path::new(file);
        if path.file_name()? != file || !file.ends_with(".wav") {
            return None;
        }
        Some(core_host::core(cx)?.paths().config_dir().ok()?.join(file))
    }

    /// 仅在自定义 WAV 文件缺失时返回置灰说明（导入时路径 + 失效提示）；正常状态不展示路径。
    pub(super) fn custom_sound_missing_description(
        &self,
        paste: bool,
        cx: &App,
    ) -> Option<gpui::SharedString> {
        let path = self.custom_sound_path(paste, cx)?;
        if path.is_file() {
            return None;
        }
        let displayed = if paste {
            self.settings
                .clipboard
                .feedback
                .paste_sound_source
                .as_deref()
        } else {
            self.settings
                .clipboard
                .feedback
                .copy_sound_source
                .as_deref()
        }
        .filter(|source| !source.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let section = if paste { "paste" } else { "copy" };
        let missing = i18n::t(&format!(
            "preferences:schema.settings.{section}.sound.custom.missing"
        ));
        Some(format!("{displayed} · {missing}").into())
    }

    fn sound_volume_percent(&self, paste: bool, cx: &App) -> u8 {
        if paste {
            self.sliders.get("paste.sound.volume").map_or(
                self.settings.clipboard.feedback.paste_sound_volume.min(100),
                |state| state.value(cx),
            )
        } else {
            self.sliders.get("copy.sound.volume").map_or(
                self.settings.clipboard.feedback.copy_sound_volume.min(100),
                |state| state.value(cx),
            )
        }
    }

    /// 点击「自定义 WAV」：只切换到自定义音色；已有有效文件时按当前音量试听，不弹文件选择器。
    pub(super) fn select_custom_sound(&mut self, paste: bool, cx: &mut Context<Self>) {
        if self
            .custom_sound_path(paste, cx)
            .is_some_and(|path| path.is_file())
        {
            let volume = self.sound_volume_percent(paste, cx);
            if let Some(core) = core_host::core(cx) {
                if paste {
                    core.preview_paste_sound(CopySoundTone::Custom, volume);
                } else {
                    core.play_copy_sound(CopySoundTone::Custom, volume);
                }
            }
        }
        let tone_path = if paste {
            SettingKey::PasteSoundTone
        } else {
            SettingKey::CopySoundTone
        };
        self.apply_patch(values::patch(tone_path.path(), json!("custom")), cx);
    }

    /// 是否已配置自定义 WAV（决定是否显示删除按钮，文件失效时也可清除配置）。
    pub(super) fn has_custom_sound(&self, paste: bool) -> bool {
        if paste {
            self.settings.clipboard.feedback.paste_sound_file.is_some()
        } else {
            self.settings.clipboard.feedback.copy_sound_file.is_some()
        }
    }

    /// 标题下方的音源文件名：优先导入时的原始文件名，缺省退回私有化文件名。
    pub(super) fn custom_sound_filename(&self, paste: bool) -> Option<gpui::SharedString> {
        let feedback = &self.settings.clipboard.feedback;
        let (source, file) = if paste {
            (
                feedback.paste_sound_source.as_deref(),
                feedback.paste_sound_file.as_deref(),
            )
        } else {
            (
                feedback.copy_sound_source.as_deref(),
                feedback.copy_sound_file.as_deref(),
            )
        };
        let name = source
            .and_then(|source| std::path::Path::new(source).file_name())
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .or(file)?;
        Some(name.to_owned().into())
    }

    /// 删除自定义 WAV：移除私有化文件、清空配置，并在音色仍为自定义时回退到经典音。
    pub(super) fn delete_custom_sound(&mut self, paste: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.custom_sound_path(paste, cx) {
            if let Err(error) = std::fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                log::warn!("custom sound removal failed: {error:#}");
            }
        }
        let (tone, tone_key, file_key, source_key) = if paste {
            (
                self.settings.clipboard.feedback.paste_sound_tone,
                SettingKey::PasteSoundTone,
                SettingKey::PasteSoundFile,
                SettingKey::PasteSoundSource,
            )
        } else {
            (
                self.settings.clipboard.feedback.copy_sound_tone,
                SettingKey::CopySoundTone,
                SettingKey::CopySoundFile,
                SettingKey::CopySoundSource,
            )
        };
        let mut patch = values::merge(
            values::patch(file_key.path(), json!(null)),
            values::patch(source_key.path(), json!(null)),
        );
        if tone == CopySoundTone::Custom {
            patch = values::merge(patch, values::patch(tone_key.path(), json!("classic")));
        }
        self.apply_patch(patch, cx);
    }

    /// 选一份自定义 WAV 并私有化导入；取消则保持原音色，失败弹 toast，成功后写设置并试听。
    pub(super) fn pick_custom_sound(
        &self,
        paste: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt_key = if paste {
            "preferences:schema.settings.paste.sound.custom.prompt"
        } else {
            "preferences:schema.settings.copy.sound.custom.prompt"
        };
        let prompt = clipboard::view::pin::prompt_file_with_types(
            Some(i18n::t(prompt_key)),
            &[("WAV (*.wav)", "*.wav")],
            cx,
        );
        let Some(core) = core_host::core(cx).cloned() else {
            return;
        };
        let volume = self.sound_volume_percent(paste, cx);
        let entity = cx.entity().downgrade();
        window
            .spawn(cx, async move |cx| {
                let Some(path) = prompt.await else {
                    return;
                };
                let source = path.to_string_lossy().into_owned();
                let import_core = core.clone();
                let imported = cx
                    .background_executor()
                    .spawn(async move { import_core.import_sound(&path) })
                    .await;
                let _ = cx.update(|window, cx| match imported {
                    Ok(file) => {
                        core.play_custom_sound(&file, volume);
                        let tone_path = if paste {
                            SettingKey::PasteSoundTone
                        } else {
                            SettingKey::CopySoundTone
                        };
                        let file_path = if paste {
                            SettingKey::PasteSoundFile
                        } else {
                            SettingKey::CopySoundFile
                        };
                        let source_path = if paste {
                            SettingKey::PasteSoundSource
                        } else {
                            SettingKey::CopySoundSource
                        };
                        let patch = values::merge(
                            values::merge(
                                values::patch(tone_path.path(), json!("custom")),
                                values::patch(file_path.path(), json!(file)),
                            ),
                            values::patch(source_path.path(), json!(source)),
                        );
                        if let Some(entity) = entity.upgrade() {
                            let _ = entity.update(cx, |this, cx| this.apply_patch(patch, cx));
                        }
                    }
                    Err(err) => {
                        log::warn!("custom sound import failed: {err:#}");
                        let error_key = if paste {
                            "preferences:schema.settings.paste.sound.custom.invalid"
                        } else {
                            "preferences:schema.settings.copy.sound.custom.invalid"
                        };
                        toast::show(Toast::error(i18n::t(error_key)), window, cx);
                    }
                });
            })
            .detach();
    }

    /// 试听取滑块当前值，不等待异步落盘；平台层异步播放，不阻塞偏好窗。
    pub(super) fn preview_copy_sound(&self, tone: CopySoundTone, cx: &App) {
        let volume_percent = self.sound_volume_percent(false, cx);
        if let Some(core) = core_host::core(cx) {
            core.play_copy_sound(tone, volume_percent);
        }
    }

    /// 粘贴提示音试听，音色与音量独立于复制提示音。
    pub(super) fn preview_paste_sound(&self, tone: CopySoundTone, cx: &App) {
        let volume_percent = self.sound_volume_percent(true, cx);
        if let Some(core) = core_host::core(cx) {
            core.preview_paste_sound(tone, volume_percent);
        }
    }
}
