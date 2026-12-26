//! 偏好窗口的创建、打开入口、初始页面与置前。

use super::*;

const WINDOW_MIN_SIZE: gpui::Size<gpui::Pixels> = size(px(640.), px(480.));

pub(super) struct PreferencesWindow {
    handle: AnyWindowHandle,
    view: WeakEntity<Preferences>,
}

impl Global for PreferencesWindow {}

pub(crate) fn logo() -> Arc<Image> {
    static LOGO: std::sync::LazyLock<Arc<Image>> = std::sync::LazyLock::new(|| {
        let bytes: &[u8] = if cfg!(target_os = "macos") {
            include_bytes!("../../../assets/logo-mac.png")
        } else {
            include_bytes!("../../../assets/logo.png")
        };
        Arc::new(Image::from_bytes(gpui::ImageFormat::Png, bytes.to_vec()))
    });
    LOGO.clone()
}

pub(super) fn window_size(cx: &App) -> gpui::Size<gpui::Pixels> {
    let scale = kwikpaste_ui::theme::text_scale(cx);
    size(px(980. * scale), px(700. * scale))
}

pub(super) fn initial_tab() -> TabId {
    if crate::selftest::active() {
        match std::env::var("KP_PREFERENCES_TAB").ok().as_deref() {
            Some("shortcuts") => TabId::Shortcuts,
            Some("capture") => TabId::Capture,
            Some("organize") => TabId::Organize,
            Some("window") => TabId::Window,
            Some("symbols") => TabId::Symbols,
            Some("paste") => TabId::Paste,
            Some("sync") => TabId::Sync,
            Some("extensions") => TabId::Extensions,
            Some("data" | "overview") => TabId::Data,
            Some("about") => TabId::About,
            _ => TabId::General,
        }
    } else {
        TabId::General
    }
}

/// 截图验收用：自测里可用 `KP_PREFERENCES_SECTION` 指定当前页的二级分区下标。
pub(super) fn initial_section() -> usize {
    if !crate::selftest::active() {
        return 0;
    }
    std::env::var("KP_PREFERENCES_SECTION")
        .ok()
        .and_then(|section| section.parse().ok())
        .unwrap_or(0)
}

static STORAGE_WARNING_SHOWN: AtomicBool = AtomicBool::new(false);

pub(crate) fn open(cx: &mut App) -> anyhow::Result<()> {
    if let Some((handle, view)) = cx
        .try_global::<PreferencesWindow>()
        .map(|window| (window.handle, window.view.clone()))
    {
        let _ = handle.update(cx, |_, window, cx| {
            let _ = view.update(cx, |this, cx| {
                this.refresh_all_apps(cx);
                this.refresh_autostart_state(cx);
                this.source_app_merge_view = None;
                if this.tab == TabId::Extensions {
                    this.refresh_extensions(window, cx);
                    this.refresh_image_text(cx);
                }
            });
            recall_window(window, cx);
        });
        return Ok(());
    }
    let options = WindowOptions {
        window_min_size: Some(WINDOW_MIN_SIZE),
        titlebar: Some(kwikpaste_ui::titlebar_options(i18n::t(
            "preferences:windowTitle",
        ))),
        ..crate::platform::centered_window(window_size(cx), cx)
    };
    let (handle, view) = crate::platform::open_window(options, cx, |window, cx| {
        let view = cx.new(|cx| Preferences::new(window, cx));
        view.update(cx, |this, cx| {
            this.refresh_storage_overview(cx);
            this.refresh_image_text(cx);
            if this.tab == TabId::Extensions {
                this.refresh_extensions(window, cx);
            }
        });
        if view
            .read(cx)
            .storage_location
            .as_ref()
            .is_some_and(|location| location.unavailable_custom_path.is_some())
            && !STORAGE_WARNING_SHOWN.swap(true, Ordering::Relaxed)
        {
            toast::show(
                Toast::warning(i18n::t("preferences:storageLocation.unavailableToast")),
                window,
                cx,
            );
        }
        crate::platform::reveal_after_first_frame(window, cx, |window, cx| {
            bring_window_to_front(window, cx);
        });
        view
    })?;
    cx.set_global(PreferencesWindow {
        handle,
        view: view.downgrade(),
    });
    let window_id = handle.window_id();
    let owner = view.entity_id();
    cx.on_window_closed(move |cx, closed_id| {
        if closed_id == window_id {
            hotkey::resume(owner, cx);
            let _ = cx.remove_global::<PreferencesWindow>();
        }
    })
    .detach();
    Ok(())
}

/// 导入确认框开在唯一的偏好窗里：已经开着就复用并带到前台，否则先打开。
pub(crate) fn open_import(path: PathBuf, cx: &mut App) -> anyhow::Result<()> {
    open(cx)?;
    let Some(handle) = cx
        .try_global::<PreferencesWindow>()
        .map(|window| window.handle)
    else {
        return Ok(());
    };
    handle.update(cx, |_, window, cx| {
        Preferences::show_import_confirmation(path, window, cx);
    })
}

/// 把窗口留在原处带到前台。
pub(crate) fn bring_window_to_front(window: &Window, cx: &App) {
    raise_window(window, false, cx);
}

/// 再次打开已经开着的窗口：不在光标所在的屏幕就先挪过来，再带到前台。
pub(crate) fn recall_window(window: &Window, cx: &App) {
    raise_window(window, true, cx);
}

/// 挪窗口、取前台会同步收到窗口消息；放到任务里，等调用方的 GPUI 借用（窗口 update、托盘 dispatch）结束后再做，
/// 否则这些消息回调拿不到 App / 窗口，日志里会是 `RefCell already borrowed` / `window not found`。
#[cfg(target_os = "windows")]
fn raise_window(window: &Window, follow_cursor: bool, cx: &App) {
    use kwikpaste_os::win::foreground::{bring_to_front, move_to_cursor_monitor};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get();
    cx.spawn(async move |_| {
        if follow_cursor && let Err(err) = move_to_cursor_monitor(hwnd) {
            log::warn!("could not move the window to the current monitor: {err}");
        }
        let _ = bring_to_front(hwnd);
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn raise_window(window: &Window, follow_cursor: bool, cx: &App) {
    use kwikpaste_os::mac::window::OrdinaryWindow;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: 正在借用的 GPUI 窗口，NSView 此刻有效；之后由 OrdinaryWindow 持有 NSWindow。
    let native = match unsafe { OrdinaryWindow::from_raw(handle.ns_view) } {
        Ok(native) => native,
        Err(err) => {
            log::warn!("could not get the native preferences window: {err}");
            return;
        }
    };
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        // 窗口在这之前关掉了就不再显示它。
        if handle.update(cx, |_, _, _| ()).is_err() {
            return;
        }
        if follow_cursor && let Err(err) = native.move_to_cursor_screen() {
            log::warn!("could not move the window to the current screen: {err}");
        }
        if let Err(err) = native.bring_to_front() {
            log::warn!("could not bring the preferences window to front: {err}");
        }
    })
    .detach();
}
