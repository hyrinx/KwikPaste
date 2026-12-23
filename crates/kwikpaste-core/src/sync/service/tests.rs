use std::net::SocketAddrV6;

use super::network::*;
use super::session::{Session, read_loop, write_loop};
use super::*;

fn connection(id: u64, max_attachment: u64) -> (Connection, mpsc::Receiver<Outgoing>) {
    let (tx, rx) = mpsc::channel(4);
    let connection = Connection {
        id,
        dialer_is_me: true,
        tx,
        kill: Arc::new(watch::channel(false).0),
        max_attachment,
        accepts_text: true,
        live: LiveCursor::default(),
    };
    (connection, rx)
}

fn test_shared(dir: &std::path::Path) -> Shared {
    let (_shutdown, shutdown) = watch::channel(false);
    Shared {
        core: Weak::new(),
        app_version: "test".to_owned(),
        supported: SUPPORTED,
        identity: identity::load_or_create(dir).unwrap().identity,
        peers: Arc::new(PeerStore::load(dir)),
        port: 0,
        connections: Mutex::new(HashMap::new()),
        nearby: Mutex::new(HashMap::new()),
        pairing: Mutex::new(PairingCode::new()),
        echo: Arc::default(),
        dials: Mutex::new(HashMap::new()),
        dial_now: Notify::new(),
        handshakes: Arc::new(Semaphore::new(1)),
        shutdown,
        next_conn_id: AtomicU64::new(1),
        captures: mpsc::channel(OUTGOING_QUEUE).0,
    }
}

fn trust(shared: &Shared, id: &str) {
    shared.peers.add(TrustedPeer {
        device_id: id.to_owned(),
        public_key: "key".to_owned(),
        name: id.to_owned(),
        platform: Platform::Windows,
        address: None,
        paired_at: Utc::now(),
        last_seen_at: None,
        watermark: 0,
        epoch: None,
    });
}

#[test]
fn registration_rechecks_pinned_key_after_unpairing() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path());
    for dialer_is_me in [true, false] {
        trust(&shared, "peer");
        let (mut pending, _rx) = connection(1, 0);
        pending.dialer_is_me = dialer_is_me;
        assert!(!shared.register("peer", "wrong-key", pending));
        assert!(shared.revoke("peer").is_none());

        let (mut pending, _rx) = connection(2, 0);
        pending.dialer_is_me = dialer_is_me;
        assert!(!shared.register("peer", "key", pending));
        assert!(!shared.is_connected("peer"));

        trust(&shared, "peer");
        let (registered, _rx) = connection(3, 0);
        assert!(shared.register("peer", "key", registered));
        let (_, kill) = shared.revoke("peer").unwrap();
        kill.send_replace(true);
        assert!(*kill.borrow());
        shared.unregister("peer", 3);
    }
}

async fn secure_pair() -> (Handshaken, Handshaken) {
    let dir = tempfile::tempdir().unwrap();
    let identity = identity::load_or_create(dir.path()).unwrap().identity;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (client, server) = tokio::join!(
        TcpStream::connect(listener.local_addr().unwrap()),
        listener.accept(),
    );
    let (sender, receiver) = tokio::join!(
        handshake(client.unwrap(), &identity, true),
        handshake(server.unwrap().0, &identity, false),
    );
    (sender.unwrap(), receiver.unwrap())
}

#[test]
fn live_captures_and_skips_wait_for_image_preparation() {
    use crate::clipboard::{ClipboardPayload, ImagePayload};
    use crate::db::models::ClipboardKind;
    use crate::testing::{Fixture, block_on, sample_png};

    let fixture = Fixture::new();
    let core = fixture.start();
    let image = core
        .build_item(&ClipboardPayload::Image(ImagePayload {
            bytes: sample_png(2, 2),
            width: 2,
            height: 2,
        }))
        .unwrap()
        .unwrap();
    let mut text = image.clone();
    text.kind = ClipboardKind::Text;
    text.content = "latest".to_owned();
    let mut shared = test_shared(fixture.root());
    shared.core = Arc::downgrade(&core.0);
    let (capture_tx, capture_rx) = mpsc::channel(3);
    shared.captures = capture_tx;
    trust(&shared, "peer");
    let (mut connection, _) = connection(1, u64::MAX);
    let (tx, mut messages) = mpsc::channel(8);
    connection.tx = tx;
    assert!(shared.register("peer", "key", connection));
    shared.confirm_catch_up("peer", 1, "e".to_owned(), 0);
    let shared = Arc::new(shared);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let blocker = tokio::task::spawn_blocking(move || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
            started_rx.await.unwrap();
            let sender = tokio::spawn(super::super::send_captures(shared.clone(), capture_rx));
            shared
                .captures
                .try_send((Some(1), Some(image), u64::MAX))
                .unwrap();
            shared.captures.try_send((Some(2), None, u64::MAX)).unwrap();
            shared
                .captures
                .try_send((Some(3), Some(text), u64::MAX))
                .unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
            let overtook_image = messages.try_recv().is_ok();
            release_tx.send(()).unwrap();
            blocker.await.unwrap();
            assert!(!overtook_image);

            assert!(matches!(messages.recv().await.unwrap().0,
                Message::Push { item, live: true } if item.kind == super::super::protocol::WireKind::Image));
            assert_eq!(checkpoint(Some(messages.recv().await.unwrap().0)), Some(1));
            assert_eq!(checkpoint(Some(messages.recv().await.unwrap().0)), Some(2));
            assert!(matches!(messages.recv().await.unwrap().0,
                Message::Push { item, live: true } if item.content == "latest"));
            assert_eq!(checkpoint(Some(messages.recv().await.unwrap().0)), Some(3));
            sender.abort();
        });
    block_on(core.shutdown()).unwrap();
}

#[test]
fn failed_receive_does_not_advance_watermark() {
    use crate::testing::{Fixture, block_on};

    let fixture = Fixture::new();
    let core = fixture.start();
    block_on(core.hop({
        let core = core.clone();
        let mut shared = test_shared(fixture.root());
        shared.core = Arc::downgrade(&core.0);
        trust(&shared, "peer");
        async move {
            sqlx::query(
                "CREATE TRIGGER fail_sync_receive BEFORE INSERT ON clipboard_items \
                    BEGIN SELECT RAISE(ABORT, 'storage temporarily unavailable'); END",
            )
            .execute(&core.0.db.pool().await)
            .await
            .unwrap();
            let (mut sender, mut receiver) = secure_pair().await;
            let push = Message::Push {
                item: super::super::protocol::WireItem {
                    kind: super::super::protocol::WireKind::Text,
                    sub_kind: None,
                    content: "received while storage is unavailable".to_owned(),
                    search_text: None,
                    summary: None,
                    width: None,
                    height: None,
                },
                live: false,
            };
            sender.writer.send_message(&push, &[]).await.unwrap();
            sender
                .writer
                .send_message(
                    &Message::CatchUpPage {
                        until: 1,
                        more: false,
                        epoch: "e".to_owned(),
                    },
                    &[],
                )
                .await
                .unwrap();
            drop(sender);
            let (tx, _rx) = mpsc::channel(1);
            let (_kill_tx, kill) = watch::channel(false);
            let (_shutdown_tx, shutdown) = watch::channel(false);
            shared.shutdown = shutdown;
            let shared = Arc::new(shared);
            let session = Session {
                peer_id: "peer",
                connection_id: 1,
                platform: Platform::Windows,
                peer_max_attachment: 0,
            };
            read_loop(&shared, &session, &mut receiver.reader, &tx, kill).await;
            assert_eq!(shared.peers.get("peer").unwrap().watermark, 0);
            Ok(())
        }
    }))
    .unwrap();
    block_on(core.shutdown()).unwrap();
}

#[tokio::test]
async fn blocked_writer_stops_on_kill_and_shutdown() {
    for stop_service in [false, true] {
        let (sender, _receiver) = secure_pair().await;
        let (tx, rx) = mpsc::channel(1);
        let (kill_tx, kill) = watch::channel(false);
        let kill_tx = Arc::new(kill_tx);
        let (shutdown_tx, shutdown) = watch::channel(false);
        tx.send((Message::Ping, Arc::new(vec![0; 32 * 1024 * 1024])))
            .await
            .unwrap();
        let writer = tokio::spawn(write_loop(
            sender.writer,
            rx,
            kill_tx.clone(),
            kill,
            shutdown,
        ));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!writer.is_finished());

        if stop_service {
            shutdown_tx.send(true).unwrap();
        } else {
            kill_tx.send(true).unwrap();
        }

        tokio::time::timeout(Duration::from_secs(2), writer)
            .await
            .expect("blocked write ignored cancellation")
            .unwrap();
        assert!(*kill_tx.borrow());
        assert!(tx.is_closed());
    }
}

fn checkpoint(message: Option<Message>) -> Option<u64> {
    match message? {
        Message::CatchUpPage {
            until,
            more: false,
            epoch,
        } if epoch == "e" => Some(until),
        other => panic!("unexpected checkpoint {other:?}"),
    }
}

/// 补齐确认之前处理过的序号先记着；确认之后连续的部分随即成为检查点，有空洞时停在空洞前。
#[test]
fn live_checkpoints_follow_contiguous_sequences() {
    let mut cursor = LiveCursor::default();

    assert_eq!(checkpoint(cursor.handle(11)), None);
    assert_eq!(checkpoint(cursor.handle(9)), None);
    assert_eq!(checkpoint(cursor.confirm("e".to_owned(), 10)), Some(11));
    assert_eq!(checkpoint(cursor.handle(13)), None);
    assert_eq!(checkpoint(cursor.handle(12)), Some(13));

    cursor.broken = true;
    assert_eq!(checkpoint(cursor.handle(14)), None);
}

/// 实时推送按每台设备申报的附件上限分别跳过，不因为一台设备的上限小而影响别的设备。
#[test]
fn broadcast_skips_attachments_over_each_peers_limit() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path());
    let (small, mut small_rx) = connection(1, 10);
    let (large, mut large_rx) = connection(2, 100);
    trust(&shared, "small");
    trust(&shared, "large");
    assert!(shared.register("small", "key", small));
    assert!(shared.register("large", "key", large));

    shared.deliver(None, Some((Message::Ping, Arc::new(vec![0; 50]))));
    shared.deliver(None, Some((Message::Unpair, Arc::new(vec![0; 10]))));

    assert!(matches!(small_rx.try_recv(), Ok((Message::Unpair, _))));
    assert!(small_rx.try_recv().is_err());
    assert!(matches!(large_rx.try_recv(), Ok((Message::Ping, _))));
    assert!(matches!(large_rx.try_recv(), Ok((Message::Unpair, _))));
}

/// 远程同步只跳过局域网真会送到的设备：关了局域网文本的设备不算，图片看它的上限。
#[test]
fn remote_skip_lists_only_devices_lan_delivers_to() {
    let dir = tempfile::tempdir().unwrap();
    let shared = test_shared(dir.path());
    let (texts, _texts_rx) = connection(1, 0);
    let (mut images, _images_rx) = connection(2, 100);
    images.accepts_text = false;
    trust(&shared, "texts");
    trust(&shared, "images");
    assert!(shared.register("texts", "key", texts));
    assert!(shared.register("images", "key", images));

    assert_eq!(shared.connected_ids(true, 0), vec!["texts".to_owned()]);
    assert_eq!(shared.connected_ids(false, 50), vec!["images".to_owned()]);
}

#[tokio::test]
async fn resolves_manual_addresses() {
    assert_eq!(
        resolve_address("192.168.1.8").await,
        Some(vec!["192.168.1.8:41573".parse().unwrap()])
    );
    assert_eq!(
        resolve_address(" 192.168.1.8:5000 ").await,
        Some(vec!["192.168.1.8:5000".parse().unwrap()])
    );
    assert_eq!(resolve_address("").await, None);
}

#[test]
fn parses_ipv6_literals_with_and_without_scope() {
    assert_eq!(
        parse_literal_address("::1"),
        Some("[::1]:41573".parse().unwrap())
    );
    assert_eq!(
        parse_literal_address("[2001:db8::5]:5000"),
        Some("[2001:db8::5]:5000".parse().unwrap())
    );
    let scoped = SocketAddr::V6(SocketAddrV6::new("fe80::1".parse().unwrap(), 41573, 0, 12));
    assert_eq!(parse_literal_address("fe80::1%12"), Some(scoped));
    assert_eq!(parse_literal_address("[fe80::1%12]"), Some(scoped));
    assert_eq!(
        parse_literal_address("[fe80::1%12]:5000"),
        Some(with_port(scoped, 5000))
    );
    // scope id 要原样带回界面和 peers.json，写回去还能再解析出来。
    assert_eq!(
        with_port(scoped, 5000)
            .to_string()
            .parse::<SocketAddr>()
            .ok(),
        Some(with_port(scoped, 5000))
    );
    assert_eq!(parse_literal_address("fe80::1%no-such-interface"), None);
    assert_eq!(parse_literal_address("[fe80::1%12]x"), None);
}

#[test]
fn addresses_rank_ipv4_first_then_global_then_link_local_ipv6() {
    let mut addresses: Vec<SocketAddr> = vec![
        SocketAddr::V6(SocketAddrV6::new("fe80::9".parse().unwrap(), 41573, 0, 7)),
        "[2001:db8::7]:41573".parse().unwrap(),
        "172.30.16.1:41573".parse().unwrap(),
        "192.168.1.20:41573".parse().unwrap(),
    ];

    rank_addresses(&mut addresses, &[Ipv4Addr::new(192, 168, 1, 8)]);

    assert_eq!(addresses[0], "192.168.1.20:41573".parse().unwrap());
    assert_eq!(addresses[1], "172.30.16.1:41573".parse().unwrap());
    assert_eq!(addresses[2], "[2001:db8::7]:41573".parse().unwrap());
    assert!(addresses[3].ip().is_ipv6());
}

#[test]
fn recognizes_virtual_adapters() {
    assert!(is_virtual_adapter("vEthernet (WSL (Hyper-V firewall))"));
    assert!(is_virtual_adapter("VMware Network Adapter VMnet8"));
    assert!(!is_virtual_adapter("以太网"));
    assert!(!is_virtual_adapter("en0"));
}

/// 回环模式在 127.0.0.1 和 ::1 上用同一个随机端口监听。
#[tokio::test]
async fn loopback_listens_on_both_families_with_one_port() {
    let (listeners, port) = bind_listeners(&LanSyncNetwork::loopback()).unwrap();

    assert_ne!(port, 0);
    let addresses: Vec<SocketAddr> = listeners
        .iter()
        .map(|listener| listener.local_addr().unwrap())
        .collect();
    assert_eq!(
        addresses[0],
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)
    );
    if let Some(v6) = addresses.get(1) {
        assert_eq!(*v6, SocketAddr::new(Ipv6Addr::LOCALHOST.into(), port));
    }
}
