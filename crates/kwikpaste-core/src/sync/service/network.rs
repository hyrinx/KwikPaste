//! 局域网同步的地址与监听：socket 绑定、手动地址解析、本机可连接地址枚举与拨号顺序。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::sync::Mutex;

use anyhow::Context;
use tokio::net::TcpListener;

use super::{DEFAULT_PORT, LISTEN_BACKLOG, LanSyncNetwork};

/// IPv4 与 IPv6 各一个监听，用同一个端口。IPv6 显式设为只收 IPv6（不同系统默认值不同，
/// macOS 默认双栈会和 IPv4 的监听冲突）；IPv6 起不来（系统关了 IPv6）时只用 IPv4。
pub(super) fn bind_listeners(network: &LanSyncNetwork) -> anyhow::Result<(Vec<TcpListener>, u16)> {
    let (v4, v6) = network.listen_ips();
    let ipv4 = match bind_socket(SocketAddr::new(IpAddr::V4(v4), network.port)) {
        Ok(listener) => listener,
        Err(err) if network.port != 0 => {
            log::info!(
                "lan sync port {} unavailable ({err:#}), using a random port",
                network.port
            );
            bind_socket(SocketAddr::new(IpAddr::V4(v4), 0))?
        }
        Err(err) => return Err(err),
    };
    let port = ipv4.local_addr()?.port();

    let mut listeners = vec![ipv4];
    match bind_socket(SocketAddr::new(IpAddr::V6(v6), port)) {
        Ok(listener) => listeners.push(listener),
        Err(err) => log::info!("lan sync listens on IPv4 only: {err:#}"),
    }
    Ok((listeners, port))
}

fn bind_socket(addr: SocketAddr) -> anyhow::Result<TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};

    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))
        .context("failed to create listening socket")?;
    if addr.is_ipv6() {
        socket
            .set_only_v6(true)
            .context("failed to restrict the socket to IPv6")?;
    }
    socket
        .bind(&addr.into())
        .with_context(|| format!("failed to bind {addr}"))?;
    socket
        .listen(LISTEN_BACKLOG)
        .with_context(|| format!("failed to listen on {addr}"))?;
    socket
        .set_nonblocking(true)
        .context("failed to make the socket non-blocking")?;
    TcpListener::from_std(socket.into()).context("failed to register the listener")
}

/// 换成对方的监听端口；IPv6 保留 scope id（链路本地地址少了它连不上）。
pub(super) fn with_port(addr: SocketAddr, port: u16) -> SocketAddr {
    match addr {
        SocketAddr::V4(v4) => SocketAddr::new(IpAddr::V4(*v4.ip()), port),
        SocketAddr::V6(v6) => SocketAddr::V6(SocketAddrV6::new(*v6.ip(), port, 0, v6.scope_id())),
    }
}

/// 解析手动输入的地址：`ip`、`ip:端口`、`[ipv6]:端口`、带 `%网卡` 的链路本地 IPv6
/// （网卡写编号或名字都行）、`主机名[:端口]`。缺端口时用默认端口。
pub(super) async fn resolve_address(text: &str) -> Option<Vec<SocketAddr>> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(addr) = parse_literal_address(text) {
        return Some(vec![addr]);
    }
    // 像 IPv6 字面量却没解析出来（网卡不存在、括号不配对）：主机名里不会有这些字符，不必再查 DNS。
    if text.contains(['%', '[', ']']) {
        return None;
    }

    let with_port = if text.contains(':') {
        text.to_owned()
    } else {
        format!("{text}:{DEFAULT_PORT}")
    };
    let addresses: Vec<SocketAddr> = tokio::net::lookup_host(with_port).await.ok()?.collect();
    (!addresses.is_empty()).then_some(addresses)
}

/// 不查 DNS 就能解析的地址字面量。
pub(super) fn parse_literal_address(text: &str) -> Option<SocketAddr> {
    if let Ok(addr) = text.parse::<SocketAddr>() {
        return Some(addr);
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, DEFAULT_PORT));
    }

    // 带 scope 的 IPv6：`[fe80::1%en0]:41573` 或 `fe80::1%12`。
    let (host, port) = match text.strip_prefix('[') {
        Some(rest) => {
            let (host, tail) = rest.split_once(']')?;
            let port = match tail.strip_prefix(':') {
                Some(port) => port.parse().ok()?,
                None if tail.is_empty() => DEFAULT_PORT,
                None => return None,
            };
            (host, port)
        }
        None => (text, DEFAULT_PORT),
    };
    let (ip, scope) = host.split_once('%')?;
    let ip: Ipv6Addr = ip.parse().ok()?;
    let scope = scope
        .parse::<u32>()
        .ok()
        .or_else(|| interface_index(scope))?;
    Some(SocketAddr::V6(SocketAddrV6::new(ip, port, 0, scope)))
}

/// 网卡名对应的编号。
fn interface_index(name: &str) -> Option<u32> {
    if_addrs::get_if_addrs()
        .ok()?
        .into_iter()
        .find(|interface| interface.name == name)
        .and_then(|interface| interface.index)
}

/// 本机可被别的设备连接的地址。枚举网卡加一次 UDP 选路要几毫秒，偏好页每次刷新、
/// 每个 mDNS 事件都要用，所以缓存起来，由 [`address_loop`] 在后台定期刷新。
#[derive(Clone, PartialEq, Eq)]
pub(super) struct LocalAddresses {
    pub(super) ipv4: Vec<Ipv4Addr>,
    pub(super) ipv6: Vec<String>,
}

static LOCAL_ADDRESSES: Mutex<Option<LocalAddresses>> = Mutex::new(None);

impl LocalAddresses {
    fn scan() -> Self {
        let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
        Self {
            ipv4: local_ipv4s(&interfaces),
            ipv6: local_ipv6s(&interfaces),
        }
    }
}

/// 缓存的本机地址；还没枚举过时当场枚举一次。
pub(super) fn local_addresses() -> LocalAddresses {
    LOCAL_ADDRESSES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get_or_insert_with(LocalAddresses::scan)
        .clone()
}

/// 重新枚举本机地址；和之前缓存的不同时返回 `true`。
pub(super) fn refresh_local_addresses() -> bool {
    let fresh = LocalAddresses::scan();
    let mut cache = LOCAL_ADDRESSES.lock().unwrap_or_else(|p| p.into_inner());
    let changed = cache.as_ref().is_some_and(|old| *old != fresh);
    *cache = Some(fresh);
    changed
}

/// 本机可被别的设备连接的 IPv4 地址，默认路由所在网卡排第一。
/// Hyper-V、WSL、VMware 等虚拟网卡的地址别的电脑连不到，只在没有别的地址时才列出。
fn local_ipv4s(interfaces: &[if_addrs::Interface]) -> Vec<Ipv4Addr> {
    let mut physical = Vec::new();
    let mut virtual_adapters = Vec::new();
    for interface in interfaces {
        let IpAddr::V4(ip) = interface.ip() else {
            continue;
        };
        if ip.is_loopback() || ip.is_link_local() {
            continue;
        }
        if is_virtual_adapter(&interface.name) {
            virtual_adapters.push(ip);
        } else {
            physical.push(ip);
        }
    }

    let mut addresses = if physical.is_empty() {
        virtual_adapters
    } else {
        physical
    };
    let primary = primary_ipv4();
    addresses.sort_by_key(|ip| (Some(*ip) != primary, *ip));
    addresses.dedup();
    addresses
}

/// 物理网卡上的 IPv6 地址：全局地址在前，链路本地地址带 `%scope`（Windows 写网卡编号，
/// macOS 写网卡名，与系统自己的写法一致）。
fn local_ipv6s(interfaces: &[if_addrs::Interface]) -> Vec<String> {
    let mut global = Vec::new();
    let mut link_local = Vec::new();
    for interface in interfaces {
        let IpAddr::V6(ip) = interface.ip() else {
            continue;
        };
        if ip.is_loopback() || ip.is_unspecified() || is_virtual_adapter(&interface.name) {
            continue;
        }
        if ip.is_unicast_link_local() {
            let scope = if cfg!(target_os = "windows") {
                interface.index.map(|index| index.to_string())
            } else {
                Some(interface.name.clone())
            };
            if let Some(scope) = scope {
                link_local.push(format!("{ip}%{scope}"));
            }
        } else {
            global.push(ip.to_string());
        }
    }
    global.sort();
    global.dedup();
    link_local.sort();
    link_local.dedup();
    global.extend(link_local);
    global
}

pub(super) fn is_virtual_adapter(name: &str) -> bool {
    const MARKERS: [&str; 7] = [
        "vethernet",
        "wsl",
        "hyper-v",
        "vmware",
        "vmnet",
        "virtualbox",
        "vboxnet",
    ];
    let name = name.to_lowercase();
    MARKERS.iter().any(|marker| name.contains(marker))
}

/// 默认路由出口的地址：对 UDP 套接字 connect 只选路由、不发包。
fn primary_ipv4() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(8, 8, 8, 8), 53)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() => Some(ip),
        _ => None,
    }
}

/// 拨号顺序：和本机同一网段（/24）的 IPv4 最先，其次别的 IPv4，再是全局 IPv6，最后链路本地 IPv6。
/// 界面上也显示排第一的那个。
pub(super) fn rank_addresses(addresses: &mut [SocketAddr], local: &[Ipv4Addr]) {
    addresses.sort_by_key(|addr| match addr.ip() {
        IpAddr::V4(ip) => {
            let same_subnet = local
                .iter()
                .any(|local| local.octets()[..3] == ip.octets()[..3]);
            if same_subnet { 0 } else { 1 }
        }
        IpAddr::V6(ip) if ip.is_unicast_link_local() => 3,
        IpAddr::V6(_) => 2,
    });
}
