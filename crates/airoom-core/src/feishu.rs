use crate::error::{AiRoomError, Result};
use crate::models::{
    ApprovalRequest, FeishuChatBinding, FeishuConfig, FeishuStatus, Message, RoomKind,
    RuntimeEvent, SenderKind,
};
use crate::runtime::AppRuntime;
use chrono::Utc;
use dashmap::DashMap;
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PbHeader {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PbFrame {
    pub seq_id: u64,
    pub log_id: u64,
    pub service: i32,
    pub method: i32,
    pub headers: Vec<PbHeader>,
    pub payload_encoding: Option<String>,
    pub payload_type: Option<String>,
    pub payload: Option<Vec<u8>>,
    pub log_id_new: Option<String>,
}

impl PbFrame {
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|h| h.key == key)
            .map(|h| h.value.as_str())
    }
}

fn encode_varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push(((v as u8) & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn decode_varint(buf: &[u8], pos: &mut usize) -> Result<u64> {
    let mut res = 0u64;
    let mut shift = 0u32;
    while *pos < buf.len() {
        let b = buf[*pos];
        *pos += 1;
        res |= ((b & 0x7f) as u64) << shift;
        if (b & 0x80) == 0 {
            return Ok(res);
        }
        shift += 7;
        if shift >= 64 {
            return Err(AiRoomError::Other("Protobuf varint overflow".into()));
        }
    }
    Err(AiRoomError::Other("Unexpected EOF decoding varint".into()))
}

fn decode_len_delimited<'a>(buf: &'a [u8], pos: &mut usize) -> Result<&'a [u8]> {
    let len = decode_varint(buf, pos)? as usize;
    if *pos + len > buf.len() {
        return Err(AiRoomError::Other("Protobuf length out of bounds".into()));
    }
    let slice = &buf[*pos..*pos + len];
    *pos += len;
    Ok(slice)
}

fn skip_wire_field(wire_type: u8, buf: &[u8], pos: &mut usize) -> Result<()> {
    match wire_type {
        0 => {
            let _ = decode_varint(buf, pos)?;
            Ok(())
        }
        1 => {
            if *pos + 8 > buf.len() {
                return Err(AiRoomError::Other("Unexpected EOF skipping 64-bit".into()));
            }
            *pos += 8;
            Ok(())
        }
        2 => {
            let _ = decode_len_delimited(buf, pos)?;
            Ok(())
        }
        5 => {
            if *pos + 4 > buf.len() {
                return Err(AiRoomError::Other("Unexpected EOF skipping 32-bit".into()));
            }
            *pos += 4;
            Ok(())
        }
        _ => Err(AiRoomError::Other(format!(
            "Unsupported protobuf wire type: {wire_type}"
        ))),
    }
}

fn encode_len_field(field_num: u64, bytes: &[u8], out: &mut Vec<u8>) {
    encode_varint((field_num << 3) | 2, out);
    encode_varint(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

fn encode_header(h: &PbHeader) -> Vec<u8> {
    let mut buf = Vec::new();
    if !h.key.is_empty() {
        encode_len_field(1, h.key.as_bytes(), &mut buf);
    }
    if !h.value.is_empty() {
        encode_len_field(2, h.value.as_bytes(), &mut buf);
    }
    buf
}

fn decode_header(buf: &[u8]) -> Result<PbHeader> {
    let mut h = PbHeader::default();
    let mut pos = 0usize;
    while pos < buf.len() {
        let tag = decode_varint(buf, &mut pos)?;
        let field_num = tag >> 3;
        let wire_type = (tag & 0x07) as u8;
        match (field_num, wire_type) {
            (1, 2) => h.key = String::from_utf8_lossy(decode_len_delimited(buf, &mut pos)?).into_owned(),
            (2, 2) => h.value = String::from_utf8_lossy(decode_len_delimited(buf, &mut pos)?).into_owned(),
            _ => skip_wire_field(wire_type, buf, &mut pos)?,
        }
    }
    Ok(h)
}

pub fn encode_frame(frame: &PbFrame) -> Vec<u8> {
    let mut out = Vec::new();
    if frame.seq_id != 0 {
        encode_varint(1 << 3, &mut out);
        encode_varint(frame.seq_id, &mut out);
    }
    if frame.log_id != 0 {
        encode_varint(2 << 3, &mut out);
        encode_varint(frame.log_id, &mut out);
    }
    if frame.service != 0 {
        encode_varint(3 << 3, &mut out);
        encode_varint(frame.service as i64 as u64, &mut out);
    }
    if frame.method != 0 {
        encode_varint(4 << 3, &mut out);
        encode_varint(frame.method as i64 as u64, &mut out);
    }
    for h in &frame.headers {
        let encoded = encode_header(h);
        encode_len_field(5, &encoded, &mut out);
    }
    if let Some(ref enc) = frame.payload_encoding {
        encode_len_field(6, enc.as_bytes(), &mut out);
    }
    if let Some(ref pt) = frame.payload_type {
        encode_len_field(7, pt.as_bytes(), &mut out);
    }
    if let Some(ref payload) = frame.payload {
        encode_len_field(8, payload, &mut out);
    }
    if let Some(ref log_new) = frame.log_id_new {
        encode_len_field(9, log_new.as_bytes(), &mut out);
    }
    out
}

pub fn decode_frame(buf: &[u8]) -> Result<PbFrame> {
    let mut frame = PbFrame::default();
    let mut pos = 0usize;
    while pos < buf.len() {
        let tag = decode_varint(buf, &mut pos)?;
        let field_num = tag >> 3;
        let wire_type = (tag & 0x07) as u8;
        match (field_num, wire_type) {
            (1, 0) => frame.seq_id = decode_varint(buf, &mut pos)?,
            (2, 0) => frame.log_id = decode_varint(buf, &mut pos)?,
            (3, 0) => frame.service = decode_varint(buf, &mut pos)? as i32,
            (4, 0) => frame.method = decode_varint(buf, &mut pos)? as i32,
            (5, 2) => {
                let slice = decode_len_delimited(buf, &mut pos)?;
                frame.headers.push(decode_header(slice)?);
            }
            (6, 2) => {
                frame.payload_encoding = Some(
                    String::from_utf8_lossy(decode_len_delimited(buf, &mut pos)?).into_owned(),
                );
            }
            (7, 2) => {
                frame.payload_type = Some(
                    String::from_utf8_lossy(decode_len_delimited(buf, &mut pos)?).into_owned(),
                );
            }
            (8, 2) => {
                frame.payload = Some(decode_len_delimited(buf, &mut pos)?.to_vec());
            }
            (9, 2) => {
                frame.log_id_new = Some(
                    String::from_utf8_lossy(decode_len_delimited(buf, &mut pos)?).into_owned(),
                );
            }
            _ => skip_wire_field(wire_type, buf, &mut pos)?,
        }
    }
    Ok(frame)
}

#[derive(Debug, Clone)]
struct TokenCacheEntry {
    app_id: String,
    domain: String,
    token: String,
    expires_at: Instant,
}

struct FragmentBuffer {
    parts: Vec<Option<Vec<u8>>>,
    created_at: Instant,
}

pub struct FeishuManager {
    http: reqwest::Client,
    runtime: RwLock<Weak<AppRuntime>>,
    reactor: RwLock<Option<tokio::runtime::Handle>>,
    config: RwLock<FeishuConfig>,
    status: RwLock<FeishuStatus>,
    worker_cancel: Mutex<Option<CancellationToken>>,
    token_cache: tokio::sync::Mutex<Option<TokenCacheEntry>>,
    seen_events: Mutex<(HashSet<String>, VecDeque<String>)>,
    dynamic_bindings: DashMap<String, (String, String)>, // chat_id -> (workspace_id, room_id)
}

impl FeishuManager {
    pub fn new(initial: FeishuConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let status = FeishuStatus {
            enabled: initial.enabled,
            mode: initial.mode.clone(),
            connected: false,
            domain: normalize_domain(&initial.domain),
            bot_name: None,
            bot_open_id: None,
            last_error: None,
            last_event_at: None,
            active_bindings: initial.bindings.len(),
        };
        Self {
            http,
            runtime: RwLock::new(Weak::new()),
            reactor: RwLock::new(tokio::runtime::Handle::try_current().ok()),
            config: RwLock::new(initial),
            status: RwLock::new(status),
            worker_cancel: Mutex::new(None),
            token_cache: tokio::sync::Mutex::new(None),
            seen_events: Mutex::new((HashSet::new(), VecDeque::new())),
            dynamic_bindings: DashMap::new(),
        }
    }

    pub fn bind_runtime(&self, rt: &Arc<AppRuntime>) {
        if let Ok(mut guard) = self.runtime.write() {
            *guard = Arc::downgrade(rt);
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            if let Ok(mut r_guard) = self.reactor.write() {
                *r_guard = Some(handle);
            }
        }
    }

    pub fn get_status(&self) -> FeishuStatus {
        self.status.read().unwrap().clone()
    }

    pub fn reconcile_with_config(self: &Arc<Self>, cfg: FeishuConfig) {
        let domain = normalize_domain(&cfg.domain);
        let binding_count = cfg.bindings.len() + self.dynamic_bindings.len();
        let needs_restart = {
            let prev = self.config.read().unwrap();
            let has_worker = self
                .worker_cancel
                .lock()
                .map(|g| g.is_some())
                .unwrap_or(false);
            prev.enabled != cfg.enabled
                || prev.mode != cfg.mode
                || normalize_domain(&prev.domain) != domain
                || prev.app_id != cfg.app_id
                || prev.app_secret != cfg.app_secret
                || (cfg.enabled && !has_worker)
        };
        {
            let mut w = self.config.write().unwrap();
            *w = cfg.clone();
        }
        {
            let mut st = self.status.write().unwrap();
            st.enabled = cfg.enabled;
            st.mode = cfg.mode.clone();
            st.domain = domain;
            st.active_bindings = binding_count;
            if needs_restart {
                st.connected = false;
                st.last_error = None;
            }
        }

        if !needs_restart {
            return;
        }

        if let Ok(mut guard) = self.worker_cancel.lock() {
            if let Some(prev) = guard.take() {
                prev.cancel();
            }
            if !cfg.enabled {
                return;
            }
            let rt_opt = self.runtime.read().ok().and_then(|w| w.upgrade());
            let Some(rt) = rt_opt else {
                return;
            };
            let cancel = CancellationToken::new();
            *guard = Some(cancel.clone());
            let mgr = Arc::clone(self);
            let handle_opt = tokio::runtime::Handle::try_current()
                .ok()
                .or_else(|| self.reactor.read().ok().and_then(|g| g.clone()));
            if let Some(handle) = handle_opt {
                handle.spawn(async move {
                    mgr.run_loops(rt, cfg, cancel).await;
                });
            } else {
                std::thread::spawn(move || {
                    if let Ok(rt_tokio) = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        rt_tokio.block_on(mgr.run_loops(rt, cfg, cancel));
                    }
                });
            }
        }
    }

    pub async fn test_connection(&self, cfg: &FeishuConfig) -> Result<FeishuStatus> {
        let domain = normalize_domain(&cfg.domain);
        let token = self
            .fetch_tenant_token_uncached(&domain, &cfg.app_id, &cfg.app_secret)
            .await?;
        let (bot_name, bot_open_id) = self.fetch_bot_info(&domain, &token).await?;
        let mut st = self.get_status();
        st.domain = domain;
        st.bot_name = bot_name;
        st.bot_open_id = bot_open_id;
        st.last_error = None;
        Ok(st)
    }

    async fn run_loops(self: Arc<Self>, rt: Arc<AppRuntime>, cfg: FeishuConfig, cancel: CancellationToken) {
        let domain = normalize_domain(&cfg.domain);
        if !cfg.app_id.trim().is_empty() && !cfg.app_secret.trim().is_empty() {
            if let Ok(tok) = self.get_tenant_token().await {
                if let Ok((name, open_id)) = self.fetch_bot_info(&domain, &tok).await {
                    let mut st = self.status.write().unwrap();
                    st.bot_name = name;
                    st.bot_open_id = open_id;
                }
            }
        }

        let outbound_mgr = Arc::clone(&self);
        let outbound_rt = Arc::clone(&rt);
        let outbound_cancel = cancel.clone();
        let outbound_task = tokio::spawn(async move {
            outbound_mgr.run_outbound_event_loop(outbound_rt, outbound_cancel).await;
        });

        if cfg.mode == "websocket" {
            self.run_websocket_loop(rt, cfg, cancel.clone()).await;
        } else {
            // Webhook mode: mark ready when credentials are present and wait for cancellation.
            {
                let mut st = self.status.write().unwrap();
                st.connected = !cfg.app_id.trim().is_empty() && !cfg.app_secret.trim().is_empty();
            }
            cancel.cancelled().await;
        }

        outbound_task.abort();
        if let Ok(mut st) = self.status.write() {
            st.connected = false;
        }
    }

    async fn run_websocket_loop(
        &self,
        rt: Arc<AppRuntime>,
        cfg: FeishuConfig,
        cancel: CancellationToken,
    ) {
        if cfg.app_id.trim().is_empty() || cfg.app_secret.trim().is_empty() {
            if let Ok(mut st) = self.status.write() {
                st.last_error = Some("Feishu App ID and App Secret are required".into());
                st.connected = false;
            }
            cancel.cancelled().await;
            return;
        }

        let domain = normalize_domain(&cfg.domain);
        let mut backoff_secs = 3u64;

        loop {
            if cancel.is_cancelled() {
                break;
            }
            match self.connect_and_serve_ws(&rt, &domain, &cfg, &cancel).await {
                Ok(()) => {
                    backoff_secs = 3;
                }
                Err(err) => {
                    if let Ok(mut st) = self.status.write() {
                        st.connected = false;
                        st.last_error = Some(err.to_string());
                    }
                    backoff_secs = (backoff_secs * 2).min(60);
                }
            }

            if cancel.is_cancelled() {
                break;
            }
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
            }
        }
    }

    async fn connect_and_serve_ws(
        &self,
        rt: &Arc<AppRuntime>,
        domain: &str,
        cfg: &FeishuConfig,
        cancel: &CancellationToken,
    ) -> Result<()> {
        #[derive(Deserialize)]
        struct WsEndpointResp {
            code: i64,
            #[serde(default)]
            msg: String,
            data: Option<WsEndpointData>,
        }
        #[derive(Deserialize)]
        struct WsEndpointData {
            #[serde(rename = "URL")]
            url: String,
            #[serde(rename = "ClientConfig")]
            client_config: Option<WsClientConfig>,
        }
        #[derive(Deserialize)]
        struct WsClientConfig {
            #[serde(rename = "PingInterval")]
            ping_interval: Option<u64>,
        }

        let endpoint_url = format!("{domain}/callback/ws/endpoint");
        let resp = self
            .http
            .post(&endpoint_url)
            .header("locale", "zh")
            .json(&json!({
                "AppID": cfg.app_id.trim(),
                "AppSecret": cfg.app_secret.trim(),
            }))
            .send()
            .await?;
        let status_code = resp.status();
        let parsed: WsEndpointResp = resp.json().await.map_err(|e| {
            AiRoomError::Other(format!(
                "Feishu ws endpoint invalid response ({status_code}): {e}"
            ))
        })?;
        if parsed.code != 0 {
            return Err(AiRoomError::Other(format!(
                "Feishu ws endpoint error {}: {}",
                parsed.code, parsed.msg
            )));
        }
        let data = parsed
            .data
            .ok_or_else(|| AiRoomError::Other("Feishu ws endpoint returned empty data".into()))?;
        let ws_url = data.url;
        let service_id = parse_query_i32(&ws_url, "service_id").unwrap_or(0);
        let mut ping_secs = data
            .client_config
            .and_then(|c| c.ping_interval)
            .unwrap_or(120)
            .clamp(15, 120);

        let (ws_stream, _) = tokio_tungstenite::connect_async(&ws_url)
            .await
            .map_err(|e| AiRoomError::Other(format!("Feishu WebSocket connect failed: {e}")))?;

        {
            let mut st = self.status.write().unwrap();
            st.connected = true;
            st.last_error = None;
        }

        let (mut write, mut read) = ws_stream.split();
        let mut ping_interval = tokio::time::interval(Duration::from_secs(ping_secs));
        let mut seq_counter = 1u64;
        let mut fragments: std::collections::HashMap<String, FragmentBuffer> =
            std::collections::HashMap::new();

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = write.send(WsMessage::Close(None)).await;
                    break;
                }
                _ = ping_interval.tick() => {
                    seq_counter += 1;
                    let ping_frame = PbFrame {
                        seq_id: seq_counter,
                        log_id: 0,
                        service: service_id,
                        method: 0,
                        headers: vec![PbHeader {
                            key: "type".into(),
                            value: "ping".into(),
                        }],
                        ..Default::default()
                    };
                    if let Err(e) = write.send(WsMessage::Binary(encode_frame(&ping_frame).into())).await {
                        return Err(AiRoomError::Other(format!("Feishu WS ping failed: {e}")));
                    }
                }
                msg_opt = read.next() => {
                    let Some(msg_res) = msg_opt else {
                        return Err(AiRoomError::Other("Feishu WebSocket closed by server".into()));
                    };
                    let msg = msg_res.map_err(|e| AiRoomError::Other(format!("Feishu WS read error: {e}")))?;
                    match msg {
                        WsMessage::Binary(bytes) => {
                            let frame = decode_frame(&bytes)?;
                            if frame.method == 0 {
                                let typ = frame.header("type").unwrap_or("");
                                if typ == "pong" {
                                    if let Some(ref payload) = frame.payload {
                                        if let Ok(cfg_json) = serde_json::from_slice::<Value>(payload) {
                                            if let Some(new_ping) = cfg_json.get("PingInterval").and_then(|v| v.as_u64()) {
                                                let clamped = new_ping.clamp(15, 120);
                                                if clamped != ping_secs {
                                                    ping_secs = clamped;
                                                    ping_interval = tokio::time::interval(Duration::from_secs(ping_secs));
                                                }
                                            }
                                        }
                                    }
                                } else if typ == "ping" {
                                    let pong = PbFrame {
                                        seq_id: frame.seq_id,
                                        log_id: frame.log_id,
                                        service: frame.service,
                                        method: 0,
                                        headers: vec![PbHeader { key: "type".into(), value: "pong".into() }],
                                        ..Default::default()
                                    };
                                    let _ = write.send(WsMessage::Binary(encode_frame(&pong).into())).await;
                                }
                                continue;
                            }

                            if frame.method == 1 {
                                let started = Instant::now();
                                let sum = frame.header("sum").and_then(|s| s.parse::<usize>().ok()).unwrap_or(1);
                                let seq = frame.header("seq").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
                                let msg_id = frame.header("message_id").unwrap_or("").to_string();

                                // Evict stale incomplete fragments
                                fragments.retain(|_, v| v.created_at.elapsed() < Duration::from_secs(30));

                                let full_payload: Option<Vec<u8>> = if sum <= 1 || msg_id.is_empty() {
                                    frame.payload.clone()
                                } else {
                                    let entry = fragments.entry(msg_id.clone()).or_insert_with(|| FragmentBuffer {
                                        parts: vec![None; sum],
                                        created_at: Instant::now(),
                                    });
                                    if seq < entry.parts.len() {
                                        entry.parts[seq] = frame.payload.clone();
                                    }
                                    if entry.parts.iter().all(|p| p.is_some()) {
                                        let assembled = fragments.remove(&msg_id).unwrap();
                                        let mut buf = Vec::new();
                                        for part in assembled.parts.into_iter().flatten() {
                                            buf.extend_from_slice(&part);
                                        }
                                        Some(buf)
                                    } else {
                                        None
                                    }
                                };

                                // Dispatch async without blocking WS ACK (< 3s requirement)
                                if let Some(payload_bytes) = full_payload {
                                    if let Ok(json_val) = serde_json::from_slice::<Value>(&payload_bytes) {
                                        let event_type = frame.header("type").unwrap_or("event").to_string();
                                        let rt_clone = Arc::clone(rt);
                                        let self_ref = self.clone_handle();
                                        tokio::spawn(async move {
                                            let _ = self_ref.process_event_json(&rt_clone, &event_type, json_val).await;
                                        });
                                    }
                                }

                                let elapsed_ms = started.elapsed().as_millis();
                                let mut ack_headers = frame.headers.clone();
                                ack_headers.push(PbHeader {
                                    key: "biz_rt".into(),
                                    value: elapsed_ms.to_string(),
                                });
                                let ack = PbFrame {
                                    seq_id: frame.seq_id,
                                    log_id: frame.log_id,
                                    service: frame.service,
                                    method: 1,
                                    headers: ack_headers,
                                    payload: Some(br#"{"code":200}"#.to_vec()),
                                    ..Default::default()
                                };
                                if let Err(e) = write.send(WsMessage::Binary(encode_frame(&ack).into())).await {
                                    return Err(AiRoomError::Other(format!("Feishu WS ack failed: {e}")));
                                }
                            }
                        }
                        WsMessage::Ping(p) => {
                            let _ = write.send(WsMessage::Pong(p)).await;
                        }
                        WsMessage::Close(_) => {
                            return Err(AiRoomError::Other("Feishu WebSocket received Close frame".into()));
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    fn clone_handle(&self) -> FeishuOutboundClient {
        FeishuOutboundClient {
            http: self.http.clone(),
            runtime: self.runtime.read().unwrap().clone(),
            config: self.config.read().unwrap().clone(),
            status_bot_open_id: self.status.read().unwrap().bot_open_id.clone(),
        }
    }

    async fn run_outbound_event_loop(&self, rt: Arc<AppRuntime>, cancel: CancellationToken) {
        let mut rx = rt.subscribe();
        loop {
            let ev = tokio::select! {
                _ = cancel.cancelled() => break,
                res = rx.recv() => match res {
                    Ok(ev) => ev,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            };

            match ev {
                RuntimeEvent::MessageCompleted { workspace_id, message } => {
                    if message.sender_kind != SenderKind::Agent {
                        continue;
                    }
                    let trimmed = message.content.trim();
                    if trimmed.is_empty() || trimmed == "[PASS]" {
                        continue;
                    }
                    let chat_ids = self.chat_ids_for_room(&workspace_id, &message.room_id);
                    if chat_ids.is_empty() {
                        continue;
                    }
                    let room_label = rt
                        .get_workspace_snapshot(&workspace_id)
                        .ok()
                        .and_then(|snap| {
                            snap.rooms
                                .into_iter()
                                .find(|r| r.id == message.room_id)
                                .map(|r| (r.name, r.worktree_branch))
                        });
                    for chat_id in chat_ids {
                        if let Err(err) = self
                            .send_agent_message_card(&chat_id, &message, room_label.as_ref())
                            .await
                        {
                            if let Ok(mut st) = self.status.write() {
                                st.last_error = Some(err.to_string());
                            }
                        }
                    }
                }
                RuntimeEvent::ApprovalRequested { approval } => {
                    let forward = self.config.read().unwrap().forward_approvals;
                    if !forward {
                        continue;
                    }
                    let chat_ids = self.chat_ids_for_room(&approval.workspace_id, &approval.room_id);
                    if chat_ids.is_empty() {
                        continue;
                    }
                    for chat_id in chat_ids {
                        if let Err(err) = self.send_approval_card(&chat_id, &approval).await {
                            if let Ok(mut st) = self.status.write() {
                                st.last_error = Some(err.to_string());
                            }
                        }
                    }
                }
                RuntimeEvent::Error {
                    workspace_id: Some(ws_id),
                    room_id: Some(rm_id),
                    message,
                } => {
                    let chat_ids = self.chat_ids_for_room(&ws_id, &rm_id);
                    for chat_id in chat_ids {
                        let txt = format!("⚠️ 执行出错：{message}");
                        if let Err(err) = self.send_im_message(&chat_id, "text", json!({ "text": txt })).await {
                            if let Ok(mut st) = self.status.write() {
                                st.last_error = Some(err.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub async fn handle_webhook_payload(&self, rt: &Arc<AppRuntime>, payload: Value) -> Result<Value> {
        if let Some(encrypt) = payload.get("encrypt").and_then(|v| v.as_str()) {
            if !encrypt.is_empty() {
                return Err(AiRoomError::InvalidInput(
                    "Feishu encrypted webhook payloads are not enabled; clear Encrypt Key in Feishu console or use WebSocket long-connection mode".into(),
                ));
            }
        }

        let cfg = self.config.read().unwrap().clone();
        if payload.get("type").and_then(|v| v.as_str()) == Some("url_verification") {
            let token = payload.get("token").and_then(|v| v.as_str()).unwrap_or("");
            if !cfg.verification_token.trim().is_empty() && token != cfg.verification_token.trim() {
                return Err(AiRoomError::Permission("Invalid Feishu verification token".into()));
            }
            let challenge = payload
                .get("challenge")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            return Ok(json!({ "challenge": challenge }));
        }

        if !cfg.verification_token.trim().is_empty() {
            let hdr_tok = payload
                .pointer("/header/token")
                .and_then(|v| v.as_str())
                .or_else(|| payload.get("token").and_then(|v| v.as_str()))
                .unwrap_or("");
            if hdr_tok != cfg.verification_token.trim() {
                return Err(AiRoomError::Permission("Invalid Feishu verification token".into()));
            }
        }

        self.process_inbound_payload(rt, payload).await
    }

    async fn process_inbound_payload(&self, rt: &Arc<AppRuntime>, payload: Value) -> Result<Value> {
        if let Some(event_id) = payload.pointer("/header/event_id").and_then(|v| v.as_str()) {
            if !self.mark_event_seen(event_id) {
                return Ok(json!({ "ok": true, "dedup": true }));
            }
        }
        if let Ok(mut st) = self.status.write() {
            st.last_event_at = Some(Utc::now().to_rfc3339());
        }

        let event_type = payload
            .pointer("/header/event_type")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if event_type == "card.action.trigger" {
            return self.handle_card_action(rt, &payload).await;
        }

        if event_type == "im.message.receive_v1" {
            return self.handle_im_message_receive(rt, &payload).await;
        }

        Ok(json!({ "ok": true }))
    }

    fn mark_event_seen(&self, event_id: &str) -> bool {
        let mut guard = self.seen_events.lock().unwrap();
        if guard.0.contains(event_id) {
            return false;
        }
        guard.0.insert(event_id.to_string());
        guard.1.push_back(event_id.to_string());
        if guard.1.len() > 2048 {
            if let Some(old) = guard.1.pop_front() {
                guard.0.remove(&old);
            }
        }
        true
    }

    async fn handle_card_action(&self, rt: &Arc<AppRuntime>, payload: &Value) -> Result<Value> {
        let action_val = payload.pointer("/event/action/value");
        let Some(val) = action_val else {
            return Ok(json!({ "ok": true }));
        };
        let ws_id = val.get("workspace_id").and_then(|v| v.as_str()).unwrap_or("");
        let approval_id = val.get("approval_id").and_then(|v| v.as_str()).unwrap_or("");
        let approved = val.get("approved").and_then(|v| v.as_bool()).unwrap_or(false);
        let selected_option = val
            .get("selected_option")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        if !ws_id.is_empty() && !approval_id.is_empty() {
            rt.resolve_interaction(ws_id, approval_id, approved, selected_option.clone())?;
            let status_text = if let Some(opt) = selected_option {
                format!("已选择：{opt}")
            } else if approved {
                "已批准执行".to_string()
            } else {
                "已拒绝操作".to_string()
            };
            return Ok(json!({
                "toast": {
                    "type": if approved { "success" } else { "info" },
                    "content": status_text
                }
            }));
        }
        Ok(json!({ "ok": true }))
    }

    async fn handle_im_message_receive(&self, rt: &Arc<AppRuntime>, payload: &Value) -> Result<Value> {
        let sender_type = payload
            .pointer("/event/sender/sender_type")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if sender_type == "app" {
            return Ok(json!({ "ok": true }));
        }

        let Some(msg_obj) = payload.pointer("/event/message") else {
            return Ok(json!({ "ok": true }));
        };
        let chat_id = msg_obj
            .get("chat_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let message_id = msg_obj
            .get("message_id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let chat_type = msg_obj
            .get("chat_type")
            .and_then(|v| v.as_str())
            .unwrap_or("p2p");
        let msg_type = msg_obj
            .get("message_type")
            .and_then(|v| v.as_str())
            .unwrap_or("text");
        let raw_content = msg_obj
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        if chat_id.is_empty() {
            return Ok(json!({ "ok": true }));
        }

        let cfg = self.config.read().unwrap().clone();
        let mentions = msg_obj
            .get("mentions")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        if chat_type == "group" && cfg.auto_reply_group_mentions_only && mentions.is_empty() {
            return Ok(json!({ "ok": true }));
        }

        let extracted = extract_feishu_message_text(msg_type, raw_content);
        let bot_open_id = self.status.read().unwrap().bot_open_id.clone();
        let clean_text = strip_feishu_mentions(&extracted, &mentions, bot_open_id.as_deref());
        let trimmed = clean_text.trim();
        if trimmed.is_empty() {
            return Ok(json!({ "ok": true }));
        }

        // Built-in Feishu bot commands
        if trimmed == "/help" {
            let help = self.format_help_text(rt, &chat_id);
            let _ = self.reply_text(&chat_id, &message_id, &help).await;
            return Ok(json!({ "ok": true }));
        }
        if trimmed == "/status" {
            let status_txt = self.format_chat_status_text(rt, &chat_id);
            let _ = self.reply_text(&chat_id, &message_id, &status_txt).await;
            return Ok(json!({ "ok": true }));
        }
        if trimmed == "/rooms" {
            let list_txt = self.format_rooms_list_text(rt);
            let _ = self.reply_text(&chat_id, &message_id, &list_txt).await;
            return Ok(json!({ "ok": true }));
        }
        if let Some(target) = trimmed.strip_prefix("/bind").map(str::trim) {
            let reply = self.handle_bind_command(rt, &chat_id, target);
            let _ = self.reply_text(&chat_id, &message_id, &reply).await;
            return Ok(json!({ "ok": true }));
        }

        let Some((ws_id, room_id)) = self.resolve_target_room(rt, &chat_id) else {
            let _ = self
                .reply_text(
                    &chat_id,
                    &message_id,
                    "当前尚未绑定任何 airoom 房间，请先在 airoom 设置中打开项目，或发送 /rooms 查看并 /bind 绑定目标房间。",
                )
                .await;
            return Ok(json!({ "ok": true }));
        };

        if trimmed == "/stop" {
            let canceled = rt.cancel_room(&ws_id, &room_id).unwrap_or(false);
            let msg = if canceled {
                "已中断当前房间正在执行的 AI 回复。"
            } else {
                "当前房间没有正在执行的 AI 任务。"
            };
            let _ = self.reply_text(&chat_id, &message_id, msg).await;
            return Ok(json!({ "ok": true }));
        }

        if trimmed == "/resume" || trimmed == "/pause" {
            let paused = trimmed == "/pause";
            let room = rt.set_room_paused(&ws_id, &room_id, paused)?;
            let msg = if paused {
                format!("已暂停房间「{}」。", room.name)
            } else {
                format!("已恢复房间「{}」的 AI 执行。", room.name)
            };
            let _ = self.reply_text(&chat_id, &message_id, &msg).await;
            return Ok(json!({ "ok": true }));
        }

        if trimmed == "/approve" || trimmed == "/reject" || trimmed.starts_with("/choose") {
            let snap = rt.get_workspace_snapshot(&ws_id)?;
            let pending = snap
                .pending_approvals
                .into_iter()
                .filter(|a| a.room_id == room_id && a.status == crate::models::ApprovalStatus::Pending)
                .last();
            let Some(app) = pending else {
                let _ = self
                    .reply_text(&chat_id, &message_id, "当前房间没有待处理的审批请求。")
                    .await;
                return Ok(json!({ "ok": true }));
            };

            let reply = if trimmed == "/reject" {
                rt.resolve_interaction(&ws_id, &app.id, false, None)?;
                format!("已拒绝 {} 的操作：{}", app.agent_name, app.tool_name)
            } else if let Some(choice_arg) = trimmed.strip_prefix("/choose").map(str::trim) {
                let chosen = choice_arg
                    .parse::<usize>()
                    .ok()
                    .and_then(|idx| idx.checked_sub(1).and_then(|i| app.options.get(i)))
                    .map(|o| o.id.clone())
                    .unwrap_or_else(|| choice_arg.to_string());
                rt.resolve_interaction(&ws_id, &app.id, true, Some(chosen.clone()))?;
                format!("已为 {} 选择：{}", app.agent_name, chosen)
            } else {
                rt.resolve_interaction(&ws_id, &app.id, true, None)?;
                format!("已批准 {} 执行：{}", app.agent_name, app.tool_name)
            };
            let _ = self.reply_text(&chat_id, &message_id, &reply).await;
            return Ok(json!({ "ok": true }));
        }

        // Remember dynamic route so outbound replies return to this Feishu chat
        self.dynamic_bindings
            .insert(chat_id.clone(), (ws_id.clone(), room_id.clone()));

        let forwarded = format!("[飞书] {trimmed}");
        rt.send_message(&ws_id, &room_id, &forwarded, None).await?;

        if let Ok(snap) = rt.get_workspace_snapshot(&ws_id) {
            if let Some(rm) = snap.rooms.into_iter().find(|r| r.id == room_id) {
                if rm.is_paused {
                    let hint = format!(
                        "提示：房间「{}」当前处于暂停状态，AI 暂未回复。可发送 /resume 恢复执行，或在 airoom 中点击「恢复 AI」。",
                        rm.name
                    );
                    let _ = self.reply_text(&chat_id, &message_id, &hint).await;
                }
            }
        }
        Ok(json!({ "ok": true }))
    }

    fn resolve_target_room(&self, rt: &AppRuntime, chat_id: &str) -> Option<(String, String)> {
        let cfg = self.config.read().unwrap().clone();
        if let Some(b) = cfg.bindings.iter().find(|b| b.chat_id == chat_id) {
            return Some((b.workspace_id.clone(), b.room_id.clone()));
        }
        if let Some(dyn_b) = self.dynamic_bindings.get(chat_id) {
            return Some(dyn_b.value().clone());
        }
        if let (Some(ws_id), Some(room_id)) = (cfg.default_workspace_id, cfg.default_room_id) {
            if !ws_id.trim().is_empty() && !room_id.trim().is_empty() {
                return Some((ws_id, room_id));
            }
        }
        let workspaces = rt.list_workspaces().ok()?;
        let first_ws = workspaces.first()?;
        let snap = rt.get_workspace_snapshot(&first_ws.id).ok()?;
        let first_room = snap
            .rooms
            .iter()
            .find(|r| r.kind == RoomKind::Group)
            .or_else(|| snap.rooms.first())?;
        Some((first_ws.id.clone(), first_room.id.clone()))
    }

    fn chat_ids_for_room(&self, workspace_id: &str, room_id: &str) -> Vec<String> {
        let mut out = Vec::new();
        let cfg = self.config.read().unwrap();
        for b in &cfg.bindings {
            if b.workspace_id == workspace_id && b.room_id == room_id && !out.contains(&b.chat_id) {
                out.push(b.chat_id.clone());
            }
        }
        for entry in self.dynamic_bindings.iter() {
            let (ws, rm) = entry.value();
            if ws == workspace_id && rm == room_id && !out.contains(entry.key()) {
                out.push(entry.key().clone());
            }
        }
        out
    }

    fn format_help_text(&self, rt: &AppRuntime, chat_id: &str) -> String {
        let cur = match self.resolve_target_room(rt, chat_id) {
            Some((ws, rm)) => format!("{ws} / {rm}"),
            None => "未绑定".into(),
        };
        format!(
            "airoom 飞书机器人指令说明：\n\
             - 直接发送消息（群聊中 @机器人）：路由到当前绑定的 airoom 房间执行\n\
             - 可用 @AI员工名 点名协作（如 @Alice 请分析这段代码）\n\
             - /status：查看当前绑定的工作区、房间、分支与成员状态\n\
             - /rooms：列出所有项目与房间编号\n\
             - /bind <编号或名称>：切换当前飞书会话绑定的 airoom 房间\n\
             - /approve / /reject / /choose <序号>：审批 AI 请求\n\
             - /stop：中断当前房间执行\n\n\
             当前路由：{cur}"
        )
    }

    fn format_chat_status_text(&self, rt: &AppRuntime, chat_id: &str) -> String {
        let Some((ws_id, room_id)) = self.resolve_target_room(rt, chat_id) else {
            return "尚未绑定任何 airoom 房间，请发送 /rooms 查看可用房间。".into();
        };
        let Ok(snap) = rt.get_workspace_snapshot(&ws_id) else {
            return format!("绑定的工作区 {ws_id} 当前不可用。");
        };
        let room = snap.rooms.iter().find(|r| r.id == room_id);
        let Some(room) = room else {
            return format!("绑定的房间 {room_id} 不存在。");
        };
        let branch = room
            .worktree_branch
            .as_deref()
            .unwrap_or("主工作区");
        let members: Vec<String> = snap
            .agents
            .iter()
            .filter(|a| room.member_ids.contains(&a.id))
            .map(|a| format!("@{}({})", a.name, a.role))
            .collect();
        let pending = snap
            .pending_approvals
            .iter()
            .filter(|a| a.room_id == room.id && a.status == crate::models::ApprovalStatus::Pending)
            .count();
        format!(
            "项目：{}\n房间：{}\n工作目录分支：{}\n成员：{}\n待处理审批：{}",
            snap.workspace.name,
            room.name,
            branch,
            members.join("、"),
            pending
        )
    }

    fn collect_all_rooms(rt: &AppRuntime) -> Vec<(String, String, String, String, Option<String>)> {
        let mut list = Vec::new();
        if let Ok(workspaces) = rt.list_workspaces() {
            for ws in workspaces {
                if let Ok(snap) = rt.get_workspace_snapshot(&ws.id) {
                    for rm in snap.rooms {
                        list.push((
                            ws.id.clone(),
                            ws.name.clone(),
                            rm.id,
                            rm.name,
                            rm.worktree_branch,
                        ));
                    }
                }
            }
        }
        list
    }

    fn format_rooms_list_text(&self, rt: &AppRuntime) -> String {
        let items = Self::collect_all_rooms(rt);
        if items.is_empty() {
            return "当前 airoom 暂无已打开的工作区和房间。".into();
        }
        let lines: Vec<String> = items
            .iter()
            .enumerate()
            .take(30)
            .map(|(idx, (_ws_id, ws_name, _rm_id, rm_name, wt))| {
                let wt_tag = wt
                    .as_deref()
                    .map(|b| format!(" [worktree: {b}]"))
                    .unwrap_or_default();
                format!("{}. {} / {}{}", idx + 1, ws_name, rm_name, wt_tag)
            })
            .collect();
        format!("可用房间列表（使用 `/bind 序号` 或 `/bind 房间名` 切换）：\n{}", lines.join("\n"))
    }

    fn handle_bind_command(&self, rt: &AppRuntime, chat_id: &str, target: &str) -> String {
        if target.is_empty() {
            return "请指定房间序号或名称，例如 `/bind 1`。".into();
        }
        let items = Self::collect_all_rooms(rt);
        let picked = if let Ok(num) = target.parse::<usize>() {
            num.checked_sub(1).and_then(|i| items.get(i))
        } else {
            let lower = target.to_lowercase();
            items.iter().find(|(_ws_id, ws_name, rm_id, rm_name, _)| {
                rm_id == target
                    || rm_name.to_lowercase() == lower
                    || format!("{}/{}", ws_name, rm_name).to_lowercase() == lower
            })
        };

        let Some((ws_id, ws_name, rm_id, rm_name, _)) = picked else {
            return format!("未找到匹配「{target}」的房间，请发送 /rooms 查看编号。");
        };

        self.dynamic_bindings
            .insert(chat_id.to_string(), (ws_id.clone(), rm_id.clone()));

        if let Ok(mut cfg) = rt.get_global_config() {
            cfg.feishu.bindings.retain(|b| b.chat_id != chat_id);
            cfg.feishu.bindings.push(FeishuChatBinding {
                chat_id: chat_id.to_string(),
                workspace_id: ws_id.clone(),
                room_id: rm_id.clone(),
                label: format!("{ws_name} / {rm_name}"),
            });
            let _ = rt.save_global_config_internal_only(cfg);
        }

        format!("已绑定当前飞书会话到「{ws_name} / {rm_name}」。")
    }

    async fn get_tenant_token(&self) -> Result<String> {
        let cfg = self.config.read().unwrap().clone();
        let domain = normalize_domain(&cfg.domain);
        let mut cache = self.token_cache.lock().await;
        if let Some(ref entry) = *cache {
            if entry.app_id == cfg.app_id
                && entry.domain == domain
                && entry.expires_at > Instant::now() + Duration::from_secs(120)
            {
                return Ok(entry.token.clone());
            }
        }
        let (token, ttl) = self
            .fetch_tenant_token_with_ttl(&domain, &cfg.app_id, &cfg.app_secret)
            .await?;
        *cache = Some(TokenCacheEntry {
            app_id: cfg.app_id,
            domain,
            token: token.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
        });
        Ok(token)
    }

    async fn fetch_tenant_token_uncached(
        &self,
        domain: &str,
        app_id: &str,
        app_secret: &str,
    ) -> Result<String> {
        let (tok, _) = self
            .fetch_tenant_token_with_ttl(domain, app_id, app_secret)
            .await?;
        Ok(tok)
    }

    async fn fetch_tenant_token_with_ttl(
        &self,
        domain: &str,
        app_id: &str,
        app_secret: &str,
    ) -> Result<(String, u64)> {
        if app_id.trim().is_empty() || app_secret.trim().is_empty() {
            return Err(AiRoomError::InvalidInput(
                "Feishu App ID and App Secret are required".into(),
            ));
        }
        #[derive(Deserialize)]
        struct TokenResp {
            code: i64,
            #[serde(default)]
            msg: String,
            #[serde(default)]
            tenant_access_token: String,
            #[serde(default)]
            expire: u64,
        }
        let url = format!("{domain}/open-apis/auth/v3/tenant_access_token/internal");
        let resp: TokenResp = self
            .http
            .post(&url)
            .json(&json!({
                "app_id": app_id.trim(),
                "app_secret": app_secret.trim(),
            }))
            .send()
            .await?
            .json()
            .await?;
        if resp.code != 0 || resp.tenant_access_token.is_empty() {
            return Err(AiRoomError::Other(format!(
                "Feishu auth failed ({}): {}",
                resp.code, resp.msg
            )));
        }
        Ok((resp.tenant_access_token, resp.expire.max(300)))
    }

    async fn fetch_bot_info(
        &self,
        domain: &str,
        token: &str,
    ) -> Result<(Option<String>, Option<String>)> {
        #[derive(Deserialize)]
        struct BotInfoResp {
            code: i64,
            #[serde(default)]
            msg: String,
            bot: Option<BotInfoData>,
        }
        #[derive(Deserialize)]
        struct BotInfoData {
            app_name: Option<String>,
            open_id: Option<String>,
        }
        let url = format!("{domain}/open-apis/bot/v3/info");
        let resp: BotInfoResp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .send()
            .await?
            .json()
            .await?;
        if resp.code != 0 {
            return Err(AiRoomError::Other(format!(
                "Feishu bot/v3/info error {}: {}",
                resp.code, resp.msg
            )));
        }
        Ok(match resp.bot {
            Some(b) => (b.app_name, b.open_id),
            None => (None, None),
        })
    }

    async fn send_im_message(&self, chat_id: &str, msg_type: &str, content: Value) -> Result<()> {
        let domain = normalize_domain(&self.config.read().unwrap().domain);
        let token = self.get_tenant_token().await?;
        let url = format!("{domain}/open-apis/im/v1/messages?receive_id_type=chat_id");
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .json(&json!({
                "receive_id": chat_id,
                "msg_type": msg_type,
                "content": content.to_string(),
            }))
            .send()
            .await?;
        let status = resp.status();
        let txt = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(AiRoomError::Other(format!(
                "Feishu send message failed ({status}): {txt}"
            )));
        }
        if let Ok(parsed) = serde_json::from_str::<Value>(&txt) {
            if parsed.get("code").and_then(|v| v.as_i64()).unwrap_or(0) != 0 {
                return Err(AiRoomError::Other(format!(
                    "Feishu send message API error: {txt}"
                )));
            }
        }
        Ok(())
    }

    async fn reply_text(&self, chat_id: &str, message_id: &str, text: &str) -> Result<()> {
        if message_id.trim().is_empty() {
            return self
                .send_im_message(chat_id, "text", json!({ "text": text }))
                .await;
        }
        let domain = normalize_domain(&self.config.read().unwrap().domain);
        let token = self.get_tenant_token().await?;
        let url = format!("{domain}/open-apis/im/v1/messages/{message_id}/reply");
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&token)
            .json(&json!({
                "msg_type": "text",
                "content": json!({ "text": text }).to_string(),
            }))
            .send()
            .await?;
        let status = resp.status();
        let txt = resp.text().await.unwrap_or_default();
        let api_ok = status.is_success()
            && serde_json::from_str::<Value>(&txt)
                .ok()
                .and_then(|v| v.get("code").and_then(|c| c.as_i64()))
                .unwrap_or(0)
                == 0;
        if !api_ok {
            return self
                .send_im_message(chat_id, "text", json!({ "text": text }))
                .await;
        }
        Ok(())
    }

    async fn send_agent_message_card(
        &self,
        chat_id: &str,
        message: &Message,
        room_meta: Option<&(String, Option<String>)>,
    ) -> Result<()> {
        let subtitle = match room_meta {
            Some((rm, Some(branch))) => format!("{} · {}", rm, branch),
            Some((rm, None)) => rm.clone(),
            None => "airoom".into(),
        };
        let chunks = split_markdown_chunks(&message.content, 5500);
        for (idx, chunk) in chunks.iter().enumerate() {
            let title = if chunks.len() > 1 {
                format!("{} ({}/{}) · {}", message.sender_name, idx + 1, chunks.len(), subtitle)
            } else {
                format!("{} · {}", message.sender_name, subtitle)
            };
            let card = json!({
                "config": { "wide_screen_mode": true },
                "header": {
                    "template": "blue",
                    "title": { "tag": "plain_text", "content": title }
                },
                "elements": [
                    {
                        "tag": "markdown",
                        "content": chunk
                    }
                ]
            });
            if self.send_im_message(chat_id, "interactive", card).await.is_err() {
                let fallback = format!("[{}]\n{}", message.sender_name, chunk);
                let _ = self
                    .send_im_message(chat_id, "text", json!({ "text": fallback }))
                    .await;
            }
        }
        Ok(())
    }

    async fn send_approval_card(&self, chat_id: &str, approval: &ApprovalRequest) -> Result<()> {
        let mut actions = Vec::new();
        if approval.kind == "choice" && !approval.options.is_empty() {
            for (idx, opt) in approval.options.iter().take(4).enumerate() {
                actions.push(json!({
                    "tag": "button",
                    "text": { "tag": "plain_text", "content": format!("{}. {}", idx + 1, opt.label) },
                    "type": if idx == 0 { "primary" } else { "default" },
                    "value": {
                        "workspace_id": approval.workspace_id,
                        "approval_id": approval.id,
                        "approved": true,
                        "selected_option": opt.id,
                    }
                }));
            }
        } else {
            actions.push(json!({
                "tag": "button",
                "text": { "tag": "plain_text", "content": "批准执行" },
                "type": "primary",
                "value": {
                    "workspace_id": approval.workspace_id,
                    "approval_id": approval.id,
                    "approved": true,
                }
            }));
            actions.push(json!({
                "tag": "button",
                "text": { "tag": "plain_text", "content": "拒绝" },
                "type": "danger",
                "value": {
                    "workspace_id": approval.workspace_id,
                    "approval_id": approval.id,
                    "approved": false,
                }
            }));
        }

        let cmd_hint = if approval.kind == "choice" && !approval.options.is_empty() {
            let list: Vec<String> = approval
                .options
                .iter()
                .enumerate()
                .map(|(i, o)| format!("{}. {}", i + 1, o.label))
                .collect();
            format!("{}\n回复 `/choose <序号>` 选择：\n{}", approval.description, list.join("\n"))
        } else {
            format!(
                "**工具**：`{}`\n**说明**：{}\n\n也可直接回复 `/approve` 或 `/reject`。",
                approval.tool_name, approval.description
            )
        };

        let card = json!({
            "config": { "wide_screen_mode": true },
            "header": {
                "template": "orange",
                "title": { "tag": "plain_text", "content": format!("{} 请求确认 · {}", approval.agent_name, approval.tool_name) }
            },
            "elements": [
                { "tag": "markdown", "content": cmd_hint },
                { "tag": "action", "actions": actions }
            ]
        });

        if self.send_im_message(chat_id, "interactive", card).await.is_err() {
            let _ = self
                .send_im_message(chat_id, "text", json!({ "text": cmd_hint }))
                .await;
        }
        Ok(())
    }
}

#[derive(Clone)]
struct FeishuOutboundClient {
    http: reqwest::Client,
    runtime: Weak<AppRuntime>,
    config: FeishuConfig,
    status_bot_open_id: Option<String>,
}

impl FeishuOutboundClient {
    async fn process_event_json(
        &self,
        rt: &Arc<AppRuntime>,
        _frame_type: &str,
        payload: Value,
    ) -> Result<()> {
        let _ = (&self.http, &self.runtime, &self.config, &self.status_bot_open_id);
        let _ = rt.feishu_manager().process_inbound_payload(rt, payload).await?;
        Ok(())
    }
}

pub fn normalize_domain(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        "https://open.feishu.cn".to_string()
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    }
}

fn parse_query_i32(url: &str, key: &str) -> Option<i32> {
    let query = url.split('?').nth(1)?;
    for pair in query.split('&') {
        let mut it = pair.splitn(2, '=');
        if it.next()? == key {
            return it.next()?.parse::<i32>().ok();
        }
    }
    None
}

pub fn extract_feishu_message_text(msg_type: &str, raw_content: &str) -> String {
    let Ok(val) = serde_json::from_str::<Value>(raw_content) else {
        return raw_content.to_string();
    };
    if msg_type == "text" {
        return val
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
    }
    if msg_type == "post" {
        let mut out = Vec::new();
        if let Some(title) = val.get("title").and_then(|v| v.as_str()) {
            if !title.trim().is_empty() {
                out.push(title.trim().to_string());
            }
        }
        if let Some(rows) = val.get("content").and_then(|v| v.as_array()) {
            for row in rows {
                if let Some(elems) = row.as_array() {
                    let mut line = String::new();
                    for el in elems {
                        let tag = el.get("tag").and_then(|v| v.as_str()).unwrap_or("");
                        match tag {
                            "text" | "a" => {
                                line.push_str(el.get("text").and_then(|v| v.as_str()).unwrap_or(""));
                            }
                            "at" => {
                                let name = el
                                    .get("user_name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("user");
                                line.push('@');
                                line.push_str(name);
                            }
                            _ => {}
                        }
                    }
                    if !line.trim().is_empty() {
                        out.push(line);
                    }
                }
            }
        }
        return out.join("\n");
    }
    raw_content.to_string()
}

pub fn strip_feishu_mentions(
    text: &str,
    mentions: &[Value],
    bot_open_id: Option<&str>,
) -> String {
    let mut out = text.to_string();
    for (idx, m) in mentions.iter().enumerate() {
        let Some(key) = m.get("key").and_then(|v| v.as_str()) else {
            continue;
        };
        let m_open_id = m.pointer("/id/open_id").and_then(|v| v.as_str());
        let is_bot = match (bot_open_id, m_open_id) {
            (Some(b), Some(o)) if !b.is_empty() => b == o,
            _ => idx == 0,
        };
        if is_bot {
            out = out.replace(key, "");
        } else if let Some(name) = m.get("name").and_then(|v| v.as_str()) {
            out = out.replace(key, &format!("@{name}"));
        }
    }
    out.trim().to_string()
}

fn split_markdown_chunks(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }
    let mut chunks = Vec::new();
    let mut cur = String::new();
    let mut cur_len = 0usize;
    for line in text.split_inclusive('\n') {
        let line_len = line.chars().count();
        if cur_len + line_len > max_chars && !cur.is_empty() {
            chunks.push(std::mem::take(&mut cur));
            cur_len = 0;
        }
        cur.push_str(line);
        cur_len += line_len;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbbp2_frame_roundtrip_control_and_data() {
        let ping = PbFrame {
            seq_id: 42,
            log_id: 7,
            service: 33554434,
            method: 0,
            headers: vec![PbHeader {
                key: "type".into(),
                value: "ping".into(),
            }],
            payload_encoding: None,
            payload_type: None,
            payload: None,
            log_id_new: None,
        };
        let encoded = encode_frame(&ping);
        let decoded = decode_frame(&encoded).unwrap();
        assert_eq!(decoded, ping);
        assert_eq!(decoded.header("type"), Some("ping"));

        let event = PbFrame {
            seq_id: 1001,
            log_id: 999999,
            service: 33554434,
            method: 1,
            headers: vec![
                PbHeader { key: "type".into(), value: "event".into() },
                PbHeader { key: "message_id".into(), value: "om_abc".into() },
                PbHeader { key: "sum".into(), value: "1".into() },
                PbHeader { key: "seq".into(), value: "0".into() },
            ],
            payload_encoding: Some("json".into()),
            payload_type: Some("json".into()),
            payload: Some(br#"{"header":{"event_type":"im.message.receive_v1"}}"#.to_vec()),
            log_id_new: Some("log-new-1".into()),
        };
        let encoded_ev = encode_frame(&event);
        let decoded_ev = decode_frame(&encoded_ev).unwrap();
        assert_eq!(decoded_ev, event);
        assert_eq!(decoded_ev.header("message_id"), Some("om_abc"));
    }

    #[test]
    fn strip_feishu_bot_mention_preserves_ai_mentions() {
        let mentions = vec![json!({
            "key": "@_user_1",
            "id": { "open_id": "ou_bot_123" },
            "name": "airoom-bot"
        })];
        let cleaned = strip_feishu_mentions(
            "@_user_1 @Alice 请帮忙检查一下串口超时问题",
            &mentions,
            Some("ou_bot_123"),
        );
        assert_eq!(cleaned, "@Alice 请帮忙检查一下串口超时问题");
    }
}
