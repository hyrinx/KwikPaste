//! 图标。
//!
//! 组件常用的 lucide 图标借用 gpui-kit-assets 的默认图标集；默认集里没有的，从 iconify
//! 包导出到 `icons/`（见 `icons/export-icons.mjs`），由 [`crate::Assets`] 一起提供。自定义分组的
//! 图标（预设或用户导入的 SVG）不在这里，见 [`crate::group_icon_path`]。

use gpui::{
    App, Hsla, IntoElement, Radians, Rems, RenderOnce, Styled, Transformation, Window,
    prelude::FluentBuilder as _, size,
};

use crate::assets::PREFIX;

/// 应用可用的图标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconName {
    /// `tabler:abc`：emoji 分类「符号」。
    Abc,
    /// `lucide:app-window`：搜索框筛选的来源应用。
    AppWindow,
    /// `lucide:blocks`：来源应用图标加载中的中性占位。
    Blocks,
    /// `tabler:apple`：emoji 分类「食物」。
    Apple,
    /// `tabler:ball-football`：emoji 分类「活动」。
    Ball,
    /// `tabler:bulb`：emoji 分类「物品」。
    Bulb,
    Check,
    ChevronDown,
    /// `lucide:chevron-left` / `chevron-right`：大图预览换图。
    ChevronLeft,
    ChevronRight,
    /// 复制成功。
    CircleCheck,
    /// `lucide:clipboard-list`：分组栏「全部」页签（全部剪贴板记录）。
    ClipboardList,
    CircleX,
    /// 粘贴。
    ClipboardPaste,
    /// 纯文本粘贴。
    ClipboardType,
    /// `lucide:clock`：搜索框筛选的时间。
    Clock,
    Close,
    Copy,
    /// 复制为纯文本。
    CopyCheck,
    Delete,
    /// `lucide:download`：大图预览另存为。
    Download,
    Ellipsis,
    ExternalLink,
    Eye,
    /// 隐藏分组。
    EyeOff,
    /// 粘贴为路径。
    FileSymlink,
    /// `lucide:filter-x`：清除搜索框筛选。
    FilterX,
    /// `lucide:flag`：emoji 分类「旗帜」。
    Flag,
    Folder,
    /// 在文件管理器中显示。
    FolderOpen,
    Globe,
    /// 管理分组里可拖动行的把手。
    GripVertical,
    /// 分组栏“收藏”。
    GroupFavorite,
    /// 分组栏“文件”。
    GroupFiles,
    /// `lucide:file-text`：分组栏“文档”。
    GroupDocument,
    /// `lucide:cloud`：分组栏“网盘”。
    GroupCloud,
    /// 分组栏“图片”。
    GroupImage,
    GroupVideo,
    /// 分组栏“文本”。
    GroupText,
    /// 分组栏“颜色”。
    GroupColor,
    /// 分组栏“路径”。
    GroupPath,
    /// 分组栏“音频”。
    GroupAudio,
    /// 分组栏“压缩包”。
    GroupArchive,
    /// 分组栏“代码文件”。
    GroupCode,
    /// 分组栏“可执行程序”。
    GroupExecutable,
    /// 分组栏“字体”。
    GroupFont,
    /// 分组栏“设计稿”。
    GroupDesign,
    /// `tabler:hand-stop`：颜文字分类「招呼」。
    HandStop,
    Heart,
    /// 缩略图解码失败。
    ImageOff,
    Inbox,
    Info,
    /// `tabler:mood-happy`：分组栏颜文字入口。
    Kaomoji,
    /// 敏感内容标记。
    KeyRound,
    /// 快捷键列表。
    Keyboard,
    /// `lucide:languages`：译文、翻译按钮。
    Languages,
    /// 来自 macOS 设备的同步记录。
    Laptop,
    /// `lucide:link`：链接类型。
    Link,
    /// 多选。
    ListChecks,
    /// `lucide:list-filter`：搜索框筛选入口。
    ListFilter,
    /// 发送邮件。
    Mail,
    /// 来自 Windows 设备的同步记录。
    Monitor,
    /// `tabler:mood-angry`：颜文字分类「生气」。
    MoodAngry,
    /// `tabler:mood-kid`：颜文字分类「卖萌」。
    MoodKid,
    /// `tabler:mood-neutral`：颜文字分类「日常」。
    MoodNeutral,
    /// `tabler:mood-sad`：颜文字分类「难过」。
    MoodSad,
    /// `tabler:mood-surprised`：颜文字分类「惊讶」。
    MoodSurprised,
    /// `tabler:user`：emoji 分类「人物」。
    Person,
    /// `tabler:paw`：emoji 分类「动物」。
    Paw,
    /// `tabler:plane`：emoji 分类「旅行」。
    Plane,
    /// `lucide:smartphone`：来自手机微信输入法的同步记录。
    Smartphone,
    Moon,
    /// 便签。
    NotebookPen,
    Palette,
    /// 编辑分组。
    Pencil,
    /// 固定窗口。
    PinWindow,
    /// `lucide:picture-in-picture-2`：贴到屏幕。
    PictureInPicture,
    /// 置顶标记。
    PushPin,
    Plus,
    /// `lucide:rotate-cw`：大图预览向右旋转。
    RotateCw,
    /// `tabler:run`：动作类颜文字。
    Run,
    /// `lucide:scan-qr-code`：大图预览识别二维码。
    ScanQrCode,
    /// `i-lucide:scan-text`：图片里识别出的文字。
    ScanText,
    Search,
    Settings,
    /// `tabler:mood-smile`：emoji 分类「表情」。
    Smile,
    /// 管理分组。
    Settings2,
    /// 偏好设置。
    SettingLine,
    /// `lucide:panel-left-close`：左上角布局按钮，单栏（点击展开双栏）。
    PanelLeftClose,
    /// `lucide:panel-left-open`：左上角布局按钮，双栏（点击收起单栏）。
    PanelLeftOpen,
    /// `lucide:shapes`：搜索框筛选的类型。
    Shapes,
    /// `lucide:shrink`：大图预览适应窗口。
    Shrink,
    /// 打开链接。
    SquareArrowOutUpRight,
    Star,
    Sun,
    /// 拆词。
    TextSelect,
    TextSize,
    /// `i-lucide:triangle-alert`：需要用户处理的提示。
    TriangleAlert,
    /// 删除记录。
    Trash,
    /// 删除分组。
    Trash2,
    /// `lucide:type`：富文本类型。
    Type,
    /// 自绘标题栏的窗口按钮（Fluent 字形）。
    WindowClose,
    WindowMaximize,
    WindowMinimize,
    WindowRestore,
    /// `lucide:zoom-in` / `zoom-out`：大图预览缩放。
    ZoomIn,
    ZoomOut,
}

impl IconName {
    /// 从 iconify 包导出的图标的资源文件名；其余用 gpui-kit-assets 的默认集。
    fn exported(self) -> Option<&'static str> {
        Some(match self {
            Self::Abc => "tabler-abc.svg",
            Self::AppWindow => "lucide-app-window.svg",
            Self::Blocks => "lucide-blocks.svg",
            Self::Apple => "tabler-apple.svg",
            Self::Ball => "tabler-ball-football.svg",
            Self::Bulb => "tabler-bulb.svg",
            Self::Clock => "lucide-clock.svg",
            Self::ChevronLeft => "lucide-chevron-left.svg",
            Self::ChevronRight => "lucide-chevron-right.svg",
            Self::Download => "lucide-download.svg",
            Self::RotateCw => "lucide-rotate-cw.svg",
            Self::ScanQrCode => "lucide-scan-qr-code.svg",
            Self::Shrink => "lucide-shrink.svg",
            Self::ZoomIn => "lucide-zoom-in.svg",
            Self::ZoomOut => "lucide-zoom-out.svg",
            Self::FilterX => "lucide-filter-x.svg",
            Self::Flag => "lucide-flag.svg",
            Self::Link => "lucide-link.svg",
            Self::ListFilter => "lucide-list-filter.svg",
            Self::Shapes => "lucide-shapes.svg",
            Self::Type => "lucide-type.svg",
            Self::CircleCheck => "lucide-circle-check.svg",
            Self::ClipboardList => "lucide-clipboard-list.svg",
            Self::ClipboardPaste => "lucide-clipboard-paste.svg",
            Self::ClipboardType => "lucide-clipboard-type.svg",
            Self::CopyCheck => "lucide-copy-check.svg",
            Self::EyeOff => "lucide-eye-off.svg",
            Self::FileSymlink => "lucide-file-symlink.svg",
            Self::FolderOpen => "lucide-folder-open.svg",
            Self::GripVertical => "lucide-grip-vertical.svg",
            Self::GroupFavorite => "lets-icons-star.svg",
            Self::GroupFiles => "lets-icons-folder-file-alt.svg",
            Self::GroupDocument => "lucide-file-text.svg",
            Self::GroupCloud => "lucide-cloud.svg",
            Self::GroupImage => "lets-icons-img-box.svg",
            Self::GroupVideo => "lets-icons-video.svg",
            Self::GroupText => "lets-icons-file-dock.svg",
            Self::GroupColor => "lucide-palette.svg",
            Self::GroupPath => "lucide-folder-tree.svg",
            Self::GroupAudio => "lucide-music.svg",
            Self::GroupArchive => "lucide-archive.svg",
            Self::GroupCode => "lets-icons-code.svg",
            Self::GroupExecutable => "lucide-terminal.svg",
            Self::GroupFont => "lucide-file-type.svg",
            Self::GroupDesign => "lucide-figma.svg",
            Self::ImageOff => "lucide-image-off.svg",
            Self::KeyRound => "lucide-key-round.svg",
            Self::Keyboard => "lucide-keyboard.svg",
            Self::Languages => "lucide-languages.svg",
            Self::Laptop => "lucide-laptop.svg",
            Self::ListChecks => "lucide-list-checks.svg",
            Self::Mail => "lucide-mail.svg",
            Self::Monitor => "lucide-monitor.svg",
            Self::Person => "tabler-user.svg",
            Self::Paw => "tabler-paw.svg",
            Self::Plane => "tabler-plane.svg",
            Self::HandStop => "tabler-hand-stop.svg",
            Self::Kaomoji => "tabler-mood-happy.svg",
            Self::MoodAngry => "tabler-mood-angry.svg",
            Self::MoodKid => "tabler-mood-kid.svg",
            Self::MoodNeutral => "tabler-mood-neutral.svg",
            Self::MoodSad => "tabler-mood-sad.svg",
            Self::MoodSurprised => "tabler-mood-surprised.svg",
            Self::Run => "tabler-run.svg",
            Self::Smile => "tabler-mood-smile.svg",
            Self::Smartphone => "lucide-smartphone.svg",
            Self::NotebookPen => "lucide-notebook-pen.svg",
            Self::Pencil => "lucide-pencil.svg",
            Self::PinWindow => "lets-icons-pin.svg",
            Self::PictureInPicture => "lucide-picture-in-picture-2.svg",
            Self::PushPin => "ph-push-pin-bold.svg",
            Self::ScanText => "lucide-scan-text.svg",
            Self::Settings2 => "lucide-settings-2.svg",
            Self::SettingLine => "lets-icons-setting-line.svg",
            Self::PanelLeftClose => "lucide-panel-left-close.svg",
            Self::PanelLeftOpen => "lucide-panel-left-open.svg",
            Self::SquareArrowOutUpRight => "lucide-square-arrow-out-up-right.svg",
            Self::TextSelect => "lucide-text-select.svg",
            Self::TriangleAlert => "lucide-triangle-alert.svg",
            Self::Trash => "lucide-trash.svg",
            Self::Trash2 => "lucide-trash-2.svg",
            _ => return None,
        })
    }

    /// gpui-kit-assets 默认集里的图标；导出的图标返回 `None`。
    fn kit(self) -> Option<gpui_component::IconName> {
        use gpui_component::IconName as Kit;

        Some(match self {
            Self::Check => Kit::Check,
            Self::ChevronDown => Kit::ChevronDown,
            Self::CircleX => Kit::CircleX,
            Self::Close => Kit::Close,
            Self::Copy => Kit::Copy,
            Self::Delete => Kit::Delete,
            Self::Ellipsis => Kit::Ellipsis,
            Self::ExternalLink => Kit::ExternalLink,
            Self::Eye => Kit::Eye,
            Self::Folder => Kit::Folder,
            Self::Globe => Kit::Globe,
            Self::Heart => Kit::Heart,
            Self::Inbox => Kit::Inbox,
            Self::Info => Kit::Info,
            Self::Moon => Kit::Moon,
            Self::Palette => Kit::Palette,
            Self::Plus => Kit::Plus,
            Self::Search => Kit::Search,
            Self::Settings => Kit::Settings,
            Self::Star => Kit::Star,
            Self::Sun => Kit::Sun,
            Self::TextSize => Kit::ALargeSmall,
            Self::WindowClose => Kit::WindowClose,
            Self::WindowMaximize => Kit::WindowMaximize,
            Self::WindowMinimize => Kit::WindowMinimize,
            Self::WindowRestore => Kit::WindowRestore,
            _ => return None,
        })
    }

    pub(crate) fn kit_icon(self) -> gpui_component::Icon {
        match (self.exported(), self.kit()) {
            (Some(file), _) => gpui_component::Icon::empty().path(format!("{PREFIX}{file}")),
            (None, Some(kit)) => gpui_component::Icon::new(kit),
            (None, None) => gpui_component::Icon::new(gpui_component::IconName::Info),
        }
    }
}

/// 单色图标，颜色默认继承文字色。
#[derive(IntoElement)]
pub struct Icon {
    name: IconName,
    size: Option<Rems>,
    color: Option<Hsla>,
    transform: Option<Transformation>,
}

impl Icon {
    pub fn new(name: IconName) -> Self {
        Self {
            name,
            size: None,
            color: None,
            transform: None,
        }
    }

    pub fn size(mut self, size: Rems) -> Self {
        self.size = Some(size);
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// 旋转。
    pub fn rotate(mut self, radians: Radians) -> Self {
        self.transform = Some(Transformation::rotate(radians));
        self
    }

    /// 只缩放绘制，不改变图标的布局尺寸和外层按钮的命中区域。
    pub fn scale(mut self, factor: f32) -> Self {
        self.transform = Some(Transformation::scale(size(factor, factor)));
        self
    }
}

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.name
            .kit_icon()
            .when_some(self.size, |icon, size| icon.size(size))
            .when_some(self.color, |icon, color| icon.text_color(color))
            .when_some(self.transform, |icon, transform| icon.transform(transform))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个图标要么是导出的、要么在默认集里，导出的文件都内嵌了。
    #[test]
    fn every_icon_has_a_source() {
        use gpui::AssetSource as _;

        let all = [
            IconName::Check,
            IconName::CircleCheck,
            IconName::Blocks,
            IconName::ClipboardList,
            IconName::CircleX,
            IconName::Info,
            IconName::TriangleAlert,
            IconName::ClipboardPaste,
            IconName::ClipboardType,
            IconName::CopyCheck,
            IconName::EyeOff,
            IconName::FileSymlink,
            IconName::FolderOpen,
            IconName::GripVertical,
            IconName::GroupFavorite,
            IconName::GroupFiles,
            IconName::GroupDocument,
            IconName::GroupCloud,
            IconName::GroupImage,
            IconName::GroupVideo,
            IconName::GroupText,
            IconName::GroupColor,
            IconName::GroupPath,
            IconName::GroupAudio,
            IconName::GroupArchive,
            IconName::GroupCode,
            IconName::GroupExecutable,
            IconName::GroupFont,
            IconName::GroupDesign,
            IconName::Keyboard,
            IconName::Languages,
            IconName::ListChecks,
            IconName::Mail,
            IconName::Pencil,
            IconName::PanelLeftClose,
            IconName::PanelLeftOpen,
            IconName::PinWindow,
            IconName::PictureInPicture,
            IconName::Settings2,
            IconName::SettingLine,
            IconName::Smartphone,
            IconName::SquareArrowOutUpRight,
            IconName::TextSelect,
            IconName::Trash,
            IconName::Trash2,
            IconName::PushPin,
        ];
        for icon in all {
            match (icon.exported(), icon.kit()) {
                (Some(file), None) => {
                    let path = format!("{PREFIX}{file}");
                    assert!(
                        crate::Assets.load(&path).ok().flatten().is_some(),
                        "{path} is embedded"
                    );
                }
                (None, Some(_)) => {}
                (exported, kit) => panic!(
                    "{icon:?} must have exactly one source (exported {exported:?}, kit {})",
                    kit.is_some()
                ),
            }
        }
    }
}
