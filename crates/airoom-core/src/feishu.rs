mod attachments;

use attachments::Resource;
use crate::cli_protocols::codex_app_server::APPROVE_TURN;
use crate::error::{AiRoomError, Result};
use crate::models::{
    ApprovalRequest, FeishuChatBinding, FeishuConfig, FeishuStatus, GlobalConfig,
    Room, RoomKind, RuntimeEvent, SenderKind, WorkspaceInfo,
};
use crate::runtime::AppRuntime;
use chrono::Utc;
use dashmap::DashMap;
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc};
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

pub(crate) struct FeishuBots {
    pub(crate) revision: u64,
    managers: Vec<Arc<FeishuManager>>,
    runtime: Option<Weak<AppRuntime>>,
    reactor: Option<tokio::runtime::Handle>,
    shutting_down: bool,
}

impl FeishuBots {
    pub fn new(cfg: &GlobalConfig) -> Self {
        Self {
            revision: cfg.feishu_bindings_revision,
            managers: cfg
                .feishu_bots()
                .cloned()
                .map(FeishuManager::new)
                .map(Arc::new)
                .collect(),
            runtime: None,
            reactor: None,
            shutting_down: false,
        }
    }

    pub fn validate(cfg: &GlobalConfig) -> Result<()> {
        let mut ids = HashSet::new();
        let mut tokens = HashSet::new();
        for bot in cfg.feishu_bots() {
            if !cfg.additional_feishu_bots.is_empty() && bot.app_id.trim().is_empty() {
                return Err(AiRoomError::InvalidInput(
                    "Each Feishu bot needs an App ID".into(),
                ));
            }
            if !ids.insert(bot.app_id.trim()) {
                return Err(AiRoomError::InvalidInput("Duplicate Feishu App ID".into()));
            }
            if bot.enabled
                && bot.mode == "webhook"
                && (!tokens.insert(bot.verification_token.trim())
                    || (tokens.len() > 1 && tokens.contains("")))
            {
                return Err(AiRoomError::InvalidInput(
                    "Each active Feishu webhook needs a distinct verification token when using multiple webhooks".into(),
                ));
            }
        }
        Ok(())
    }

    pub fn start(&mut self, rt: &Arc<AppRuntime>) {
        if self.shutting_down || self.runtime.is_some() {
            return;
        }
        self.runtime = Some(Arc::downgrade(rt));
        self.reactor = tokio::runtime::Handle::try_current().ok();
        for mgr in &self.managers {
            self.spawn(mgr);
        }
    }

    pub fn shutdown(&mut self) {
        self.shutting_down = true;
        self.runtime = None;
        self.reactor = None;
        for mgr in &self.managers {
            mgr.cancel.cancel();
            if let Ok(mut st) = mgr.status.write() {
                st.connected = false;
            }
        }
    }

    fn spawn(&self, mgr: &Arc<FeishuManager>) {
        let Some(rt) = self.runtime.clone() else {
            return;
        };
        if !mgr.config.read().unwrap().enabled {
            return;
        }
        let Some(events) = rt.upgrade().map(|app| app.subscribe()) else {
            return;
        };
        let worker = Arc::clone(mgr).run_loops(rt, events);
        if let Some(handle) = &self.reactor {
            handle.spawn(worker);
        } else {
            std::thread::spawn(move || {
                if let Ok(handle) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    handle.block_on(worker);
                }
            });
        }
    }

    pub fn reconcile(&mut self, rt: &AppRuntime, cfg: &GlobalConfig) {
        if self.shutting_down {
            return;
        }
        self.revision = cfg.feishu_bindings_revision;
        let mut previous = std::mem::take(&mut self.managers);
        let mut added = Vec::new();
        for bot in cfg.feishu_bots() {
            if let Some(index) = previous.iter().position(|mgr| mgr.same_connection(bot)) {
                let mgr = previous.swap_remove(index);
                mgr.update_routes(rt, bot);
                self.managers.push(mgr);
            } else {
                let mgr = Arc::new(FeishuManager::new(bot.clone()));
                added.push(Arc::clone(&mgr));
                self.managers.push(mgr);
            }
        }
        for mgr in previous {
            mgr.cancel.cancel();
        }
        for mgr in added {
            self.spawn(&mgr);
        }
    }

    pub fn statuses(&self) -> Vec<FeishuStatus> {
        self.managers.iter().map(|mgr| mgr.get_status()).collect()
    }

    pub fn webhook(&self, payload: &Value) -> Result<Arc<FeishuManager>> {
        let app_id = payload
            .pointer("/header/app_id")
            .or_else(|| payload.get("app_id"))
            .and_then(Value::as_str);
        let token = payload
            .pointer("/header/token")
            .or_else(|| payload.get("token"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mut matches = self.managers.iter().filter(|mgr| {
            let cfg = mgr.config.read().unwrap();
            cfg.enabled
                && cfg.mode == "webhook"
                && app_id.is_none_or(|id| id == cfg.app_id.trim())
                && (cfg.verification_token.trim().is_empty()
                    || cfg.verification_token.trim() == token)
        });
        match (matches.next(), matches.next()) {
            (Some(mgr), None) => Ok(Arc::clone(mgr)),
            _ => Err(AiRoomError::Permission(
                "No unique matching Feishu webhook".into(),
            )),
        }
    }
}

impl Drop for FeishuBots {
    fn drop(&mut self) {
        for mgr in &self.managers {
            mgr.cancel.cancel();
        }
    }
}

enum Notice {
    Reply { sender: String, content: String },
    Approval(Box<ApprovalRequest>),
    User(String),
    Progress(String),
    Error(String),
}

impl Notice {
    fn enabled(&self, cfg: &FeishuConfig) -> bool {
        match self {
            Self::Reply { .. } => cfg.forward_agent_replies,
            Self::Approval(_) => cfg.forward_approvals,
            Self::User(_) => cfg.forward_user_messages,
            Self::Progress(_) => cfg.forward_progress,
            Self::Error(_) => cfg.forward_errors,
        }
    }
}

struct Delivery {
    workspace_id: String,
    room_id: String,
    chats: Vec<String>,
    notice: Notice,
}

pub struct FeishuManager {
    http: reqwest::Client,
    config: RwLock<FeishuConfig>,
    status: RwLock<FeishuStatus>,
    cancel: CancellationToken,
    token_cache: tokio::sync::Mutex<Option<TokenCacheEntry>>,
    seen_events: Mutex<(HashSet<String>, VecDeque<String>)>,
    dynamic_bindings: DashMap<String, FeishuChatBinding>,
}

impl FeishuManager {
    pub fn new(initial: FeishuConfig) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let status = FeishuStatus {
            app_id: initial.app_id.trim().to_string(),
            enabled: initial.enabled,
            mode: initial.mode.clone(),
            connected: false,
            domain: normalize_domain(&initial.domain),
            bot_name: None,
            bot_open_id: None,
            last_error: None,
            last_event_at: None,
            active_bindings: initial.bindings.len(),
            temporary_bindings: Vec::new(),
            fixed_bindings: Vec::new(),
        };
        Self {
            http,
            config: RwLock::new(initial),
            status: RwLock::new(status),
            cancel: CancellationToken::new(),
            token_cache: tokio::sync::Mutex::new(None),
            seen_events: Mutex::new((HashSet::new(), VecDeque::new())),
            dynamic_bindings: DashMap::new(),
        }
    }

    pub fn get_status(&self) -> FeishuStatus {
        let mut status = self.status.read().unwrap().clone();
        let cfg = self.config.read().unwrap();
        status.fixed_bindings = cfg.bindings.clone();
        status.temporary_bindings = self
            .dynamic_bindings
            .iter()
            .map(|b| b.value().clone())
            .collect();
        status
            .temporary_bindings
            .sort_by(|a, b| a.chat_id.cmp(&b.chat_id));
        status.active_bindings = status.fixed_bindings.len() + status.temporary_bindings.len();
        status
    }

    pub(crate) fn is_current(&self, cfg: &FeishuConfig) -> bool {
        cfg.enabled && !self.cancel.is_cancelled() && self.same_connection(cfg)
    }

    fn refresh_routes(&self, rt: &AppRuntime) -> bool {
        if let Err(err) = rt.refresh_feishu_bots() {
            self.status.write().unwrap().last_error = Some(err.to_string());
            return false;
        }
        !self.cancel.is_cancelled()
    }

    fn same_connection(&self, cfg: &FeishuConfig) -> bool {
        let prev = self.config.read().unwrap();
        prev.app_id.trim() == cfg.app_id.trim()
            && prev.enabled == cfg.enabled
            && prev.mode == cfg.mode
            && normalize_domain(&prev.domain) == normalize_domain(&cfg.domain)
            && prev.app_secret == cfg.app_secret
            && prev.verification_token == cfg.verification_token
    }

    fn update_routes(&self, rt: &AppRuntime, cfg: &FeishuConfig) {
        let mut prev = self.config.write().unwrap();
        for binding in &cfg.bindings {
            self.dynamic_bindings.remove(&binding.chat_id);
        }
        if !self.dynamic_bindings.is_empty()
            && (prev.default_workspace_id != cfg.default_workspace_id
                || prev.default_room_id != cfg.default_room_id)
        {
            let target = Self::default_target(rt, cfg);
            self.dynamic_bindings.retain(|_, binding| {
                let Some(target) = &target else { return false };
                binding.workspace_id.clone_from(&target.workspace_id);
                binding.room_id.clone_from(&target.room_id);
                binding.label.clone_from(&target.label);
                true
            });
        }
        *prev = cfg.clone();
    }

    pub async fn test_connection(&self) -> Result<FeishuStatus> {
        let mut st = self.get_status();
        let token = self.get_tenant_token().await?;
        (st.bot_name, st.bot_open_id) = self.fetch_bot_info(&st.domain, &token).await?;
        st.last_error = None;
        Ok(st)
    }

    async fn refresh_identity(&self) -> bool {
        let result = self.test_connection().await;
        let mut st = self.status.write().unwrap();
        match result {
            Ok(info) => {
                st.bot_name = info.bot_name;
                st.bot_open_id = info.bot_open_id;
                if st.mode == "webhook" {
                    st.connected = true;
                    st.last_error = None;
                }
                st.bot_open_id.is_some()
            }
            Err(err) => {
                st.last_error = Some(err.to_string());
                false
            }
        }
    }

    async fn run_loops(
        self: Arc<Self>,
        rt: Weak<AppRuntime>,
        events: broadcast::Receiver<RuntimeEvent>,
    ) {
        let cfg = self.config.read().unwrap().clone();
        let inbound = async {
            let identified = self.refresh_identity().await;
            let retry_identity = async {
                if !identified {
                    loop {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                        if self.refresh_identity().await {
                            break;
                        }
                    }
                }
            };
            let receive = async {
                if cfg.mode == "websocket" {
                    self.run_websocket_loop(rt.clone(), cfg, self.cancel.clone())
                        .await;
                } else {
                    self.cancel.cancelled().await;
                }
            };
            tokio::join!(receive, retry_identity);
        };
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => {}
            _ = self.run_outbound_event_loop(rt.clone(), events) => {}
            _ = inbound => {}
        }
    }

    async fn run_websocket_loop(
        self: &Arc<Self>,
        rt: Weak<AppRuntime>,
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
        self: &Arc<Self>,
        rt: &Weak<AppRuntime>,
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
                                        let Some(rt) = rt.upgrade() else { return Ok(()) };
                                        let mgr = Arc::clone(self);
                                        tokio::spawn(async move {
                                            if mgr.refresh_routes(&rt) {
                                                let _ = mgr.process_inbound_payload(&rt, json_val).await;
                                            }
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

    async fn run_outbound_event_loop(
        &self,
        runtime: Weak<AppRuntime>,
        events: broadcast::Receiver<RuntimeEvent>,
    ) {
        // Drain streaming deltas while Feishu HTTP requests are in flight.
        let (tx, mut rx) = mpsc::channel(64);
        let send = async {
            while let Some(delivery) = rx.recv().await {
                let Some(rt) = runtime.upgrade() else { break };
                self.deliver(&rt, delivery).await;
            }
        };
        tokio::join!(self.collect_notices(&runtime, events, tx), send);
    }

    async fn collect_notices(
        &self,
        runtime: &Weak<AppRuntime>,
        mut rx: broadcast::Receiver<RuntimeEvent>,
        tx: mpsc::Sender<Delivery>,
    ) {
        let mut running = HashSet::new();
        let mut tool_updates = HashMap::<String, Instant>::new();
        loop {
            let ev = match rx.recv().await {
                Ok(ev) => ev,
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    self.status.write().unwrap().last_error =
                        Some(format!("Feishu missed {n} runtime events"));
                    running.clear();
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            };
            let (ws_id, room_id, notice) = match ev {
                RuntimeEvent::MessageCreated {
                    workspace_id,
                    message,
                } if message.sender_kind == SenderKind::User
                    && message.sender_id.as_deref() != Some("feishu") =>
                {
                    let mut text = format!("用户：{}", message.content);
                    if !message.attachments.is_empty() {
                        text.push_str(&format!(" [附件 × {}]", message.attachments.len()));
                    }
                    (workspace_id, message.room_id, Notice::User(text))
                }
                RuntimeEvent::MessageCompleted {
                    workspace_id,
                    message,
                    ..
                } if message.sender_kind == SenderKind::Agent
                    && !matches!(message.content.trim(), "" | "[PASS]") =>
                {
                    (
                        workspace_id,
                        message.room_id,
                        Notice::Reply {
                            sender: message.sender_name,
                            content: message.content,
                        },
                    )
                }
                RuntimeEvent::AgentStatusChanged {
                    workspace_id,
                    room_id: Some(room_id),
                    agent_id,
                    trace_id,
                    status,
                } => {
                    let phase = match status.as_str() {
                        "idle" if running.remove(&trace_id) => "本轮执行结束",
                        "thinking" if running.insert(trace_id.clone()) => "开始执行",
                        _ => continue,
                    };
                    let Some(rt) = runtime.upgrade() else { break };
                    let name = rt
                        .get_or_load_workspace(&workspace_id)
                        .ok()
                        .and_then(|ws| ws.db.get_agent(&agent_id).ok().flatten())
                        .map(|a| a.name)
                        .unwrap_or(agent_id);
                    (
                        workspace_id,
                        room_id,
                        Notice::Progress(format!("{name} · {phase}")),
                    )
                }
                RuntimeEvent::MessageUpdated {
                    workspace_id,
                    message,
                } if message.sender_kind == SenderKind::Agent && !message.tool_calls.is_empty() => {
                    tool_updates.retain(|_, at| at.elapsed() < Duration::from_secs(30));
                    if tool_updates.contains_key(&message.id) {
                        continue;
                    }
                    tool_updates.insert(message.id, Instant::now());
                    let text = format!(
                        "{} · 本轮已调用工具 {} 次",
                        message.sender_name,
                        message.tool_calls.len()
                    );
                    (workspace_id, message.room_id, Notice::Progress(text))
                }
                RuntimeEvent::ApprovalRequested { approval } => (
                    approval.workspace_id.clone(),
                    approval.room_id.clone(),
                    Notice::Approval(Box::new(approval)),
                ),
                RuntimeEvent::Error {
                    workspace_id: Some(ws_id),
                    room_id: Some(room_id),
                    message,
                } => (
                    ws_id,
                    room_id,
                    Notice::Error(format!("⚠️ 执行出错：{message}")),
                ),
                _ => continue,
            };
            let Some(rt) = runtime.upgrade() else { break };
            if !self.refresh_routes(&rt) {
                continue;
            }
            let chats = self.chat_ids_for_room(&ws_id, &room_id, Some(&notice));
            if chats.is_empty() {
                continue;
            }
            let delivery = Delivery {
                workspace_id: ws_id,
                room_id,
                chats,
                notice,
            };
            if tx.send(delivery).await.is_err() {
                break;
            }
        }
    }

    async fn deliver(&self, rt: &AppRuntime, delivery: Delivery) {
        let Delivery {
            workspace_id: ws_id,
            room_id,
            chats,
            notice,
        } = delivery;
        let label = Self::room_label(rt, &ws_id, &room_id)
            .unwrap_or_else(|| format!("{ws_id} / {room_id}"));
        for chat_id in chats {
            if !self.refresh_routes(rt) {
                return;
            }
            if !self
                .chat_ids_for_room(&ws_id, &room_id, Some(&notice))
                .contains(&chat_id)
            {
                continue;
            }
            let result = match &notice {
                Notice::Reply { sender, content } => {
                    self.send_agent_message_card(&chat_id, sender, content, &label)
                        .await
                }
                Notice::Approval(req) => self.send_approval_card(&chat_id, req, &label).await,
                Notice::User(text) | Notice::Progress(text) | Notice::Error(text) => {
                    self.send_notification_text(&chat_id, &label, text).await
                }
            };
            if let Err(err) = result {
                self.status.write().unwrap().last_error = Some(err.to_string());
            }
        }
    }

    async fn send_notification_text(&self, chat_id: &str, label: &str, text: &str) -> Result<()> {
        for part in split_markdown_chunks(text, 4000) {
            self.send_im_message(
                chat_id,
                "text",
                json!({ "text": format!("[{label}]\n{part}") }),
            )
            .await?;
        }
        Ok(())
    }

    pub(crate) async fn handle_webhook_payload(
        &self,
        rt: &Arc<AppRuntime>,
        payload: Value,
    ) -> Result<Value> {
        if let Some(encrypt) = payload.get("encrypt").and_then(|v| v.as_str()) {
            if !encrypt.is_empty() {
                return Err(AiRoomError::InvalidInput(
                    "Feishu encrypted webhook payloads are not enabled; clear Encrypt Key in Feishu console or use WebSocket long-connection mode".into(),
                ));
            }
        }

        if payload.get("type").and_then(|v| v.as_str()) == Some("url_verification") {
            let challenge = payload
                .get("challenge")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            return Ok(json!({ "challenge": challenge }));
        }

        self.process_inbound_payload(rt, payload).await
    }

    async fn process_inbound_payload(&self, rt: &Arc<AppRuntime>, payload: Value) -> Result<Value> {
        let app_id = payload.pointer("/header/app_id").and_then(Value::as_str);
        if self.cancel.is_cancelled()
            || app_id.is_some_and(|id| id != self.config.read().unwrap().app_id.trim())
        {
            return Err(AiRoomError::Permission(
                "Inactive or mismatched Feishu bot".into(),
            ));
        }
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
            let card_chat = val.get("chat_id").and_then(Value::as_str);
            let chat_id = payload
                .pointer("/event/context/open_chat_id")
                .and_then(Value::as_str)
                .or(card_chat)
                .unwrap_or("");
            let status = self.get_status();
            let forward = self.config.read().unwrap().forward_approvals;
            let authorized = forward
                && !chat_id.is_empty()
                && card_chat.is_none_or(|id| id == chat_id)
                && val
                    .get("app_id")
                    .and_then(Value::as_str)
                    .is_none_or(|id| id == status.app_id)
                && rt
                    .get_workspace_activity(ws_id)?
                    .pending_approvals
                    .iter()
                    .any(|a| {
                        a.id == approval_id
                            && self
                                .chat_ids_for_room(ws_id, &a.room_id, None)
                                .iter()
                                .any(|id| id == chat_id)
                    });
            if !authorized {
                return Err(AiRoomError::Permission(
                    "Feishu approval does not belong to this chat".into(),
                ));
            }
            rt.resolve_interaction(ws_id, approval_id, approved, selected_option.clone())?;
            let status_text = if !approved {
                "已拒绝操作".to_string()
            } else if selected_option.as_deref() == Some(APPROVE_TURN) {
                "已批准本轮全部命令".to_string()
            } else if selected_option.as_deref() == Some("approve_once") {
                "已批准本次命令".to_string()
            } else if let Some(opt) = selected_option {
                format!("已选择：{opt}")
            } else {
                "已批准执行".to_string()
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

        let bot_open_id = self.status.read().unwrap().bot_open_id.clone();
        if chat_type == "group" && cfg.auto_reply_group_mentions_only {
            let mentioned = match bot_open_id.as_deref() {
                Some(id) => mentions
                    .iter()
                    .any(|m| m.pointer("/id/open_id").and_then(Value::as_str) == Some(id)),
                None => {
                    !mentions.is_empty()
                        && rt
                            .get_feishu_statuses()
                            .iter()
                            .filter(|s| s.enabled)
                            .count()
                            == 1
                }
            };
            if !mentioned {
                return Ok(json!({ "ok": true }));
            }
        }

        let mut resources = Vec::new();
        let extracted = parse_content(msg_type, raw_content, &mut resources);
        let clean_text = strip_feishu_mentions(&extracted, &mentions, bot_open_id.as_deref());
        let trimmed = clean_text.trim();
        let mut command = trimmed.splitn(2, char::is_whitespace);
        if let Some(cmd @ ("/rooms" | "/room")) = command.next() {
            let reply = if resources.is_empty() {
                Self::handle_rooms_command(rt, command.next().unwrap_or_default().trim())
            } else {
                format!("本条消息和附件均未转交。{cmd} 仅支持文本，发送附件请先绑定目标对话。")
            };
            for part in split_markdown_chunks(&reply, 4000) {
                self.reply_text(&chat_id, &message_id, &part).await?;
            }
            return Ok(json!({ "ok": true }));
        }
        if !resources.is_empty() {
            let result = self
                .receive_attachments(rt, &chat_id, &message_id, trimmed, &resources)
                .await;
            match result {
                Ok(room) => self.notify_if_paused(&room, &chat_id, &message_id).await,
                Err(err) => {
                    let reason = match err {
                        AiRoomError::InvalidInput(reason) => reason,
                        AiRoomError::Http(_) => "下载失败，请检查网络和机器人读取消息资源的权限。".into(),
                        _ => "请检查项目、对话和目录写入权限。".into(),
                    };
                    let hint = format!("未保存附件，本条消息未转交。{reason}");
                    self.status.write().unwrap().last_error = Some(hint.clone());
                    self.send_im_message(&chat_id, "text", json!({"text":hint})).await?;
                }
            }
            return Ok(json!({ "ok": true }));
        }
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
        if let Some(target) = trimmed.strip_prefix("/bind").map(str::trim) {
            let reply = self.handle_bind_command(rt, &chat_id, target);
            let _ = self.reply_text(&chat_id, &message_id, &reply).await;
            return Ok(json!({ "ok": true }));
        }

        let is_control = matches!(
            trimmed,
            "/stop" | "/pause" | "/resume" | "/approve" | "/reject"
        ) || trimmed.starts_with("/choose");
        let Some((ws_id, room_id)) = self.resolve_target_room(rt, &chat_id, !is_control) else {
            let _ = self
                .reply_text(
                    &chat_id,
                    &message_id,
                    "尚未绑定对话。请先在 airoom 打开项目，再发送 /rooms 查看项目，发送 /rooms <项目> 查看对话和绑定命令。",
                )
                .await;
            return Ok(json!({ "ok": true }));
        };

        if is_control
            && !self
                .chat_ids_for_room(&ws_id, &room_id, None)
                .contains(&chat_id)
        {
            return Err(AiRoomError::Permission(
                "Feishu controls require a primary room".into(),
            ));
        }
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
            if !cfg.forward_approvals {
                return Err(AiRoomError::Permission(
                    "Feishu approvals require a bound chat".into(),
                ));
            }
            let snap = rt.get_workspace_activity(&ws_id)?;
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
                if has_turn_approval(&app) {
                    if let Some(opt) = app.options.iter().find(|opt| opt.id == chosen) {
                        rt.resolve_interaction(&ws_id, &app.id, chosen != "reject", Some(chosen))?;
                        format!("已为 {} 选择：{}", app.agent_name, opt.label)
                    } else {
                        "选项无效，请按审批卡片中的序号选择。".into()
                    }
                } else {
                    rt.resolve_interaction(&ws_id, &app.id, true, Some(chosen.clone()))?;
                    format!("已为 {} 选择：{}", app.agent_name, chosen)
                }
            } else {
                rt.resolve_interaction(&ws_id, &app.id, true, None)?;
                format!("已批准 {} 执行：{}", app.agent_name, app.tool_name)
            };
            let _ = self.reply_text(&chat_id, &message_id, &reply).await;
            return Ok(json!({ "ok": true }));
        }

        let room = Self::forward_text(rt, &ws_id, &room_id, trimmed)?;
        self.notify_if_paused(&room, &chat_id, &message_id).await;
        Ok(json!({ "ok": true }))
    }

    fn forward_text(rt: &AppRuntime, ws_id: &str, room_id: &str, text: &str) -> Result<Room> {
        let ws = rt.get_or_load_workspace(ws_id)?;
        let room = ws
            .db
            .get_room(room_id)?
            .ok_or_else(|| AiRoomError::NotFound("Feishu room".into()))?;
        ws.orchestrator.create_user_message(
            &room,
            &format!("[飞书] {text}"),
            vec![],
            None,
            Some("feishu".into()),
        )?;
        Ok(room)
    }

    async fn notify_if_paused(&self, room: &Room, chat_id: &str, message_id: &str) {
        if room.is_paused {
            let hint = format!(
                "提示：房间「{}」当前处于暂停状态，AI 暂未回复。可发送 /resume 恢复执行，或在 airoom 中点击「恢复 AI」。",
                room.name
            );
            let _ = self.reply_text(chat_id, message_id, &hint).await;
        }
    }

    fn resolve_target_room(
        &self,
        rt: &AppRuntime,
        chat_id: &str,
        remember: bool,
    ) -> Option<(String, String)> {
        let cfg = self.config.read().unwrap();
        if let Some(b) = cfg.bindings.iter().find(|b| b.chat_id == chat_id) {
            return Some((b.workspace_id.clone(), b.room_id.clone()));
        }
        if let Some(b) = self.dynamic_bindings.get(chat_id) {
            return Some((b.workspace_id.clone(), b.room_id.clone()));
        }
        let mut target = Self::default_target(rt, &cfg)?;
        if remember {
            target.chat_id = chat_id.to_owned();
            self.dynamic_bindings
                .insert(chat_id.to_owned(), target.clone());
        }
        Some((target.workspace_id, target.room_id))
    }

    fn default_target(rt: &AppRuntime, cfg: &FeishuConfig) -> Option<FeishuChatBinding> {
        let ws_id = match cfg
            .default_workspace_id
            .as_ref()
            .filter(|id| !id.is_empty())
        {
            Some(id) => id.clone(),
            None => rt.list_workspaces().ok()?.first()?.id.clone(),
        };
        let ws = rt.get_or_load_workspace(&ws_id).ok()?;
        let room = match cfg.default_room_id.as_ref().filter(|id| !id.is_empty()) {
            Some(id) => ws.db.get_room(id).ok()??,
            None => {
                let rooms = ws.db.list_rooms().ok()?;
                rooms
                    .iter()
                    .find(|r| r.kind == RoomKind::Group)
                    .or_else(|| rooms.first())?
                    .clone()
            }
        };
        Some(FeishuChatBinding {
            chat_id: String::new(),
            workspace_id: ws_id,
            room_id: room.id,
            label: format!("{} / {}", ws.info.name, room.name),
        })
    }

    fn chat_ids_for_room(
        &self,
        workspace_id: &str,
        room_id: &str,
        notice: Option<&Notice>,
    ) -> Vec<String> {
        let cfg = self.config.read().unwrap();
        if notice.is_some_and(|n| !n.enabled(&cfg)) {
            return vec![];
        }
        let mut ids = HashSet::new();
        let mut collect = |b: &FeishuChatBinding| {
            if b.workspace_id == workspace_id && b.room_id == room_id {
                ids.insert(b.chat_id.clone());
            }
        };
        cfg.bindings.iter().for_each(&mut collect);
        for b in self.dynamic_bindings.iter() {
            collect(b.value());
        }
        if notice.is_some_and(|n| !matches!(n, Notice::Approval(_))) {
            for sub in &cfg.subscriptions {
                let matches = match (sub.workspace_id.as_str(), sub.room_id.as_str()) {
                    ("*", "*") => true,
                    (ws, "*") => ws == workspace_id,
                    (ws, room) => ws == workspace_id && room == room_id,
                };
                if matches {
                    ids.insert(sub.chat_id.clone());
                }
            }
        }
        ids.into_iter().collect()
    }

    fn room_label(rt: &AppRuntime, ws_id: &str, room_id: &str) -> Option<String> {
        // 编号与 /rooms 的当前列表同步，不能随绑定持久化。
        let (p, ws) = rt
            .list_workspaces()
            .ok()?
            .into_iter()
            .enumerate()
            .find(|(_, ws)| ws.id == ws_id)?;
        let (r, room) = rt
            .list_rooms(ws_id)
            .ok()?
            .into_iter()
            .enumerate()
            .find(|(_, room)| room.id == room_id)?;
        let mut label = format!("{}:{} · {} / {}", p + 1, r + 1, ws.name, room.name);
        if let Some(branch) = room.worktree_branch {
            label.push_str(&format!(" · {branch}"));
        }
        Some(label)
    }

    fn binding_mode(&self, chat_id: &str) -> &'static str {
        let cfg = self.config.read().unwrap();
        if cfg.bindings.iter().any(|b| b.chat_id == chat_id) {
            "固定绑定"
        } else if self.dynamic_bindings.contains_key(chat_id) {
            "临时绑定，跟随默认房间"
        } else {
            "尚未绑定，默认对话"
        }
    }

    fn format_current_binding(&self, rt: &AppRuntime, chat_id: &str) -> String {
        let Some((ws, room)) = self.resolve_target_room(rt, chat_id, false) else {
            return "尚未绑定对话。发送 /rooms 查看项目，再用 /bind 项目编号:对话编号 固定绑定。".into();
        };
        let mode = self.binding_mode(chat_id);
        match Self::room_label(rt, &ws, &room) {
            Some(label) => format!("{mode}：{label}"),
            None => format!("{mode}：{ws} / {room} 当前不可用，请用 /rooms 查看可用对话。"),
        }
    }

    fn format_help_text(&self, rt: &AppRuntime, chat_id: &str) -> String {
        let cur = self.format_current_binding(rt, chat_id);
        format!(
            "airoom 飞书机器人指令说明：\n\
             - 直接发送消息（群聊中 @机器人）：路由到当前绑定的 airoom 房间执行\n\
             - 图片和文件保存到绑定项目或指定默认项目的 .airoom/attachments/feishu/ 目录\n\
             - 可用 @AI员工名 点名协作（如 @Alice 请分析这段代码）\n\
             - /status：查看当前绑定的工作区、房间、分支与成员状态\n\
             - /rooms：列出所有项目（以下所有 /rooms 命令也可用 /room）\n\
             - /rooms <项目编号或名称>：列出该项目的群聊和私聊\n\
             - /rooms 2:1 消息内容：仅发送这条文本到指定对话，绑定和订阅不变\n\
             - /bind：查看当前绑定。转发消息中的编号可用于单次发送或绑定\n\
             - /bind <项目编号:对话编号>：绑定对话，例如 /bind 2:1（也支持原有全局编号或房间名）\n\
             - /approve / /reject / /choose <序号>：审批 AI 请求\n\
             - /stop：中断当前房间执行\n\n\
             当前路由：{cur}"
        )
    }

    fn format_chat_status_text(&self, rt: &AppRuntime, chat_id: &str) -> String {
        let Some((ws_id, room_id)) = self.resolve_target_room(rt, chat_id, false) else {
            return "尚未绑定对话。发送 /rooms 查看项目，再发送 /rooms <项目> 查看对话。".into();
        };
        let Ok(ws) = rt.get_or_load_workspace(&ws_id) else {
            return format!("绑定的工作区 {ws_id} 当前不可用。");
        };
        let Ok(Some(room)) = ws.db.get_room(&room_id) else {
            return format!("绑定的房间 {room_id} 不存在。");
        };
        let branch = room.worktree_branch.as_deref().unwrap_or("主工作区");
        let members: Vec<String> = ws
            .db
            .list_sidebar_agents()
            .unwrap_or_default()
            .iter()
            .filter(|a| room.member_ids.contains(&a.id))
            .map(|a| format!("@{}({})", a.name, a.role))
            .collect();
        let pending = ws
            .db
            .list_pending_approvals()
            .unwrap_or_default()
            .iter()
            .filter(|a| a.room_id == room.id)
            .count();
        let mode = self.binding_mode(chat_id);
        let cfg = self.config.read().unwrap();
        let subscriptions = cfg
            .subscriptions
            .iter()
            .filter(|b| b.chat_id == chat_id)
            .map(|b| {
                if b.workspace_id == "*" && b.room_id == "*" {
                    "所有项目 / 所有对话".to_owned()
                } else if !b.label.is_empty() {
                    b.label.clone()
                } else if b.room_id == "*" {
                    format!("{} / 所有对话", b.workspace_id)
                } else {
                    b.room_id.clone()
                }
            })
            .collect::<Vec<_>>();
        let types = [
            (cfg.forward_user_messages, "用户消息"),
            (cfg.forward_agent_replies, "AI 回复"),
            (cfg.forward_progress, "执行进度"),
            (cfg.forward_errors, "错误"),
            (cfg.forward_approvals, "审批（仅主房间）"),
        ]
        .into_iter()
        .filter_map(|(on, label)| on.then_some(label))
        .collect::<Vec<_>>();
        format!(
            "{}\n项目：{}\n房间：{}\n工作目录分支：{}\n成员：{}\n待处理审批：{}\n同步类型：{}\n额外订阅：{}",
            mode, ws.info.name, room.name, branch, members.join("、"), pending,
            if types.is_empty() { "无".into() } else { types.join("、") },
            if subscriptions.is_empty() { "无".into() } else { subscriptions.join("、") },
        )
    }

    fn handle_rooms_command(rt: &AppRuntime, args: &str) -> String {
        let mut parts = args.splitn(2, char::is_whitespace);
        let target = parts.next().unwrap_or_default();
        let Some((project, room)) = target
            .split_once([':', '：'])
            .filter(|(p, _)| p.bytes().all(|b| b.is_ascii_digit()))
        else {
            return Self::format_rooms_list_text(rt, args);
        };
        let text = parts.next().unwrap_or_default().trim_start();
        let (Ok(p), Ok(r)) = (project.parse(), room.parse()) else {
            return "编号格式有误，请使用 /rooms 项目编号:对话编号 消息内容。".into();
        };
        if text.is_empty() {
            return format!("请在编号后加空格和消息内容，例如 /rooms {p}:{r} 请汇报进度。");
        }
        let Some((ws, room)) = Self::find_numbered_room(rt, p, r) else {
            return format!("未找到对话「{p}:{r}」，消息未发送。请用 /rooms 查看项目和对话编号。");
        };
        let Ok(room) = Self::forward_text(rt, &ws.id, &room.id, text) else {
            return "发送失败，请检查目标项目和对话。".into();
        };
        let mut reply = format!("已发送到「{} / {}」（{p}:{r}），当前绑定不变。", ws.name, room.name);
        if room.is_paused {
            reply.push_str("该对话已暂停，AI 暂未回复。");
        }
        reply
    }

    fn format_rooms_list_text(rt: &AppRuntime, project: &str) -> String {
        let Ok(workspaces) = rt.list_workspaces() else {
            return "读取项目列表失败，请稍后重试。".into();
        };
        if workspaces.is_empty() {
            return "暂无项目，请先在 airoom 打开项目。".into();
        }
        if project.is_empty() {
            let mut lines = vec!["项目列表（按编号或名称查看对话，例如 /rooms 1）：".into()];
            for (i, ws) in workspaces.iter().enumerate() {
                lines.push(format!("{}. {}", i + 1, ws.name));
            }
            return lines.join("\n");
        }

        let by_number = project
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .filter(|&i| i < workspaces.len());
        let index = if let Some(i) = by_number {
            i
        } else {
            let name = project.to_lowercase();
            let mut matches = workspaces
                .iter()
                .enumerate()
                .filter(|(_, ws)| ws.id == project || ws.name.to_lowercase() == name);
            let Some((i, _)) = matches.next() else {
                return format!("未找到项目「{project}」，请发送 /rooms 查看项目列表。");
            };
            if matches.next().is_some() {
                return format!("有多个名为「{project}」的项目，请发送 /rooms 查看编号，再用 /rooms <项目编号> 查询。");
            }
            i
        };
        let ws = &workspaces[index];
        let Ok(rooms) = rt.list_rooms(&ws.id) else {
            return format!("无法读取项目「{}」的对话，请检查项目是否可用。", ws.name);
        };
        if rooms.is_empty() {
            return format!("项目「{}」暂无对话。", ws.name);
        }
        let mut lines = vec![format!(
            "「{}」的全部对话（在 /rooms 编号后加空格和正文即可单次发送，/bind 切换绑定）：",
            ws.name
        )];
        for (i, room) in rooms.iter().enumerate() {
            let (kind, name) = match room.kind {
                RoomKind::Group => ("群聊", room.name.as_str()),
                RoomKind::Dm => (
                    "私聊",
                    room.name.strip_suffix(" (私聊)").unwrap_or(&room.name),
                ),
            };
            let branch = room
                .worktree_branch
                .as_deref()
                .map(|b| format!(" [worktree: {b}]"))
                .unwrap_or_default();
            let target = format!("{}:{}", index + 1, i + 1);
            lines.push(format!("[{kind}] {name}{branch}  /rooms {target}  /bind {target}"));
        }
        lines.join("\n")
    }

    fn find_numbered_room(
        rt: &AppRuntime,
        project: usize,
        room: usize,
    ) -> Option<(WorkspaceInfo, Room)> {
        let ws = rt
            .list_workspaces()
            .ok()?
            .into_iter()
            .nth(project.checked_sub(1)?)?;
        let room = rt
            .list_rooms(&ws.id)
            .ok()?
            .into_iter()
            .nth(room.checked_sub(1)?)?;
        Some((ws, room))
    }

    fn find_bind_target(rt: &AppRuntime, target: &str) -> Option<(WorkspaceInfo, Room)> {
        if let Some((project, room)) = target.split_once([':', '：']) {
            if let (Ok(p), Ok(r)) = (project.parse::<usize>(), room.parse::<usize>()) {
                return Self::find_numbered_room(rt, p, r);
            }
        }

        // 旧版 /bind 的单个数字是跨项目的全局房间编号。
        let workspaces = rt.list_workspaces().ok()?;
        let number = target.parse::<usize>().ok();
        let lower = target.to_lowercase();
        let mut index = 0;
        for ws in workspaces {
            let Ok(rooms) = rt.list_rooms(&ws.id) else {
                continue;
            };
            for room in rooms {
                index += 1;
                let matches = match number {
                    Some(n) => index == n,
                    None => {
                        room.id == target
                            || room.name.to_lowercase() == lower
                            || format!("{}/{}", ws.name, room.name).to_lowercase() == lower
                    }
                };
                if matches {
                    return Some((ws, room));
                }
            }
        }
        None
    }

    fn handle_bind_command(&self, rt: &AppRuntime, chat_id: &str, target: &str) -> String {
        if target.is_empty() {
            return self.format_current_binding(rt, chat_id);
        }
        let Some((ws, room)) = Self::find_bind_target(rt, target) else {
            return format!(
                "未找到对话「{target}」。发送 /rooms 查看项目，再发送 /rooms <项目> 查看对话。"
            );
        };

        let label = format!("{} / {}", ws.name, room.name);
        let binding = FeishuChatBinding {
            chat_id: chat_id.to_string(),
            workspace_id: ws.id,
            room_id: room.id,
            label: label.clone(),
        };
        if rt.bind_feishu_chat(self, binding).is_err() {
            return "保存绑定失败，请检查机器人配置后重试。".into();
        }

        format!("已绑定当前飞书会话到「{label}」。")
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
        sender: &str,
        content: &str,
        subtitle: &str,
    ) -> Result<()> {
        let chunks = split_markdown_chunks(content, 5500);
        for (idx, chunk) in chunks.iter().enumerate() {
            let title = if chunks.len() > 1 {
                format!("{} ({}/{}) · {}", sender, idx + 1, chunks.len(), subtitle)
            } else {
                format!("{} · {}", sender, subtitle)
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
            if self
                .send_im_message(chat_id, "interactive", card)
                .await
                .is_err()
            {
                let fallback = format!("[{} · {subtitle}]\n{}", sender, chunk);
                self.send_im_message(chat_id, "text", json!({ "text": fallback }))
                    .await?;
            }
        }
        Ok(())
    }

    async fn send_approval_card(
        &self,
        chat_id: &str,
        approval: &ApprovalRequest,
        label: &str,
    ) -> Result<()> {
        let mut actions = approval_actions(approval);
        let app_id = self.config.read().unwrap().app_id.trim().to_owned();
        for action in &mut actions {
            action["value"]["app_id"] = json!(app_id);
            action["value"]["chat_id"] = json!(chat_id);
        }

        let cmd_hint = if (approval.kind == "choice" && !approval.options.is_empty())
            || has_turn_approval(approval)
        {
            let list: Vec<String> = approval
                .options
                .iter()
                .enumerate()
                .map(|(i, o)| format!("{}. {}", i + 1, o.label))
                .collect();
            format!(
                "{}\n回复 `/choose <序号>` 选择：\n{}",
                approval.description,
                list.join("\n")
            )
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
                "title": { "tag": "plain_text", "content": format!("{} 请求确认 · {} · {label}", approval.agent_name, approval.tool_name) }
            },
            "elements": [
                { "tag": "markdown", "content": cmd_hint },
                { "tag": "action", "actions": actions }
            ]
        });

        if self
            .send_im_message(chat_id, "interactive", card)
            .await
            .is_err()
        {
            self.send_notification_text(chat_id, label, &cmd_hint)
                .await?;
        }
        Ok(())
    }
}

fn has_turn_approval(approval: &ApprovalRequest) -> bool {
    approval.kind == "approval"
        && approval.tool_name == "codex_exec_command"
        && approval.options.iter().any(|o| o.id == APPROVE_TURN)
}

fn approval_actions(approval: &ApprovalRequest) -> Vec<Value> {
    let commands = has_turn_approval(approval);
    let mut actions = Vec::new();
    let mut button = |label: &str, style: &str, approved: bool, option: Option<&str>| {
        let mut value = json!({
            "workspace_id": approval.workspace_id,
            "approval_id": approval.id,
            "approved": approved,
        });
        if let Some(id) = option {
            value["selected_option"] = json!(id);
        }
        actions.push(json!({
            "tag": "button",
            "text": { "tag": "plain_text", "content": label },
            "type": style,
            "value": value,
        }));
    };
    if (approval.kind == "choice" && !approval.options.is_empty()) || commands {
        for (idx, opt) in approval.options.iter().take(4).enumerate() {
            let reject = commands && opt.id == "reject";
            let style = match (reject, idx) {
                (true, _) => "danger",
                (_, 0) => "primary",
                _ => "default",
            };
            button(
                &format!("{}. {}", idx + 1, opt.label),
                style,
                !reject,
                Some(&opt.id),
            );
        }
    } else {
        button("批准执行", "primary", true, None);
        button("拒绝", "danger", false, None);
    }
    actions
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
    parse_content(msg_type, raw_content, &mut Vec::new())
}

fn parse_content(msg_type: &str, raw_content: &str, resources: &mut Vec<Resource>) -> String {
    if matches!(msg_type, "image" | "file") {
        let value = serde_json::from_str(raw_content).unwrap_or(Value::Null);
        resources.push(Resource::parse(&value, msg_type == "image"));
        return String::new();
    }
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
                            "img" => resources.push(Resource::parse(el, true)),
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
        if line_len > max_chars {
            for ch in line.chars() {
                if cur_len == max_chars {
                    chunks.push(std::mem::take(&mut cur));
                    cur_len = 0;
                }
                cur.push(ch);
                cur_len += 1;
            }
        } else {
            cur.push_str(line);
            cur_len += line_len;
        }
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
    fn command_buttons_preserve_scope_and_rejection() {
        let mut approval: ApprovalRequest = serde_json::from_value(json!({
            "id":"a", "workspace_id":"workspace", "room_id":"room", "message_id":"msg",
            "agent_id":"agent", "agent_name":"Tester", "tool_name":"codex_exec_command",
            "arguments":{}, "description":"test", "status":"pending", "created_at":"",
            "options":[
                {"id":"approve_once","label":"once"},
                {"id":APPROVE_TURN,"label":"turn"},
                {"id":"reject","label":"reject"}
            ]
        })).unwrap();
        let actions = approval_actions(&approval);
        assert_eq!(actions.len(), 3);
        for (idx, option) in approval.options.iter().enumerate() {
            let value = &actions[idx]["value"];
            assert_eq!(value["approval_id"], approval.id);
            assert_eq!(value["approved"], idx != 2);
            assert_eq!(value["selected_option"], option.id);
        }
        approval.tool_name = "serial_write".into();
        let serial = approval_actions(&approval);
        assert_eq!(serial.len(), 2);
        assert!(serial[0]["value"].get("selected_option").is_none());
        assert_eq!(serial[1]["value"]["approved"], false);
    }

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

    #[tokio::test]
    async fn progress_is_throttled_per_message_and_queued_routes_are_rechecked() {
        let manager = FeishuManager::new(
            serde_json::from_value(json!({
                "forward_progress":true,
                "forward_errors":false,
                "subscriptions":[{"chat_id":"read","workspace_id":"ws","room_id":"room"}]
            }))
            .unwrap(),
        );
        let (events, rx) = broadcast::channel(8);
        let (tx, mut deliveries) = mpsc::channel(8);
        for id in ["first", "first", "second"] {
            events.send(RuntimeEvent::MessageUpdated {
                workspace_id:"ws".into(),
                message:serde_json::from_value(json!({
                    "id":id,"room_id":"room","sender_kind":"agent","sender_name":"agent",
                    "content":"partial","created_at":"now",
                    "tool_calls":[{"id":"tool","name":"example","arguments":{"arg":"private"},"status":"running"}]
                })).unwrap(),
            }).unwrap();
        }
        events
            .send(RuntimeEvent::Error {
                workspace_id: Some("ws".into()),
                room_id: Some("room".into()),
                message: "error".into(),
            })
            .unwrap();
        drop(events);
        let tmp = tempfile::tempdir().unwrap();
        let store = crate::config::ConfigStore::with_global_dir(tmp.path().into()).unwrap();
        let rt = Arc::new(AppRuntime::with_config_store(store).unwrap());
        manager.collect_notices(&Arc::downgrade(&rt), rx, tx).await;
        let first = deliveries.recv().await.unwrap();
        assert!(
            matches!(&first.notice, Notice::Progress(text) if text == "agent · 本轮已调用工具 1 次")
        );
        assert_eq!(first.chats, ["read"]);
        assert!(matches!(
            deliveries.recv().await.unwrap().notice,
            Notice::Progress(_)
        ));
        assert!(deliveries.recv().await.is_none());
        manager.config.write().unwrap().subscriptions.clear();
        assert!(manager
            .chat_ids_for_room("ws", "room", Some(&first.notice))
            .is_empty());
    }

    #[test]
    fn long_lines_split_without_losing_unicode() {
        let text = "开头\n测试长文本12345\n结束";
        let parts = split_markdown_chunks(text, 4);
        assert!(parts.iter().all(|part| part.chars().count() <= 4));
        assert_eq!(parts.concat(), text);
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
