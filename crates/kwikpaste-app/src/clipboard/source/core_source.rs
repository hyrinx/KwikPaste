//! 接 core 的适配器：`Core::list_items` 的 `ClipboardItemView` 转成列表的 [`ListItem`]，筛选条件转成
//! `ClipboardItemQuery`，记录与分组操作直接调 core 的 CS2 接口。
//!
//! core 的公开 async 方法自己跳到 core runtime 上执行，这里的 future 可以直接在 GPUI 的执行器里 await。

use std::{path::PathBuf, sync::Arc};

use futures::{FutureExt as _, future::BoxFuture};
use kwikpaste_core::{
    AppEnv, AppInfo, Core, CoreEvent, CoreOptions, CorePaths, CoreRuntime,
    clipboard::{ClipboardPayload, ImagePayload, MemoryClipboard, TextPayload},
    ocr::ImageTextLine,
    ops::{ClipboardGroupInput, ClipboardGroupLayoutInput},
    presenter::{
        ClipboardGroup, ClipboardGroupFilter, ClipboardItemQuery, ClipboardItemView, FileEntry,
    },
    settings::Settings,
};

use super::{
    ClipboardSource, Group, GroupInput, ImageSave, ListQuery, NoteSaved, Preview, PreviewTextView,
    TranslationView,
    synthetic::{self, AssetSet, GenerateOptions},
};
use crate::clipboard::model::{
    actions::OpenTarget,
    filter::{Category, ListFilter, SourceApp},
    item::{FileRow, ItemKind, ItemRef, ListItem, TextSnippet},
    layout::ImageBox,
    list_model::Page,
};

/// 以 core 为数据源。
pub struct CoreSource {
    core: Core,
    /// 自测时由这里持有 core 的 runtime；正式入口由宿主持有，这里为 `None`。
    _runtime: Option<Arc<CoreRuntime>>,
}

impl CoreSource {
    pub fn new(core: Core) -> Self {
        Self {
            core,
            _runtime: None,
        }
    }

    /// 连同 runtime 一起持有：数据源活多久，core 的线程就活多久。
    pub fn with_runtime(core: Core, runtime: Arc<CoreRuntime>) -> Self {
        Self {
            _runtime: Some(runtime),
            ..Self::new(core)
        }
    }
}

/// 列表的筛选条件转成 core 的查询（`favorite`、`groupId`、`keyword`、`kind`、`sort`）。
pub fn item_query(query: &ListQuery) -> ClipboardItemQuery {
    let ListFilter {
        range: _,
        category,
        group_id,
        keyword,
        search,
    } = &query.filter;

    let selected_types = crate::clipboard::model::filter::type_query(&search.types);
    let day_ranges = search.period.bounds();

    ClipboardItemQuery {
        // 图片、视频、文档按 sub_kind 语义筛选，显式 kind 留空（与 core 的 `group` 取值一致）。
        kind: category.and_then(|category| (!category.file_sub_kind()).then(|| category.kind())),
        group_id: group_id.as_deref().map(str::to_owned),
        favorite: if query.filter.favorites() {
            Some(true)
        } else {
            query.hide_favorites.then_some(false)
        },
        group: Some(match category {
            Some(Category::Text) => ClipboardGroupFilter::Text,
            Some(Category::Color) => ClipboardGroupFilter::Color,
            Some(Category::Path) => ClipboardGroupFilter::Path,
            Some(Category::Image) => ClipboardGroupFilter::Image,
            Some(Category::Files) => ClipboardGroupFilter::Files,
            Some(Category::Audio) => ClipboardGroupFilter::Audio,
            Some(Category::Archive) => ClipboardGroupFilter::Archive,
            Some(Category::Code) => ClipboardGroupFilter::Code,
            Some(Category::Executable) => ClipboardGroupFilter::Executable,
            Some(Category::Font) => ClipboardGroupFilter::Font,
            Some(Category::Design) => ClipboardGroupFilter::Design,
            Some(Category::Link) => ClipboardGroupFilter::Link,
            Some(Category::Video) => ClipboardGroupFilter::Video,
            Some(Category::Document) => ClipboardGroupFilter::Document,
            Some(Category::Cloud) => ClipboardGroupFilter::Cloud,
            Some(Category::Email) => ClipboardGroupFilter::Email,
            None => ClipboardGroupFilter::All,
        }),
        keyword: (!keyword.is_empty()).then(|| keyword.to_string()),
        source_app_ids: search
            .apps
            .iter()
            .flat_map(|app| app.ids.iter().map(|id| id.to_string()))
            .collect(),
        sub_kinds: selected_types.sub_kinds,
        created_days: day_ranges,
        sort: query.sort,
        limit: i64::try_from(query.limit).unwrap_or(i64::MAX),
        offset: i64::try_from(query.offset).unwrap_or(i64::MAX),
        ..ClipboardItemQuery::default()
    }
}

fn group_input(input: GroupInput) -> ClipboardGroupInput {
    ClipboardGroupInput {
        name: input.name,
        icon: input.icon,
        is_hidden: input.is_hidden,
    }
}

fn group(group: ClipboardGroup) -> Group {
    Group {
        id: shared(group.id),
        name: shared(group.name),
        icon: shared(group.icon),
        is_hidden: group.is_hidden,
    }
}

impl ClipboardSource for CoreSource {
    fn list(&self, query: ListQuery) -> BoxFuture<'static, anyhow::Result<Page>> {
        let core = self.core.clone();

        async move {
            let page = core.list_items(item_query(&query)).await?;

            Ok(Page {
                items: page
                    .list
                    .into_iter()
                    .map(|view| Arc::new(ListItem::from(view)))
                    .collect(),
                total: usize::try_from(page.total).unwrap_or_default(),
            })
        }
        .boxed()
    }

    fn thumbnail(&self, file_name: Arc<str>) -> BoxFuture<'static, anyhow::Result<PathBuf>> {
        let core = self.core.clone();

        async move { Ok(core.ensure_thumbnail(&file_name).await?) }.boxed()
    }

    fn settings(&self) -> Settings {
        self.core.settings()
    }

    fn groups(&self) -> BoxFuture<'static, anyhow::Result<Vec<Group>>> {
        let core = self.core.clone();

        async move { Ok(core.list_groups().await?.into_iter().map(group).collect()) }.boxed()
    }

    fn history_apps(&self) -> BoxFuture<'static, anyhow::Result<Vec<SourceApp>>> {
        let core = self.core.clone();

        async move {
            Ok(core
                .list_history_apps()
                .await?
                .into_iter()
                .map(|app| SourceApp {
                    ids: app.ids.into_iter().map(shared).collect(),
                    name: shared(app.name),
                    icon_path: app.icon_path.map(shared),
                })
                .collect())
        }
        .boxed()
    }

    fn item_refs(&self, query: ListQuery) -> BoxFuture<'static, anyhow::Result<Vec<ItemRef>>> {
        let core = self.core.clone();

        async move {
            let refs = core.list_item_refs(item_query(&query)).await?;
            Ok(refs
                .into_iter()
                .map(|item| ItemRef {
                    id: shared(item.id),
                    is_favorite: item.is_favorite,
                    is_pinned: item.is_pinned,
                })
                .collect())
        }
        .boxed()
    }

    fn copy(&self, id: Arc<str>, plain: bool) -> BoxFuture<'static, anyhow::Result<bool>> {
        let core = self.core.clone();

        async move { Ok(core.copy_item(&id, plain).await?.hide_window) }.boxed()
    }

    fn copy_image_text(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<bool>> {
        let core = self.core.clone();
        async move { Ok(core.copy_image_text(&id).await?.hide_window) }.boxed()
    }

    fn translate(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();
        async move { Ok(core.translate_item(&id).await?) }.boxed()
    }

    fn copy_translation(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<bool>> {
        let core = self.core.clone();
        async move { Ok(core.copy_translation(&id).await?.hide_window) }.boxed()
    }

    fn translation(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<TranslationView>> {
        let core = self.core.clone();
        async move { Ok(core.translation_view(&id).await?) }.boxed()
    }

    fn toggle_favorite(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<bool>> {
        let core = self.core.clone();

        async move { Ok(core.toggle_favorite(&id).await?) }.boxed()
    }

    fn toggle_pinned(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<bool>> {
        let core = self.core.clone();

        async move { Ok(core.toggle_pinned(&id).await?) }.boxed()
    }

    fn reorder(
        &self,
        section: kwikpaste_core::ops::ReorderSection,
        id: Arc<str>,
        anchor: kwikpaste_core::ops::ReorderAnchor,
    ) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();

        async move { Ok(core.reorder_item(section, &id, anchor).await?) }.boxed()
    }

    fn update_note(
        &self,
        id: Arc<str>,
        note: Option<String>,
    ) -> BoxFuture<'static, anyhow::Result<NoteSaved>> {
        let core = self.core.clone();

        async move {
            let result = core.update_note(&id, note).await?;
            Ok(NoteSaved {
                note: result.note.map(shared),
                auto_favorited: result.auto_favorited,
            })
        }
        .boxed()
    }

    fn text_content(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<String>> {
        let core = self.core.clone();
        async move {
            let item = core
                .find_item(&id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Text record no longer exists"))?;
            anyhow::ensure!(item.kind.is_text(), "Only text records can be edited");
            Ok(if item.kind.is_rich() {
                item.search_text.unwrap_or(item.content)
            } else {
                item.content
            })
        }
        .boxed()
    }

    fn update_text_content(
        &self,
        id: Arc<str>,
        content: String,
    ) -> BoxFuture<'static, anyhow::Result<ListItem>> {
        let core = self.core.clone();
        async move {
            core.update_text_content(&id, content).await?;
            let view = core
                .list_item(&id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Text record no longer exists"))?;
            Ok(ListItem::from(view))
        }
        .boxed()
    }

    fn restore_original_content(
        &self,
        id: Arc<str>,
    ) -> BoxFuture<'static, anyhow::Result<ListItem>> {
        let core = self.core.clone();
        async move {
            core.restore_original_content(&id).await?;
            let view = core
                .list_item(&id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("Text record no longer exists"))?;
            Ok(ListItem::from(view))
        }
        .boxed()
    }

    fn delete(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();

        async move { Ok(core.delete_item(&id).await?) }.boxed()
    }

    fn delete_many(
        &self,
        ids: Vec<Arc<str>>,
        delete_favorites: bool,
        delete_pinned: bool,
    ) -> BoxFuture<'static, anyhow::Result<u64>> {
        let core = self.core.clone();
        let ids = ids.iter().map(|id| id.to_string()).collect();

        async move {
            Ok(core
                .delete_items(ids, delete_favorites, delete_pinned)
                .await?)
        }
        .boxed()
    }

    fn favicon(&self, url: Arc<str>) -> BoxFuture<'static, anyhow::Result<Option<PathBuf>>> {
        let core = self.core.clone();

        async move { Ok(core.favicon(&url).await?) }.boxed()
    }

    fn open_target(
        &self,
        id: Arc<str>,
        target: OpenTarget,
    ) -> BoxFuture<'static, anyhow::Result<Option<String>>> {
        let core = self.core.clone();

        async move {
            Ok(match target {
                OpenTarget::Link => core.link_target(&id, false).await?,
                OpenTarget::Email => core.link_target(&id, true).await?,
                OpenTarget::Reveal => core.reveal_target(&id).await?,
            })
        }
        .boxed()
    }

    fn set_item_group(
        &self,
        id: Arc<str>,
        group_id: Option<Arc<str>>,
    ) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();

        async move {
            match group_id {
                Some(group_id) => core.set_item_group(&id, &group_id).await?,
                None => core.clear_item_group(&id).await?,
            }
            Ok(())
        }
        .boxed()
    }

    fn image_save(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<ImageSave>> {
        let core = self.core.clone();

        async move {
            let save = core.prepare_image_save(&id).await?;
            Ok(ImageSave {
                source: save.source,
                file_name: save.default_file_name,
            })
        }
        .boxed()
    }

    fn hide_group(&self, group: Group) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();

        async move {
            let input = ClipboardGroupInput {
                name: group.name.to_string(),
                icon: group.icon.to_string(),
                is_hidden: true,
            };
            Ok(core.update_group(&group.id, input).await?)
        }
        .boxed()
    }

    fn delete_group(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();

        async move { Ok(core.delete_group(&id).await?) }.boxed()
    }

    fn create_group(&self, input: GroupInput) -> BoxFuture<'static, anyhow::Result<Group>> {
        let core = self.core.clone();

        async move { Ok(group(core.create_group(group_input(input)).await?)) }.boxed()
    }

    fn update_group(
        &self,
        id: Arc<str>,
        input: GroupInput,
    ) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();

        async move { Ok(core.update_group(&id, group_input(input)).await?) }.boxed()
    }

    fn update_groups_layout(
        &self,
        order: Vec<Arc<str>>,
        visible: Vec<Arc<str>>,
    ) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();
        let input = ClipboardGroupLayoutInput {
            order: order.iter().map(|id| id.to_string()).collect(),
            visible_ids: visible.iter().map(|id| id.to_string()).collect(),
        };

        async move { Ok(core.update_groups_layout(input).await?) }.boxed()
    }

    fn import_group_svg(&self, path: PathBuf) -> BoxFuture<'static, anyhow::Result<String>> {
        let core = self.core.clone();

        async move { Ok(core.import_group_svg(&path)?) }.boxed()
    }

    fn preview(&self, id: Arc<str>) -> BoxFuture<'static, anyhow::Result<Option<Preview>>> {
        let core = self.core.clone();

        async move {
            let (payload, metrics) =
                futures::try_join!(core.preview_payload(&id), core.preview_metrics(&id))?;
            Ok(payload
                .zip(metrics)
                .map(|(payload, metrics)| Preview { payload, metrics }))
        }
        .boxed()
    }

    fn image_text_preview(
        &self,
        id: Arc<str>,
    ) -> BoxFuture<'static, anyhow::Result<Option<Preview>>> {
        let core = self.core.clone();

        async move {
            Ok(core
                .image_text_preview(&id)
                .await?
                .map(|(payload, metrics)| Preview { payload, metrics }))
        }
        .boxed()
    }

    fn image_text_lines(
        &self,
        id: Arc<str>,
    ) -> BoxFuture<'static, anyhow::Result<Option<Vec<ImageTextLine>>>> {
        let core = self.core.clone();

        async move { Ok(core.image_text_lines(&id).await?) }.boxed()
    }

    fn set_preview_text_view(
        &self,
        view: PreviewTextView,
    ) -> BoxFuture<'static, anyhow::Result<()>> {
        let core = self.core.clone();
        let patch = serde_json::json!({ "clipboard": { "preview": { "textView": view } } });

        async move {
            core.update_settings(patch).await?;
            Ok(())
        }
        .boxed()
    }
}

/// 自测：在临时目录里启动一个独立的 core（开发环境、内存剪贴板、不启动监听），灌入合成记录。
///
/// 只碰 `<临时目录>/kwikpaste-selftest-core-<pid>`，不读本机任何 1.x 或开发版数据，不碰系统剪贴板。
pub fn start_selftest_core(assets: &AssetSet) -> anyhow::Result<CoreSource> {
    let root = std::env::temp_dir().join(format!("kwikpaste-selftest-core-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let local = root.join("local");
    let paths = CorePaths::new(AppEnv::Dev, local.clone(), local.join("logs"), None);
    let runtime = Arc::new(CoreRuntime::new()?);
    let info = AppInfo {
        name: kwikpaste_core::APP_NAME,
        identifier: SELFTEST_IDENTIFIER,
        version: semver::Version::parse(env!("CARGO_PKG_VERSION"))?,
        env: AppEnv::Dev,
    };
    let sink = |event: CoreEvent| log::debug!("selftest core event: {event:?}");

    let core = futures::executor::block_on(Core::start(
        info,
        paths,
        CoreOptions::default(),
        Arc::new(sink),
        runtime.handle(),
    ))?;
    core.set_clipboard_provider(Arc::new(MemoryClipboard::default()));
    futures::executor::block_on(seed(&core, assets))?;
    log::info!("selftest core started in {}", root.display());

    Ok(CoreSource::with_runtime(core, runtime))
}

/// 自测 core 的 identifier（只写进它自己临时目录里的 storage.json）。
const SELFTEST_IDENTIFIER: &str = "com.fastthree.kwikpaste.native-dev.selftest";

/// 按 core 的采集流程（`build_item` → `store_item`）存几十条合成记录：文本、各子类型、图片、文件。
async fn seed(core: &Core, assets: &AssetSet) -> anyhow::Result<()> {
    let mut payloads = Vec::new();
    for index in 0..24usize {
        let item = synthetic::item(
            assets,
            index,
            GenerateOptions {
                pinned: 0,
                missing_thumbnails: false,
                rows: 24,
            },
        );
        let payload = match item.kind {
            ItemKind::Text | ItemKind::Html | ItemKind::Rtf => {
                item.summary.as_ref().map(|summary| {
                    ClipboardPayload::Text(TextPayload {
                        text: summary.to_string(),
                        html: None,
                        rtf: None,
                    })
                })
            }
            ItemKind::Image => match item.image_thumbnail_path.as_deref() {
                Some(path) => {
                    let bytes = std::fs::read(path)?;
                    let (width, height) = image::image_dimensions(path)?;
                    Some(ClipboardPayload::Image(ImagePayload {
                        bytes,
                        width,
                        height,
                    }))
                }
                None => None,
            },
            ItemKind::Files => Some(ClipboardPayload::Files(
                assets
                    .app_icons
                    .iter()
                    .take(1 + index % 3)
                    .map(|path| path.to_string())
                    .collect(),
            )),
        };
        payloads.extend(payload);
    }

    // 最旧的先存，列表按更新时间倒序，最后存的在最上面。
    for payload in payloads.into_iter().rev() {
        if let Some(item) = core.build_item(&payload)? {
            core.store_item(item, None).await?;
        }
    }

    Ok(())
}

fn shared(text: String) -> Arc<str> {
    Arc::from(text)
}

fn dimension(value: Option<i64>) -> Option<u32> {
    value.and_then(|value| u32::try_from(value).ok())
}

impl From<ClipboardItemView> for ListItem {
    fn from(view: ClipboardItemView) -> Self {
        let item = view.item;

        Self {
            id: shared(item.id),
            kind: item.kind,
            sub_kind: item.sub_kind,
            group_id: item.group_id.map(shared),
            content: shared(item.content),
            summary: item.summary.map(shared),
            width: dimension(item.width),
            height: dimension(item.height),
            is_favorite: item.is_favorite,
            is_pinned: item.is_pinned,
            is_sensitive: item.is_sensitive,
            platform: item.platform,
            note: item.note.map(shared),
            created_at: item.created_at,
            source_app_id: item.source_app_id.map(shared),
            source_app_name: item.source_app_name.map(shared),
            source_app_icon_path: view.source_app_icon_path.map(shared),
            origin_device_id: item.origin_device_id.map(shared),
            origin_device_name: view.origin_device_name.map(shared),
            image_thumbnail_path: view.image_thumbnail_path.map(shared),
            file_entries: view
                .file_entries
                .map(|entries| entries.into_iter().map(FileRow::from).collect()),
            files_preview_kind: view.files_preview_kind,
            available_actions: view.available_actions,
            color_preview: view.color_preview.map(shared),
            quick_snippets: view.quick_snippets,
            image_display: view.image_display_size.map(|size| ImageBox {
                width: size.width as f32,
                height: size.height as f32,
            }),
            has_image_text: view.has_image_text,
            image_text_snippet: view.image_text_snippet.map(|snippet| TextSnippet {
                text: shared(snippet.text),
                matched: snippet.matched,
            }),
            translation: view.translation.map(shared),
            translating: view.translating,
        }
    }
}

impl From<FileEntry> for FileRow {
    fn from(entry: FileEntry) -> Self {
        Self {
            path: shared(entry.path),
            name: shared(entry.name),
            is_dir: entry.is_dir,
            file_category: entry.file_category,
            exists: entry.exists,
            modified: entry.modified,
            icon_path: entry.icon_path.map(shared),
            width: entry.width,
            height: entry.height,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::clipboard::model::item::{FilesPreview, ItemAction};

    #[test]
    fn restore_original_action_deserializes() {
        assert_eq!(
            serde_json::from_str::<ItemAction>(r#""restoreOriginal""#).unwrap(),
            ItemAction::RestoreOriginal
        );
    }

    /// 真 core（临时目录、内存剪贴板）存入合成记录，经适配器读回列表。
    #[test]
    fn lists_seeded_records_through_the_real_core() {
        let dir = std::env::temp_dir().join(format!("kp-core-source-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let png = |name: &str, width: u32, height: u32| -> Arc<str> {
            let path = dir.join(name);
            image::RgbaImage::from_pixel(width, height, image::Rgba([40, 90, 200, 255]))
                .save(&path)
                .expect("write png");
            Arc::from(path.to_string_lossy().as_ref())
        };
        let images = (0..2)
            .map(|index| synthetic::SyntheticImage {
                file_name: Arc::from(format!("seed-{index}.png")),
                width: 120,
                height: 60,
                thumbnail: png(&format!("seed-{index}.png"), 120, 60),
            })
            .collect();
        let assets = AssetSet {
            root: PathBuf::from(&dir),
            images,
            originals: Vec::new(),
            app_icons: vec![png("icon-a.png", 16, 16), png("icon-b.png", 16, 16)],
            file_icons: Vec::new(),
        };

        let source = start_selftest_core(&assets).expect("core starts");
        let page = futures::executor::block_on(source.list(ListQuery {
            offset: 0,
            limit: 100,
            filter: ListFilter::default(),
            sort: Default::default(),
            hide_favorites: false,
        }))
        .expect("lists");

        assert_eq!(page.total, page.items.len());
        assert!(page.items.iter().any(|item| item.kind == ItemKind::Text));
        let image = page
            .items
            .iter()
            .find(|item| item.kind == ItemKind::Image)
            .expect("an image record");
        assert!(image.image_display.is_some(), "core sends the display size");
        assert!(
            page.items
                .iter()
                .any(|item| { item.kind == ItemKind::Files && item.files_preview_kind.is_some() })
        );
        assert!(
            page.items
                .iter()
                .all(|item| !item.available_actions.is_empty())
        );
        // 单个存在的 PNG 文件按图片预览显示。
        assert!(
            page.items
                .iter()
                .any(|item| { item.files_preview_kind == Some(FilesPreview::ImagePreview) })
        );

        let thumbnail = futures::executor::block_on(source.thumbnail(image.content.clone()))
            .expect("thumbnail generated");
        assert!(thumbnail.exists());

        // CS2 的操作经适配器生效，筛选条件映射到 core 的查询。
        let text = page
            .items
            .iter()
            .find(|item| item.kind == ItemKind::Text)
            .expect("a text record")
            .id
            .clone();
        let favorite = futures::executor::block_on(source.toggle_favorite(text.clone()))
            .expect("toggles favorite");
        assert!(favorite);
        let favorites = futures::executor::block_on(source.list(ListQuery {
            offset: 0,
            limit: 100,
            filter: ListFilter {
                range: crate::clipboard::model::filter::Range::Favorite,
                ..ListFilter::default()
            },
            sort: Default::default(),
            hide_favorites: false,
        }))
        .expect("lists favorites");
        assert_eq!(favorites.total, 1);
        assert_eq!(
            favorites.items.first().map(|item| item.id.clone()),
            Some(text.clone())
        );
        let without_favorites = futures::executor::block_on(source.list(ListQuery {
            offset: 0,
            limit: 100,
            filter: ListFilter::default(),
            sort: Default::default(),
            hide_favorites: true,
        }))
        .expect("lists all without favorites");
        assert_eq!(without_favorites.total, page.total - 1);
        assert!(without_favorites.items.iter().all(|item| item.id != text));

        let saved =
            futures::executor::block_on(source.update_note(text.clone(), Some("  备注 ".into())))
                .expect("saves the note");
        assert_eq!(saved.note.as_deref(), Some("备注"));

        let images = futures::executor::block_on(source.item_refs(ListQuery {
            offset: 0,
            limit: 0,
            filter: ListFilter {
                category: Some(Category::Image),
                ..ListFilter::default()
            },
            sort: Default::default(),
            hide_favorites: false,
        }))
        .expect("lists refs");
        assert!(!images.is_empty());
        assert!(images.len() < page.total);

        futures::executor::block_on(source.delete(text.clone())).expect("deletes");
        let after = futures::executor::block_on(source.list(ListQuery {
            offset: 0,
            limit: 100,
            filter: ListFilter::default(),
            sort: Default::default(),
            hide_favorites: false,
        }))
        .expect("lists again");
        assert_eq!(after.total, page.total - 1);
        assert!(
            futures::executor::block_on(source.groups())
                .expect("groups")
                .is_empty()
        );

        drop(source);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(
            std::env::temp_dir().join(format!("kwikpaste-selftest-core-{}", std::process::id())),
        );
    }
}

/// 缩略图冷路径与各阶段基准（手动 `--ignored` 运行）。
#[cfg(all(test, target_os = "windows"))]
mod thumbnail_bench {
    use std::time::Instant;

    use kwikpaste_core::{AppEnv, CorePaths, clipboard::ImageStore};

    #[cfg(target_os = "windows")]
    fn peak_working_set_mb() -> f64 {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        unsafe {
            let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            let ok = GetProcessMemoryInfo(
                GetCurrentProcess(),
                &mut counters,
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            );
            if ok != 0 {
                counters.PeakWorkingSetSize as f64 / (1024.0 * 1024.0)
            } else {
                0.0
            }
        }
    }

    #[test]
    #[ignore = "manual thumbnail stage benchmark; run with --ignored"]
    fn stages() {
        let temp = tempfile::tempdir().expect("temp dir");
        let origin = temp.path().join("source.png");
        let (width, height) = (3840, 2160);
        {
            let rgba = image::RgbaImage::from_fn(width, height, |x, y| {
                let noise = (x.wrapping_mul(37) ^ y.wrapping_mul(91) ^ x.wrapping_mul(y)) as u8;
                image::Rgba([
                    (x / 16 % 256) as u8 ^ noise,
                    (y / 16 % 256) as u8 ^ noise,
                    ((x + y) / 32 % 256) as u8 ^ noise,
                    255,
                ])
            });
            image::DynamicImage::ImageRgba8(rgba)
                .save(&origin)
                .expect("encode synthetic png");
        }
        let bytes = std::fs::read(&origin).expect("read origin");
        let mut decode_ms = 0u128;
        let mut resize_ms = 0u128;
        let mut encode_ms = 0u128;
        for _ in 0..3 {
            let t0 = Instant::now();
            let image = kwikpaste_core::imaging::from_bytes(&bytes)
                .expect("open")
                .decode()
                .expect("decode");
            let t1 = Instant::now();
            let thumb = image.thumbnail(300, 300);
            let t2 = Instant::now();
            let mut out = Vec::new();
            thumb
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .expect("encode");
            let t3 = Instant::now();
            decode_ms += t1.duration_since(t0).as_millis();
            resize_ms += t2.duration_since(t1).as_millis();
            encode_ms += t3.duration_since(t2).as_millis();
        }
        println!(
            "STAGE_BENCH size={width}x{height} png_bytes={} decode_avg_ms={:.1} resize_avg_ms={:.1} encode_avg_ms={:.1}",
            bytes.len(),
            decode_ms as f64 / 3.0,
            resize_ms as f64 / 3.0,
            encode_ms as f64 / 3.0,
        );
    }

    #[test]
    #[ignore = "manual thumbnail cold-path benchmark; run with --ignored"]
    fn cold_path() {
        let temp = tempfile::tempdir().expect("temp dir");
        let paths = CorePaths::new(
            AppEnv::Dev,
            temp.path().to_path_buf(),
            temp.path().to_path_buf(),
            None,
        );
        let store = ImageStore::new(&paths).expect("image store");

        let (width, height) = (3840, 2160);
        let file_name = "abcdef0123456789.png";
        let origin = store.origin_path(file_name);
        std::fs::create_dir_all(origin.parent().expect("origin shard")).expect("create shard");
        {
            let rgba = image::RgbaImage::from_fn(width, height, |x, y| {
                let noise = (x.wrapping_mul(37) ^ y.wrapping_mul(91) ^ x.wrapping_mul(y)) as u8;
                image::Rgba([
                    (x / 16 % 256) as u8 ^ noise,
                    (y / 16 % 256) as u8 ^ noise,
                    ((x + y) / 32 % 256) as u8 ^ noise,
                    255,
                ])
            });
            image::DynamicImage::ImageRgba8(rgba)
                .save(&origin)
                .expect("encode synthetic png");
        }

        let png = std::fs::metadata(&origin).expect("origin metadata");
        let _ = store.ensure_thumbnail(file_name).expect("warm up");

        let runs = 5;
        let mut total_ms = 0u128;
        for _ in 0..runs {
            let thumb = store.thumbnail_path(file_name);
            let _ = std::fs::remove_file(&thumb);
            let start = Instant::now();
            store.ensure_thumbnail(file_name).expect("ensure thumbnail");
            total_ms += start.elapsed().as_millis();
        }
        println!(
            "THUMB_BENCH size={width}x{height} png_bytes={} avg_ms={:.1} total_ms={total_ms} peak_ws_mb={:.1}",
            png.len() as u64,
            total_ms as f64 / runs as f64,
            peak_working_set_mb(),
        );
    }
}
