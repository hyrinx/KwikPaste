//! 表情 PNG：资源在编译期拼成单块嵌进 rodata，运行时按索引切片解码。
//!
//! 只在格子被渲染时登记需求、只解可见区；滚动期间不主动释放图集（`drop_image` 改图集
//! 会和当前帧的精灵引用冲突，触到上限时进程会直接消失），面板隐藏时整批释放。

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    sync::Arc,
};

use gpui::{AppContext as _, Context, RenderImage, Task, Window};

use crate::view::EmojiView;

/// 编译期生成的 PNG 单块与索引（`build.rs::build_emoji_png`）。
const BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/emoji-png.blob"));
include!(concat!(env!("OUT_DIR"), "/emoji-png-index.rs"));

/// 缓存上限：超过后不再解码新格子，直到面板隐藏整批释放。
///
/// 全量 72px RGBA 约 40 MB 位图；面板隐藏时整批归还，不留常驻。
const LIMIT: usize = 2048;

pub struct PngCache {
    images: HashMap<String, Arc<RenderImage>>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    wanted: RefCell<HashSet<String>>,
    hit: Cell<u64>,
    miss: Cell<u64>,
    task: Option<Task<()>>,
}

impl PngCache {
    /// 资源已随二进制分发，构造即可用。
    pub fn embedded() -> Self {
        log::info!(
            "emoji png: {} entries embedded ({} KB)",
            EMOJI_PNG_INDEX.len(),
            BLOB.len() / 1024
        );
        Self {
            images: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            wanted: RefCell::new(HashSet::new()),
            hit: Cell::new(0),
            miss: Cell::new(0),
            task: None,
        }
    }

    /// 跑分诊断：(已解码, 失败, 排队中, 本帧可见登记数, 命中格子数, 占位格子数)。
    pub fn stats(&self) -> (usize, usize, usize, usize, u64, u64) {
        (
            self.images.len(),
            self.failed.len(),
            self.pending.len(),
            self.wanted.borrow().len(),
            self.hit.get(),
            self.miss.get(),
        )
    }

    /// 返回已解码的图片，同时登记「当前可见」；没有就等下一批后台解码。
    pub fn image(&self, glyph: &str) -> Option<Arc<RenderImage>> {
        let key = file_key(glyph);
        self.wanted.borrow_mut().insert(key.clone());
        let found = self.images.get(&key).cloned();
        if found.is_some() {
            self.hit.set(self.hit.get() + 1);
        } else {
            self.miss.set(self.miss.get() + 1);
        }
        found
    }

    /// 每次 render 调用：发起这一批可见格子缺图的后台解码。
    pub fn sync(&mut self, cx: &mut Context<EmojiView>) {
        let wanted = std::mem::take(&mut *self.wanted.borrow_mut());

        // 上一批还没回来：把这一帧的需求并回去，否则这些格子要等下一次交互才会重新登记。
        if self.task.is_some() {
            self.wanted.borrow_mut().extend(wanted);
            return;
        }
        let missing: Vec<String> = wanted
            .iter()
            .filter(|key| {
                !self.images.contains_key(*key)
                    && !self.pending.contains(*key)
                    && !self.failed.contains(*key)
            })
            .cloned()
            .collect();
        if missing.is_empty() || self.images.len() + missing.len() > LIMIT {
            return;
        }
        for key in &missing {
            self.pending.insert(key.clone());
        }

        let load = cx.background_spawn(async move {
            missing
                .into_iter()
                .map(|key| {
                    let decoded = png_bytes(&key)
                        .and_then(|bytes| image::load_from_memory(bytes).ok())
                        .map(|image| {
                            let mut rgba = image.into_rgba8();
                            for pixel in rgba.pixels_mut() {
                                pixel.0.swap(0, 2);
                            }
                            Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]))
                        });
                    (key, decoded)
                })
                .collect::<Vec<_>>()
        });

        let task = cx.spawn(async move |this, cx| {
            let results = load.await;
            let _ = this.update(cx, |view, cx| {
                let png = &mut view.png;
                png.task = None;
                for (key, decoded) in results {
                    png.pending.remove(&key);
                    match decoded {
                        Some(image) => {
                            png.images.insert(key, image);
                        }
                        None => {
                            png.failed.insert(key);
                        }
                    }
                }
                log::debug!(
                    "emoji png: decoded={} failed={} pending={}",
                    png.images.len(),
                    png.failed.len(),
                    png.pending.len()
                );
                cx.notify();
            });
        });
        self.task = Some(task);
    }

    /// 面板隐藏时整批归还图集：此时不在 render 中，可以安全 `drop_image`。
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<EmojiView>) {
        let images: Vec<Arc<RenderImage>> = self.images.drain().map(|(_, image)| image).collect();
        self.pending.clear();
        if images.is_empty() {
            return;
        }
        log::info!("emoji png: release {} images on hide", images.len());
        window.defer(cx, move |window, cx| {
            for image in images {
                cx.drop_image(image, Some(window));
            }
        });
    }
}

/// 单块内按索引取一张 PNG 的原始字节。
fn png_bytes(key: &str) -> Option<&'static [u8]> {
    let found = EMOJI_PNG_INDEX
        .binary_search_by(|entry| entry.0.cmp(key))
        .ok()?;
    let (_, offset, len) = *EMOJI_PNG_INDEX.get(found)?;
    let start = offset as usize;
    BLOB.get(start..start + len as usize)
}

/// 文件名：去掉变体选择符 FE0F 后逐码点十六进制，与 build.rs 的 `hex_key` 一致。
fn file_key(glyph: &str) -> String {
    let normalized: String = glyph.chars().filter(|c| *c != '\u{fe0f}').collect();
    normalized
        .chars()
        .map(|c| format!("{:x}", c as u32))
        .collect::<Vec<_>>()
        .join("_")
}
