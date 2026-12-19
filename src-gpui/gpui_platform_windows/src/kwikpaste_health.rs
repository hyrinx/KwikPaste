//! [kwikpaste patch H0001] Windows 渲染健康信号与自测钩子。
//!
//! 官方 `gpui_platform_windows` 在设备丢失时直接 panic（release 是 panic=abort），
//! 这里把它改成有状态的重试，并向宿主看门狗暴露状态查询与模拟入口。

use std::{
    sync::{
        Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceLossStatus {
    pub failing: bool,
    pub losses: u32,
    pub recoveries: u32,
    pub last_recovery_ms: u64,
}

#[derive(Default)]
struct State {
    status: DeviceLossStatus,
    simulated_failures: u32,
    display_sleeping: bool,
    loss_started: Option<Instant>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: Mutex<State> = Mutex::new(State::new_const());
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl State {
    const fn new_const() -> Self {
        Self {
            status: DeviceLossStatus {
                failing: false,
                losses: 0,
                recoveries: 0,
                last_recovery_ms: 0,
            },
            simulated_failures: 0,
            display_sleeping: false,
            loss_started: None,
        }
    }
}

/// 当前设备丢失/恢复状态。
pub fn device_loss_status() -> DeviceLossStatus {
    state().status
}

/// 唤醒 vsync 线程并请求立即重新检测设备。
pub fn request_device_recheck() {
    wake_vsync_thread();
}

/// 自测：模拟显示器进入/退出睡眠。
pub fn simulate_display_sleeping(sleeping: bool) {
    state().display_sleeping = sleeping;
}

/// 自测：模拟一次设备丢失，前 `failed_attempts` 次重建失败。
pub fn simulate_device_lost(failed_attempts: u32) {
    let mut state = state();
    state.status.losses += 1;
    state.status.failing = true;
    state.simulated_failures = failed_attempts;
    state.loss_started = Some(Instant::now());
}

/// 由 vsync 线程每次 tick 调用：返回本次检测是否失败。
pub(crate) fn poll_device() -> bool {
    let mut state = state();
    if state.display_sleeping {
        return true;
    }
    if state.simulated_failures > 0 {
        state.simulated_failures -= 1;
        return true;
    }
    if state.loss_started.is_some() {
        let started = state.loss_started.take().unwrap();
        state.status.recoveries += 1;
        state.status.failing = false;
        state.status.last_recovery_ms = started.elapsed().as_millis() as u64;
    }
    false
}

static VSYNC_ALIVE: AtomicBool = AtomicBool::new(false);

/// vsync 线程是否仍在运行。
pub fn vsync_thread_alive() -> bool {
    VSYNC_ALIVE.load(Ordering::Acquire)
}

/// 在 vsync 线程存活期间置位，线程退出时自动复位。
pub(crate) struct VsyncAlive;

impl VsyncAlive {
    pub(crate) fn mark() -> Self {
        VSYNC_ALIVE.store(true, Ordering::Release);
        Self
    }
}

impl Drop for VsyncAlive {
    fn drop(&mut self) {
        VSYNC_ALIVE.store(false, Ordering::Release);
    }
}

struct Wake {
    woken: bool,
}

static WAKE: (Mutex<Wake>, Condvar) = (
    Mutex::new(Wake { woken: false }),
    Condvar::new(),
);

/// 唤醒空闲中的 vsync 线程。
pub(crate) fn wake_vsync_thread() {
    let (state, condvar) = &WAKE;
    if let Ok(mut state) = state.lock() {
        state.woken = true;
        condvar.notify_all();
    }
}

/// 无可见窗口时停放 vsync 线程，直到被唤醒或超时。
pub(crate) fn park_vsync_thread(timeout: Duration) {
    let (state, condvar) = &WAKE;
    let guard = state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Ok((mut guard, _)) = condvar.wait_timeout_while(guard, timeout, |state| !state.woken) {
        guard.woken = false;
    }
}
