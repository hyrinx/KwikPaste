//! 局域网同步运行时：监听端口、mDNS 发现、拨号、配对与同步会话（协议 v2，见 `PROTOCOL.md`）。
//!
//! 每台设备既监听也主动连接，没有主机角色；同一对设备只保留一条连接
//! （两边同时连上时，保留设备 id 较小一方发起的那条）。连上后先按水位线互相请求补齐，
//! 之后本机每次复制都实时推给所有在线设备。
//!
//! IPv4 与 IPv6 都监听（同一个端口）；链路本地的 IPv6 地址带 scope id。监听范围、端口与要不要
//! mDNS 由 [`LanSyncNetwork`] 决定：正式运行监听所有网卡并广播，自动测试只用本机回环地址、不广播。

use std::collections::{BTreeSet, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use chrono::{DateTime, Utc};
use serde::Serialize;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, mpsc, watch};

use super::discovery::{Discovery, DiscoveryEvent};
use super::engine::{self, EchoFilter};
use super::identity::{self, DeviceIdentity, device_id_for};
use super::pairing::{self, PairingCode, Role, Transcript};
use super::peers::{PeerStore, TrustedPeer};
use super::protocol::{
    DeviceInfo, Incompatibility, Intent, MAX_HEADER_BYTES, Message, RejectReason, SUPPORTED,
    VersionRange, from_hex, incompatibility, to_hex,
};
use super::transport::{HANDSHAKE_TIMEOUT, Handshaken, SecureReader, SecureWriter, handshake};
use super::{current_platform, default_device_name, effective_device_name};
use crate::db::models::{ClipboardKind, Platform};
use crate::error::{AppError, Result};
use crate::events::CoreEvent;
use crate::i18n::commands::Key;
use crate::root::CoreInner;

use self::network::{
    bind_listeners, local_addresses, rank_addresses, refresh_local_addresses, resolve_address,
    with_port,
};
use self::session::{DialError, DialGoal, accept_loop, address_loop, dial, dial_loop};

/// 默认监听端口，被占用时改用随机端口（mDNS 广播实际端口）。
pub const DEFAULT_PORT: u16 = 41573;

const DIAL_INTERVAL: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const PING_INTERVAL: Duration = Duration::from_secs(20);
const OUTGOING_QUEUE: usize = 64;
/// 补齐读库或读原图失败（数据库忙、原图被占用）后隔多久重试；一张原图第几次读不出来就跳过。
const CATCH_UP_RETRY: Duration = Duration::from_secs(30);
const CATCH_UP_SKIP_ATTEMPT: u32 = 3;
/// 补齐读下一张原图前，多久看一次发送队列有没有排空。
const QUEUE_POLL: Duration = Duration::from_millis(20);
const MAX_PENDING_HANDSHAKES: usize = 16;
const BACKOFF_BASE_SECS: u64 = 5;
const BACKOFF_MAX_SECS: u64 = 120;
const UNPAIR_FLUSH_DELAY: Duration = Duration::from_millis(300);
const LISTEN_BACKLOG: i32 = 128;
/// 后台多久重新枚举一次本机地址（换网、连上 VPN 后界面跟着变）。
const ADDRESS_REFRESH: Duration = Duration::from_secs(30);

type Outgoing = (Message, Arc<Vec<u8>>);

/// 同步服务的网络行为。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanSyncNetwork {
    /// 首选端口，被占用时改用随机端口；0 表示直接用随机端口。IPv4 与 IPv6 用同一个端口。
    pub port: u16,
    /// 是否在局域网里用 mDNS 广播本机并发现附近设备。
    pub discovery: bool,
    /// 只监听本机回环地址（127.0.0.1 与 ::1），不对局域网开放。
    pub loopback_only: bool,
}

impl Default for LanSyncNetwork {
    /// 正式运行：监听所有网卡（IPv4 与 IPv6）的 41573 端口并用 mDNS 广播。
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            discovery: true,
            loopback_only: false,
        }
    }
}

impl LanSyncNetwork {
    /// 只在本机回环地址上监听、随机端口、不广播，供自动测试与自测使用。
    pub fn loopback() -> Self {
        Self {
            port: 0,
            discovery: false,
            loopback_only: true,
        }
    }

    fn listen_ips(&self) -> (Ipv4Addr, Ipv6Addr) {
        if self.loopback_only {
            (Ipv4Addr::LOCALHOST, Ipv6Addr::LOCALHOST)
        } else {
            (Ipv4Addr::UNSPECIFIED, Ipv6Addr::UNSPECIFIED)
        }
    }

    /// 界面上给用户看的本机地址：回环模式只有回环地址，否则列出可被别的设备连接的地址。
    fn advertised_addresses(&self) -> Vec<String> {
        if self.loopback_only {
            return vec![
                Ipv4Addr::LOCALHOST.to_string(),
                Ipv6Addr::LOCALHOST.to_string(),
            ];
        }

        let local = local_addresses();
        local
            .ipv4
            .iter()
            .map(ToString::to_string)
            .chain(local.ipv6)
            .collect()
    }
}

/// 偏好页展示的状态快照。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanSyncState {
    pub running: bool,
    pub error: Option<String>,
    pub device_id: Option<String>,
    pub device_name: String,
    pub default_device_name: String,
    pub platform: Platform,
    pub port: Option<u16>,
    /// 本机可被连接的地址：IPv4 在前，链路本地 IPv6 带 `%scope`，可以直接填进对方的「按地址连接」。
    pub addresses: Vec<String>,
    pub pairing_code: Option<String>,
    pub pairing_attempts_left: u8,
    pub devices: Vec<LanDeviceView>,
    pub nearby: Vec<LanNearbyView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanDeviceView {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub online: bool,
    pub address: Option<String>,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub paired_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanNearbyView {
    pub id: String,
    pub name: String,
    pub platform: Platform,
    pub address: String,
    /// 双方有共同的协议版本；为假时界面提示升级（哪边旧了在配对时报出）。
    pub compatible: bool,
}

/// 配对目标：附近设备列表里的一台，或手动输入的地址。
pub enum PairTarget {
    Device(String),
    Address(String),
}

/// 由 `Core` 持有。已配对设备启动时就读入（列表显示「来自 xxx」要用）；网络部分要宿主调用
/// [`crate::Core::start_lan_sync`] 后才按设置启动。
pub struct LanSyncService {
    core: OnceLock<Weak<CoreInner>>,
    network: Mutex<Option<LanSyncNetwork>>,
    peers: Arc<PeerStore>,
    lifecycle: tokio::sync::Mutex<Option<Runtime>>,
    shared: RwLock<Option<Arc<Shared>>>,
    error: Mutex<Option<String>>,
    /// 本机申报的协议版本范围；只有测试会改，用来模拟新旧版本。
    supported: Mutex<VersionRange>,
    /// 回声过滤，局域网与远程同步共用一份：同一内容不会经两条路来回写。
    echo: Arc<Mutex<EchoFilter>>,
}

struct Runtime {
    shared: Arc<Shared>,
    discovery: Option<Discovery>,
    shutdown: watch::Sender<bool>,
    advertised_name: String,
}

impl LanSyncService {
    pub fn new(peers: Arc<PeerStore>) -> Self {
        Self {
            core: OnceLock::new(),
            network: Mutex::new(None),
            peers,
            lifecycle: tokio::sync::Mutex::new(None),
            shared: RwLock::new(None),
            error: Mutex::new(None),
            supported: Mutex::new(SUPPORTED),
            echo: Arc::default(),
        }
    }

    /// `Core` 建好后登记自己，运行时的会话据此访问设置、数据库与剪贴板。
    pub(crate) fn bind(&self, core: Weak<CoreInner>) {
        let _ = self.core.set(core);
    }

    pub(crate) fn peers(&self) -> &PeerStore {
        &self.peers
    }

    pub(crate) fn echo(&self) -> &Mutex<EchoFilter> {
        &self.echo
    }

    /// 测试用：假装本机支持另一个版本范围，下次启动运行时生效。
    #[cfg(test)]
    pub(crate) fn override_supported(&self, range: VersionRange) {
        *self.supported.lock().expect("lan sync poisoned") = range;
    }

    pub(super) fn shared(&self) -> Option<Arc<Shared>> {
        self.shared.read().expect("lan sync poisoned").clone()
    }

    /// 宿主启用同步服务，之后按设置启停；返回 `false` 表示之前已经启用过。
    pub(super) fn enable(&self, network: LanSyncNetwork) -> bool {
        let mut current = self.network.lock().expect("lan sync poisoned");
        if current.is_some() {
            return false;
        }
        *current = Some(network);
        true
    }

    fn network(&self) -> Option<LanSyncNetwork> {
        self.network.lock().expect("lan sync poisoned").clone()
    }

    /// 宿主启用了同步服务时返回 core，供设置变化后在后台重新应用。
    pub(super) fn bound_core(&self) -> Option<Arc<CoreInner>> {
        self.network()?;
        self.core.get()?.upgrade()
    }

    /// 按当前设置启动、停止或更新运行时；宿主还没启用同步服务时什么都不做。
    pub(super) async fn apply(&self, core: &Arc<CoreInner>) {
        let Some(network) = self.network() else {
            return;
        };
        let lan = core.settings.snapshot().sync.lan;
        let mut lifecycle = self.lifecycle.lock().await;

        if !lan.enabled {
            if let Some(runtime) = lifecycle.take() {
                self.stop_runtime(runtime).await;
            }
            self.set_error(None);
            return;
        }

        if let Some(runtime) = lifecycle.as_mut() {
            let name = effective_device_name(&lan);
            if runtime.advertised_name != name {
                if let Some(discovery) = runtime.discovery.as_mut() {
                    discovery.update_name(&name, current_platform());
                }
                runtime.advertised_name = name;
            }
            return;
        }

        match self.start_runtime(core, &network).await {
            Ok(runtime) => {
                *lifecycle = Some(runtime);
                self.set_error(None);
            }
            Err(err) => {
                log::error!("lan sync start failed: {err:#}");
                self.set_error(Some(format!("{err:#}")));
            }
        }
    }

    async fn start_runtime(
        &self,
        core: &Arc<CoreInner>,
        network: &LanSyncNetwork,
    ) -> anyhow::Result<Runtime> {
        let dir = core.paths.sync_dir();
        let loaded = identity::load_or_create(&dir)?;
        if loaded.regenerated {
            self.peers.forget_all();
        }

        let (listeners, port) = bind_listeners(network)?;
        let supported = *self.supported.lock().expect("lan sync poisoned");
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (capture_tx, capture_rx) = mpsc::channel(OUTGOING_QUEUE);
        let shared = Arc::new(Shared {
            core: Arc::downgrade(core),
            app_version: core.info.version.to_string(),
            supported,
            identity: loaded.identity,
            peers: self.peers.clone(),
            port,
            connections: Mutex::new(HashMap::new()),
            nearby: Mutex::new(HashMap::new()),
            pairing: Mutex::new(PairingCode::new()),
            echo: self.echo.clone(),
            dials: Mutex::new(HashMap::new()),
            dial_now: Notify::new(),
            handshakes: Arc::new(Semaphore::new(MAX_PENDING_HANDSHAKES)),
            shutdown: shutdown_rx,
            next_conn_id: AtomicU64::new(1),
            captures: capture_tx,
        });

        let sender_shared = shared.clone();
        tokio::spawn(async move {
            let mut shutdown = sender_shared.shutdown.clone();
            tokio::select! {
                _ = super::send_captures(sender_shared, capture_rx) => {}
                _ = shutdown.changed() => {}
            }
        });

        for listener in listeners {
            tokio::spawn(accept_loop(shared.clone(), listener));
        }
        tokio::spawn(dial_loop(shared.clone()));
        tokio::spawn(address_loop(shared.clone()));

        let lan = core.settings.snapshot().sync.lan;
        let name = effective_device_name(&lan);
        let weak = Arc::downgrade(&shared);
        // mDNS 起不来（如端口被系统服务独占）不影响手动输入地址配对和已知地址重连。
        let discovery = if network.discovery {
            match Discovery::start(
                shared.identity.device_id(),
                &name,
                current_platform(),
                supported,
                port,
                move |event| {
                    if let Some(shared) = weak.upgrade() {
                        shared.on_discovery(event);
                    }
                },
            ) {
                Ok(discovery) => Some(discovery),
                Err(err) => {
                    log::warn!("lan sync discovery unavailable: {err:#}");
                    None
                }
            }
        } else {
            None
        };

        *self.shared.write().expect("lan sync poisoned") = Some(shared.clone());
        log::info!(
            "lan sync started as {} on port {port}",
            shared.identity.device_id()
        );

        Ok(Runtime {
            shared,
            discovery,
            shutdown: shutdown_tx,
            advertised_name: name,
        })
    }

    /// 关掉运行时（core 关闭时调用）；之后设置变化不再启动它。
    pub(super) async fn stop(&self) {
        *self.network.lock().expect("lan sync poisoned") = None;
        if let Some(runtime) = self.lifecycle.lock().await.take() {
            self.stop_runtime(runtime).await;
        }
    }

    async fn stop_runtime(&self, runtime: Runtime) {
        *self.shared.write().expect("lan sync poisoned") = None;
        let _ = runtime.shutdown.send(true);
        runtime.shared.kill_all();
        self.peers.flush();
        if let Some(discovery) = runtime.discovery {
            let _ = tokio::task::spawn_blocking(move || discovery.stop()).await;
        }
        log::info!("lan sync stopped");
    }

    fn set_error(&self, error: Option<String>) {
        *self.error.lock().expect("lan sync poisoned") = error;
    }

    pub(super) fn snapshot(&self, core: &CoreInner) -> LanSyncState {
        let lan = core.settings.snapshot().sync.lan;
        let shared = self.shared();
        let error = self.error.lock().expect("lan sync poisoned").clone();

        let devices = self
            .peers
            .list()
            .into_iter()
            .map(|peer| LanDeviceView {
                online: shared
                    .as_ref()
                    .is_some_and(|shared| shared.is_connected(&peer.device_id)),
                id: peer.device_id,
                name: peer.name,
                platform: peer.platform,
                address: peer.address,
                last_seen_at: peer.last_seen_at,
                paired_at: peer.paired_at,
            })
            .collect();

        let (pairing_code, pairing_attempts_left, nearby) = match &shared {
            Some(shared) => {
                let pairing = shared.pairing.lock().expect("lan sync poisoned");
                let code = pairing.code().map(str::to_owned);
                let attempts = pairing.attempts_left();
                drop(pairing);
                (code, attempts, shared.nearby_views())
            }
            None => (None, 0, Vec::new()),
        };

        LanSyncState {
            running: shared.is_some(),
            error,
            device_id: shared
                .as_ref()
                .map(|shared| shared.identity.device_id().to_owned()),
            device_name: effective_device_name(&lan),
            default_device_name: default_device_name(),
            platform: current_platform(),
            port: shared.as_ref().map(|shared| shared.port),
            addresses: self
                .network()
                .map(|network| network.advertised_addresses())
                .unwrap_or_default(),
            pairing_code,
            pairing_attempts_left,
            devices,
            nearby,
        }
    }

    pub(super) fn refresh_pairing_code(&self, core: &CoreInner) -> Result<()> {
        let shared = self.require_running(core)?;
        *shared.pairing.lock().expect("lan sync poisoned") = PairingCode::new();
        Ok(())
    }

    /// 用对方显示的配对码配对，返回对方设备名。
    pub(super) async fn pair(
        &self,
        core: &CoreInner,
        target: PairTarget,
        code: &str,
    ) -> Result<String> {
        let shared = self.require_running(core)?;
        let Some(code) = pairing::normalize_code(code, pairing::CODE_DIGITS) else {
            return Err(sync_error(core, Key::SyncInvalidCode));
        };

        let addresses = match target {
            PairTarget::Device(device_id) => shared
                .nearby_addresses(&device_id)
                .ok_or_else(|| sync_error(core, Key::SyncDeviceNotFound))?,
            PairTarget::Address(text) => resolve_address(&text)
                .await
                .ok_or_else(|| sync_error(core, Key::SyncInvalidAddress))?,
        };

        let goal = DialGoal::Pair { code };
        for addr in addresses {
            let key = match dial(&shared, addr, &goal).await {
                Ok(name) => {
                    shared.emit_state();
                    return Ok(name);
                }
                Err(DialError::Unreachable(err)) => {
                    log::info!("lan sync pairing could not reach {addr}: {err:#}");
                    continue;
                }
                Err(DialError::Rejected(RejectReason::NotPaired)) => continue,
                Err(DialError::Other(err)) => {
                    log::info!("lan sync pairing with {addr} failed: {err:#}");
                    continue;
                }
                Err(err) => err.key(),
            };
            return Err(sync_error(core, key));
        }

        Err(sync_error(core, Key::SyncUnreachable))
    }

    /// 按地址连接一台已配对的设备（mDNS 不通、记着的地址也换了时用），返回对方设备名。
    pub(super) async fn connect(&self, core: &CoreInner, address: &str) -> Result<String> {
        let shared = self.require_running(core)?;
        let addresses = resolve_address(address)
            .await
            .ok_or_else(|| sync_error(core, Key::SyncInvalidAddress))?;

        for addr in addresses {
            match dial(&shared, addr, &DialGoal::SyncAny).await {
                Ok(name) => {
                    shared.emit_state();
                    return Ok(name);
                }
                Err(DialError::Unreachable(err)) | Err(DialError::Other(err)) => {
                    log::info!("lan sync connect to {addr} failed: {err:#}");
                }
                Err(err) => return Err(sync_error(core, err.key())),
            }
        }

        Err(sync_error(core, Key::SyncUnreachable))
    }

    /// 取消配对：先从本机移除（避免断开后又自动重连），在线时再通知对方。
    pub(super) async fn remove_device(&self, device_id: &str) {
        let Some(shared) = self.shared() else {
            self.peers.remove(device_id);
            return;
        };
        let Some((tx, kill)) = shared.revoke(device_id) else {
            return;
        };

        let unpair = (Message::Unpair, Arc::new(Vec::new()));
        let _ = tokio::time::timeout(Duration::from_secs(1), tx.send(unpair)).await;
        tokio::time::sleep(UNPAIR_FLUSH_DELAY).await;
        let _ = kill.send(true);
    }

    fn require_running(&self, core: &CoreInner) -> Result<Arc<Shared>> {
        self.shared()
            .ok_or_else(|| sync_error(core, Key::SyncNotRunning))
    }
}

fn sync_error(core: &CoreInner, key: Key) -> AppError {
    AppError::Sync(crate::i18n::commands::label(core.language(), key).to_owned())
}

struct Connection {
    id: u64,
    dialer_is_me: bool,
    tx: mpsc::Sender<Outgoing>,
    kill: Arc<watch::Sender<bool>>,
    /// 对方申报的附件上限，实时推送按它跳过放不下的图片。
    max_attachment: u64,
    /// 对方局域网收不收文本。
    accepts_text: bool,
    live: LiveCursor,
}

/// 实时推送的检查点。本机序号是连续发出的，每个序号对应一次本机采集；补齐的最后一页发出后，
/// 对方已收齐到 `confirmed`，之后每个序号要么推送了、要么按规则不需要推送（敏感、文件、超限），
/// 从 `confirmed` 起连续处理过的部分就可以作为检查点发给对方推进水位线，重连时不必再补发。
#[derive(Default)]
struct LiveCursor {
    /// `(代次, 序号)`：最后一页补齐发出后才知道。
    confirmed: Option<(String, u64)>,
    /// 已经处理过、还没连上 `confirmed` 的序号。
    handled: BTreeSet<u64>,
    /// 有记录因为发送队列满被丢掉（或读图失败）：这次连接不再发检查点，留给下次补齐。
    broken: bool,
}

impl LiveCursor {
    /// 记下一个处理过的序号；能推进时返回检查点。
    fn handle(&mut self, seq: u64) -> Option<Message> {
        self.handled.insert(seq);
        self.advance()
    }

    /// 补齐的最后一页已经发出：对方收齐到 `until`。之后连续处理过的序号随即作为检查点发出。
    fn confirm(&mut self, epoch: String, until: u64) -> Option<Message> {
        match &mut self.confirmed {
            Some((current, confirmed)) if *current == epoch => *confirmed = (*confirmed).max(until),
            _ => self.confirmed = Some((epoch, until)),
        }
        self.advance()
    }

    fn advance(&mut self) -> Option<Message> {
        if self.broken {
            return None;
        }
        let (epoch, until) = self.confirmed.as_mut()?;
        self.handled = self.handled.split_off(&(*until + 1));
        let start = *until;
        while self.handled.remove(&(*until + 1)) {
            *until += 1;
        }

        (*until > start).then(|| Message::CatchUpPage {
            until: *until,
            more: false,
            epoch: epoch.clone(),
        })
    }
}

struct Nearby {
    name: String,
    platform: Platform,
    protocol: VersionRange,
    addresses: Vec<SocketAddr>,
}

#[derive(Default)]
struct DialState {
    dialing: bool,
    failures: u32,
    next_at: Option<Instant>,
}

pub(super) struct Shared {
    /// 弱引用：会话任务不该让已经关闭的 core 一直活着。
    core: Weak<CoreInner>,
    app_version: String,
    supported: VersionRange,
    identity: DeviceIdentity,
    peers: Arc<PeerStore>,
    port: u16,
    connections: Mutex<HashMap<String, Connection>>,
    nearby: Mutex<HashMap<String, Nearby>>,
    pairing: Mutex<PairingCode>,
    echo: Arc<Mutex<EchoFilter>>,
    dials: Mutex<HashMap<String, DialState>>,
    dial_now: Notify,
    handshakes: Arc<Semaphore>,
    shutdown: watch::Receiver<bool>,
    next_conn_id: AtomicU64,
    pub(super) captures: mpsc::Sender<super::LocalCapture>,
}

impl Shared {
    pub(super) fn core(&self) -> Option<Arc<CoreInner>> {
        self.core.upgrade()
    }

    /// 本机愿意接收的附件上限：跟随设置里的图片大小上限；不收图片时为 0。
    fn max_attachment(&self) -> u64 {
        self.core().map_or(0, |core| {
            let lan = core.settings.snapshot().sync.lan;
            if lan.image { lan.max_image_bytes() } else { 0 }
        })
    }

    fn my_info(&self) -> DeviceInfo {
        let name = self
            .core()
            .map(|core| effective_device_name(&core.settings.snapshot().sync.lan))
            .unwrap_or_else(default_device_name);
        DeviceInfo {
            name,
            platform: current_platform(),
            app_version: self.app_version.clone(),
            protocol: self.supported,
            listen_port: self.port,
            max_attachment_bytes: self.max_attachment(),
            accepts_text: self
                .core()
                .is_none_or(|core| core.settings.snapshot().sync.lan.text),
        }
    }

    fn emit(&self, event: CoreEvent) {
        if let Some(core) = self.core() {
            core.events.emit(event);
        }
    }

    fn emit_state(&self) {
        self.emit(CoreEvent::LanSyncChanged);
    }

    pub(super) fn has_connections(&self) -> bool {
        !self
            .connections
            .lock()
            .expect("lan sync poisoned")
            .is_empty()
    }

    fn is_connected(&self, device_id: &str) -> bool {
        self.connections
            .lock()
            .expect("lan sync poisoned")
            .contains_key(device_id)
    }

    /// 在线、收这条的已配对设备（文本看对方收不收文本，图片看放不放得下 `attachment` 字节）：
    /// 本机复制经远程同步发出时让服务器跳过它们（局域网已经直接送到）。
    pub(super) fn connected_ids(&self, text: bool, attachment: u64) -> Vec<String> {
        self.connections
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(_, connection)| {
                if text {
                    connection.accepts_text
                } else {
                    attachment <= connection.max_attachment
                }
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// 处理一次本机采集：`push` 推给所有在线设备（附件超过对方上限的跳过；某台设备的发送队列满了
    /// 就丢掉这一条，它重连后会补齐），`seq` 是这次采集的本机序号，记为已处理并按需发检查点。
    /// 不需要推送的采集（敏感、文件、超限）也要调用，`push` 传 `None`。
    pub(super) fn deliver(&self, seq: Option<u64>, push: Option<(Message, Arc<Vec<u8>>)>) {
        let mut connections = self.connections.lock().expect("lan sync poisoned");
        for (peer_id, connection) in connections.iter_mut() {
            if let Some((message, attachment)) = &push {
                if attachment.len() as u64 > connection.max_attachment {
                    log::info!("lan sync skips an attachment over the limit of {peer_id}");
                } else if connection
                    .tx
                    .try_send((message.clone(), attachment.clone()))
                    .is_err()
                {
                    log::warn!("lan sync queue to {peer_id} is full, dropping an item");
                    connection.live.broken = true;
                }
            }
            if let Some(checkpoint) = seq.and_then(|seq| connection.live.handle(seq)) {
                let _ = connection.tx.try_send((checkpoint, Arc::new(Vec::new())));
            }
        }
    }

    /// 本机这次采集的记录没法转成线上格式（读图失败）：这次连接不再发检查点，重连时补齐。
    pub(super) fn deliver_failed(&self) {
        let mut connections = self.connections.lock().expect("lan sync poisoned");
        for connection in connections.values_mut() {
            connection.live.broken = true;
        }
    }

    /// 补齐的最后一页已经排进 `connection_id` 的发送队列：记下对方收齐到哪里。
    fn confirm_catch_up(&self, peer_id: &str, connection_id: u64, epoch: String, until: u64) {
        let mut connections = self.connections.lock().expect("lan sync poisoned");
        let Some(connection) = connections
            .get_mut(peer_id)
            .filter(|connection| connection.id == connection_id)
        else {
            return;
        };
        if let Some(checkpoint) = connection.live.confirm(epoch, until) {
            let _ = connection.tx.try_send((checkpoint, Arc::new(Vec::new())));
        }
    }

    /// 登记一条已认证的连接。同一台设备已有连接时，保留设备 id 较小一方发起的那条；
    /// 发起方相同（旧连接还没发现断开）时新的替换旧的。
    fn register(&self, peer_id: &str, public_key: &str, connection: Connection) -> bool {
        let preferred_dialer_is_me = self.identity.device_id() < peer_id;
        let mut connections = self.connections.lock().expect("lan sync poisoned");
        if !self.peers.is_trusted(peer_id, public_key) {
            return false;
        }
        if let Some(existing) = connections.get(peer_id) {
            let existing_preferred = existing.dialer_is_me == preferred_dialer_is_me;
            let new_preferred = connection.dialer_is_me == preferred_dialer_is_me;
            if existing_preferred && !new_preferred {
                return false;
            }
            let _ = existing.kill.send(true);
        }
        connections.insert(peer_id.to_owned(), connection);
        true
    }

    fn unregister(&self, peer_id: &str, connection_id: u64) {
        let mut connections = self.connections.lock().expect("lan sync poisoned");
        if connections
            .get(peer_id)
            .is_some_and(|connection| connection.id == connection_id)
        {
            connections.remove(peer_id);
        }
    }

    /// 移除信任与登记连接共用一把锁，握手期间取消配对也不能再登记会话。
    fn revoke(&self, peer_id: &str) -> Option<(mpsc::Sender<Outgoing>, Arc<watch::Sender<bool>>)> {
        let connections = self.connections.lock().expect("lan sync poisoned");
        self.peers.remove(peer_id);
        connections
            .get(peer_id)
            .map(|connection| (connection.tx.clone(), connection.kill.clone()))
    }

    fn kill_all(&self) {
        let connections = std::mem::take(&mut *self.connections.lock().expect("lan sync poisoned"));
        for connection in connections.into_values() {
            let _ = connection.kill.send(true);
        }
    }

    fn on_discovery(&self, event: DiscoveryEvent) {
        let changed = match event {
            DiscoveryEvent::Found(mut found) => {
                rank_addresses(&mut found.addresses, &local_addresses().ipv4);
                let mut nearby = self.nearby.lock().expect("lan sync poisoned");
                let changed = nearby.get(&found.device_id).is_none_or(|existing| {
                    existing.name != found.name
                        || existing.addresses != found.addresses
                        || existing.protocol != found.protocol
                });
                nearby.insert(
                    found.device_id.clone(),
                    Nearby {
                        name: found.name,
                        platform: found.platform,
                        protocol: found.protocol,
                        addresses: found.addresses,
                    },
                );
                drop(nearby);

                if self.peers.get(&found.device_id).is_some()
                    && !self.is_connected(&found.device_id)
                {
                    self.reset_backoff(&found.device_id);
                    self.dial_now.notify_one();
                }
                changed
            }
            DiscoveryEvent::Lost(device_id) => self
                .nearby
                .lock()
                .expect("lan sync poisoned")
                .remove(&device_id)
                .is_some(),
        };

        if changed {
            self.emit_state();
        }
    }

    fn nearby_views(&self) -> Vec<LanNearbyView> {
        let nearby = self.nearby.lock().expect("lan sync poisoned");
        let mut views: Vec<LanNearbyView> = nearby
            .iter()
            .filter(|(id, _)| self.peers.get(id).is_none())
            .filter_map(|(id, device)| {
                Some(LanNearbyView {
                    id: id.clone(),
                    name: device.name.clone(),
                    platform: device.platform,
                    address: device.addresses.first()?.to_string(),
                    compatible: self.supported.negotiate(device.protocol).is_some(),
                })
            })
            .collect();
        views.sort_by(|a, b| a.name.cmp(&b.name));
        views
    }

    fn nearby_addresses(&self, device_id: &str) -> Option<Vec<SocketAddr>> {
        self.nearby
            .lock()
            .expect("lan sync poisoned")
            .get(device_id)
            .map(|device| device.addresses.clone())
    }

    /// 取出这一轮要拨的设备和候选地址，并标记为拨号中。
    fn dial_candidates(&self) -> Vec<(TrustedPeer, Vec<SocketAddr>)> {
        let peers = self.peers.list();
        let connections = self.connections.lock().expect("lan sync poisoned");
        let nearby = self.nearby.lock().expect("lan sync poisoned");
        let mut dials = self.dials.lock().expect("lan sync poisoned");
        let now = Instant::now();

        peers
            .into_iter()
            .filter_map(|peer| {
                if connections.contains_key(&peer.device_id) {
                    return None;
                }
                let state = dials.entry(peer.device_id.clone()).or_default();
                if state.dialing || state.next_at.is_some_and(|at| at > now) {
                    return None;
                }

                let mut addresses = nearby
                    .get(&peer.device_id)
                    .map(|device| device.addresses.clone())
                    .unwrap_or_default();
                if let Some(address) = peer
                    .address
                    .as_deref()
                    .and_then(|text| text.parse::<SocketAddr>().ok())
                    && !addresses.contains(&address)
                {
                    addresses.push(address);
                }
                if addresses.is_empty() {
                    return None;
                }

                state.dialing = true;
                Some((peer, addresses))
            })
            .collect()
    }

    fn finish_dial(&self, device_id: &str, connected: bool) {
        let mut dials = self.dials.lock().expect("lan sync poisoned");
        let state = dials.entry(device_id.to_owned()).or_default();
        state.dialing = false;
        if connected {
            state.failures = 0;
            state.next_at = None;
            return;
        }

        state.failures = state.failures.saturating_add(1);
        let shift = state.failures.saturating_sub(1).min(5);
        let secs = (BACKOFF_BASE_SECS << shift).min(BACKOFF_MAX_SECS);
        state.next_at = Some(Instant::now() + Duration::from_secs(secs));
    }

    fn reset_backoff(&self, device_id: &str) {
        if let Some(state) = self
            .dials
            .lock()
            .expect("lan sync poisoned")
            .get_mut(device_id)
        {
            state.failures = 0;
            state.next_at = None;
        }
    }
}

mod network;
mod session;

#[cfg(test)]
mod tests;
