//! 表情 PNG：资源在编译期拼成单块嵌进 rodata，运行时按索引切片解码。
//!
//! 参考 QcClip 的视口调度：只解当前视口（list 的 overdraw 已含上下各 200px 缓冲）内的图，
//! 视口一变就淘汰视口外的图。`sync` 在 render 帧里，`drop_image` 不能当场调，
//! 交给 `window.defer` 等这一帧画完再归还图集。miss 走后台解码，下一帧补上；
//! 面板隐藏时整批释放。按需解码：进入表情页才有解码开销，剪贴板页不预热。

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use gpui::{AppContext as _, Context, RenderImage, SharedString, Task, Window};

use crate::view::EmojiView;

/// 编译期生成的 PNG 单块与索引（`build.rs::build_emoji_png`）。
const BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/emoji-png.blob"));
include!(concat!(env!("OUT_DIR"), "/emoji-png-index.rs"));

/// 一次视口从出现到其中图片全部就绪的记录（自测用，见 [`bench`](crate::bench)）。
#[derive(Clone, Copy, Debug)]
pub struct ViewportFill {
    /// 视口代次：首次出现为 0，之后每次视口集合变化自增。
    pub generation: usize,
    /// 视口首次登记的时刻。
    pub started: Instant,
    /// 视口内图片全部就绪的时刻；同一代只记第一次。
    pub filled: Option<Instant>,
    /// 全显瞬间视口内的格子数。
    pub cells: usize,
    /// 全显瞬间缓存的已解码图片数。
    pub cached: usize,
    /// 这一代新登记的解码张数（视口命中缓存时为 0）。
    pub miss: usize,
}

/// 首帧布局求证：canvas paint 回调里读到的权威几何与行统计（自测用）。
#[derive(Clone, Copy, Debug, Default)]
pub struct LayoutProbe {
    /// paint 回调里 `viewport_bounds()` 的高（px）；0 表示该帧尚未测得。
    pub viewport_h: f32,
    /// paint 回调里 `viewport_bounds()` 的宽（px）。
    pub viewport_w: f32,
    /// 首帧被明确测量（above/below 返回 Some）的行数：即本帧真正渲染的行。
    pub measured_rows: usize,
    /// 首帧未测量（above/below 返回 None）的行数。
    pub unmeasured_rows: usize,
    /// 权威判定与视口相交的行数。
    pub visible_rows: usize,
    /// 与视口相交的行所含的去重格子数。
    pub visible_keys: usize,
    /// 已测量行（预热取数的来源）所含的去重格子数。
    pub measured_keys: usize,
    /// 是否已采样（只记第一次 paint 回调）。
    pub sampled: bool,
}

/// 首屏预热集合与首代真实视口的差集（自测用）：验证「解的就是要渲染的」。
#[derive(Clone, Copy, Debug, Default)]
pub struct PrewarmDiff {
    /// 预热的去重 key 数。
    pub prewarmed: usize,
    /// 首代视口里命中的预热 key 数。
    pub matched: usize,
    /// 预热了但首代视口不要的 key 数：解完必然被 evict，白解。
    pub extra: usize,
    /// 首代视口要却没预热的 key 数：只能等 sync 后的第二批。
    pub missing: usize,
    /// 是否已在首代视口建立时比对过。
    pub recorded: bool,
}

pub struct PngCache {
    images: HashMap<String, Arc<RenderImage>>,
    /// 上一帧的视口集合：变化时按它严格淘汰视口外的图。
    visible: HashSet<String>,
    /// 本帧渲染登记的格子（视口）。
    wanted: RefCell<HashSet<String>>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    hit: Cell<u64>,
    miss: Cell<u64>,
    /// 渲染帧里拿不到图的格子数：滚动中 miss 未补齐会增长，收敛后为 0。
    placeholder: Cell<u64>,
    /// 当前帧渲染时画成占位的格子数：每次 `sync` 开头清零，`image` 未命中时累加（自测用）。
    frame_miss: Cell<u64>,
    /// 在途解码任务：每帧视口缺的图都立即发起（并发队列），完成时置位再被回收。
    /// 单任务串行会让快速滚动期间的新 miss 排不上队，停手才补图——「不及时出现」的根源。
    tasks: Vec<(Rc<Cell<bool>>, Task<()>)>,
    /// 视口全显计时记录（自测用）：每次视口变化开一代，图片补齐时记 filled。
    fills: Vec<ViewportFill>,
    /// 当前代是否已经记过全显，避免收敛后每帧重复记。
    fill_done: bool,
    /// 首屏是否已预热：wanted 由 list 渲染在 sync 之后填充，首帧 sync 拿不到视口，
    /// 解码要等下一帧才启动（实测空窗 8~24ms）。首帧 paint 阶段按 list 的权威测量
    /// 结果主动解码首屏格子，让解码与首帧 paint 重叠；此标志确保只预热一次。
    prewarmed: bool,
    /// 首屏预热的 key 集合（自测诊断）：与首代视口比对，量化多解 / 漏解。
    prewarmed_keys: HashSet<String>,
    /// 预热集合与首代视口的差集快照（自测用）。
    prewarm_diff: PrewarmDiff,
    /// 首帧布局求证快照（自测用）。
    probe: LayoutProbe,
    /// 解码后重采样的目标边长（方块）：格子按显示尺寸渲染（逻辑 30.96px × scale_factor），
    /// 按目标边长缩小后再进图集，CPU 缓冲与 GPU 图集同步按像素比例缩小；源图本身即 72px 时不缩放。
    /// 由视图在每帧 render 前按 `rem_size × scale_factor` 计算写入，默认 72 兜底不失真。
    decode_size: u32,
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
            visible: HashSet::new(),
            wanted: RefCell::new(HashSet::new()),
            pending: HashSet::new(),
            failed: HashSet::new(),
            hit: Cell::new(0),
            miss: Cell::new(0),
            placeholder: Cell::new(0),
            frame_miss: Cell::new(0),
            tasks: Vec::new(),
            fills: Vec::new(),
            fill_done: false,
            prewarmed: false,
            prewarmed_keys: HashSet::new(),
            prewarm_diff: PrewarmDiff::default(),
            probe: LayoutProbe::default(),
            decode_size: 72,
        }
    }

    /// 设定解码后重采样的目标边长（方块）。渲染层缩放的目标即显示物理尺寸，由视图
    /// 在每帧 render 前写入；clamp 到 [8, 72]，极端缩放下也不失真、不放大。
    pub fn set_decode_size(&mut self, side: u32) {
        self.decode_size = side.clamp(8, 72);
    }

    /// 跑分诊断：(已解码, 失败, 排队中, 本帧视口登记数, 命中格子数, 占位格子数)。
    pub fn stats(&self) -> (usize, usize, usize, usize, u64, u64) {
        (
            self.images.len(),
            self.failed.len(),
            self.pending.len(),
            self.visible.len(),
            self.hit.get(),
            self.miss.get(),
        )
    }

    /// 滚动全程拿不到图的格子总数（诊断）。
    pub fn placeholders(&self) -> u64 {
        self.placeholder.get()
    }

    /// 上一渲染帧画成占位的格子数（`sync` 清零后按本帧未命中累计）。
    pub fn frame_placeholders(&self) -> u64 {
        self.frame_miss.get()
    }

    /// 当前内存里留存的图片 key（排序后，自测诊断用）。
    pub fn retained_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.images.keys().cloned().collect();
        keys.sort();
        keys
    }

    /// 当前视口登记的 key（排序后，自测诊断用）。
    pub fn visible_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.visible.iter().cloned().collect();
        keys.sort();
        keys
    }

    /// 自测：首帧布局求证快照。
    #[doc(hidden)]
    pub fn probe(&self) -> &LayoutProbe {
        &self.probe
    }

    /// glyph 转缓存 key（供自测逐行判定可见集合比对）。
    #[doc(hidden)]
    pub fn key_of(glyph: &str) -> String {
        file_key(glyph)
    }

    /// 采集首帧布局求证快照：只记第一次 paint 回调，不影响解码与视口逻辑。
    #[doc(hidden)]
    pub fn set_probe(&mut self, probe: LayoutProbe) {
        if self.probe.sampled {
            return;
        }
        self.probe = probe;
    }

    /// 自测：首屏预热集合与首代视口的差集。
    #[doc(hidden)]
    pub fn prewarm_diff(&self) -> PrewarmDiff {
        self.prewarm_diff
    }

    /// 当前视口中还没有图的格子数：后台任务收敛后应为 0（收敛覆盖门禁的数据源）。
    pub fn viewport_uncovered(&self) -> usize {
        self.visible
            .iter()
            .filter(|key| !self.images.contains_key(*key) && !self.failed.contains(*key))
            .count()
    }

    /// 自测：历代视口的全显计时记录。
    #[doc(hidden)]
    pub fn fills(&self) -> &[ViewportFill] {
        &self.fills
    }

    /// 视口集合变化时开一代新计时：起点为当前时刻，尚未全显。
    fn begin_fill(&mut self, now: Instant) {
        let generation = self.fills.len();
        // 首代视口就是首屏：此刻比对预热集合，量化多解 / 漏解（自测用）。
        if generation == 0 && self.prewarmed {
            let matched = self
                .visible
                .iter()
                .filter(|key| self.prewarmed_keys.contains(*key))
                .count();
            self.prewarm_diff = PrewarmDiff {
                prewarmed: self.prewarmed_keys.len(),
                matched,
                extra: self.prewarmed_keys.len() - matched,
                missing: self.visible.len() - matched,
                recorded: true,
            };
        }
        self.fills.push(ViewportFill {
            generation,
            started: now,
            filled: None,
            cells: self.visible.len(),
            cached: self.images.len(),
            miss: 0,
        });
        self.fill_done = false;
    }

    /// 本代视口图片补齐时记下终点；已记过或本代无格子则跳过。
    fn finish_fill(&mut self, now: Instant) {
        if self.fill_done || self.visible.is_empty() {
            return;
        }
        if self.viewport_uncovered() != 0 {
            return;
        }
        if let Some(fill) = self.fills.last_mut() {
            fill.filled = Some(now);
            fill.cells = self.visible.len();
            fill.cached = self.images.len();
            self.fill_done = true;
        }
    }

    /// 返回已解码的图片，同时登记「当前视口」；没有就等下一批后台解码。
    pub fn image(&self, glyph: &str) -> Option<Arc<RenderImage>> {
        let key = file_key(glyph);
        self.wanted.borrow_mut().insert(key.clone());
        let found = self.images.get(&key).cloned();
        if found.is_some() {
            self.hit.set(self.hit.get() + 1);
        } else {
            self.miss.set(self.miss.get() + 1);
            self.placeholder.set(self.placeholder.get() + 1);
            self.frame_miss.set(self.frame_miss.get() + 1);
        }
        found
    }

    /// 是否已经做过首屏预热。
    pub fn is_prewarmed(&self) -> bool {
        self.prewarmed
    }

    /// 首屏预热：把首屏这些图的解码提前到首帧 paint 期间，与渲染重叠。
    /// wanted 由 list 渲染在 sync 之后才填充，首帧 sync 拿不到视口，解码要等下一帧
    /// 才启动（实测空窗 8~24ms）；预热先把这批图解好，下一帧 sync 建立视口时即命中。
    /// 不碰 visible 与 fills：gen0 仍由下一帧 sync 用真实 wanted 建立，计时口径与基线
    /// 一致可比。只跑一次，复用 pending 去重避免下一帧重复解码。
    ///
    /// `glyphs` 允许重复（最近使用与分类区会出现同一个 emoji），这里按 key 去重后
    /// 再解——同一张图解两遍是纯浪费，还会在落地时重复插入图集。
    pub fn prewarm(&mut self, glyphs: &[SharedString], cx: &mut Context<EmojiView>) {
        if self.prewarmed || glyphs.is_empty() {
            return;
        }
        self.prewarmed = true;

        let mut keys: Vec<String> = Vec::with_capacity(glyphs.len());
        let mut unique: HashSet<String> = HashSet::with_capacity(glyphs.len());
        for glyph in glyphs {
            let key = file_key(glyph);
            if unique.insert(key.clone()) {
                keys.push(key);
            }
        }
        self.prewarmed_keys = unique;
        for key in &keys {
            self.pending.insert(key.clone());
        }

        // 按 CPU 核数切分，每份一个后台 task：一个 future 里的同步像素循环只在单线程
        // poll，首屏这批一次几十上百张，串行解就是补齐段的全部开销。上限 8 并留一核给
        // 首帧 paint——预热与绘制重叠，把核全占了反而会拖慢首帧。
        let cores = cx
            .background_executor()
            .num_cpus()
            .saturating_sub(1)
            .clamp(1, 8)
            .min(keys.len());
        let chunk_size = keys.len().div_ceil(cores);
        log::info!(
            "emoji png: prewarm {} glyphs -> {} unique keys, {} cores",
            glyphs.len(),
            keys.len(),
            cores
        );
        let loads: Vec<_> = keys
            .chunks(chunk_size)
            .map(|chunk| {
                let chunk = chunk.to_vec();
                let decode_size = self.decode_size;
                cx.background_spawn(async move {
                    chunk
                        .into_iter()
                        .map(|key| decode_key(key, decode_size))
                        .collect::<Vec<_>>()
                })
            })
            .collect();

        let done = Rc::new(Cell::new(false));
        let done_flag = done.clone();
        let task = cx.spawn(async move |this, cx| {
            let mut results = Vec::new();
            for load in loads {
                results.extend(load.await);
            }
            let _ = this.update(cx, |view, cx| {
                let png = &mut view.png;
                for (key, decoded) in results {
                    png.pending.remove(&key);
                    match decoded {
                        Some(image) => {
                            // 首屏预热图无条件收下：回调可能早于下一帧 sync，那时 visible 仍空，
                            // 按 visible 守卫会丢弃全部预热成果；超出真实视口的由 sync 随后 evict。
                            png.images.insert(key, image);
                        }
                        None => {
                            png.failed.insert(key);
                        }
                    }
                }
                // 若下一帧 sync 已建立 gen0，这里补终点；若尚未发生，visible 空会跳过。
                png.finish_fill(Instant::now());
                cx.notify();
            });
            done_flag.set(true);
        });
        self.tasks.push((done, task));
    }

    /// 每次 render 开头调用：视口变化时严格淘汰视口外的图，再发起视口缺图的后台解码。
    pub fn sync(&mut self, window: &mut Window, cx: &mut Context<EmojiView>) {
        self.frame_miss.set(0);
        let wanted = std::mem::take(&mut *self.wanted.borrow_mut());
        if wanted != self.visible {
            // 视口变了：只保留视口内的图。后台在途的图回来后若已滚出视口，直接丢弃
            //（从没画过、没进图集，不需要 drop_image）。
            let mut evicted = Vec::new();
            self.images.retain(|key, image| {
                if wanted.contains(key) {
                    true
                } else {
                    evicted.push(image.clone());
                    false
                }
            });
            if !evicted.is_empty() {
                log::debug!("emoji png: evict {} images", evicted.len());
                window.defer(cx, move |window, cx| {
                    for image in evicted {
                        cx.drop_image(image, Some(window));
                    }
                });
            }
            self.visible = wanted;
            // 视口集合变了：开一代新计时（含首次进入表情页的第一帧视口）。
            self.begin_fill(Instant::now());
        }

        // 回收已完成的任务句柄；并发不设上限——pending 去重保证同一张图只解一次，
        // background_spawn 在线程池排队，瞬时工作量有界。
        self.tasks.retain(|(done, _)| !done.get());
        let missing: Vec<String> = self
            .visible
            .iter()
            .filter(|key| {
                !self.images.contains_key(*key)
                    && !self.pending.contains(*key)
                    && !self.failed.contains(*key)
            })
            .cloned()
            .collect();
        if let Some(fill) = self.fills.last_mut() {
            fill.miss = missing.len();
        }
        if missing.is_empty() {
            // 视口全命中（如回滚到已解码区域）：这一代在开计时当下即全显。
            self.finish_fill(Instant::now());
            return;
        }
        for key in &missing {
            self.pending.insert(key.clone());
        }

        let decode_size = self.decode_size;
        let load = cx.background_spawn(async move {
            missing
                .into_iter()
                .map(|key| decode_key(key, decode_size))
                .collect::<Vec<_>>()
        });

        let done = Rc::new(Cell::new(false));
        let done_flag = done.clone();
        let task = cx.spawn(async move |this, cx| {
            let results = load.await;
            let _ = this.update(cx, |view, cx| {
                let png = &mut view.png;
                for (key, decoded) in results {
                    png.pending.remove(&key);
                    match decoded {
                        Some(image) => {
                            // 滚出视口的图不再收下：严格视口策略只留当前视口。
                            if png.visible.contains(&key) {
                                png.images.insert(key, image);
                            }
                        }
                        None => {
                            png.failed.insert(key);
                        }
                    }
                }
                // 一批图落地后视口可能已全显：记下这一代的终点。
                png.finish_fill(Instant::now());
                cx.notify();
            });
            done_flag.set(true);
        });
        self.tasks.push((done, task));
    }

    /// 面板隐藏时整批归还图集：此时不在 render 中，可以安全 `drop_image`。
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<EmojiView>) {
        let images: Vec<Arc<RenderImage>> = self.images.drain().map(|(_, image)| image).collect();
        self.visible.clear();
        self.pending.clear();
        self.failed.clear();
        // 丢弃在途任务句柄即取消解码：隐藏后不再有视口需求。
        self.tasks.clear();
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

/// 解码一张 PNG → 按显示所需边长重采样 → RGBA 转 BGRA（GPUI 的图集格式）。
/// 源图固定 72×72（见 `build/emoji_export.rs`）；target_side≤72 时只缩不放，拿到的是
/// 一块尺寸恰好等于该格子物理显示所需像素的纹理，图集按最小包围盒打包，占用随之下调。
/// 目标边长与源边长相同时原样返回，无额外开销（例如大缩放显示器上的极端 clamp 场景）。
fn decode_key(key: String, target_side: u32) -> (String, Option<Arc<RenderImage>>) {
    let decoded = png_bytes(&key)
        .and_then(|bytes| image::load_from_memory(bytes).ok())
        .map(|image| {
            let mut rgba = if image.width() == target_side && image.height() == target_side {
                image.into_rgba8()
            } else {
                image
                    .resize(
                        target_side,
                        target_side,
                        image::imageops::FilterType::Triangle,
                    )
                    .into_rgba8()
            };
            for pixel in rgba.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]))
        });
    (key, decoded)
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

#[cfg(test)]
mod tests {
    use super::{PngCache, file_key};

    /// `file_key` 去掉 FE0F、逐码点小写十六进制、下划线连接，与 build.rs 的 `hex_key` 对齐。
    #[test]
    fn file_key_strips_fe0f_and_joins_codepoints() {
        assert_eq!(file_key("\u{1f600}"), "1f600");
        assert_eq!(file_key("\u{2764}\u{fe0f}"), "2764");
        assert_eq!(file_key("\u{1f1e6}\u{1f1e8}"), "1f1e6_1f1e8");
    }

    /// 预热标志初始为 false；`prewarm` 需要真实 Context 驱动，这里只锁定初始态语义。
    #[test]
    fn prewarm_starts_disabled() {
        assert!(!PngCache::embedded().is_prewarmed());
    }

    /// 视口调度：miss 登记进视口但不产生图；`sync` 视口不变时不再重复发起解码。
    #[test]
    fn miss_registers_viewport_and_stats_track_it() {
        let cache = PngCache::embedded();
        assert!(cache.image("\u{1f600}").is_none());
        let (decoded, failed, pending, wanted, hit, miss) = cache.stats();
        assert_eq!(decoded, 0);
        assert_eq!(failed, 0);
        assert_eq!(pending, 0);
        assert_eq!(wanted, 0);
        assert_eq!(hit, 0);
        assert_eq!(miss, 1);
        assert_eq!(cache.placeholders(), 1);
        assert_eq!(cache.viewport_uncovered(), 0);
    }

    /// 计时状态机：开代后未补齐不记终点，补齐后只记一次，视口变化另开一代。
    #[test]
    fn viewport_fill_records_once_per_generation() {
        use std::time::Instant;

        let mut cache = PngCache::embedded();
        let t0 = Instant::now();

        // 第一代：开计时，仍缺图，不记终点。
        cache.begin_fill(t0);
        assert_eq!(cache.fills().len(), 1);
        cache.finish_fill(t0);
        let first = cache.fills().first();
        assert!(first.is_some_and(|fill| fill.filled.is_none()));

        // 手动补一张图后补齐：记终点，重复调用不再改。
        cache.images.insert(
            "k".into(),
            std::sync::Arc::new(gpui::RenderImage::new(vec![])),
        );
        // visible 为空时 finish 应跳过；先登记一个 visible key。
        cache.visible.insert("k".into());
        let t1 = t0 + std::time::Duration::from_millis(20);
        cache.finish_fill(t1);
        let first = cache.fills().first();
        assert!(first.is_some_and(|fill| {
            fill.filled == Some(t1) && fill.cells == 1 && fill.cached == 1
        }));
        cache.finish_fill(t1 + std::time::Duration::from_millis(10));
        assert!(
            cache
                .fills()
                .first()
                .is_some_and(|fill| fill.filled == Some(t1))
        );

        // 视口变化：开第二代，尚未补齐。
        let t3 = t1 + std::time::Duration::from_millis(100);
        cache.begin_fill(t3);
        assert_eq!(cache.fills().len(), 2);
        let second = cache.fills().get(1);
        assert!(second.is_some_and(|fill| { fill.generation == 1 && fill.filled.is_none() }));
    }
}
