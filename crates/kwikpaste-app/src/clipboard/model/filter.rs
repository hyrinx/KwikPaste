//! 列表的筛选条件：范围、分类、自定义分组、搜索词。
//! 与 `Group.tsx` 的切换规则。

use std::sync::Arc;

use chrono::{DateTime, Days, Local, NaiveDate, NaiveTime, Utc};
use kwikpaste_core::clipboard::TagKind;
use kwikpaste_core::settings::GroupBarEntry;

use super::item::{ItemKind, ListItem, SubKind};

/// 范围：全部或收藏，始终有一个选中。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    #[default]
    All,
    Favorite,
}

impl Range {
    /// Mod+Q：在全部与收藏之间切换。
    pub fn toggled(self) -> Self {
        match self {
            Self::All => Self::Favorite,
            Self::Favorite => Self::All,
        }
    }
}

/// 分组栏的分类：按记录类型与入库时的语义子类型组合；顺序与 `GroupBarEntry::ALL` 去掉
/// 「收藏」一致。颜色 / 路径是文本子类型（`sub_kind = color` / `path`），音频 / 压缩包 /
/// 代码 / 可执行程序 / 字体 / 设计稿是单文件子类型（`sub_kind = audio` / `archive` 等，
/// 按扩展名在入库时判定，与图片 / 视频 / 文档同一套）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Text,
    Color,
    Path,
    Image,
    Files,
    Audio,
    Archive,
    Code,
    Executable,
    Font,
    Design,
    Link,
    Cloud,
    Video,
    Document,
    Email,
}

impl Category {
    /// 从内置分组按钮还原分类；收藏与「全部」不是分类，返回 `None`。
    pub fn from_entry(entry: GroupBarEntry) -> Option<Self> {
        match entry {
            GroupBarEntry::Favorite => None,
            GroupBarEntry::Text => Some(Self::Text),
            GroupBarEntry::Color => Some(Self::Color),
            GroupBarEntry::Path => Some(Self::Path),
            GroupBarEntry::Image => Some(Self::Image),
            GroupBarEntry::Files => Some(Self::Files),
            GroupBarEntry::Audio => Some(Self::Audio),
            GroupBarEntry::Archive => Some(Self::Archive),
            GroupBarEntry::Code => Some(Self::Code),
            GroupBarEntry::Executable => Some(Self::Executable),
            GroupBarEntry::Font => Some(Self::Font),
            GroupBarEntry::Design => Some(Self::Design),
            GroupBarEntry::Link => Some(Self::Link),
            GroupBarEntry::Cloud => Some(Self::Cloud),
            GroupBarEntry::Video => Some(Self::Video),
            GroupBarEntry::Document => Some(Self::Document),
            GroupBarEntry::Email => Some(Self::Email),
        }
    }

    /// 分类里记录的类型。
    pub fn kind(self) -> ItemKind {
        match self {
            Self::Text | Self::Color | Self::Path | Self::Link | Self::Cloud | Self::Email => {
                ItemKind::Text
            }
            Self::Image => ItemKind::Image,
            Self::Files
            | Self::Audio
            | Self::Archive
            | Self::Code
            | Self::Executable
            | Self::Font
            | Self::Design
            | Self::Video
            | Self::Document => ItemKind::Files,
        }
    }

    /// 这个分类是否只匹配「单个文件」的语义子类型（`sub_kind = image` / `audio` / `video` /
    /// `document` 等，不含多文件与目录）：查询时显式 kind 留空，只按 sub_kind 筛。
    pub fn file_sub_kind(self) -> bool {
        matches!(
            self,
            Self::Image
                | Self::Audio
                | Self::Archive
                | Self::Code
                | Self::Executable
                | Self::Font
                | Self::Design
                | Self::Video
                | Self::Document
        )
    }

    /// 夹具数据源用的归类，与 core 的查询一致（单文件分类按扩展名归类、文本子类按 `sub_kind`）。
    fn contains(self, item: &ListItem) -> bool {
        match self {
            Self::Link => item.sub_kind == Some(SubKind::Url),
            Self::Cloud => item.sub_kind == Some(SubKind::Cloud),
            Self::Email => item.sub_kind == Some(SubKind::Email),
            Self::Color => item.kind.is_text() && item.sub_kind == Some(SubKind::Color),
            Self::Path => item.kind.is_text() && item.sub_kind == Some(SubKind::Path),
            Self::Image => item.sub_kind == Some(SubKind::Image),
            Self::Audio => item.sub_kind == Some(SubKind::Audio),
            Self::Archive => item.sub_kind == Some(SubKind::Archive),
            Self::Code => item.sub_kind == Some(SubKind::Code),
            Self::Executable => item.sub_kind == Some(SubKind::Executable),
            Self::Font => item.sub_kind == Some(SubKind::Font),
            Self::Design => item.sub_kind == Some(SubKind::Design),
            Self::Video => item.sub_kind == Some(SubKind::Video),
            Self::Document => item.sub_kind == Some(SubKind::Document),
            Self::Files => {
                item.kind == ItemKind::Files
                    && matches!(
                        item.sub_kind,
                        None | Some(SubKind::Files | SubKind::Directory)
                    )
            }
            Self::Text => item.kind.is_text(),
        }
    }
}

/// 分组栏按钮对应的分类；收藏不是分类。
pub fn entry_category(entry: GroupBarEntry) -> Option<Category> {
    Category::from_entry(entry)
}

/// 分组栏上显示的分类，按设置的顺序。
pub fn bar_categories(entries: &[GroupBarEntry]) -> Vec<Category> {
    entries.iter().copied().filter_map(entry_category).collect()
}

/// 搜索框筛选里的时间：选中的若干自然日，可多选、可跨月；空列表表示不限。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Period {
    Days(Vec<NaiveDate>),
}

impl Default for Period {
    fn default() -> Self {
        Self::Days(Vec::new())
    }
}

impl Period {
    /// 把日期去重并按时间升序排好。
    pub fn from_days(days: impl IntoIterator<Item = NaiveDate>) -> Self {
        let mut days: Vec<NaiveDate> = days.into_iter().collect();
        days.sort();
        days.dedup();
        Self::Days(days)
    }

    pub fn days(&self) -> &[NaiveDate] {
        match self {
            Self::Days(days) => days,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.days().is_empty()
    }

    /// 每个选中日的创建时间范围（本地零点起含、次日零点止不含）；同一自然日返回一条。
    pub fn bounds(&self) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
        match self {
            Self::Days(days) => days
                .iter()
                .filter_map(|day| {
                    let end = day.checked_add_days(Days::new(1))?;
                    Some((local_midnight(*day), local_midnight(end)))
                })
                .collect(),
        }
    }
}

/// 本地这天的零点；零点因夏令时不存在时按 UTC 的零点算。
fn local_midnight(day: NaiveDate) -> DateTime<Utc> {
    let midnight = day.and_time(NaiveTime::MIN);

    midnight
        .and_local_timezone(Local)
        .earliest()
        .map_or_else(|| midnight.and_utc(), |time| time.with_timezone(&Utc))
}

/// 搜索框类型筛选弹窗里的一项：与卡片分类标签 [`TagKind`] 一一对应，弹窗展示的名称、表情、
/// 颜色都按它查，因此这里不再维护另一套类型枚举。
pub type FilterType = TagKind;

/// 选这一项时匹配的子类型（与 `sub_kind` 列比较），直接取 [`TagKind::meta`]。
pub fn filter_sub_kind(kind: FilterType) -> SubKind {
    kind.meta().sub_kind
}

/// 某一类筛选对应的查询条件：语义子类型走 `sub_kind`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypeQuery {
    pub sub_kinds: Vec<SubKind>,
}

/// 把若干筛选类型合并成一条查询条件：同维度取并集。
pub fn type_query(types: &[FilterType]) -> TypeQuery {
    let mut query = TypeQuery::default();
    for &kind in types {
        let sub_kind = filter_sub_kind(kind);
        if !query.sub_kinds.contains(&sub_kind) {
            query.sub_kinds.push(sub_kind);
        }
    }
    query
}

/// 历史记录里出现过的来源应用（core `HistoryApp`）：同一应用的各安装版本合成一项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceApp {
    pub ids: Arc<[Arc<str>]>,
    pub name: Arc<str>,
    pub icon_path: Option<Arc<str>>,
}

/// 搜索框的筛选条件：同一类里多选取“或”，不同类之间、与分组栏和搜索词之间取“且”。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchFilters {
    pub period: Period,
    pub apps: Vec<SourceApp>,
    /// 弹窗里选中的类型（可多选，勾选顺序即展示顺序）；空表示不限。
    pub types: Vec<FilterType>,
}

impl SearchFilters {
    pub fn is_empty(&self) -> bool {
        self.period.is_empty() && self.apps.is_empty() && self.types.is_empty()
    }

    /// 设置选中的日期集合（去重、升序）；空集合等于不限时间。
    pub fn set_days(&mut self, days: impl IntoIterator<Item = NaiveDate>) {
        self.period = Period::from_days(days);
    }

    /// 选中或取消一个应用（按 id 集合比较）。
    pub fn toggle_app(&mut self, app: SourceApp) {
        if let Some(index) = self.apps.iter().position(|it| it.ids == app.ids) {
            self.apps.remove(index);
        } else {
            self.apps.push(app);
        }
    }

    /// 选中或取消一个类型；保持弹窗里的固定顺序（`TagKind::ALL`），与点击先后无关。
    pub fn toggle_type(&mut self, kind: FilterType) {
        if let Some(index) = self.types.iter().position(|it| *it == kind) {
            self.types.remove(index);
        } else {
            self.types.push(kind);
            let order = |value: FilterType| {
                TagKind::ALL
                    .iter()
                    .position(|candidate| *candidate == value)
                    .unwrap_or(usize::MAX)
            };
            self.types.sort_by_key(|kind| order(*kind));
        }
    }

    fn matches(&self, item: &ListItem, _now: DateTime<Local>) -> bool {
        let ranges = self.period.bounds();
        if !ranges.is_empty()
            && !ranges
                .iter()
                .any(|(start, end)| item.created_at >= *start && item.created_at < *end)
        {
            return false;
        }
        if !self.apps.is_empty()
            && !item.source_app_id.as_ref().is_some_and(|id| {
                self.apps
                    .iter()
                    .any(|app| app.ids.iter().any(|it| it == id))
            })
        {
            return false;
        }

        self.types.is_empty()
            || self
                .types
                .iter()
                .any(|kind| item.sub_kind == Some(filter_sub_kind(*kind)))
    }
}

/// 当前视图的筛选条件。改动任何一项列表都整体重载。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListFilter {
    pub range: Range,
    /// 分类；再次点击当前分类时取消。
    pub category: Option<Category>,
    /// 自定义分组；再次点击当前分组时取消。
    pub group_id: Option<Arc<str>>,
    /// 搜索词（已去掉首尾空白）。
    pub keyword: Arc<str>,
    /// 搜索框的时间、来源应用、类型筛选。
    pub search: SearchFilters,
}

impl ListFilter {
    pub fn favorites(&self) -> bool {
        self.range == Range::Favorite
    }

    pub fn searching(&self) -> bool {
        !self.keyword.is_empty()
    }

    /// 偏好「全部视图隐藏收藏」只作用于「全部」本身：搜索和自定义分组照常包含收藏。
    pub fn hides_favorites(&self, setting: bool) -> bool {
        setting && !self.favorites() && self.group_id.is_none() && !self.searching()
    }

    /// 一条新记录可能出现在当前视图里吗。`group_id` 是它自动归入的分组。
    /// 不看搜索词：搜索时有新记录也回到顶部刷新。
    pub fn may_include(&self, kind: Option<ItemKind>, group_id: Option<&str>) -> bool {
        if self.favorites()
            || self
                .group_id
                .as_deref()
                .is_some_and(|group| group_id != Some(group))
        {
            return false;
        }

        self.may_include_existing(kind)
    }

    /// 已有记录变化可能影响当前分类；收藏和分组成员资格由重查确认。
    pub fn may_include_existing(&self, kind: Option<ItemKind>) -> bool {
        match (self.category, kind) {
            (None, _) => true,
            (Some(_), None) => false,
            // 单个图片 / 视频 / 文档文件的记录属于对应分组，文本是不是链接也不知道：这里只知道类型，宁可多刷新一次。
            (
                Some(Category::Image | Category::Video | Category::Document),
                Some(ItemKind::Files),
            ) => true,
            (Some(category), Some(kind)) => category.kind() == kind,
        }
    }

    /// 夹具数据源的过滤：与 core 的查询语义一致（分类、收藏、分组、搜索框筛选、搜索词不区分大小写
    /// 地包含在摘要、备注或文件名里）。core 的搜索走 FTS，这里只求自测可用。
    pub fn matches(&self, item: &ListItem) -> bool {
        if self
            .category
            .is_some_and(|category| !category.contains(item))
        {
            return false;
        }
        if !self.search.matches(item, Local::now()) {
            return false;
        }
        if self.favorites() && !item.is_favorite {
            return false;
        }
        if let Some(group) = &self.group_id
            && item.group_id.as_deref() != Some(&**group)
        {
            return false;
        }
        if !self.searching() {
            return true;
        }

        let keyword = self.keyword.to_lowercase();
        let contains = |text: &str| text.to_lowercase().contains(&keyword);
        item.summary.as_deref().is_some_and(contains)
            || item.note.as_deref().is_some_and(contains)
            || item.file_rows().iter().any(|row| contains(&row.name))
    }

    /// ←/→：在分组栏显示的分类里循环；还没选分类时从方向对应的一端进入。。分类都隐藏了时没有可选的。
    pub fn adjacent_category(&self, forward: bool, categories: &[Category]) -> Option<Category> {
        let count = categories.len();
        if count == 0 {
            return None;
        }

        let next = match self
            .category
            .and_then(|category| categories.iter().position(|kind| *kind == category))
        {
            Some(current) if forward => (current + 1) % count,
            Some(current) => (current + count - 1) % count,
            None if forward => 0,
            None => count - 1,
        };

        categories.get(next).copied()
    }

    /// 分组栏上隐藏的按钮不能停在选中状态：分类回到不限，收藏回到全部。
    pub fn keep_to_bar(&mut self, entries: &[GroupBarEntry]) {
        if self.category.is_some_and(|kind| {
            !entries
                .iter()
                .any(|entry| entry_category(*entry) == Some(kind))
        }) {
            self.category = None;
        }
        if self.favorites() && !entries.contains(&GroupBarEntry::Favorite) {
            self.range = Range::All;
        }
    }
}

/// Tab / Shift+Tab：在可见的自定义分组之间循环；没有选中分组时正向取第一个、反向取最后一个
pub fn adjacent_group(
    groups: &[Arc<str>],
    current: Option<&str>,
    reverse: bool,
) -> Option<Arc<str>> {
    let count = groups.len();
    if count == 0 {
        return None;
    }

    let current = current.and_then(|id| groups.iter().position(|group| &**group == id));
    let next = match (current, reverse) {
        (None, false) => 0,
        (None, true) => count - 1,
        (Some(index), false) => (index + 1) % count,
        (Some(index), true) => (index + count - 1) % count,
    };

    groups.get(next).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_cycle_from_the_matching_end() {
        let all = bar_categories(&GroupBarEntry::ALL);
        let none = ListFilter::default();
        assert_eq!(none.adjacent_category(true, &all), Some(Category::Text));
        assert_eq!(none.adjacent_category(false, &all), Some(Category::Email));

        let image = ListFilter {
            category: Some(Category::Image),
            ..ListFilter::default()
        };
        assert_eq!(image.adjacent_category(true, &all), Some(Category::Files));
        assert_eq!(image.adjacent_category(false, &all), Some(Category::Path));

        let link = ListFilter {
            category: Some(Category::Link),
            ..ListFilter::default()
        };
        assert_eq!(link.adjacent_category(true, &all), Some(Category::Video));

        let email = ListFilter {
            category: Some(Category::Email),
            ..ListFilter::default()
        };
        assert_eq!(
            email.adjacent_category(true, &all),
            Some(Category::Text),
            "wraps"
        );

        let files = ListFilter {
            category: Some(Category::Files),
            ..ListFilter::default()
        };
        let reordered = bar_categories(&[GroupBarEntry::Files, GroupBarEntry::Text]);
        assert_eq!(
            files.adjacent_category(true, &reordered),
            Some(Category::Text)
        );
        assert_eq!(none.adjacent_category(true, &[]), None);
    }

    /// 邮箱在分类顺序末尾：文件往右经各单文件分类到链接，文档往右是网盘，网盘往右是邮箱，邮箱往右回到文本。
    #[test]
    fn email_category_is_at_the_end_of_the_cycle() {
        let all = bar_categories(&GroupBarEntry::ALL);
        let files = ListFilter {
            category: Some(Category::Files),
            ..ListFilter::default()
        };
        assert_eq!(files.adjacent_category(true, &all), Some(Category::Audio));
        let link = ListFilter {
            category: Some(Category::Link),
            ..ListFilter::default()
        };
        assert_eq!(link.adjacent_category(true, &all), Some(Category::Video));
        let video = ListFilter {
            category: Some(Category::Video),
            ..ListFilter::default()
        };
        assert_eq!(
            video.adjacent_category(true, &all),
            Some(Category::Document)
        );
        assert_eq!(video.adjacent_category(false, &all), Some(Category::Link));
        let document = ListFilter {
            category: Some(Category::Document),
            ..ListFilter::default()
        };
        assert_eq!(
            document.adjacent_category(true, &all),
            Some(Category::Cloud)
        );
        assert_eq!(
            document.adjacent_category(false, &all),
            Some(Category::Video)
        );
        let cloud = ListFilter {
            category: Some(Category::Cloud),
            ..ListFilter::default()
        };
        assert_eq!(cloud.adjacent_category(true, &all), Some(Category::Email));
        assert_eq!(
            cloud.adjacent_category(false, &all),
            Some(Category::Document)
        );
        let email = ListFilter {
            category: Some(Category::Email),
            ..ListFilter::default()
        };
        assert_eq!(email.adjacent_category(true, &all), Some(Category::Text));
        assert_eq!(email.adjacent_category(false, &all), Some(Category::Cloud));
    }

    #[test]
    fn hidden_bar_entries_are_not_left_selected() {
        let mut filter = ListFilter {
            range: Range::Favorite,
            category: Some(Category::Image),
            ..ListFilter::default()
        };
        filter.keep_to_bar(&GroupBarEntry::ALL);
        assert_eq!(
            (filter.range, filter.category),
            (Range::Favorite, Some(Category::Image))
        );

        filter.keep_to_bar(&[GroupBarEntry::Text]);
        assert_eq!((filter.range, filter.category), (Range::All, None));
    }

    #[test]
    fn custom_groups_cycle_in_both_directions() {
        let groups: Vec<Arc<str>> = vec!["a".into(), "b".into(), "c".into()];

        assert_eq!(adjacent_group(&groups, None, false).as_deref(), Some("a"));
        assert_eq!(adjacent_group(&groups, None, true).as_deref(), Some("c"));
        assert_eq!(
            adjacent_group(&groups, Some("c"), false).as_deref(),
            Some("a")
        );
        assert_eq!(
            adjacent_group(&groups, Some("a"), true).as_deref(),
            Some("c")
        );
        assert_eq!(
            adjacent_group(&groups, Some("hidden"), false).as_deref(),
            Some("a"),
            "a group that is no longer visible counts as none"
        );
        assert_eq!(adjacent_group(&[], None, false), None);
    }

    #[test]
    fn new_records_refresh_only_views_that_may_show_them() {
        let all = ListFilter::default();
        assert!(all.may_include(Some(ItemKind::Image), None));
        assert!(all.may_include(Some(ItemKind::Text), Some("g")));

        let text = ListFilter {
            category: Some(Category::Text),
            ..ListFilter::default()
        };
        assert!(text.may_include(Some(ItemKind::Text), None));
        assert!(!text.may_include(Some(ItemKind::Files), None));
        assert!(!text.may_include(None, None));

        let image = ListFilter {
            category: Some(Category::Image),
            ..ListFilter::default()
        };
        assert!(
            image.may_include(Some(ItemKind::Files), None),
            "image files"
        );
        assert!(!image.may_include(Some(ItemKind::Text), None));

        let link = ListFilter {
            category: Some(Category::Link),
            ..ListFilter::default()
        };
        assert!(
            link.may_include(Some(ItemKind::Text), None),
            "may be a link"
        );
        assert!(!link.may_include(Some(ItemKind::Image), None));

        let favorites = ListFilter {
            range: Range::Favorite,
            ..ListFilter::default()
        };
        assert!(!favorites.may_include(Some(ItemKind::Text), None));

        let group = ListFilter {
            group_id: Some("g".into()),
            ..ListFilter::default()
        };
        assert!(!group.may_include(Some(ItemKind::Text), None));
        assert!(!group.may_include(Some(ItemKind::Text), Some("other")));
        assert!(
            group.may_include(Some(ItemKind::Text), Some("g")),
            "auto-grouped"
        );

        let searching = ListFilter {
            keyword: "abc".into(),
            ..ListFilter::default()
        };
        assert!(searching.may_include(Some(ItemKind::Text), None));
    }

    #[test]
    fn periods_cover_each_selected_day_from_local_midnight_to_next() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 9).unwrap();
        let next = NaiveDate::from_ymd_opt(2026, 3, 11).unwrap();
        let local = |time: DateTime<Utc>| time.with_timezone(&Local);

        let period = Period::from_days([next, day, day]);
        assert_eq!(period.days(), &[day, next]);
        let ranges = period.bounds();
        assert_eq!(ranges.len(), 2);

        let (start, end) = ranges[0];
        assert_eq!(local(start).date_naive(), day);
        assert_eq!(local(start).time(), NaiveTime::MIN);
        let end = local(end);
        assert_eq!(
            end.date_naive(),
            day.checked_add_days(Days::new(1)).unwrap()
        );
        assert_eq!(end.time(), NaiveTime::MIN);
    }

    #[test]
    fn picked_days_are_sorted_and_deduplicated() {
        let a = NaiveDate::from_ymd_opt(2026, 3, 9).unwrap();
        let b = NaiveDate::from_ymd_opt(2026, 3, 7).unwrap();
        let mut filters = SearchFilters::default();
        assert!(filters.is_empty());

        filters.set_days([a, b, a]);
        assert_eq!(filters.period.days(), &[b, a]);
        assert!(!filters.is_empty());

        filters.set_days(Vec::new());
        assert!(filters.is_empty());
    }

    #[test]
    fn hiding_favorites_covers_only_the_plain_all_view() {
        let all = ListFilter::default();
        assert!(all.hides_favorites(true));
        assert!(!all.hides_favorites(false));

        let text = ListFilter {
            category: Some(Category::Text),
            ..ListFilter::default()
        };
        assert!(text.hides_favorites(true), "categories inside All");

        for filter in [
            ListFilter {
                range: Range::Favorite,
                ..ListFilter::default()
            },
            ListFilter {
                group_id: Some("g".into()),
                ..ListFilter::default()
            },
            ListFilter {
                keyword: "abc".into(),
                ..ListFilter::default()
            },
        ] {
            assert!(!filter.hides_favorites(true), "{filter:?}");
        }
    }

    #[test]
    fn range_toggles() {
        assert_eq!(Range::All.toggled(), Range::Favorite);
        assert_eq!(Range::Favorite.toggled(), Range::All);
    }
}
