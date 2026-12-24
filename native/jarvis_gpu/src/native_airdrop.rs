//! Pure-Rust Two-Way Local Wi-Fi QR AirDrop & Mobile Companion v2 (Workstream G).
//!
//! - Legacy mode (`general.mobile_companion_v2 == false`): preserves original lightweight HTTP QR drop.
//! - Mobile Companion v2 (`general.mobile_companion_v2 == true`):
//!   * Advertises `_jarvis._tcp.local.` over LAN via `mdns-sd` (zero async runtime)
//!   * Self-signed ECDSA TLS certificate (`rcgen` + `rustls`), SHA-256 fingerprint pinned in QR
//!   * One-time pairing token in QR (`?t=<token>&fp=<fp16>`) exchanged for `HttpOnly; Secure; SameSite=Strict`
//!     session cookie (`jarvis_sid`) — unpaired devices receive `401 Unauthorized` on every route
//!   * Lightweight Apple dark-glass PWA (`/`, `/manifest.webmanifest` with Web Share Target for Android
//!     Chrome, `/sw.js`, plus explicit iOS Safari upload button, text/link composer, Dropzone shelf pull,
//!     and manual Push/Pull shared clipboard — never automatic!)
//!   * Streaming 64 KB disk I/O: chunked/resumable uploads (`POST /api/upload?id=&offset=&total=&name=`)
//!     and HTTP `Range` (`206 Partial Content`) downloads so 100 MB+ transfers work both ways on LAN
//!   * Configurable size cap (`companion_max_mb`, default 256 MB), graceful bind/firewall handling,
//!     and automatic idle shutdown after 10 minutes of inactivity (instant restart on QR open)

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mdns_sd::{ServiceDaemon, ServiceInfo};
use qrcode::{Color, QrCode};
use rcgen::{CertificateParams, KeyPair, SanType};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use sha2::{Digest, Sha256};

const IDLE_STOP_SECS: u64 = 600; // Auto-stop companion listener after 10 min of idle inactivity
const STREAM_BUF: usize = 64 * 1024;

#[derive(Clone, Debug, Default)]
pub struct QrCard {
    pub active: bool,
    pub url: String,
    pub label: String,
    pub sub: String,
    pub dim: usize,
    pub modules: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompanionItemKind {
    File,
    Text,
    Link,
    Clipboard,
}

#[derive(Clone, Debug)]
pub struct IncomingCompanionItem {
    pub id: String,
    pub kind: CompanionItemKind,
    pub title: String,
    pub subtitle: String,
    pub file_path: Option<PathBuf>,
    pub text_payload: Option<String>,
}

struct PartialUpload {
    temp_path: PathBuf,
    final_name: String,
    bytes_written: u64,
    total_bytes: u64,
    updated_at: Instant,
}

struct CompanionShared {
    shared_file: Option<PathBuf>,
    shelf_files: Vec<PathBuf>,
    received_legacy: Vec<String>,
    incoming_items: Vec<IncomingCompanionItem>,
    pairing_tokens: HashMap<String, Instant>,
    sessions: HashMap<String, Instant>,
    uploads: HashMap<String, PartialUpload>,
    pc_clipboard_cache: String,
    clipboard_push_out: Option<String>,
    cert_fp_hex: String,
    max_bytes: u64,
}

impl CompanionShared {
    fn new(max_mb: u32) -> Self {
        Self {
            shared_file: None,
            shelf_files: Vec::new(),
            received_legacy: Vec::new(),
            incoming_items: Vec::new(),
            pairing_tokens: HashMap::new(),
            sessions: HashMap::new(),
            uploads: HashMap::new(),
            pc_clipboard_cache: String::new(),
            clipboard_push_out: None,
            cert_fp_hex: String::new(),
            max_bytes: (max_mb.clamp(16, 2048) as u64) * 1024 * 1024,
        }
    }

    fn all_shelf_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        if let Some(ref p) = self.shared_file {
            if p.is_file() && seen.insert(p.clone()) {
                out.push(p.clone());
            }
        }
        for p in &self.shelf_files {
            if p.is_file() && seen.insert(p.clone()) {
                out.push(p.clone());
            }
        }
        out
    }

    fn mint_pairing_token(&mut self) -> String {
        let now = Instant::now();
        self.pairing_tokens.retain(|_, exp| *exp > now);
        let tok = generate_secure_hex(32);
        // One-time pairing token valid for 10 minutes
        self.pairing_tokens.insert(tok.clone(), now + Duration::from_secs(600));
        tok
    }

    fn redeem_pairing_token(&mut self, tok: &str) -> Option<String> {
        let now = Instant::now();
        self.pairing_tokens.retain(|_, exp| *exp > now);
        // Constant-time search so token is consumed strictly once
        let matched = self
            .pairing_tokens
            .keys()
            .find(|k| constant_time_eq(k.as_bytes(), tok.as_bytes()))
            .cloned()?;
        self.pairing_tokens.remove(&matched);
        let sid = generate_secure_hex(32);
        self.sessions.insert(sid.clone(), now + Duration::from_secs(12 * 3600));
        Some(sid)
    }

    fn verify_session(&mut self, sid: &str) -> bool {
        let now = Instant::now();
        self.sessions.retain(|_, exp| *exp > now);
        self.sessions
            .keys()
            .any(|k| constant_time_eq(k.as_bytes(), sid.as_bytes()))
    }
}

struct V2Runtime {
    port: u16,
    stop: Arc<AtomicBool>,
    last_activity_ms: Arc<AtomicU64>,
    mdns: Option<(ServiceDaemon, String)>,
}

pub struct AirDropServer {
    legacy_port: u16,
    v2_enabled: Arc<AtomicBool>,
    shared: Arc<Mutex<CompanionShared>>,
    v2_rt: Mutex<Option<V2Runtime>>,
    tls_cfg: Mutex<Option<(Arc<ServerConfig>, String)>>,
}

impl AirDropServer {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(CompanionShared::new(256)));
        let v2_enabled = Arc::new(AtomicBool::new(false));

        let mut bound = None;
        let mut legacy_port = 18769u16;
        for p in 18769..=18776 {
            if let Ok(l) = TcpListener::bind(("0.0.0.0", p)) {
                legacy_port = p;
                bound = Some(l);
                break;
            }
        }

        if let Some(listener) = bound {
            let sh = Arc::clone(&shared);
            let v2_flag = Arc::clone(&v2_enabled);
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    if v2_flag.load(Ordering::Relaxed) {
                        // When v2 HTTPS is active, reject unauthenticated legacy HTTP cleanly
                        let mut s = stream;
                        send_http_plain(
                            &mut s,
                            "426 Upgrade Required",
                            "text/plain",
                            b"Mobile Companion v2 requires HTTPS pairing QR",
                            None,
                            None,
                        );
                        continue;
                    }
                    let sh_c = Arc::clone(&sh);
                    thread::spawn(move || handle_legacy_client(stream, sh_c));
                }
            });
        }

        Self {
            legacy_port,
            v2_enabled,
            shared,
            v2_rt: Mutex::new(None),
            tls_cfg: Mutex::new(None),
        }
    }

    pub fn set_v2_config(&self, enabled: bool, max_mb: u32) {
        self.v2_enabled.store(enabled, Ordering::Relaxed);
        if let Ok(mut g) = self.shared.lock() {
            g.max_bytes = (max_mb.clamp(16, 2048) as u64) * 1024 * 1024;
        }
        if !enabled {
            self.stop_v2_runtime();
        }
    }

    pub fn sync_dropzone_shelf(&self, paths: &[String]) {
        if let Ok(mut g) = self.shared.lock() {
            g.shelf_files = paths.iter().map(PathBuf::from).collect();
        }
    }

    pub fn sync_pc_clipboard(&self, text: String) {
        if let Ok(mut g) = self.shared.lock() {
            g.pc_clipboard_cache = text;
        }
    }

    pub fn pop_clipboard_push(&self) -> Option<String> {
        self.shared.lock().ok().and_then(|mut g| g.clipboard_push_out.take())
    }

    pub fn pop_incoming_item(&self) -> Option<IncomingCompanionItem> {
        self.shared.lock().ok().and_then(|mut g| {
            if g.incoming_items.is_empty() {
                None
            } else {
                Some(g.incoming_items.remove(0))
            }
        })
    }

    /// Check idle timeout (~10 min) and stop the v2 HTTPS + mDNS listener cleanly when idle.
    pub fn tick_idle_shutdown(&self) {
        let should_stop = {
            let Ok(guard) = self.v2_rt.lock() else { return };
            if let Some(ref rt) = *guard {
                let last = rt.last_activity_ms.load(Ordering::Relaxed);
                now_epoch_ms().saturating_sub(last) > IDLE_STOP_SECS * 1000
            } else {
                false
            }
        };
        if should_stop {
            self.stop_v2_runtime();
        }
    }

    fn stop_v2_runtime(&self) {
        if let Ok(mut g) = self.v2_rt.lock() {
            if let Some(rt) = g.take() {
                rt.stop.store(true, Ordering::Relaxed);
                // Wake non-blocking/accepting listener cleanly
                let _ = TcpStream::connect_timeout(
                    &std::net::SocketAddr::from(([127, 0, 0, 1], rt.port)),
                    Duration::from_millis(80),
                );
                if let Some((daemon, fullname)) = rt.mdns {
                    let _ = daemon.unregister(&fullname);
                    let _ = daemon.shutdown();
                }
            }
        }
    }

    fn ensure_v2_running(&self) -> Option<(u16, String)> {
        let lan_ip = detect_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());

        // Reuse live runtime if already active
        if let Ok(g) = self.v2_rt.lock() {
            if let Some(ref rt) = *g {
                rt.last_activity_ms.store(now_epoch_ms(), Ordering::Relaxed);
                let fp = self
                    .shared
                    .lock()
                    .map(|s| s.cert_fp_hex.clone())
                    .unwrap_or_default();
                return Some((rt.port, fp));
            }
        }

        // Lazily build self-signed TLS cert + SHA-256 fingerprint once per process
        let (tls_cfg, fp_hex) = {
            let mut cg = self.tls_cfg.lock().ok()?;
            if let Some(ref existing) = *cg {
                existing.clone()
            } else {
                let created = build_self_signed_tls(&lan_ip)?;
                *cg = Some(created.clone());
                created
            }
        };
        if let Ok(mut g) = self.shared.lock() {
            g.cert_fp_hex = fp_hex.clone();
        }

        // Bind HTTPS port (18777..=18786) gracefully
        let mut bound = None;
        let mut port = 18777u16;
        for p in 18777..=18786 {
            if let Ok(l) = TcpListener::bind(("0.0.0.0", p)) {
                port = p;
                bound = Some(l);
                break;
            }
        }
        let listener = bound?;
        let _ = listener.set_nonblocking(true);

        let stop = Arc::new(AtomicBool::new(false));
        let last_activity_ms = Arc::new(AtomicU64::new(now_epoch_ms()));

        // Advertise _jarvis._tcp.local. via mDNS/DNS-SD (best-effort; QR remains primary)
        let mdns = start_mdns_advertisement(&lan_ip, port, &fp_hex);

        let stop_bg = Arc::clone(&stop);
        let act_bg = Arc::clone(&last_activity_ms);
        let sh_bg = Arc::clone(&self.shared);
        let tls_bg = Arc::clone(&tls_cfg);

        thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        if stop_bg.load(Ordering::Relaxed) {
                            break;
                        }
                        act_bg.store(now_epoch_ms(), Ordering::Relaxed);
                        let _ = stream.set_nonblocking(false);
                        let sh_c = Arc::clone(&sh_bg);
                        let tls_c = Arc::clone(&tls_bg);
                        let act_c = Arc::clone(&act_bg);
                        thread::spawn(move || handle_v2_https_client(stream, tls_c, sh_c, act_c));
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(25));
                    }
                    Err(_) => {
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        });

        if let Ok(mut g) = self.v2_rt.lock() {
            *g = Some(V2Runtime {
                port,
                stop,
                last_activity_ms,
                mdns,
            });
        }
        Some((port, fp_hex))
    }

    pub fn lan_base_url(&self) -> String {
        let ip = detect_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());
        format!("http://{ip}:{}", self.legacy_port)
    }

    pub fn make_send_qr(&self, path: &str) -> Option<QrCard> {
        let p = PathBuf::from(path);
        if !p.is_file() {
            return None;
        }
        let fname = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        if let Ok(mut g) = self.shared.lock() {
            g.shared_file = Some(p);
        }

        if self.v2_enabled.load(Ordering::Relaxed) {
            let (port, fp) = self.ensure_v2_running()?;
            let ip = detect_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());
            let tok = self.shared.lock().ok()?.mint_pairing_token();
            let fp16: String = fp.chars().take(16).collect();
            let url = format!("https://{ip}:{port}/?t={tok}&fp={fp16}");
            return build_qr_card(
                url,
                format!("Pair & Pull: {fname}"),
                format!("HTTPS · PIN {fp16} · One-time token"),
            );
        }

        let url = format!("{}/file", self.lan_base_url());
        build_qr_card(url, fname, "Scan on iPad / iPhone (same Wi-Fi)".into())
    }

    pub fn make_receive_qr(&self) -> Option<QrCard> {
        if self.v2_enabled.load(Ordering::Relaxed) {
            let (port, fp) = self.ensure_v2_running()?;
            let ip = detect_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());
            let tok = self.shared.lock().ok()?.mint_pairing_token();
            let fp16: String = fp.chars().take(16).collect();
            let url = format!("https://{ip}:{port}/?t={tok}&fp={fp16}");
            return build_qr_card(
                url,
                "J.A.R.V.I.S Companion PWA".into(),
                format!("HTTPS · PIN {fp16} · Send, Pull & Clipboard"),
            );
        }

        let url = format!("{}/receive", self.lan_base_url());
        build_qr_card(
            url,
            "Receive via AirDrop".into(),
            "Scan to send photos or files to PC".into(),
        )
    }

    pub fn pop_received(&self) -> Option<String> {
        self.shared.lock().ok().and_then(|mut g| {
            if g.received_legacy.is_empty() {
                None
            } else {
                Some(g.received_legacy.remove(0))
            }
        })
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn generate_secure_hex(hex_len: usize) -> String {
    let mut hasher = Sha256::new();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    hasher.update(nanos.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    hasher.update(seq.to_le_bytes());
    let stack_addr = (&seq as *const u64) as usize;
    hasher.update(stack_addr.to_le_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(hex_len);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
        if out.len() >= hex_len {
            break;
        }
    }
    out.truncate(hex_len);
    out
}

#[allow(deprecated)]
fn build_self_signed_tls(lan_ip: &str) -> Option<(Arc<ServerConfig>, String)> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut params = CertificateParams::default();
    params.subject_alt_names = vec![
        SanType::DnsName("jarvis.local".try_into().ok()?),
        SanType::DnsName("localhost".try_into().ok()?),
        SanType::IpAddress(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
    ];
    if let Ok(ip) = lan_ip.parse::<IpAddr>() {
        params.subject_alt_names.push(SanType::IpAddress(ip));
    }
    let key_pair = KeyPair::generate().ok()?;
    let cert = params.self_signed(&key_pair).ok()?;
    let cert_der = cert.der().to_vec();
    let key_der = key_pair.serialize_der();

    let mut sha = Sha256::new();
    sha.update(&cert_der);
    let fp_hex: String = sha
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert_der)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der)),
        )
        .ok()?;
    Some((Arc::new(cfg), fp_hex))
}

fn start_mdns_advertisement(lan_ip: &str, port: u16, fp_hex: &str) -> Option<(ServiceDaemon, String)> {
    let daemon = ServiceDaemon::new().ok()?;
    let fp16: String = fp_hex.chars().take(16).collect();
    let props = [
        ("v", "2"),
        ("proto", "https"),
        ("fp", fp16.as_str()),
        ("host", lan_ip),
    ];
    let host_fqdn = "jarvis.local.";
    let svc = ServiceInfo::new(
        "_jarvis._tcp.local.",
        "JARVIS-Notch",
        host_fqdn,
        lan_ip,
        port,
        &props[..],
    )
    .ok()?;
    let fullname = svc.get_fullname().to_string();
    daemon.register(svc).ok()?;
    Some((daemon, fullname))
}

fn build_qr_card(url: String, label: String, sub: String) -> Option<QrCard> {
    let code = QrCode::new(url.as_bytes()).ok()?;
    let dim = code.width();
    let mut modules = Vec::with_capacity(dim * dim);
    for y in 0..dim {
        for x in 0..dim {
            modules.push(if code[(x, y)] == Color::Dark { 1 } else { 0 });
        }
    }
    Some(QrCard {
        active: true,
        url,
        label,
        sub,
        dim,
        modules,
    })
}

fn detect_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("1.1.1.1:80").ok()?;
    let ip = sock.local_addr().ok()?.ip().to_string();
    if !ip.starts_with("127.") {
        Some(ip)
    } else {
        None
    }
}

fn downloads_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("Downloads").join("JARVIS-AirDrop");
    let _ = fs::create_dir_all(&dir);
    dir
}

// ==================== WORKSTREAM G: HTTPS MOBILE COMPANION v2 HANDLER ====================

fn handle_v2_https_client(
    tcp: TcpStream,
    tls_cfg: Arc<ServerConfig>,
    shared: Arc<Mutex<CompanionShared>>,
    last_activity_ms: Arc<AtomicU64>,
) {
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(30)));
    let Ok(conn) = ServerConnection::new(tls_cfg) else { return };
    let mut stream = StreamOwned::new(conn, tcp);
    handle_v2_http_io(&mut stream, shared, last_activity_ms);
}

fn handle_v2_http_io<S: Read + Write>(
    stream: &mut S,
    shared: Arc<Mutex<CompanionShared>>,
    last_activity_ms: Arc<AtomicU64>,
) {
    let mut head_buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let header_end;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                head_buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = head_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
                if head_buf.len() > 32 * 1024 {
                    send_http_io(stream, "431 Request Header Fields Too Large", "text/plain", b"Headers too large", &[]);
                    return;
                }
            }
        }
    }

    last_activity_ms.store(now_epoch_ms(), Ordering::Relaxed);

    let head_str = String::from_utf8_lossy(&head_buf[..header_end]);
    let mut lines = head_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let full_target = parts.next().unwrap_or("/");
    let (path, query) = match full_target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (full_target, ""),
    };

    let mut content_len: u64 = 0;
    let mut range_hdr: Option<String> = None;
    let mut content_type_hdr = String::new();
    let mut cookie_sid = String::new();
    let mut header_tok = String::new();

    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            let vt = v.trim();
            match kl.as_str() {
                "content-length" => content_len = vt.parse().unwrap_or(0),
                "range" => range_hdr = Some(vt.to_string()),
                "content-type" => content_type_hdr = vt.to_string(),
                "cookie" => {
                    for pair in vt.split(';') {
                        if let Some((ck, cv)) = pair.trim().split_once('=') {
                            if ck.trim() == "jarvis_sid" {
                                cookie_sid = cv.trim().to_string();
                            }
                        }
                    }
                }
                "authorization" => {
                    if let Some(b) = vt.strip_prefix("Bearer ").or_else(|| vt.strip_prefix("bearer ")) {
                        header_tok = b.trim().to_string();
                    }
                }
                "x-jarvis-token" if header_tok.is_empty() => {
                    header_tok = vt.to_string();
                }
                _ => {}
            }
        }
    }

    let q_params = parse_query(query);
    let mut new_cookie_hdr: Option<String> = None;

    // 1. Strict pairing / session gate — unpaired devices get NOTHING!
    let mut authed = false;
    let candidate_sid = if !header_tok.is_empty() { &header_tok } else { &cookie_sid };
    if !candidate_sid.is_empty() {
        if let Ok(mut g) = shared.lock() {
            authed = g.verify_session(candidate_sid);
        }
    }
    if !authed {
        if let Some(pair_tok) = q_params.get("t") {
            if let Ok(mut g) = shared.lock() {
                if let Some(new_sid) = g.redeem_pairing_token(pair_tok) {
                    authed = true;
                    new_cookie_hdr = Some(format!(
                        "Set-Cookie: jarvis_sid={new_sid}; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age=43200"
                    ));
                }
            }
        }
    }

    if !authed {
        send_http_io(
            stream,
            "401 Unauthorized",
            "application/json",
            br#"{"ok":false,"error":"unpaired_device"}"#,
            &[],
        );
        return;
    }

    let mut extra_hdrs: Vec<String> = Vec::new();
    if let Some(c) = new_cookie_hdr {
        extra_hdrs.push(c);
    }
    let extra_refs: Vec<&str> = extra_hdrs.iter().map(|s| s.as_str()).collect();

    // 2. PWA Shell, Manifest (with Android Web Share Target) & Service Worker
    if method == "GET" && (path == "/" || path == "/index.html") {
        let fp16 = shared
            .lock()
            .map(|g| g.cert_fp_hex.chars().take(16).collect::<String>())
            .unwrap_or_default();
        let html = build_companion_pwa_html(&fp16);
        send_http_io(stream, "200 OK", "text/html; charset=utf-8", html.as_bytes(), &extra_refs);
        return;
    }

    if method == "GET" && path == "/manifest.webmanifest" {
        let manifest = r##"{
  "name": "J.A.R.V.I.S. Companion",
  "short_name": "JARVIS",
  "start_url": "/",
  "display": "standalone",
  "background_color": "#0B0B0D",
  "theme_color": "#0B0B0D",
  "share_target": {
    "action": "/api/share-target",
    "method": "POST",
    "enctype": "multipart/form-data",
    "params": {
      "title": "title",
      "text": "text",
      "url": "url",
      "files": [{"name": "files", "accept": ["*/*"]}]
    }
  }
}"##;
        send_http_io(stream, "200 OK", "application/manifest+json", manifest.as_bytes(), &extra_refs);
        return;
    }

    if method == "GET" && path == "/sw.js" {
        let sw = "self.addEventListener('install',()=>self.skipWaiting());\
                  self.addEventListener('activate',e=>e.waitUntil(self.clients.claim()));\
                  self.addEventListener('fetch',()=>{});";
        send_http_io(stream, "200 OK", "application/javascript", sw.as_bytes(), &extra_refs);
        return;
    }

    // 3. Dropzone Shelf Listing
    if method == "GET" && path == "/api/shelf" {
        let items: Vec<serde_json::Value> = shared
            .lock()
            .map(|g| {
                g.all_shelf_paths()
                    .into_iter()
                    .enumerate()
                    .map(|(idx, p)| {
                        let name = p
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("file")
                            .to_string();
                        let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                        serde_json::json!({ "idx": idx, "name": name, "size": size })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let body = serde_json::json!({ "ok": true, "files": items }).to_string();
        send_http_io(stream, "200 OK", "application/json", body.as_bytes(), &extra_refs);
        return;
    }

    // 4. Streaming / Resumable Download from Dropzone Shelf (supports HTTP Range -> 206 Partial Content)
    if method == "GET" && path == "/api/download" {
        let idx = q_params.get("idx").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
        let target_path = shared
            .lock()
            .ok()
            .and_then(|g| g.all_shelf_paths().get(idx).cloned());
        let Some(p) = target_path else {
            send_http_io(stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"not_found"}"#, &extra_refs);
            return;
        };
        let Ok(mut file) = File::open(&p) else {
            send_http_io(stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"open_failed"}"#, &extra_refs);
            return;
        };
        let Ok(meta) = file.metadata() else { return };
        let total = meta.len();
        let fname = sanitize_filename(p.file_name().and_then(|s| s.to_str()).unwrap_or("file.bin"));

        let (start, end, is_partial) = parse_byte_range(range_hdr.as_deref(), total);
        let send_len = if total == 0 { 0 } else { end.saturating_sub(start) + 1 };
        let _ = file.seek(SeekFrom::Start(start));

        let status = if is_partial { "206 Partial Content" } else { "200 OK" };
        let mut hdr = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nContent-Length: {send_len}\r\n\
            Accept-Ranges: bytes\r\nContent-Disposition: attachment; filename=\"{fname}\"\r\nConnection: close\r\n"
        );
        if is_partial {
            hdr.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
        }
        for e in &extra_refs {
            hdr.push_str(e);
            hdr.push_str("\r\n");
        }
        hdr.push_str("\r\n");
        if stream.write_all(hdr.as_bytes()).is_err() {
            return;
        }
        let mut rem = send_len;
        let mut buf = vec![0u8; STREAM_BUF];
        while rem > 0 {
            let want = (rem as usize).min(buf.len());
            match file.read(&mut buf[..want]) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if stream.write_all(&buf[..n]).is_err() {
                        break;
                    }
                    rem -= n as u64;
                }
            }
        }
        let _ = stream.flush();
        last_activity_ms.store(now_epoch_ms(), Ordering::Relaxed);
        return;
    }

    // 5. Resumable Upload Status Query
    if method == "GET" && path == "/api/upload-status" {
        let uid = q_params.get("id").cloned().unwrap_or_default();
        let written = shared
            .lock()
            .ok()
            .and_then(|g| g.uploads.get(&uid).map(|u| u.bytes_written))
            .unwrap_or(0);
        let body = serde_json::json!({ "ok": true, "offset": written }).to_string();
        send_http_io(stream, "200 OK", "application/json", body.as_bytes(), &extra_refs);
        return;
    }

    // 6. Chunked & Resumable Streaming Upload (`POST /api/upload?id=&offset=&total=&name=`)
    if method == "POST" && path == "/api/upload" {
        let max_bytes = shared.lock().map(|g| g.max_bytes).unwrap_or(256 * 1024 * 1024);
        let uid = sanitize_id_token(q_params.get("id").map(|s| s.as_str()).unwrap_or("single"));
        let offset = q_params.get("offset").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        let total = q_params
            .get("total")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(offset.saturating_add(content_len));
        let fname = sanitize_filename(q_params.get("name").map(|s| s.as_str()).unwrap_or("mobile_upload.bin"));

        if total == 0 || total > max_bytes || offset.saturating_add(content_len) > max_bytes {
            send_http_io(
                stream,
                "413 Payload Too Large",
                "application/json",
                br#"{"ok":false,"error":"exceeds_size_limit"}"#,
                &extra_refs,
            );
            return;
        }

        let part_path = downloads_dir().join(format!(".{uid}.part"));
        let Ok(mut file) = OpenOptions::new().create(true).write(true).open(&part_path) else {
            send_http_io(stream, "500 Internal Server Error", "application/json", br#"{"ok":false,"error":"disk_open"}"#, &extra_refs);
            return;
        };
        if file.seek(SeekFrom::Start(offset)).is_err() {
            send_http_io(stream, "500 Internal Server Error", "application/json", br#"{"ok":false,"error":"disk_seek"}"#, &extra_refs);
            return;
        }

        // Stream initial buffered bytes + remaining socket bytes straight to disk (64 KB buffer -> zero RAM spike!)
        let already = &head_buf[header_end..];
        let mut remaining = content_len;
        let init_n = (already.len() as u64).min(remaining) as usize;
        if init_n > 0 {
            if file.write_all(&already[..init_n]).is_err() {
                return;
            }
            remaining -= init_n as u64;
        }
        let mut buf = vec![0u8; STREAM_BUF];
        while remaining > 0 {
            let want = (remaining as usize).min(buf.len());
            match stream.read(&mut buf[..want]) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if file.write_all(&buf[..n]).is_err() {
                        return;
                    }
                    remaining -= n as u64;
                }
            }
        }
        let _ = file.flush();
        drop(file);
        last_activity_ms.store(now_epoch_ms(), Ordering::Relaxed);

        let written_now = offset + (content_len - remaining);
        let done = written_now >= total && remaining == 0;
        if done {
            let final_path = unique_dest_path(&downloads_dir(), &fname);
            let _ = fs::rename(&part_path, &final_path);
            let final_name = final_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&fname)
                .to_string();
            if let Ok(mut g) = shared.lock() {
                g.uploads.remove(&uid);
                g.incoming_items.push(IncomingCompanionItem {
                    id: format!("mob-{}", generate_secure_hex(8)),
                    kind: CompanionItemKind::File,
                    title: final_name.clone(),
                    subtitle: format!("Received from phone ({:.1} MB)", total as f64 / 1_048_576.0),
                    file_path: Some(final_path),
                    text_payload: None,
                });
            }
            let body = serde_json::json!({ "ok": true, "done": true, "offset": written_now, "name": final_name }).to_string();
            send_http_io(stream, "200 OK", "application/json", body.as_bytes(), &extra_refs);
        } else {
            if let Ok(mut g) = shared.lock() {
                g.uploads.insert(
                    uid,
                    PartialUpload {
                        temp_path: part_path,
                        final_name: fname,
                        bytes_written: written_now,
                        total_bytes: total,
                        updated_at: Instant::now(),
                    },
                );
            }
            let body = serde_json::json!({ "ok": true, "done": false, "offset": written_now }).to_string();
            send_http_io(stream, "200 OK", "application/json", body.as_bytes(), &extra_refs);
        }
        return;
    }

    // 7. Send Text / Link from Phone (`POST /api/text`)
    if method == "POST" && path == "/api/text" {
        let body_bytes = read_small_body(stream, &head_buf[header_end..], content_len, 256 * 1024);
        let text = serde_json::from_slice::<serde_json::Value>(&body_bytes)
            .ok()
            .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(|s| s.trim().to_string()))
            .unwrap_or_else(|| String::from_utf8_lossy(&body_bytes).trim().to_string());
        if text.is_empty() {
            send_http_io(stream, "400 Bad Request", "application/json", br#"{"ok":false,"error":"empty"}"#, &extra_refs);
            return;
        }
        let is_link = text.starts_with("http://") || text.starts_with("https://");
        let preview: String = text.chars().take(60).collect();
        if let Ok(mut g) = shared.lock() {
            g.incoming_items.push(IncomingCompanionItem {
                id: format!("mob-{}", generate_secure_hex(8)),
                kind: if is_link { CompanionItemKind::Link } else { CompanionItemKind::Text },
                title: if is_link { "Link from Phone".into() } else { "Text from Phone".into() },
                subtitle: preview,
                file_path: None,
                text_payload: Some(text),
            });
        }
        send_http_io(stream, "200 OK", "application/json", br#"{"ok":true}"#, &extra_refs);
        return;
    }

    // 8. Manual Shared Clipboard (NEVER automatic — explicit Push / Pull only!)
    if method == "GET" && path == "/api/clipboard" {
        let clip = shared
            .lock()
            .map(|g| g.pc_clipboard_cache.clone())
            .unwrap_or_default();
        let body = serde_json::json!({ "ok": true, "text": clip }).to_string();
        send_http_io(stream, "200 OK", "application/json", body.as_bytes(), &extra_refs);
        return;
    }

    if method == "POST" && path == "/api/clipboard" {
        let body_bytes = read_small_body(stream, &head_buf[header_end..], content_len, 256 * 1024);
        let text = serde_json::from_slice::<serde_json::Value>(&body_bytes)
            .ok()
            .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(|s| s.to_string()))
            .unwrap_or_else(|| String::from_utf8_lossy(&body_bytes).to_string());
        if !text.trim().is_empty() {
            let preview: String = text.trim().chars().take(54).collect();
            if let Ok(mut g) = shared.lock() {
                g.clipboard_push_out = Some(text.clone());
                g.incoming_items.push(IncomingCompanionItem {
                    id: format!("mob-{}", generate_secure_hex(8)),
                    kind: CompanionItemKind::Clipboard,
                    title: "Phone Clipboard Pushed".into(),
                    subtitle: preview,
                    file_path: None,
                    text_payload: Some(text),
                });
            }
        }
        send_http_io(stream, "200 OK", "application/json", br#"{"ok":true}"#, &extra_refs);
        return;
    }

    // 9. Android Chrome Web Share Target (`POST /api/share-target`)
    if method == "POST" && path == "/api/share-target" {
        let max_bytes = shared.lock().map(|g| g.max_bytes).unwrap_or(256 * 1024 * 1024);
        let cap = (max_bytes as usize).min(64 * 1024 * 1024);
        let body_bytes = read_small_body(stream, &head_buf[header_end..], content_len, cap);
        handle_multipart_share(&content_type_hdr, &body_bytes, &shared);
        let mut redir = extra_refs;
        redir.push("Location: /?shared=1");
        send_http_io(stream, "303 See Other", "text/plain", b"Shared", &redir);
        return;
    }

    send_http_io(stream, "404 Not Found", "application/json", br#"{"ok":false,"error":"not_found"}"#, &extra_refs);
}

fn read_small_body<S: Read>(stream: &mut S, initial: &[u8], content_len: u64, cap: usize) -> Vec<u8> {
    let want = (content_len as usize).min(cap);
    let mut out = Vec::with_capacity(want.min(65536));
    let init_n = initial.len().min(want);
    out.extend_from_slice(&initial[..init_n]);
    let mut buf = [0u8; 8192];
    while out.len() < want {
        let need = (want - out.len()).min(buf.len());
        match stream.read(&mut buf[..need]) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    out
}

fn handle_multipart_share(content_type: &str, body: &[u8], shared: &Arc<Mutex<CompanionShared>>) {
    let Some(boundary) = content_type
        .split(';')
        .find_map(|p| p.trim().strip_prefix("boundary="))
        .map(|b| b.trim_matches('"'))
    else {
        return;
    };
    let delim = format!("--{boundary}").into_bytes();
    let mut pos = 0usize;
    let mut shared_text_parts = Vec::new();
    while let Some(rel) = find_bytes(&body[pos..], &delim) {
        let part_start = pos + rel + delim.len();
        if part_start + 2 > body.len() || &body[part_start..part_start + 2] == b"--" {
            break;
        }
        let body_start = if body[part_start..].starts_with(b"\r\n") {
            part_start + 2
        } else {
            part_start
        };
        let next_rel = find_bytes(&body[body_start..], &delim).unwrap_or(body.len() - body_start);
        let part = &body[body_start..body_start + next_rel];
        pos = body_start + next_rel;

        if let Some(hdr_end) = part.windows(4).position(|w| w == b"\r\n\r\n") {
            let hdr_str = String::from_utf8_lossy(&part[..hdr_end]);
            let mut payload = &part[hdr_end + 4..];
            if payload.ends_with(b"\r\n") {
                payload = &payload[..payload.len() - 2];
            }
            if let Some(fn_pos) = hdr_str.find("filename=\"") {
                let rest = &hdr_str[fn_pos + 10..];
                if let Some(q_end) = rest.find('"') {
                    let fname = sanitize_filename(&rest[..q_end]);
                    if !payload.is_empty() {
                        let dest = unique_dest_path(&downloads_dir(), &fname);
                        if fs::write(&dest, payload).is_ok() {
                            if let Ok(mut g) = shared.lock() {
                                g.incoming_items.push(IncomingCompanionItem {
                                    id: format!("mob-{}", generate_secure_hex(8)),
                                    kind: CompanionItemKind::File,
                                    title: fname,
                                    subtitle: "Shared via Mobile Share Sheet".into(),
                                    file_path: Some(dest),
                                    text_payload: None,
                                });
                            }
                        }
                    }
                }
            } else {
                let s = String::from_utf8_lossy(payload).trim().to_string();
                if !s.is_empty() {
                    shared_text_parts.push(s);
                }
            }
        }
    }
    if !shared_text_parts.is_empty() {
        let joined = shared_text_parts.join(" ");
        let is_link = joined.starts_with("http://") || joined.starts_with("https://");
        let preview: String = joined.chars().take(60).collect();
        if let Ok(mut g) = shared.lock() {
            g.incoming_items.push(IncomingCompanionItem {
                id: format!("mob-{}", generate_secure_hex(8)),
                kind: if is_link { CompanionItemKind::Link } else { CompanionItemKind::Text },
                title: if is_link { "Shared Link".into() } else { "Shared Text".into() },
                subtitle: preview,
                file_path: None,
                text_payload: Some(joined),
            });
        }
    }
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

fn parse_byte_range(hdr: Option<&str>, total: u64) -> (u64, u64, bool) {
    if total == 0 {
        return (0, 0, false);
    }
    let Some(h) = hdr else { return (0, total - 1, false) };
    let Some(spec) = h.strip_prefix("bytes=") else { return (0, total - 1, false) };
    let first = spec.split(',').next().unwrap_or("").trim();
    let Some((a, b)) = first.split_once('-') else { return (0, total - 1, false) };
    let start = a.trim().parse::<u64>().unwrap_or(0).min(total - 1);
    let end = if b.trim().is_empty() {
        total - 1
    } else {
        b.trim().parse::<u64>().unwrap_or(total - 1).min(total - 1)
    };
    if start > end {
        (0, total - 1, false)
    } else {
        (start, end, true)
    }
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(url_decode(k), url_decode(v));
        }
    }
    map
}

fn unique_dest_path(dir: &Path, safe_name: &str) -> PathBuf {
    let candidate = dir.join(safe_name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = Path::new(safe_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = Path::new(safe_name).extension().and_then(|s| s.to_str());
    for i in 1..1000 {
        let alt = match ext {
            Some(e) => format!("{stem}_{i}.{e}"),
            None => format!("{stem}_{i}"),
        };
        let p = dir.join(alt);
        if !p.exists() {
            return p;
        }
    }
    candidate
}

fn send_http_io<S: Write>(stream: &mut S, status: &str, ct: &str, body: &[u8], extra_hdrs: &[&str]) {
    let mut hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    for e in extra_hdrs {
        hdr.push_str(e);
        hdr.push_str("\r\n");
    }
    hdr.push_str("\r\n");
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn build_companion_pwa_html(fp16: &str) -> String {
    format!(
        r##"<!doctype html><html lang="en"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<meta name="theme-color" content="#0B0B0D"><link rel="manifest" href="/manifest.webmanifest">
<title>J.A.R.V.I.S. Companion</title>
<style>
:root{{--bg:#0B0B0D;--card:#141418;--blue:#0A84FF;--green:#30D158;--muted:rgba(255,255,255,.55)}}
*{{box-sizing:border-box}}body{{margin:0;background:var(--bg);color:#fff;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;padding:18px 16px 40px}}
.wrap{{max-width:460px;margin:0 auto;display:flex;flex-direction:column;gap:14px}}
.hdr{{display:flex;align-items:center;justify-content:space-between;padding:4px 2px}}
.title{{font-size:19px;font-weight:700;letter-spacing:-.02em}}.badge{{font-size:11px;color:var(--green);background:rgba(48,209,88,.14);padding:4px 10px;border-radius:999px}}
.card{{background:var(--card);border:1px solid rgba(255,255,255,.09);border-radius:20px;padding:16px}}
h3{{margin:0 0 10px;font-size:13px;text-transform:uppercase;letter-spacing:.05em;color:var(--muted)}}
.btn{{display:block;width:100%;border:0;border-radius:13px;padding:13px 14px;font-size:15px;font-weight:600;cursor:pointer;text-align:center;color:#fff;background:var(--blue);text-decoration:none}}
.btn.sec{{background:rgba(255,255,255,.1)}}.row{{display:flex;gap:8px}}
textarea{{width:100%;min-height:68px;background:rgba(255,255,255,.06);border:1px solid rgba(255,255,255,.1);border-radius:12px;color:#fff;padding:10px;font:inherit;font-size:14px;resize:vertical;margin-bottom:10px}}
input[type=file]{{display:none}}.st{{margin-top:10px;font-size:13px;color:var(--green);min-height:18px}}
.bar{{height:5px;border-radius:99px;background:rgba(255,255,255,.1);overflow:hidden;margin-top:8px;display:none}}
.bar>i{{display:block;height:100%;width:0;background:var(--blue);transition:width .12s}}
.item{{display:flex;align-items:center;justify-content:space-between;padding:10px 12px;background:rgba(255,255,255,.05);border-radius:12px;margin-top:8px;gap:10px}}
.item span{{font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.item a{{color:var(--blue);font-size:13px;font-weight:600;text-decoration:none;flex-shrink:0}}
.note{{font-size:11px;color:var(--muted);margin-top:8px;line-height:1.4}}
</style></head><body><div class="wrap">
<div class="hdr"><div class="title">J.A.R.V.I.S. Companion</div><div class="badge">HTTPS · {fp16}</div></div>
<div class="card"><h3>Send Files or Photos to PC</h3>
<label class="btn">Choose Files / Photos (iOS & Android)<input id="f" type="file" multiple></label>
<div class="bar" id="pbar"><i id="pfill"></i></div><div class="st" id="ust"></div>
<div class="note">Chunked & resumable LAN transfer (supports 100 MB+). On Android Chrome, install as an app to use the system Share Sheet; on iOS Safari, tap the button above.</div></div>
<div class="card"><h3>Send Text or Link</h3>
<textarea id="txt" placeholder="Paste a link or quick note to send to your PC notch..."></textarea>
<button class="btn sec" onclick="sendText()">Send to PC Notch</button><div class="st" id="tst"></div></div>
<div class="card"><h3>Shared Clipboard (Manual Only)</h3>
<div class="row"><button class="btn sec" onclick="pushClip()">Push Phone → PC</button><button class="btn sec" onclick="pullClip()">Pull PC → Phone</button></div>
<div class="st" id="cst"></div></div>
<div class="card"><h3>PC Dropzone Shelf</h3><div id="shelf"><div class="note">Loading shelf...</div></div></div>
</div><script>
if('serviceWorker' in navigator)navigator.serviceWorker.register('/sw.js').catch(()=>{{}});
const CHUNK=2*1024*1024;
document.getElementById('f').onchange=async(e)=>{{
  const st=document.getElementById('ust'),pb=document.getElementById('pbar'),pf=document.getElementById('pfill');
  for(const file of e.target.files){{
    pb.style.display='block';
    const uid=Math.random().toString(36).slice(2)+Date.now().toString(36);
    let off=0;
    while(off<file.size){{
      const slice=file.slice(off,Math.min(file.size,off+CHUNK));
      st.textContent='Sending '+file.name+' ('+Math.round(off/file.size*100)+'%)';
      const r=await fetch('/api/upload?id='+uid+'&offset='+off+'&total='+file.size+'&name='+encodeURIComponent(file.name),{{method:'POST',body:slice}});
      if(!r.ok){{st.textContent='Upload failed ('+r.status+')';return;}}
      const d=await r.json(); off=d.offset; pf.style.width=Math.round(off/file.size*100)+'%';
    }}
    st.textContent='Sent '+file.name+' to PC!'; pf.style.width='100%';
  }}
}};
async function sendText(){{
  const el=document.getElementById('txt'),st=document.getElementById('tst');
  if(!el.value.trim())return;
  const r=await fetch('/api/text',{{method:'POST',headers:{{'Content-Type':'application/json'}},body:JSON.stringify({{text:el.value}})}});
  st.textContent=r.ok?'Sent to PC Notch!':'Failed'; if(r.ok)el.value='';
}}
async function pushClip(){{
  const st=document.getElementById('cst');
  try{{const t=await navigator.clipboard.readText();if(!t){{st.textContent='Clipboard empty';return;}}
  const r=await fetch('/api/clipboard',{{method:'POST',headers:{{'Content-Type':'application/json'}},body:JSON.stringify({{text:t}})}});
  st.textContent=r.ok?'Pushed clipboard to PC!':'Failed';}}catch(e){{st.textContent='Clipboard access denied — paste in box above';}}
}}
async function pullClip(){{
  const st=document.getElementById('cst');
  const r=await fetch('/api/clipboard'); if(!r.ok)return;
  const d=await r.json(); if(!d.text){{st.textContent='PC clipboard empty';return;}}
  try{{await navigator.clipboard.writeText(d.text);st.textContent='Copied PC clipboard!';}}catch(e){{document.getElementById('txt').value=d.text;st.textContent='Pulled into text box above';}}
}}
async function loadShelf(){{
  const el=document.getElementById('shelf');
  const r=await fetch('/api/shelf'); if(!r.ok)return;
  const d=await r.json();
  if(!d.files||!d.files.length){{el.innerHTML='<div class="note">No files on PC Dropzone shelf yet.</div>';return;}}
  el.innerHTML=d.files.map(f=>'<div class="item"><span>'+f.name+' ('+(f.size/1048576).toFixed(1)+' MB)</span><a href="/api/download?idx='+f.idx+'" download>Pull</a></div>').join('');
}}
loadShelf();
</script></body></html>"##
    )
}

// ==================== LEGACY HTTP AIRDROP HANDLER (mobile_companion_v2 == false) ====================

fn handle_legacy_client(mut stream: TcpStream, shared: Arc<Mutex<CompanionShared>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut head_buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let header_end;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                head_buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = head_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
                if head_buf.len() > 32768 {
                    return;
                }
            }
        }
    }

    let head_str = String::from_utf8_lossy(&head_buf[..header_end]);
    let mut lines = head_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_path = parts.next().unwrap_or("/");

    let mut content_len: usize = 0;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }

    if method == "GET" && (raw_path == "/file" || raw_path == "/") {
        let fname = shared
            .lock()
            .ok()
            .and_then(|g| g.shared_file.clone())
            .and_then(|p| p.file_name().and_then(|s| s.to_str()).map(|s| s.to_string()))
            .unwrap_or_else(|| "No file selected".into());
        let html = format!(
            "<!doctype html><html><head><meta name='viewport' content='width=device-width,initial-scale=1'>\
            <title>JARVIS AirDrop</title><style>body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;\
            background:#0B0B0D;color:#fff;font-family:-apple-system,sans-serif;padding:20px}}.card{{background:#141418;border:1px solid rgba(255,255,255,.12);\
            border-radius:24px;padding:28px;max-width:340px;width:100%;text-align:center}}h2{{margin:0 0 8px;font-size:20px}}\
            p{{color:rgba(255,255,255,.65);font-size:14px;word-break:break-all;margin:0 0 22px}}a.btn{{display:block;background:#0A84FF;color:#fff;\
            text-decoration:none;font-weight:600;padding:14px;border-radius:14px;font-size:16px}}</style></head>\
            <body><div class='card'><h2>J.A.R.V.I.S AirDrop</h2><p>{fname}</p>\
            <a class='btn' href='/raw' download>Save to Device</a></div></body></html>"
        );
        send_http_plain(&mut stream, "200 OK", "text/html; charset=utf-8", html.as_bytes(), None, None);
        return;
    }

    if method == "GET" && raw_path == "/raw" {
        let path_opt = shared.lock().ok().and_then(|g| g.shared_file.clone());
        if let Some(p) = path_opt {
            if let Ok(bytes) = fs::read(&p) {
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("download.bin");
                let disp = format!("attachment; filename=\"{fname}\"");
                send_http_plain(&mut stream, "200 OK", "application/octet-stream", &bytes, Some(&disp), None);
                return;
            }
        }
        send_http_plain(&mut stream, "404 Not Found", "text/plain", b"No file shared", None, None);
        return;
    }

    if method == "GET" && raw_path == "/receive" {
        let html = "<!doctype html><html><head><meta name='viewport' content='width=device-width,initial-scale=1'>\
            <title>JARVIS AirDrop</title><style>body{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;\
            background:#0B0B0D;color:#fff;font-family:-apple-system,sans-serif;padding:20px}.card{background:#141418;border:1px solid rgba(255,255,255,.12);\
            border-radius:24px;padding:28px;max-width:340px;width:100%;text-align:center}h2{margin:0 0 8px;font-size:20px}\
            p{color:rgba(255,255,255,.65);font-size:14px;margin:0 0 20px}label{display:block;background:#0A84FF;color:#fff;font-weight:600;\
            padding:14px;border-radius:14px;font-size:16px;cursor:pointer}input{display:none}#st{margin-top:16px;font-size:14px;color:#30D158}</style></head>\
            <body><div class='card'><h2>Send to PC</h2><p>Select any photo, video, or file to AirDrop straight to J.A.R.V.I.S.</p>\
            <label>Choose File<input id='f' type='file' multiple></label><div id='st'></div></div>\
            <script>document.getElementById('f').onchange=async(e)=>{const st=document.getElementById('st');\
            for(const file of e.target.files){st.textContent='Sending '+file.name+'...';\
            const r=await fetch('/upload?name='+encodeURIComponent(file.name),{method:'POST',body:file});\
            st.textContent=r.ok?('Sent '+file.name+'!'):'Upload failed';}};</script></body></html>";
        send_http_plain(&mut stream, "200 OK", "text/html; charset=utf-8", html.as_bytes(), None, None);
        return;
    }

    if method == "POST" && raw_path.starts_with("/upload") {
        if content_len == 0 || content_len > 128 * 1024 * 1024 {
            send_http_plain(&mut stream, "400 Bad Request", "text/plain", b"Invalid size", None, None);
            return;
        }
        let mut body = Vec::with_capacity(content_len);
        body.extend_from_slice(&head_buf[header_end..]);
        while body.len() < content_len {
            let mut b = [0u8; 8192];
            match stream.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(n) => body.extend_from_slice(&b[..n]),
            }
        }
        body.truncate(content_len);

        let raw_name = raw_path
            .split("name=")
            .nth(1)
            .unwrap_or("airdrop_file.bin");
        let safe_name = sanitize_filename(&url_decode(raw_name));
        let dest = downloads_dir().join(&safe_name);
        if fs::write(&dest, &body).is_ok() {
            if let Ok(mut g) = shared.lock() {
                g.received_legacy.push(safe_name);
            }
            send_http_plain(&mut stream, "200 OK", "text/plain", b"OK", None, None);
        } else {
            send_http_plain(&mut stream, "500 Internal Server Error", "text/plain", b"Save failed", None, None);
        }
        return;
    }

    send_http_plain(&mut stream, "404 Not Found", "text/plain", b"Not Found", None, None);
}

fn send_http_plain(
    stream: &mut TcpStream,
    status: &str,
    ct: &str,
    body: &[u8],
    extra_disp: Option<&str>,
    extra_hdr: Option<&str>,
) {
    let mut hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(d) = extra_disp {
        hdr.push_str(&format!("Content-Disposition: {d}\r\n"));
    }
    if let Some(e) = extra_hdr {
        hdr.push_str(&format!("{e}\r\n"));
    }
    hdr.push_str("\r\n");
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn sanitize_id_token(s: &str) -> String {
    let clean: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(40)
        .collect();
    if clean.is_empty() { "up".into() } else { clean }
}

fn sanitize_filename(s: &str) -> String {
    let base = Path::new(s)
        .file_name()
        .and_then(|x| x.to_str())
        .unwrap_or("airdrop.bin");
    let clean: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' })
        .collect();
    if clean.is_empty() { "airdrop.bin".into() } else { clean }
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct MemStream {
        rx: Cursor<Vec<u8>>,
        tx: Vec<u8>,
    }

    impl MemStream {
        fn new(req: Vec<u8>) -> Self {
            Self { rx: Cursor::new(req), tx: Vec::new() }
        }
        fn resp_str(&self) -> String {
            String::from_utf8_lossy(&self.tx).to_string()
        }
    }

    impl Read for MemStream {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.rx.read(buf)
        }
    }

    impl Write for MemStream {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.tx.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn unpaired_device_rejected_and_one_time_pairing_token_consumed() {
        let shared = Arc::new(Mutex::new(CompanionShared::new(256)));
        let act = Arc::new(AtomicU64::new(now_epoch_ms()));

        // 1. Unpaired device gets 401 on EVERY route
        let mut s_unauth = MemStream::new(b"GET /api/shelf HTTP/1.1\r\nHost: x\r\n\r\n".to_vec());
        handle_v2_http_io(&mut s_unauth, Arc::clone(&shared), Arc::clone(&act));
        assert!(s_unauth.resp_str().starts_with("HTTP/1.1 401 Unauthorized"));

        // 2. Mint one-time pairing token & pair -> 200 OK + HttpOnly Secure session cookie
        let tok = shared.lock().unwrap().mint_pairing_token();
        let req = format!("GET /?t={tok} HTTP/1.1\r\nHost: x\r\n\r\n");
        let mut s_pair = MemStream::new(req.into_bytes());
        handle_v2_http_io(&mut s_pair, Arc::clone(&shared), Arc::clone(&act));
        let resp = s_pair.resp_str();
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.contains("Set-Cookie: jarvis_sid="));
        assert!(resp.contains("HttpOnly; Secure; SameSite=Strict"));

        // 3. Replaying the exact same one-time pairing token must fail with 401!
        let req2 = format!("GET /?t={tok} HTTP/1.1\r\nHost: x\r\n\r\n");
        let mut s_replay = MemStream::new(req2.into_bytes());
        handle_v2_http_io(&mut s_replay, Arc::clone(&shared), Arc::clone(&act));
        assert!(s_replay.resp_str().starts_with("HTTP/1.1 401 Unauthorized"));
    }

    #[test]
    fn chunked_resumable_upload_size_cap_and_range_download_100mb() {
        let shared = Arc::new(Mutex::new(CompanionShared::new(128)));
        let act = Arc::new(AtomicU64::new(now_epoch_ms()));
        let tok = shared.lock().unwrap().mint_pairing_token();
        let sid = shared.lock().unwrap().redeem_pairing_token(&tok).unwrap();

        // 1. Size cap enforcement (> 128 MB rejected with 413)
        let oversized = format!(
            "POST /api/upload?id=big&offset=0&total={}&name=huge.bin HTTP/1.1\r\nCookie: jarvis_sid={sid}\r\nContent-Length: 4\r\n\r\ntest",
            200u64 * 1024 * 1024
        );
        let mut s_cap = MemStream::new(oversized.into_bytes());
        handle_v2_http_io(&mut s_cap, Arc::clone(&shared), Arc::clone(&act));
        assert!(s_cap.resp_str().starts_with("HTTP/1.1 413 Payload Too Large"));

        // 2. Real 100 MB chunked resumable upload (10 x 10 MB chunks) + 100 MB Range download!
        let total_size: u64 = 100 * 1024 * 1024;
        let chunk_sz: usize = 10 * 1024 * 1024;
        let uid = format!("test100mb_{}", now_epoch_ms());
        let chunk_data = vec![0x5Au8; chunk_sz];

        for i in 0..10u64 {
            let off = i * (chunk_sz as u64);
            let mut req = format!(
                "POST /api/upload?id={uid}&offset={off}&total={total_size}&name={uid}.bin HTTP/1.1\r\n\
                Authorization: Bearer {sid}\r\nContent-Length: {chunk_sz}\r\n\r\n"
            )
            .into_bytes();
            req.extend_from_slice(&chunk_data);
            let mut s = MemStream::new(req);
            handle_v2_http_io(&mut s, Arc::clone(&shared), Arc::clone(&act));
            let r = s.resp_str();
            assert!(r.starts_with("HTTP/1.1 200 OK"), "chunk {i} failed: {r}");
        }

        // Verify incoming Live Activity item & exact 100 MB on disk
        let item = shared.lock().unwrap().incoming_items.pop().expect("incoming file item");
        assert_eq!(item.kind, CompanionItemKind::File);
        let saved_path = item.file_path.expect("saved file path");
        assert_eq!(fs::metadata(&saved_path).unwrap().len(), total_size);

        // Add saved 100 MB file to Dropzone shelf and verify Range download (last 1 MB -> 206 Partial Content)
        shared.lock().unwrap().shared_file = Some(saved_path.clone());
        let range_start = total_size - (1024 * 1024);
        let dl_req = format!(
            "GET /api/download?idx=0 HTTP/1.1\r\nCookie: jarvis_sid={sid}\r\nRange: bytes={range_start}-\r\n\r\n"
        );
        let mut s_dl = MemStream::new(dl_req.into_bytes());
        handle_v2_http_io(&mut s_dl, Arc::clone(&shared), Arc::clone(&act));
        let hdr_end = s_dl.tx.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let hdr = String::from_utf8_lossy(&s_dl.tx[..hdr_end]);
        assert!(hdr.starts_with("HTTP/1.1 206 Partial Content"), "hdr={hdr}");
        let body = &s_dl.tx[hdr_end + 4..];
        assert_eq!(body.len(), 1024 * 1024);
        assert!(body.iter().all(|&b| b == 0x5A));

        // Cleanup 100 MB test artifact
        let _ = fs::remove_file(&saved_path);
    }

    #[test]
    fn self_signed_tls_cert_and_fingerprint_generated_cleanly() {
        let (_cfg, fp) = build_self_signed_tls("192.168.1.42").expect("self-signed TLS cert");
        assert_eq!(fp.len(), 64, "SHA-256 hex fingerprint must be 64 chars");
    }
}
