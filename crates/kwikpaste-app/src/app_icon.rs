//! 来源应用图标的解码键与缓存渲染：偏好页各应用列表与主面板筛选菜单共用。

use std::sync::Arc;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, Entity, ImageSource,
    IntoElement as _, ParentElement as _, Rems, RenderImage, SharedString, Styled as _, Window,
    div, img, rems,
};
use kwikpaste_ui::{
    Icon, IconName,
    theme::{self, SemanticTokens, motion},
};

use crate::clipboard::view::image_cache::{
    ImageKey, ImageState, KpImageCache, ResizeMode, path_of,
};

/// 应用图标缓存键：按逻辑显示尺寸与窗口缩放取物理像素，等比缩放避免非方形图标变形。
pub(crate) fn app_icon_key(path: &str, size: Rems, window: &Window) -> ImageKey {
    let side = (size.to_pixels(window.rem_size()).as_f32() * window.scale_factor())
        .ceil()
        .max(1.) as u32;

    ImageKey {
        modified: None,
        path: path_of(path),
        width: side,
        height: side,
        resize: ResizeMode::Contain,
    }
}

/// 只取已解码的图标位图；没有路径、解码中或解码失败时返回 `None`。
/// 给只接收位图、自己处理占位的地方用（筛选菜单、归并组显示来源选项）。
pub(crate) fn app_icon_image(
    cache: &Entity<KpImageCache>,
    cx: &mut App,
    path: Option<&str>,
    size: Rems,
    window: &mut Window,
) -> Option<Arc<RenderImage>> {
    let path = path.filter(|path| !path.is_empty())?;
    let key = app_icon_key(path, size, window);

    match cache.update(cx, |icons, cx| icons.request(key, window, cx)) {
        ImageState::Ready(image) => Some(image),
        ImageState::Loading | ImageState::Failed => None,
    }
}

/// 中性应用占位图标：没有图标、解码中、解码失败都显示它，尺寸与真实图标一致。
fn placeholder_app_icon(size: Rems, tokens: &SemanticTokens) -> AnyElement {
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(IconName::Monitor)
                .size(rems(size.0 * 0.88))
                .color(tokens.text.muted),
        )
        .into_any_element()
}

/// 解码完成的应用图标：100ms 淡入替换占位；减少动画时直接显示。
fn ready_app_icon(path: &str, key: &str, image: Arc<RenderImage>, size: Rems) -> AnyElement {
    let id = ElementId::Name(SharedString::from(format!("app-icon-{key}:{path}")));

    img(ImageSource::Render(image))
        .size(size)
        .flex_none()
        .with_animation(
            id,
            Animation::new(motion::MICRO).with_easing(kwikpaste_ui::motion::ease_out),
            |image, delta| image.opacity(delta),
        )
        .into_any_element()
}

/// 显示来源应用缓存图标；无路径、解码中或解码失败时显示固定尺寸的中性占位图标。
pub(crate) fn app_icon_element(
    cache: &Entity<KpImageCache>,
    cx: &mut App,
    path: Option<&str>,
    key: &str,
    size: Rems,
    window: &mut Window,
) -> AnyElement {
    let tokens = theme::semantic(cx);
    let placeholder = || placeholder_app_icon(size, tokens);
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        return placeholder();
    };

    let image_key = app_icon_key(path, size, window);
    let state = cache.update(cx, |icons, cx| icons.request(image_key, window, cx));
    match state {
        ImageState::Ready(image) => ready_app_icon(path, key, image, size),
        ImageState::Loading | ImageState::Failed => placeholder(),
    }
}
