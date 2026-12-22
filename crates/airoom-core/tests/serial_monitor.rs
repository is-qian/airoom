#![cfg(target_os = "linux")]

use airoom_core::models::RuntimeEvent;
use airoom_core::tools::serial::SerialManager;
use std::os::unix::fs::symlink;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::broadcast;
use tokio::time::{timeout, Duration};
use tokio_serial::{SerialPort, SerialPortBuilderExt, SerialStream};

fn setup() -> (SerialManager, SerialStream, String) {
    let (events, _) = broadcast::channel(256);
    let (device, endpoint) = SerialStream::pair().unwrap();
    (SerialManager::new(events), device, endpoint.name().unwrap())
}

fn open_client(path: &str) -> SerialStream {
    tokio_serial::new(path, 115200).open_native_async().unwrap()
}

async fn exchange(sender: &mut SerialStream, receiver: &mut SerialStream, bytes: &[u8]) {
    timeout(Duration::from_secs(2), async {
        sender.write_all(bytes).await.unwrap();
        let mut actual = vec![0; bytes.len()];
        receiver.read_exact(&mut actual).await.unwrap();
        assert_eq!(actual, bytes);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn direct_logs_preserve_wire_bytes_and_text_labels() {
    let (events, mut listener) = broadcast::channel(16);
    let manager = SerialManager::new(events);
    let (mut device, endpoint) = SerialStream::pair().unwrap();
    let path = endpoint.name().unwrap();
    drop(endpoint);
    manager.open_port("a", &path, 115200, None).await.unwrap();
    timeout(Duration::from_secs(2), async {
        manager.write_serial("a", "AT", false, true).await.unwrap();
        manager
            .write_serial("a", "00 FF", true, false)
            .await
            .unwrap();
        let mut sent = [0; 6];
        device.read_exact(&mut sent).await.unwrap();
        assert_eq!(&sent, b"AT\r\n\x00\xff");
        let logs = manager.read_recent_logs("a", 2).unwrap();
        assert_eq!(logs[0].data, "AT");
        assert_eq!(logs[0].hex.as_deref(), Some("41 54 0D 0A"));
        assert_eq!(logs[1].data, "[HEX] 00 FF");

        for (bytes, expected) in [
            (&b"OK\r\n"[..], "4F 4B 0D 0A"),
            (&b"A\xffB\x00"[..], "41 FF 42 00"),
        ] {
            device.write_all(bytes).await.unwrap();
            let mut hex = String::new();
            while hex.len() < expected.len() {
                let RuntimeEvent::SerialLog { entry, .. } = listener.recv().await.unwrap() else {
                    continue;
                };
                if entry.direction != "rx" {
                    continue;
                }
                if !hex.is_empty() {
                    hex.push(' ');
                }
                hex.push_str(
                    entry
                        .hex
                        .as_deref()
                        .or_else(|| entry.data.strip_prefix("[HEX] "))
                        .unwrap(),
                );
            }
            assert_eq!(hex, expected);
        }
    })
    .await
    .unwrap();
    manager.close_port("a").await;
}

#[tokio::test]
async fn binary_and_text_reach_both_endpoints_and_logs() {
    let (manager, mut device, path) = setup();
    let status = manager.start_monitor("a", &path, 115200).await.unwrap();
    let mut client = open_client(status.virtual_port.as_ref().unwrap());
    exchange(&mut client, &mut device, &[0, 255, 13, 10, 3, 17, 19]).await;
    exchange(&mut device, &mut client, b"OK\r\n").await;
    let logs = manager.read_recent_logs("a", 10).unwrap();
    assert!(logs
        .iter()
        .any(|e| e.direction == "tx" && e.data == "[HEX] 00 FF 0D 0A 03 11 13"));
    assert!(logs.iter().any(|e| e.direction == "rx"
        && e.data == "OK\r\n"
        && e.hex.as_deref() == Some("4F 4B 0D 0A")));
    manager.stop_monitor("a", &status.session_id).await.unwrap();
    assert!(!std::path::Path::new(status.virtual_port.as_ref().unwrap()).exists());
    manager.open_port("b", &path, 115200, None).await.unwrap();
    manager.close_port("b").await;
}

#[tokio::test]
async fn simultaneous_transfers_preserve_order_and_bytes() {
    let (events, mut listener) = broadcast::channel(4096);
    let manager = SerialManager::new(events);
    let (device, endpoint) = SerialStream::pair().unwrap();
    let path = endpoint.name().unwrap();
    drop(endpoint);
    let status = manager.start_monitor("a", &path, 1_500_000).await.unwrap();
    assert_eq!(status.baud_rate, 1_500_000);
    assert_eq!(device.baud_rate().unwrap(), 1_500_000);
    let client = open_client(status.virtual_port.as_ref().unwrap());
    let (mut client_in, mut client_out) = tokio::io::split(client);
    let (mut device_in, mut device_out) = tokio::io::split(device);
    let req: Vec<u8> = (0..=255).cycle().take(512 * 1024).collect();
    let resp: Vec<u8> = req.iter().rev().copied().collect();
    let mut rx = vec![0; resp.len()];
    let mut tx = vec![0; req.len()];
    timeout(Duration::from_secs(5), async {
        tokio::try_join!(
            client_out.write_all(&req),
            device_out.write_all(&resp),
            client_in.read_exact(&mut rx),
            device_in.read_exact(&mut tx)
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert!(tx == req && rx == resp);
    manager.stop_monitor("a", &status.session_id).await.unwrap();

    // Compare event streams independently of PTY read and write boundaries.
    let (mut logged_tx, mut logged_rx) = (Vec::new(), Vec::new());
    let mut sequence = 0;
    while !listener.is_empty() {
        let event = listener.try_recv().unwrap();
        if let RuntimeEvent::SerialStatusChanged { status } = &event {
            assert!(status.disconnect_error.is_none());
        }
        let RuntimeEvent::SerialLog {
            session_id, entry, ..
        } = event
        else {
            continue;
        };
        assert_eq!(session_id, status.session_id);
        sequence += 1;
        assert_eq!(entry.sequence, sequence);
        let bytes = match entry.direction.as_str() {
            "tx" => &mut logged_tx,
            "rx" => &mut logged_rx,
            "sys" => continue,
            _ => panic!("unexpected serial direction"),
        };
        let hex = entry
            .hex
            .as_deref()
            .or_else(|| entry.data.strip_prefix("[HEX] "))
            .unwrap();
        bytes.extend(
            hex.split_whitespace()
                .map(|s| u8::from_str_radix(s, 16).unwrap()),
        );
    }
    assert!(logged_tx == req && logged_rx == resp);
}

#[tokio::test]
async fn reconnect_discards_unread_input_from_previous_client() {
    let (manager, mut device, path) = setup();
    let status = manager.start_monitor("a", &path, 115200).await.unwrap();
    let name = status.virtual_port.as_deref().unwrap();
    let mut client = open_client(name);
    for _ in 0..20 {
        device.write_all(b"OLD").await.unwrap();
        timeout(Duration::from_secs(1), async {
            while client.bytes_to_read().unwrap() < 3 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        drop(client);
        // An immediate open may race the close notification, but must never expose OLD.
        client = timeout(Duration::from_secs(1), async {
            loop {
                if let Ok(next) = tokio_serial::new(name, 115200).open_native_async() {
                    break next;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(client.bytes_to_read().unwrap(), 0);
        exchange(&mut device, &mut client, b"NEW").await;
        exchange(&mut client, &mut device, b"ping").await;
        assert_eq!(client.bytes_to_read().unwrap(), 0);
    }
    manager.stop_monitor("a", &status.session_id).await.unwrap();
}

#[tokio::test]
async fn detached_client_can_reopen_without_replaying_unsolicited_bytes() {
    let (manager, mut device, path) = setup();
    let status = manager.start_monitor("a", &path, 115200).await.unwrap();
    let name = status.virtual_port.as_ref().unwrap();
    for _ in 0..3 {
        device.write_all(b"offline").await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        let logs = manager.read_recent_logs("a", 1).unwrap();
        assert_eq!(logs[0].data, "offline");
        let mut client = open_client(name);
        exchange(&mut device, &mut client, b"live").await;
        exchange(&mut client, &mut device, b"ping").await;
    }
    manager.stop_monitor("a", &status.session_id).await.unwrap();
}

#[tokio::test]
async fn cannot_steal_inject_reset_or_stop_a_replacement_session() {
    let (manager, _device, path) = setup();
    assert!(manager.start_monitor("a", "", 115200).await.is_err());
    let mut old = String::new();
    for _ in 0..20 {
        let status = manager.start_monitor("a", &path, 115200).await.unwrap();
        assert!(manager.stop_monitor("a", &old).await.is_err());
        assert!(manager.start_monitor("b", &path, 115200).await.is_err());
        assert!(manager
            .open_port("b", status.virtual_port.as_ref().unwrap(), 115200, None)
            .await
            .is_err());
        assert!(manager
            .open_port("a", &path, 115200, Some("agent".into()))
            .await
            .is_err());
        assert!(manager.write_serial("a", "TX", false, false).await.is_err());
        assert!(manager.set_dtr_rts("a", Some(true), None).await.is_err());
        manager.close_port("a").await;
        assert_eq!(
            manager.status_for_workspace("a").unwrap().session_id,
            status.session_id
        );
        manager.stop_monitor("a", &status.session_id).await.unwrap();
        old = status.session_id;
    }
    manager.open_port("a", &path, 115200, None).await.unwrap();
    assert!(manager.start_monitor("a", &path, 115200).await.is_err());
    manager.close_port("a").await;
}

#[tokio::test]
async fn port_aliases_cannot_bypass_monitor_ownership() {
    let (manager, mut device, path) = setup();
    let status = manager.start_monitor("a", &path, 115200).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let alias = dir.path().join("port");
    let name = status.virtual_port.as_deref().unwrap();
    symlink(name, &alias).unwrap();
    assert!(manager
        .open_port("b", alias.to_str().unwrap(), 115200, Some("agent".into()))
        .await
        .is_err());
    let actual = dir.path().join("actual");
    symlink(&path, &actual).unwrap();
    assert!(manager
        .start_monitor("b", actual.to_str().unwrap(), 115200)
        .await
        .is_err());
    let mut client = open_client(name);
    exchange(&mut client, &mut device, b"still connected").await;
    manager.stop_monitor("a", &status.session_id).await.unwrap();
}

#[tokio::test]
async fn failed_start_and_stop_allow_regular_serial_io() {
    let (manager, mut device, path) = setup();
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    assert!(manager
        .start_monitor("a", missing.to_str().unwrap(), 115200)
        .await
        .is_err());
    assert!(manager.start_monitor("a", &path, 0).await.is_err());
    assert!(manager.status_for_workspace("a").is_none());
    let status = manager.start_monitor("a", &path, 115200).await.unwrap();
    manager.stop_monitor("a", &status.session_id).await.unwrap();
    let direct = manager
        .open_port("a", &path, 1_500_000, None)
        .await
        .unwrap();
    assert_eq!(direct.baud_rate, 1_500_000);
    assert_eq!(device.baud_rate().unwrap(), 1_500_000);
    assert!(direct.virtual_port.is_none());
    timeout(Duration::from_secs(2), async {
        manager.write_serial("a", "AT", false, true).await.unwrap();
        manager
            .write_serial("a", "00 ff", true, false)
            .await
            .unwrap();
        let mut bytes = [0; 6];
        device.read_exact(&mut bytes).await.unwrap();
        assert_eq!(&bytes, b"AT\r\n\x00\xff");
        device.write_all(b"OK").await.unwrap();
        loop {
            let logs = manager.read_recent_logs("a", 10).unwrap();
            let rx: String = logs
                .iter()
                .filter(|e| e.direction == "rx")
                .map(|e| e.data.as_str())
                .collect();
            if rx == "OK" {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    manager.close_port("a").await;
    assert!(manager.status_for_workspace("a").is_none());
}

#[tokio::test]
async fn disconnect_notifies_ui_and_releases_session() {
    let (events, mut rx) = broadcast::channel(16);
    let manager = SerialManager::new(events);
    let (device, endpoint) = SerialStream::pair().unwrap();
    let path = endpoint.name().unwrap();
    drop(endpoint);
    let status = manager.start_monitor("a", &path, 115200).await.unwrap();
    drop(device);
    timeout(Duration::from_secs(2), async {
        loop {
            if let RuntimeEvent::SerialStatusChanged { status: end } = rx.recv().await.unwrap() {
                if !end.connected {
                    assert_eq!(end.session_id, status.session_id);
                    let error = end.disconnect_error.unwrap();
                    assert!(!error.timed_out && !error.message.is_empty());
                    assert!(end
                        .recent_logs
                        .back()
                        .unwrap()
                        .data
                        .contains("disconnected"));
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(manager.status_for_workspace("a").is_none());
}

#[tokio::test]
async fn stalled_client_reports_write_timeout_and_releases_port() {
    let (events, mut rx) = broadcast::channel(256);
    let manager = SerialManager::new(events);
    let (mut device, endpoint) = SerialStream::pair().unwrap();
    let path = endpoint.name().unwrap();
    drop(endpoint);
    let status = manager.start_monitor("a", &path, 1_500_000).await.unwrap();
    let _client = open_client(status.virtual_port.as_deref().unwrap());
    let payload = vec![0xff; 512 * 1024];
    assert!(
        timeout(Duration::from_millis(150), device.write_all(&payload))
            .await
            .is_err()
    );
    let end = timeout(Duration::from_secs(15), async {
        loop {
            if let RuntimeEvent::SerialStatusChanged { status } = rx.recv().await.unwrap() {
                if !status.connected {
                    break status;
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(end.session_id, status.session_id);
    assert!(end.disconnect_error.unwrap().timed_out);
    let next = manager.start_monitor("a", &path, 1_500_000).await.unwrap();
    manager.stop_monitor("a", &next.session_id).await.unwrap();
}

#[tokio::test]
async fn blocked_client_does_not_block_tx_or_stop() {
    let (manager, mut device, path) = setup();
    let status = manager.start_monitor("a", &path, 115200).await.unwrap();
    let mut client = open_client(status.virtual_port.as_ref().unwrap());
    let payload = vec![0xff; 512 * 1024];
    assert!(
        timeout(Duration::from_millis(150), device.write_all(&payload))
            .await
            .is_err()
    );
    assert!(manager
        .read_recent_logs("a", 10)
        .unwrap()
        .iter()
        .any(|entry| entry.direction == "rx"));
    exchange(&mut client, &mut device, b"tx").await;
    timeout(
        Duration::from_secs(1),
        manager.stop_monitor("a", &status.session_id),
    )
    .await
    .unwrap()
    .unwrap();
    manager.open_port("b", &path, 115200, None).await.unwrap();
    manager.close_port("b").await;
}

#[tokio::test]
async fn concurrent_open_has_one_owner_and_logs_stay_bounded() {
    let (manager, mut device, path) = setup();
    let (a, b) = tokio::join!(
        manager.start_monitor("a", &path, 115200),
        manager.start_monitor("b", &path, 115200),
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let status = a.or(b).unwrap();
    let mut client = open_client(status.virtual_port.as_ref().unwrap());
    for _ in 0..310 {
        exchange(&mut device, &mut client, b"ping").await;
    }
    let state = manager.status_for_workspace(&status.workspace_id).unwrap();
    assert_eq!(state.recent_logs.len(), 300);
    assert_eq!(state.recent_logs.front().unwrap().sequence, 12);
    assert_eq!(state.recent_logs.back().unwrap().sequence, 311);
    manager
        .stop_monitor(&state.workspace_id, &state.session_id)
        .await
        .unwrap();
}
