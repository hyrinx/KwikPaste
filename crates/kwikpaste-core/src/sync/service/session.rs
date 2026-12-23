use super::*;

pub(super) async fn accept_loop(shared: Arc<Shared>, listener: TcpListener) {
    let mut shutdown = shared.shutdown.clone();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, addr)) => {
                    let Ok(permit) = shared.handshakes.clone().try_acquire_owned() else {
                        log::warn!("lan sync drops {addr}: too many pending handshakes");
                        continue;
                    };
                    let shared = shared.clone();
                    tokio::spawn(async move {
                        if let Err(err) = handle_incoming(shared, stream, addr, permit).await {
                            log::info!("lan sync incoming connection from {addr} ended: {err:#}");
                        }
                    });
                }
                Err(err) => {
                    log::warn!("lan sync accept failed: {err}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            },
            _ = shutdown.changed() => break,
        }
    }
}

async fn handle_incoming(
    shared: Arc<Shared>,
    stream: TcpStream,
    addr: SocketAddr,
    permit: OwnedSemaphorePermit,
) -> anyhow::Result<()> {
    let Handshaken {
        mut reader,
        mut writer,
        remote_public_key,
        handshake_hash,
    } = handshake(stream, &shared.identity, false).await?;
    let remote_id = device_id_for(&remote_public_key);
    if remote_id == shared.identity.device_id() {
        return Err(anyhow!("connected to itself"));
    }

    let (message, _) = recv_within(&mut reader).await?;
    let Message::Hello { device, intent } = message else {
        return Err(anyhow!("expected hello"));
    };
    let Some(version) = shared.supported.negotiate(device.protocol) else {
        reject(
            &mut writer,
            RejectReason::Incompatible,
            Some(shared.supported),
        )
        .await;
        return Err(anyhow!(
            "no common protocol version with {:?}",
            device.protocol
        ));
    };

    match intent {
        Intent::Sync => {
            if !shared
                .peers
                .is_trusted(&remote_id, &to_hex(&remote_public_key))
            {
                reject(&mut writer, RejectReason::NotPaired, None).await;
                return Err(anyhow!("unpaired device {remote_id} asked to sync"));
            }
            writer
                .send_message(
                    &Message::Welcome {
                        device: shared.my_info(),
                        protocol: version,
                    },
                    &[],
                )
                .await?;
        }
        Intent::Pair { spake } => {
            let request = PairRequest {
                remote_id: &remote_id,
                remote_key: &remote_public_key,
                handshake_hash: &handshake_hash,
                device: &device,
                spake: &spake,
                addr,
                version,
            };
            accept_pairing(&shared, &mut reader, &mut writer, request).await?;
        }
        Intent::Unknown => {
            reject(
                &mut writer,
                RejectReason::Incompatible,
                Some(shared.supported),
            )
            .await;
            return Err(anyhow!("unknown intent from {remote_id}"));
        }
    }

    drop(permit);
    run_session(
        shared,
        remote_public_key,
        device,
        reader,
        writer,
        false,
        addr,
    )
    .await;
    Ok(())
}

struct PairRequest<'a> {
    remote_id: &'a str,
    remote_key: &'a [u8; 32],
    handshake_hash: &'a [u8],
    device: &'a DeviceInfo,
    spake: &'a str,
    addr: SocketAddr,
    version: u16,
}

/// 显示配对码的一方：校验对方的确认值，通过后记为已配对设备并换一个新配对码。
async fn accept_pairing(
    shared: &Arc<Shared>,
    reader: &mut SecureReader,
    writer: &mut SecureWriter,
    request: PairRequest<'_>,
) -> anyhow::Result<()> {
    let code = shared
        .pairing
        .lock()
        .expect("lan sync poisoned")
        .begin_attempt();
    shared.emit_state();
    let Some(code) = code else {
        reject(writer, RejectReason::PairingUnavailable, None).await;
        return Err(anyhow!("pairing attempts used up"));
    };

    let (spake, outbound) = pairing::start_listener(&code);
    let Ok(key) = spake.finish(&from_hex(request.spake)?) else {
        reject(writer, RejectReason::WrongCode, None).await;
        return Err(anyhow!("invalid spake message"));
    };
    writer
        .send_message(
            &Message::PairChallenge {
                device: shared.my_info(),
                protocol: request.version,
                spake: to_hex(&outbound),
            },
            &[],
        )
        .await?;

    let (message, _) = recv_within(reader).await?;
    let Message::PairConfirm { mac } = message else {
        return Err(anyhow!("expected pairing confirmation"));
    };
    let transcript = Transcript {
        handshake_hash: request.handshake_hash,
        dialer_key: request.remote_key,
        listener_key: shared.identity.public_key(),
    };
    let expected = pairing::confirmation(&key, Role::Dialer, &transcript);
    if !pairing::verify_confirmation(&expected, &mac) {
        reject(writer, RejectReason::WrongCode, None).await;
        return Err(anyhow!("wrong pairing code from {}", request.addr));
    }

    let ours = pairing::confirmation(&key, Role::Listener, &transcript);
    writer
        .send_message(
            &Message::PairDone {
                mac: to_hex(ours.as_bytes()),
            },
            &[],
        )
        .await?;

    let now = Utc::now();
    shared.peers.add(TrustedPeer {
        device_id: request.remote_id.to_owned(),
        public_key: to_hex(request.remote_key),
        name: request.device.name.clone(),
        platform: request.device.platform,
        address: Some(with_port(request.addr, request.device.listen_port).to_string()),
        paired_at: now,
        last_seen_at: Some(now),
        watermark: 0,
        epoch: None,
    });
    *shared.pairing.lock().expect("lan sync poisoned") = PairingCode::new();
    log::info!(
        "lan sync paired with {} ({})",
        request.device.name,
        request.remote_id
    );
    shared.emit(CoreEvent::LanDevicePaired {
        name: request.device.name.clone(),
    });
    Ok(())
}

pub(super) enum DialGoal {
    /// 连一台指定的已配对设备。
    Sync {
        device_id: String,
    },
    /// 按地址连接，对方是任何一台已配对设备都行。
    SyncAny,
    Pair {
        code: String,
    },
}

#[derive(Debug)]
pub(super) enum DialError {
    /// 连不上或握手失败，可以换下一个地址再试。
    Unreachable(anyhow::Error),
    SelfConnection,
    WrongCode,
    /// 按地址连接时，对方不是已配对设备。
    NotPaired,
    Rejected(RejectReason),
    /// 没有共同的协议版本；`None` 是对方没说明自己支持哪些版本。
    Incompatible(Option<Incompatibility>),
    Other(anyhow::Error),
}

impl DialError {
    /// 给用户看的原因。
    pub(super) fn key(&self) -> Key {
        match self {
            Self::SelfConnection => Key::SyncSelfPairing,
            Self::WrongCode | Self::Rejected(RejectReason::WrongCode) => Key::SyncWrongCode,
            Self::Rejected(RejectReason::PairingUnavailable) => Key::SyncPairingUnavailable,
            Self::NotPaired | Self::Rejected(RejectReason::NotPaired) => Key::SyncNotPaired,
            Self::Incompatible(Some(Incompatibility::PeerOutdated)) => Key::SyncPeerOutdated,
            Self::Incompatible(Some(Incompatibility::SelfOutdated)) => Key::SyncSelfOutdated,
            Self::Incompatible(None) | Self::Rejected(RejectReason::Incompatible) => {
                Key::SyncIncompatible
            }
            Self::Rejected(RejectReason::Unknown) | Self::Unreachable(_) | Self::Other(_) => {
                Key::SyncUnreachable
            }
        }
    }
}

/// 对方拒绝时的错误：版本不兼容要分清是哪边旧了。
fn rejection(shared: &Shared, reason: RejectReason, supported: Option<VersionRange>) -> DialError {
    if reason == RejectReason::Incompatible {
        return DialError::Incompatible(
            supported.and_then(|theirs| incompatibility(shared.supported, theirs)),
        );
    }
    DialError::Rejected(reason)
}

/// 主动连接 `addr`；成功时已在后台开始同步会话，返回对方设备名。
pub(super) async fn dial(
    shared: &Arc<Shared>,
    addr: SocketAddr,
    goal: &DialGoal,
) -> std::result::Result<String, DialError> {
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr))
        .await
        .map_err(|_| DialError::Unreachable(anyhow!("connect timed out")))?
        .map_err(|err| DialError::Unreachable(err.into()))?;
    let Handshaken {
        mut reader,
        mut writer,
        remote_public_key,
        handshake_hash,
    } = handshake(stream, &shared.identity, true)
        .await
        .map_err(DialError::Unreachable)?;
    let remote_id = device_id_for(&remote_public_key);
    if remote_id == shared.identity.device_id() {
        return Err(DialError::SelfConnection);
    }

    let device = match goal {
        DialGoal::Sync { .. } | DialGoal::SyncAny => {
            let trusted = shared
                .peers
                .is_trusted(&remote_id, &to_hex(&remote_public_key));
            match goal {
                DialGoal::Sync { device_id } if &remote_id != device_id || !trusted => {
                    return Err(DialError::Other(anyhow!(
                        "{addr} now belongs to another device"
                    )));
                }
                DialGoal::SyncAny if !trusted => return Err(DialError::NotPaired),
                _ => {}
            }

            let hello = Message::Hello {
                device: shared.my_info(),
                intent: Intent::Sync,
            };
            writer
                .send_message(&hello, &[])
                .await
                .map_err(DialError::Unreachable)?;
            match recv_within(&mut reader)
                .await
                .map_err(DialError::Unreachable)?
                .0
            {
                Message::Welcome { device, protocol } if shared.supported.contains(protocol) => {
                    device
                }
                Message::Welcome { protocol, .. } => {
                    return Err(DialError::Other(anyhow!(
                        "peer chose unsupported protocol {protocol}"
                    )));
                }
                Message::Reject { reason, supported } => {
                    return Err(rejection(shared, reason, supported));
                }
                other => return Err(DialError::Other(anyhow!("unexpected reply {other:?}"))),
            }
        }
        DialGoal::Pair { code } => {
            let device = pair_as_dialer(
                shared,
                &mut reader,
                &mut writer,
                code,
                &remote_public_key,
                &handshake_hash,
            )
            .await?;
            let now = Utc::now();
            shared.peers.add(TrustedPeer {
                device_id: remote_id.clone(),
                public_key: to_hex(&remote_public_key),
                name: device.name.clone(),
                platform: device.platform,
                address: Some(with_port(addr, device.listen_port).to_string()),
                paired_at: now,
                last_seen_at: Some(now),
                watermark: 0,
                epoch: None,
            });
            log::info!("lan sync paired with {} ({remote_id})", device.name);
            device
        }
    };

    let name = device.name.clone();
    let shared = shared.clone();
    tokio::spawn(async move {
        run_session(
            shared,
            remote_public_key,
            device,
            reader,
            writer,
            true,
            addr,
        )
        .await;
    });
    Ok(name)
}

/// 输入配对码的一方：发 SPAKE2 首条消息，先交出自己的确认值，再校验对方的。
async fn pair_as_dialer(
    shared: &Arc<Shared>,
    reader: &mut SecureReader,
    writer: &mut SecureWriter,
    code: &str,
    remote_key: &[u8; 32],
    handshake_hash: &[u8],
) -> std::result::Result<DeviceInfo, DialError> {
    let (spake, outbound) = pairing::start_dialer(code);
    let hello = Message::Hello {
        device: shared.my_info(),
        intent: Intent::Pair {
            spake: to_hex(&outbound),
        },
    };
    writer
        .send_message(&hello, &[])
        .await
        .map_err(DialError::Unreachable)?;

    let (device, spake_hex) = match recv_within(reader).await.map_err(DialError::Unreachable)?.0 {
        Message::PairChallenge {
            device,
            protocol,
            spake,
        } if shared.supported.contains(protocol) => (device, spake),
        Message::PairChallenge { protocol, .. } => {
            return Err(DialError::Other(anyhow!(
                "peer chose unsupported protocol {protocol}"
            )));
        }
        Message::Reject { reason, supported } => return Err(rejection(shared, reason, supported)),
        other => return Err(DialError::Other(anyhow!("unexpected reply {other:?}"))),
    };
    let inbound = from_hex(&spake_hex).map_err(DialError::Other)?;
    let key = spake.finish(&inbound).map_err(|_| DialError::WrongCode)?;

    let transcript = Transcript {
        handshake_hash,
        dialer_key: shared.identity.public_key(),
        listener_key: remote_key,
    };
    let ours = pairing::confirmation(&key, Role::Dialer, &transcript);
    writer
        .send_message(
            &Message::PairConfirm {
                mac: to_hex(ours.as_bytes()),
            },
            &[],
        )
        .await
        .map_err(DialError::Unreachable)?;

    match recv_within(reader).await.map_err(DialError::Unreachable)?.0 {
        Message::PairDone { mac } => {
            let expected = pairing::confirmation(&key, Role::Listener, &transcript);
            if pairing::verify_confirmation(&expected, &mac) {
                Ok(device)
            } else {
                Err(DialError::WrongCode)
            }
        }
        Message::Reject { reason, supported } => Err(rejection(shared, reason, supported)),
        other => Err(DialError::Other(anyhow!("unexpected reply {other:?}"))),
    }
}

pub(super) async fn dial_loop(shared: Arc<Shared>) {
    let mut shutdown = shared.shutdown.clone();
    loop {
        for (peer, addresses) in shared.dial_candidates() {
            let shared = shared.clone();
            tokio::spawn(async move {
                dial_peer(shared, peer, addresses).await;
            });
        }

        tokio::select! {
            _ = tokio::time::sleep(DIAL_INTERVAL) => {}
            _ = shared.dial_now.notified() => {}
            _ = shutdown.changed() => return,
        }
    }
}

/// 定期在后台重新枚举本机地址，变了才通知界面。
pub(super) async fn address_loop(shared: Arc<Shared>) {
    let mut shutdown = shared.shutdown.clone();
    loop {
        tokio::select! {
            _ = tokio::time::sleep(ADDRESS_REFRESH) => {}
            _ = shutdown.changed() => return,
        }
        if tokio::task::spawn_blocking(refresh_local_addresses)
            .await
            .unwrap_or(false)
        {
            shared.emit_state();
        }
    }
}

async fn dial_peer(shared: Arc<Shared>, peer: TrustedPeer, addresses: Vec<SocketAddr>) {
    let goal = DialGoal::Sync {
        device_id: peer.device_id.clone(),
    };
    let mut connected = false;
    for addr in addresses {
        match dial(&shared, addr, &goal).await {
            Ok(_) => {
                connected = true;
                break;
            }
            Err(DialError::Rejected(RejectReason::NotPaired)) => {
                // 对方已经取消了和本机的配对（离线时发不了 Unpair），本机也跟着移除。
                log::info!("{} no longer trusts this device, removing it", peer.name);
                shared.revoke(&peer.device_id);
                shared.emit_state();
                break;
            }
            Err(err) => log::debug!("lan sync dial {} at {addr} failed: {err:?}", peer.name),
        }
    }
    shared.finish_dial(&peer.device_id, connected);
}

/// 已认证连接上的同步会话：登记连接、按水位线请求补齐，然后收发直到断开。
async fn run_session(
    shared: Arc<Shared>,
    remote_public_key: [u8; 32],
    device: DeviceInfo,
    mut reader: SecureReader,
    writer: SecureWriter,
    dialer_is_me: bool,
    addr: SocketAddr,
) {
    let peer_id = device_id_for(&remote_public_key);
    let connection_id = shared.next_conn_id.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel::<Outgoing>(OUTGOING_QUEUE);
    let (kill_tx, kill_rx) = watch::channel(false);
    let kill_tx = Arc::new(kill_tx);
    let registered = shared.register(
        &peer_id,
        &to_hex(&remote_public_key),
        Connection {
            id: connection_id,
            dialer_is_me,
            tx: tx.clone(),
            kill: kill_tx.clone(),
            max_attachment: device.max_attachment_bytes,
            accepts_text: device.accepts_text,
            live: LiveCursor::default(),
        },
    );
    if !registered {
        log::debug!("lan sync declined session registration for {peer_id}");
        return;
    }

    // 认证完成：放宽到 JSON 头上限加本机的附件上限。
    let own_limit = usize::try_from(shared.max_attachment()).unwrap_or(usize::MAX);
    reader.set_limit(4 + MAX_HEADER_BYTES.saturating_add(own_limit));

    let address = with_port(addr, device.listen_port).to_string();
    shared
        .peers
        .touch(&peer_id, &device.name, device.platform, Some(address));
    shared.reset_backoff(&peer_id);
    log::info!(
        "lan sync connected to {} ({peer_id}) via {addr}",
        device.name
    );
    shared.emit_state();

    let writer_task = tokio::spawn(write_loop(
        writer,
        rx,
        kill_tx.clone(),
        kill_rx.clone(),
        shared.shutdown.clone(),
    ));

    let (after, epoch) = shared
        .peers
        .get(&peer_id)
        .map_or((0, None), |peer| (peer.watermark, peer.epoch));
    let request = Message::CatchUp { after, epoch };
    let _ = tx.send((request, Arc::new(Vec::new()))).await;

    let session = Session {
        peer_id: &peer_id,
        connection_id,
        platform: device.platform,
        peer_max_attachment: device.max_attachment_bytes,
    };
    read_loop(&shared, &session, &mut reader, &tx, kill_rx).await;

    let _ = kill_tx.send(true);
    drop(tx);
    let _ = writer_task.await;
    shared.unregister(&peer_id, connection_id);
    log::info!("lan sync disconnected from {} ({peer_id})", device.name);
    shared.emit_state();
    shared.dial_now.notify_one();
}

pub(super) struct Session<'a> {
    pub(super) peer_id: &'a str,
    pub(super) connection_id: u64,
    pub(super) platform: Platform,
    pub(super) peer_max_attachment: u64,
}

pub(super) async fn read_loop(
    shared: &Arc<Shared>,
    session: &Session<'_>,
    reader: &mut SecureReader,
    tx: &mpsc::Sender<Outgoing>,
    mut kill: watch::Receiver<bool>,
) {
    let peer_id = session.peer_id;
    let mut shutdown = shared.shutdown.clone();
    // 同一条连接同时只答一个补齐请求，对方连发的请求不会让原图读取叠起来。
    // 正常的对端收到一页才要下一页。
    let catching_up = Arc::new(AtomicBool::new(false));
    loop {
        let received = tokio::select! {
            received = reader.recv_message() => received,
            _ = kill.changed() => return,
            _ = shutdown.changed() => return,
        };
        let (message, attachment) = match received {
            Ok(message) => message,
            Err(err) => {
                log::info!("lan sync connection to {peer_id} closed: {err:#}");
                return;
            }
        };

        match message {
            Message::Ping => {}
            Message::Push { item, live } => {
                let Some(core) = shared.core() else {
                    return;
                };
                if let Err(err) = engine::receive(
                    &core,
                    &shared.echo,
                    peer_id,
                    session.platform,
                    item,
                    attachment,
                    live,
                )
                .await
                {
                    log::warn!("lan sync receive from {peer_id} failed: {err:#}");
                    return;
                }
            }
            Message::CatchUp { after, epoch } => {
                let Some(core) = shared.core() else {
                    return;
                };
                if catching_up.swap(true, Ordering::AcqRel) {
                    log::debug!(
                        "lan sync ignores a catch-up request from {peer_id} while one runs"
                    );
                    continue;
                }
                let busy = catching_up.clone();
                let request = CatchUpRequest {
                    shared: shared.clone(),
                    peer_id: peer_id.to_owned(),
                    connection_id: session.connection_id,
                    tx: tx.clone(),
                    attachment_limit: session.peer_max_attachment,
                };
                tokio::spawn(async move {
                    send_catch_up(core, request, after, epoch).await;
                    busy.store(false, Ordering::Release);
                });
            }
            // 这一页（或检查点）之前的记录都已经在上面逐条入库，可以推进水位线。
            Message::CatchUpPage { until, more, epoch } => {
                shared.peers.advance_watermark(peer_id, &epoch, until);
                if more {
                    let next = Message::CatchUp {
                        after: until,
                        epoch: Some(epoch),
                    };
                    if tx.send((next, Arc::new(Vec::new()))).await.is_err() {
                        return;
                    }
                }
            }
            Message::Unpair => {
                log::info!("lan sync peer {peer_id} removed this device");
                shared.revoke(peer_id);
                shared.emit_state();
                return;
            }
            Message::Unknown => log::debug!("lan sync skips a message it does not understand"),
            other => log::debug!("lan sync ignores unexpected {other:?}"),
        }
    }
}

/// 对方的一次补齐请求要回到哪条连接。
struct CatchUpRequest {
    shared: Arc<Shared>,
    peer_id: String,
    connection_id: u64,
    tx: mpsc::Sender<Outgoing>,
    attachment_limit: u64,
}

/// 答一次补齐请求。读库或读原图失败时隔一会儿在这条连接上重试：对方收到这一页才会要下一页，
/// 放弃就会让补齐和检查点一直停着；断线重连又会立刻重拨，不能代替重试的间隔。
/// 一张原图几次都读不出来就像原图不存在一样跳过，不让它卡住后面的记录。
async fn send_catch_up(
    core: Arc<CoreInner>,
    request: CatchUpRequest,
    after: u64,
    epoch: Option<String>,
) {
    let page = loop {
        match engine::collect_catch_up(&core, after, epoch.as_deref(), request.attachment_limit)
            .await
        {
            Ok(page) => break page,
            Err(err) => log::warn!("lan sync catch-up failed: {err:#}"),
        }
        if !pause(&request.tx, CATCH_UP_RETRY).await {
            return;
        }
    };

    for item in &page.items {
        // 一页最多 50 张原图：等队列里排着的都交给了写任务再读下一张，内存里只留一两张。
        if item.kind == ClipboardKind::Image && !queue_drained(&request.tx).await {
            return;
        }
        let mut attempt = 1;
        let wire = loop {
            match engine::wire_from_item(&core, item, page.attachment_limit).await {
                Ok(wire) => break wire,
                Err(err) if attempt >= CATCH_UP_SKIP_ATTEMPT => {
                    log::warn!(
                        "lan sync catch-up skips unreadable item {}: {err:#}",
                        item.id
                    );
                    break None;
                }
                Err(err) => log::warn!(
                    "lan sync catch-up attempt {attempt} for item {} failed: {err:#}",
                    item.id
                ),
            }
            attempt += 1;
            if !pause(&request.tx, CATCH_UP_RETRY).await {
                return;
            }
        };
        let Some((wire, attachment)) = wire else {
            continue;
        };
        let push = Message::Push {
            item: wire,
            live: false,
        };
        if request.tx.send((push, Arc::new(attachment))).await.is_err() {
            return;
        }
    }
    let done = Message::CatchUpPage {
        until: page.until,
        more: page.more,
        epoch: page.epoch.clone(),
    };
    if request.tx.send((done, Arc::new(Vec::new()))).await.is_err() {
        return;
    }
    if !page.more {
        request.shared.confirm_catch_up(
            &request.peer_id,
            request.connection_id,
            page.epoch,
            page.until,
        );
    }
}

/// 等 `delay`；连接先断开时返回 `false`。
async fn pause(tx: &mpsc::Sender<Outgoing>, delay: Duration) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(delay) => true,
        _ = tx.closed() => false,
    }
}

/// 等发送队列排空（排着的消息都交给了写任务）；连接先断开时返回 `false`。
/// 只看剩余容量、不占名额，实时推送照常入队。
async fn queue_drained(tx: &mpsc::Sender<Outgoing>) -> bool {
    while tx.capacity() < tx.max_capacity() {
        if !pause(tx, QUEUE_POLL).await {
            return false;
        }
    }
    true
}

pub(super) async fn write_loop(
    mut writer: SecureWriter,
    mut rx: mpsc::Receiver<Outgoing>,
    kill_tx: Arc<watch::Sender<bool>>,
    mut kill: watch::Receiver<bool>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ping.tick().await;

    loop {
        let (message, attachment) = tokio::select! {
            outgoing = rx.recv() => match outgoing {
                Some(outgoing) => outgoing,
                None => break,
            },
            _ = ping.tick() => (Message::Ping, Arc::new(Vec::new())),
            _ = kill.changed() => break,
            _ = shutdown.changed() => break,
        };
        // 写到一半取消或超时后直接丢弃流，不能继续复用部分写出的消息。
        let result = tokio::select! {
            biased;
            _ = kill.changed() => break,
            _ = shutdown.changed() => break,
            result = writer.send_message(&message, &attachment) => result,
        };
        if let Err(err) = result {
            log::info!("lan sync write failed: {err:#}");
            break;
        }
    }
    let _ = kill_tx.send(true);
}

async fn recv_within(reader: &mut SecureReader) -> anyhow::Result<(Message, Vec<u8>)> {
    tokio::time::timeout(HANDSHAKE_TIMEOUT, reader.recv_message())
        .await
        .map_err(|_| anyhow!("peer did not answer in time"))?
}

async fn reject(writer: &mut SecureWriter, reason: RejectReason, supported: Option<VersionRange>) {
    if let Err(err) = writer
        .send_message(&Message::Reject { reason, supported }, &[])
        .await
    {
        log::debug!("lan sync reject not delivered: {err:#}");
    }
}
