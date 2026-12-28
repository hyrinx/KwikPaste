//! 表情 / 颜文字选择器的共同骨架：滚轮平滑状态、点击动作判定与 JSON 列表持久化。
//!
//! 两套选择器视图的渲染与布局不同，但这些与视图类型无关的逻辑完全一致，收在这里避免平行维护。

use std::{collections::HashSet, io, path::Path, time::Instant};

use crate::settings::{AutoPaste, SmoothScroll};

/// 滚轮一行的距离（设计 px）：与 Chromium 在 Windows 上相同（100/3 px）。
pub const WHEEL_LINE: f32 = 100. / 3.;
/// 最近使用列表上限：一屏网格放得下，也够快速找回常用条目。
pub const RECENT_MAX: usize = 24;
/// 常用列表上限。
pub const FAVORITES_MAX: usize = 48;

/// 平滑滚动的每帧状态：滚轮目标增量的剩余量与上帧时间。
pub struct Motion {
    /// 还没滚完的滚轮增量（px）。
    pub wheel: f32,
    pub last_frame: Option<Instant>,
    /// 上一帧的时长（秒），钳到 1/60。
    pub dt: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            wheel: 0.,
            last_frame: None,
            dt: 1. / 60.,
        }
    }
}

impl Motion {
    /// 推进到 `now`：记录本帧时长（秒，钳在 0.001..=1/60，首帧按 1/60）。
    pub fn advance(&mut self, now: Instant) -> f32 {
        self.dt = frame_dt(&mut self.last_frame, now);
        self.dt
    }
}

/// 推进帧时间：把 `last_frame` 更新为 `now`，返回本帧时长（秒，钳在 0.001..=1/60，首帧按 1/60）。
pub fn frame_dt(last_frame: &mut Option<Instant>, now: Instant) -> f32 {
    let dt = last_frame
        .map(|last| (now - last).as_secs_f32())
        .unwrap_or(1. / 60.);
    *last_frame = Some(now);
    dt.clamp(0.001, 1. / 60.)
}

/// 平滑滚动档位对应的时间常数；关闭时返回 `None`（不拦截滚轮，走原生滚动）。
pub fn wheel_tau(speed: SmoothScroll) -> Option<f32> {
    match speed {
        SmoothScroll::Off => None,
        SmoothScroll::Fast => Some(0.030),
        SmoothScroll::Standard => Some(0.070),
        SmoothScroll::Slow => Some(0.120),
    }
}

/// 本帧推进剩余增量的比例，剩最后不足 1px 时直接到位。
pub fn eased_step(remaining: f32, fraction: f32) -> f32 {
    let step = remaining * fraction;
    if step.abs() < 1. {
        remaining.signum() * remaining.abs().min(1.)
    } else {
        step
    }
}

/// 一次点击要执行的动作。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClickAction {
    Paste,
    Copy,
}

/// 点击在当前设置下的动作（与剪贴板条目的 [`AutoPaste`] 共用同一份语义）。
pub fn click_action(auto_paste: AutoPaste, click_count: usize) -> Option<ClickAction> {
    let double = click_count >= 2;
    match auto_paste {
        AutoPaste::Disabled => None,
        AutoPaste::SingleClickPaste => Some(ClickAction::Paste),
        AutoPaste::SingleClickCopy => Some(ClickAction::Copy),
        AutoPaste::DoubleClickPaste | AutoPaste::DoubleClickView if double => {
            Some(ClickAction::Paste)
        }
        AutoPaste::DoubleClickCopy if double => Some(ClickAction::Copy),
        AutoPaste::DoubleClickPaste | AutoPaste::DoubleClickView | AutoPaste::DoubleClickCopy => {
            None
        }
    }
}

/// 读取字符串列表；文件不存在或损坏时返回空集，损坏只记日志。
pub fn load_list(label: &str, path: &Path, max: usize) -> Vec<String> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return Vec::new();
    };

    match serde_json::from_str::<Vec<String>>(&content) {
        Ok(items) => items.into_iter().take(max).collect(),
        Err(error) => {
            log::warn!("{label} 文件损坏，已忽略：{}（{error}）", path.display());
            Vec::new()
        }
    }
}

/// 覆写字符串列表；写失败只记日志，内存顺序照常生效。
pub fn save_list(label: &str, path: &Path, items: &[String]) {
    let Ok(json) = serde_json::to_string(items) else {
        return;
    };
    if let Err(error) = save_file(path, &json) {
        log::warn!("{label} 保存失败：{error}");
    }
}

/// 记录一次使用：置顶去重、截断并落盘；写失败只记日志，内存顺序照常生效。
pub fn record_list(label: &str, path: &Path, item: &str, max: usize) -> Vec<String> {
    let mut items = load_list(label, path, max);
    items.retain(|existing| existing != item);
    items.insert(0, item.to_string());
    items.truncate(max);
    save_list(label, path, &items);
    items
}

/// 切换一个条目的常用状态：已在列表则移除，否则置顶添加。返回新列表与是否为添加。
pub fn toggle_list(label: &str, path: &Path, item: &str, max: usize) -> (Vec<String>, bool) {
    let mut items = load_list(label, path, max);
    let added = match items.iter().position(|existing| existing == item) {
        Some(position) => {
            items.remove(position);
            false
        }
        None => {
            items.insert(0, item.to_string());
            items.truncate(max);
            true
        }
    };
    save_list(label, path, &items);
    (items, added)
}

/// 读取折叠分类的稳定键集合；文件不存在或损坏时返回空集。
pub fn load_keys(label: &str, path: &Path) -> HashSet<String> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return HashSet::new();
    };

    match serde_json::from_str::<Vec<String>>(&content) {
        Ok(keys) => keys.into_iter().collect(),
        Err(error) => {
            log::warn!("{label} 文件损坏，已忽略：{}（{error}）", path.display());
            HashSet::new()
        }
    }
}

/// 覆写折叠分类的稳定键集合；写失败只记日志。
pub fn save_keys(label: &str, path: &Path, keys: &[&str]) {
    let Ok(json) = serde_json::to_string(keys) else {
        return;
    };
    if let Err(error) = save_file(path, &json) {
        log::warn!("{label} 保存失败：{error}");
    }
}

fn save_file(path: &Path, json: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, json)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn frame_steps_clamp_to_a_60hz_range() {
        let now = Instant::now();
        let mut motion = Motion::default();
        assert_eq!(motion.advance(now), 1. / 60.);

        motion.last_frame = Some(now - Duration::from_secs(1));
        assert_eq!(motion.advance(now), 1. / 60.);

        motion.last_frame = Some(now);
        assert_eq!(motion.advance(now), 0.001);
    }

    #[test]
    fn record_and_toggle_deduplicate_and_respect_limit() {
        let dir = tempfile::tempdir().unwrap();
        let recent = dir.path().join("recent.json");
        assert_eq!(record_list("test", &recent, "a", 2), ["a"]);
        assert_eq!(record_list("test", &recent, "b", 2), ["b", "a"]);
        assert_eq!(record_list("test", &recent, "a", 2), ["a", "b"]);

        let favorites = dir.path().join("favorites.json");
        assert_eq!(
            toggle_list("test", &favorites, "a", 2),
            (vec!["a".into()], true)
        );
        assert_eq!(
            toggle_list("test", &favorites, "b", 2),
            (vec!["b".into(), "a".into()], true)
        );
        assert_eq!(
            toggle_list("test", &favorites, "b", 2),
            (vec!["a".into()], false)
        );
    }

    #[test]
    fn broken_files_fall_back_to_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.json");
        std::fs::write(&path, "not json").unwrap();
        assert!(load_list("test", &path, 8).is_empty());
        assert!(load_keys("test", &path).is_empty());
    }
}
