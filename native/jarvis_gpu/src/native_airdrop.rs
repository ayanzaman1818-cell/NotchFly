//! Pure-Rust Two-Way Local Wi-Fi QR AirDrop Server (Send to iPad/iPhone & Receive from Mobile).
//! Zero Python, zero external web server — serves a sleek Apple dark-glass mobile page over LAN
//! and encodes a razor-sharp QR matrix rendered natively in Direct2D.

#![allow(dead_code)]

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use qrcode::{Color, QrCode};

#[derive(Clone, Debug, Default)]
pub struct QrCard {
    pub active: bool,
    pub url: String,
    pub label: String,
    pub sub: String,
    pub dim: usize,
    pub modules: Vec<u8>,
}

pub struct AirDropServer {
    port: u16,
    shared_file: Arc<Mutex<Option<PathBuf>>>,
    received_events: Arc<Mutex<Vec<String>>>,
}

impl AirDropServer {
    pub fn start() -> Self {
        let shared_file: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
        let received_events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

        let mut bound = None;
        let mut port = 18769u16;
        for p in 18769..=18776 {
            if let Ok(l) = TcpListener::bind(("0.0.0.0", p)) {
                port = p;
                bound = Some(l);
                break;
            }
        }

        if let Some(listener) = bound {
            let sf = Arc::clone(&shared_file);
            let rx = Arc::clone(&received_events);
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let sf_c = Arc::clone(&sf);
                    let rx_c = Arc::clone(&rx);
                    thread::spawn(move || handle_client(stream, sf_c, rx_c));
                }
            });
        }

        Self {
            port,
            shared_file,
            received_events,
        }
    }

    pub fn lan_base_url(&self) -> String {
        let ip = detect_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());
        format!("http://{ip}:{}", self.port)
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
        if let Ok(mut g) = self.shared_file.lock() {
            *g = Some(p);
        }
        let url = format!("{}/file", self.lan_base_url());
        build_qr_card(url, fname, "Scan on iPad / iPhone (same Wi-Fi)".into())
    }

    pub fn make_receive_qr(&self) -> Option<QrCard> {
        let url = format!("{}/receive", self.lan_base_url());
        build_qr_card(
            url,
            "Receive via AirDrop".into(),
            "Scan to send photos or files to PC".into(),
        )
    }

    pub fn pop_received(&self) -> Option<String> {
        self.received_events.lock().ok().and_then(|mut g| {
            if g.is_empty() {
                None
            } else {
                Some(g.remove(0))
            }
        })
    }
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

fn handle_client(
    mut stream: TcpStream,
    shared_file: Arc<Mutex<Option<PathBuf>>>,
    received_events: Arc<Mutex<Vec<String>>>,
) {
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
        let fname = shared_file
            .lock()
            .ok()
            .and_then(|g| g.clone())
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
        send_response(&mut stream, "200 OK", "text/html; charset=utf-8", html.as_bytes(), None);
        return;
    }

    if method == "GET" && raw_path == "/raw" {
        let path_opt = shared_file.lock().ok().and_then(|g| g.clone());
        if let Some(p) = path_opt {
            if let Ok(bytes) = fs::read(&p) {
                let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("download.bin");
                let disp = format!("attachment; filename=\"{fname}\"");
                send_response(&mut stream, "200 OK", "application/octet-stream", &bytes, Some(&disp));
                return;
            }
        }
        send_response(&mut stream, "404 Not Found", "text/plain", b"No file shared", None);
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
        send_response(&mut stream, "200 OK", "text/html; charset=utf-8", html.as_bytes(), None);
        return;
    }

    if method == "POST" && raw_path.starts_with("/upload") {
        if content_len == 0 || content_len > 128 * 1024 * 1024 {
            send_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid size", None);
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
            if let Ok(mut g) = received_events.lock() {
                g.push(safe_name);
            }
            send_response(&mut stream, "200 OK", "text/plain", b"OK", None);
        } else {
            send_response(&mut stream, "500 Internal Server Error", "text/plain", b"Save failed", None);
        }
        return;
    }

    send_response(&mut stream, "404 Not Found", "text/plain", b"Not Found", None);
}

fn send_response(stream: &mut TcpStream, status: &str, ct: &str, body: &[u8], extra_disp: Option<&str>) {
    let mut hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(d) = extra_disp {
        hdr.push_str(&format!("Content-Disposition: {d}\r\n"));
    }
    hdr.push_str("\r\n");
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body);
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
