//! 窗口位置与尺寸的存档文件（`state/` 目录下），只做纯文件读写，不碰窗口。
//!
//! `window-state.gpui.json`：逻辑像素，按窗口 label 存
//! `{x, y, width, height, scale}`，`scale` 是保存时所在显示器的缩放。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, RwLock};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};
use crate::paths::CorePaths;

/// 原生版的窗口存档文件名。
const NATIVE_STATE_FILENAME: &str = "window-state.gpui.json";
/// 坐标绝对值的合理上限。从未显示过的窗口取到的几何是 −1431655800 这类垃圾值，不能存。
const MAX_COORDINATE: f64 = 1_000_000.0;

/// 原生版保存的窗口几何，逻辑像素。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// 保存时窗口所在显示器的缩放（物理像素 / 逻辑像素）。
    pub scale: f64,
}

/// 窗口存档。常驻内存，每次保存整份写回。
pub struct WindowStateStore {
    dir: RwLock<PathBuf>,
    states: Mutex<HashMap<String, WindowGeometry>>,
}

impl WindowStateStore {
    pub fn new(paths: &CorePaths) -> Result<Self> {
        let dir = state_dir(paths)?;
        let states = read_states(&dir.join(NATIVE_STATE_FILENAME));
        log::info!("window state store ready at {dir:?}");

        Ok(Self {
            dir: RwLock::new(dir),
            states: Mutex::new(states),
        })
    }

    /// 原生存档里某个窗口的几何。
    pub fn get(&self, label: &str) -> Option<WindowGeometry> {
        self.states().get(label).copied()
    }

    /// 保存一个窗口的几何并整份写回原生存档。只在窗口显示过之后调用；
    /// 非有限值、非正尺寸和明显越界的坐标直接拒绝，不落盘。
    pub fn save(&self, label: &str, geometry: WindowGeometry) -> Result<()> {
        validate(&geometry)?;

        let mut states = self.states();
        states.insert(label.to_owned(), geometry);
        write_states(&self.native_path(), &states)
    }

    /// 数据目录热切换后重新绑定存档目录，并重新读取新目录里的存档。
    pub fn rebase(&self, paths: &CorePaths) -> Result<()> {
        let dir = state_dir(paths)?;
        let states = read_states(&dir.join(NATIVE_STATE_FILENAME));

        *self.dir.write().expect("window state dir poisoned") = dir;
        *self.states() = states;
        Ok(())
    }

    fn native_path(&self) -> PathBuf {
        self.dir
            .read()
            .expect("window state dir poisoned")
            .join(NATIVE_STATE_FILENAME)
    }

    fn states(&self) -> MutexGuard<'_, HashMap<String, WindowGeometry>> {
        self.states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

fn state_dir(paths: &CorePaths) -> Result<PathBuf> {
    let dir = paths.state_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("failed to create dir at {dir:?}"))?;
    Ok(dir)
}

fn read_states(path: &Path) -> HashMap<String, WindowGeometry> {
    match fs::read_to_string(path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_else(|err| {
            log::warn!("failed to parse window state at {path:?}, using defaults: {err}");
            HashMap::new()
        }),
        Err(err) => {
            log::warn!("failed to read window state at {path:?}, using defaults: {err}");
            HashMap::new()
        }
    }
}

fn write_states(path: &Path, states: &HashMap<String, WindowGeometry>) -> Result<()> {
    let json = serde_json::to_string_pretty(states).context("failed to serialize window states")?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).with_context(|| format!("failed to write {tmp:?}"))?;
    fs::rename(&tmp, path).with_context(|| format!("failed to promote {tmp:?} to {path:?}"))?;
    Ok(())
}

fn validate(geometry: &WindowGeometry) -> Result<()> {
    let WindowGeometry {
        x,
        y,
        width,
        height,
        scale,
    } = *geometry;
    let finite = [x, y, width, height, scale]
        .iter()
        .all(|value| value.is_finite());
    let in_range = x.abs() <= MAX_COORDINATE
        && y.abs() <= MAX_COORDINATE
        && width > 0.0
        && height > 0.0
        && width <= MAX_COORDINATE
        && height <= MAX_COORDINATE
        && scale > 0.0;
    if finite && in_range {
        return Ok(());
    }

    Err(AppError::Other(anyhow::anyhow!(
        "invalid window geometry: {geometry:?}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::AppEnv;

    fn paths(temp: &tempfile::TempDir) -> CorePaths {
        let local = temp.path().join("local");
        CorePaths::new(AppEnv::Dev, local.clone(), local.join("logs"), None)
    }

    fn geometry(x: f64, y: f64) -> WindowGeometry {
        WindowGeometry {
            x,
            y,
            width: 400.0,
            height: 600.0,
            scale: 1.5,
        }
    }

    #[test]
    fn save_round_trips_through_native_file() {
        let temp = tempfile::tempdir().unwrap();
        let paths = paths(&temp);
        let store = WindowStateStore::new(&paths).unwrap();

        store.save("main", geometry(10.5, -20.0)).unwrap();

        let reopened = WindowStateStore::new(&paths).unwrap();
        assert_eq!(reopened.get("main"), Some(geometry(10.5, -20.0)));
        assert_eq!(reopened.get("preference"), None);
        assert!(
            paths
                .state_dir()
                .unwrap()
                .join(NATIVE_STATE_FILENAME)
                .is_file()
        );
    }

    #[test]
    fn garbage_geometry_is_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let store = WindowStateStore::new(&paths(&temp)).unwrap();

        assert!(
            store
                .save("main", geometry(-1_431_655_800.0, -1_431_655_800.0))
                .is_err()
        );
        assert!(store.save("main", geometry(f64::NAN, 0.0)).is_err());
        assert!(
            store
                .save(
                    "main",
                    WindowGeometry {
                        width: 0.0,
                        ..geometry(0.0, 0.0)
                    }
                )
                .is_err()
        );
        assert_eq!(store.get("main"), None);
    }

    #[test]
    fn missing_file_means_no_state() {
        let temp = tempfile::tempdir().unwrap();
        let store = WindowStateStore::new(&paths(&temp)).unwrap();

        assert_eq!(store.get("main"), None);
    }

    #[test]
    fn rebase_reloads_from_the_new_data_dir() {
        let temp = tempfile::tempdir().unwrap();
        let paths = paths(&temp);
        let store = WindowStateStore::new(&paths).unwrap();
        store.save("main", geometry(1.0, 1.0)).unwrap();

        let custom = paths.custom_data_dir(&temp.path().join("elsewhere"));
        paths.set_app_data_dir(custom.clone()).unwrap();
        store.rebase(&paths).unwrap();
        assert_eq!(store.get("main"), None);

        store.save("main", geometry(3.0, 4.0)).unwrap();
        assert!(custom.join("state").join(NATIVE_STATE_FILENAME).is_file());
    }
}
