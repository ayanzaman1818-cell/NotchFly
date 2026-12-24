//! Zero-dependency native Windows HTTPS client via `winhttp.dll` (OS TLS 1.3, 0 extra crates).
//! Used by Apple Music Live Lyrics (LRCLIB) and VoiceOS Groq Whisper transcription.

#![allow(dead_code)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

type HINTERNET = *mut c_void;

const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        proxy_bypass: *const u16,
        flags: u32,
    ) -> HINTERNET;
    fn WinHttpConnect(session: HINTERNET, server: *const u16, port: u16, reserved: u32) -> HINTERNET;
    fn WinHttpOpenRequest(
        connect: HINTERNET,
        verb: *const u16,
        object_name: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
    ) -> HINTERNET;
    fn WinHttpSetTimeouts(
        handle: HINTERNET,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpAddRequestHeaders(
        request: HINTERNET,
        headers: *const u16,
        headers_len: u32,
        modifiers: u32,
    ) -> i32;
    fn WinHttpSendRequest(
        request: HINTERNET,
        headers: *const u16,
        headers_len: u32,
        optional: *const c_void,
        optional_len: u32,
        total_len: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: HINTERNET, reserved: *mut c_void) -> i32;
    fn WinHttpQueryDataAvailable(request: HINTERNET, bytes_avail: *mut u32) -> i32;
    fn WinHttpReadData(
        request: HINTERNET,
        buffer: *mut c_void,
        to_read: u32,
        bytes_read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(handle: HINTERNET) -> i32;
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn https_request(
    host: &str,
    path: &str,
    verb: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout_ms: i32,
) -> Option<Vec<u8>> {
    unsafe {
        let agent = wide_z("JARVIS-Notch/3.0");
        let h_sess = WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0);
        if h_sess.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(h_sess, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let w_host = wide_z(host);
        let h_conn = WinHttpConnect(h_sess, w_host.as_ptr(), 443, 0);
        if h_conn.is_null() {
            WinHttpCloseHandle(h_sess);
            return None;
        }

        let w_verb = wide_z(verb);
        let w_path = wide_z(path);
        let h_req = WinHttpOpenRequest(
            h_conn,
            w_verb.as_ptr(),
            w_path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        );
        if h_req.is_null() {
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_sess);
            return None;
        }

        for &(k, v) in headers {
            let line = wide_z(&format!("{k}: {v}\r\n"));
            let _ = WinHttpAddRequestHeaders(
                h_req,
                line.as_ptr(),
                (line.len() - 1) as u32,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }

        let (opt_ptr, opt_len) = match body {
            Some(b) if !b.is_empty() => (b.as_ptr() as *const c_void, b.len() as u32),
            _ => (null(), 0),
        };

        let ok = WinHttpSendRequest(h_req, null(), 0, opt_ptr, opt_len, opt_len, 0) != 0
            && WinHttpReceiveResponse(h_req, null_mut()) != 0;

        let mut out = Vec::new();
        if ok {
            let mut avail: u32 = 0;
            while WinHttpQueryDataAvailable(h_req, &mut avail) != 0 && avail > 0 {
                let chunk = avail.min(65536) as usize;
                let mut buf = vec![0u8; chunk];
                let mut read: u32 = 0;
                if WinHttpReadData(h_req, buf.as_mut_ptr() as *mut c_void, chunk as u32, &mut read) == 0
                    || read == 0
                {
                    break;
                }
                out.extend_from_slice(&buf[..read as usize]);
                if out.len() > 2 * 1024 * 1024 {
                    break;
                }
            }
        }

        WinHttpCloseHandle(h_req);
        WinHttpCloseHandle(h_conn);
        WinHttpCloseHandle(h_sess);

        if ok && !out.is_empty() {
            Some(out)
        } else {
            None
        }
    }
}

pub fn https_get(host: &str, path: &str, timeout_ms: i32) -> Option<Vec<u8>> {
    https_request(host, path, "GET", &[("Accept", "application/json")], None, timeout_ms)
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
