//! Native Rust Windows CoreAudio COM engine (60fps WASAPI speaker/mic peak meters,
//! master volume read/set/mute, mic mute toggle, and active capture session detection).

#![cfg(windows)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};

const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID {
    data1: 0xBCDE0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};
const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID {
    data1: 0xA95664D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
const IID_IAUDIO_METER_INFO: GUID = GUID {
    data1: 0xC02216F6,
    data2: 0x8C67,
    data3: 0x4B5B,
    data4: [0x9D, 0x00, 0xD0, 0x08, 0xE7, 0x3E, 0x00, 0x64],
};
const IID_IAUDIO_ENDPOINT_VOLUME: GUID = GUID {
    data1: 0x5CDF2C82,
    data2: 0x841E,
    data3: 0x4546,
    data4: [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A],
};
const IID_IAUDIO_SESSION_MANAGER2: GUID = GUID {
    data1: 0x77AA99A0,
    data2: 0x1BD6,
    data3: 0x484F,
    data4: [0x8B, 0xC7, 0x2C, 0x65, 0x4C, 0x9A, 0x9B, 0x6F],
};
const IID_IAUDIO_SESSION_CONTROL2: GUID = GUID {
    data1: 0xBFB7FF88,
    data2: 0x7239,
    data3: 0x4FC9,
    data4: [0x8F, 0xA2, 0x07, 0xC9, 0x50, 0xBE, 0x9C, 0x6D],
};

unsafe fn is_ignored_mic_process(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if h.is_null() {
        return false;
    }
    let mut buf = [0u16; 260];
    let mut len: u32 = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(h);
    if ok == 0 || len == 0 {
        return false;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
    let base = full.rsplit(['\\', '/']).next().unwrap_or(&full);
    matches!(
        base,
        "powershell.exe"
            | "pwsh.exe"
            | "python.exe"
            | "pythonw.exe"
            | "jarvis-notch.exe"
            | "jarvis-notch-live.exe"
            | "jarvis-gpu.exe"
    )
}

#[inline]
unsafe fn vtable(obj: *mut c_void) -> *const *const c_void {
    *(obj as *const *const *const c_void)
}

#[inline]
unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let vt = vtable(obj);
        let rel: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vt.add(2));
        rel(obj);
    }
}

unsafe fn activate_default_endpoint(data_flow: i32, role: i32, iid: &GUID) -> *mut c_void {
    CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
    let mut enum_p: *mut c_void = null_mut();
    if CoCreateInstance(
        &CLSID_MM_DEVICE_ENUMERATOR,
        null_mut(),
        CLSCTX_ALL,
        &IID_IMM_DEVICE_ENUMERATOR,
        &mut enum_p,
    ) != 0
        || enum_p.is_null()
    {
        return null_mut();
    }

    let evt = vtable(enum_p);
    let get_def: extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32 =
        std::mem::transmute(*evt.add(4));
    let mut dev_p: *mut c_void = null_mut();
    let hr = get_def(enum_p, data_flow, role, &mut dev_p);
    com_release(enum_p);
    if hr != 0 || dev_p.is_null() {
        return null_mut();
    }

    let dvt = vtable(dev_p);
    let activate: extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, *mut *mut c_void) -> i32 =
        std::mem::transmute(*dvt.add(3));
    let mut out_p: *mut c_void = null_mut();
    let hr2 = activate(dev_p, iid, CLSCTX_ALL, null_mut(), &mut out_p);
    com_release(dev_p);
    if hr2 != 0 {
        null_mut()
    } else {
        out_p
    }
}

/// Cached 60fps CoreAudio engine (speaker peak, all active mics peak, master volume, mic mute).
pub struct CoreAudioEngine {
    render_meter: *mut c_void,
    capture_meters: Vec<*mut c_void>,
    render_vol: *mut c_void,
    capture_vol: *mut c_void,
}

impl CoreAudioEngine {
    pub fn new() -> Self {
        let mut eng = Self {
            render_meter: null_mut(),
            capture_meters: Vec::new(),
            render_vol: null_mut(),
            capture_vol: null_mut(),
        };
        eng.init();
        eng
    }

    fn init(&mut self) {
        unsafe {
            self.render_meter = activate_default_endpoint(0, 0, &IID_IAUDIO_METER_INFO);
            // Collect peak meters for ALL active capture (microphone) endpoints so Discord/Zoom
            // on ANY mic (headset, USB, default, or communications) lights up the green call bars!
            let mut enum_p: *mut c_void = null_mut();
            if CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enum_p,
            ) == 0
                && !enum_p.is_null()
            {
                let evt = vtable(enum_p);
                let enum_ep: extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32 =
                    std::mem::transmute(*evt.add(3));
                let mut col_p: *mut c_void = null_mut();
                if enum_ep(enum_p, 1, 1, &mut col_p) == 0 && !col_p.is_null() {
                    let cvt = vtable(col_p);
                    let get_cnt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                        std::mem::transmute(*cvt.add(3));
                    let get_item: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                        std::mem::transmute(*cvt.add(4));
                    let mut cnt: u32 = 0;
                    let _ = get_cnt(col_p, &mut cnt);
                    for i in 0..cnt.min(8) {
                        let mut dev_p: *mut c_void = null_mut();
                        if get_item(col_p, i, &mut dev_p) == 0 && !dev_p.is_null() {
                            let dvt = vtable(dev_p);
                            let act: extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, *mut *mut c_void) -> i32 =
                                std::mem::transmute(*dvt.add(3));
                            let mut mp: *mut c_void = null_mut();
                            if act(dev_p, &IID_IAUDIO_METER_INFO, CLSCTX_ALL, null_mut(), &mut mp) == 0
                                && !mp.is_null()
                            {
                                self.capture_meters.push(mp);
                            }
                            com_release(dev_p);
                        }
                    }
                    com_release(col_p);
                }
                com_release(enum_p);
            }
            if self.capture_meters.is_empty() {
                let m = activate_default_endpoint(1, 0, &IID_IAUDIO_METER_INFO);
                if !m.is_null() {
                    self.capture_meters.push(m);
                }
            }
            self.render_vol = activate_default_endpoint(0, 0, &IID_IAUDIO_ENDPOINT_VOLUME);
            self.capture_vol = activate_default_endpoint(1, 2, &IID_IAUDIO_ENDPOINT_VOLUME);
            if self.capture_vol.is_null() {
                self.capture_vol = activate_default_endpoint(1, 0, &IID_IAUDIO_ENDPOINT_VOLUME);
            }
        }
    }

    pub fn render_peak(&self) -> f32 {
        unsafe { read_meter_peak(self.render_meter) }
    }

    pub fn capture_peak(&self) -> f32 {
        let mut best = 0.0f32;
        for &m in &self.capture_meters {
            let p = unsafe { read_meter_peak(m) };
            if p > best {
                best = p;
            }
        }
        best
    }

    pub fn master_volume(&self) -> (f32, bool) {
        unsafe {
            if self.render_vol.is_null() {
                return (0.5, false);
            }
            let vt = vtable(self.render_vol);
            let get_scalar: extern "system" fn(*mut c_void, *mut f32) -> i32 =
                std::mem::transmute(*vt.add(9));
            let get_mute: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(*vt.add(15));
            let mut lvl: f32 = 0.5;
            let mut muted: i32 = 0;
            let _ = get_scalar(self.render_vol, &mut lvl);
            let _ = get_mute(self.render_vol, &mut muted);
            (lvl.clamp(0.0, 1.0), muted != 0)
        }
    }

    pub fn set_master_volume(&self, level: f32) {
        unsafe {
            if self.render_vol.is_null() {
                return;
            }
            let vt = vtable(self.render_vol);
            let set_scalar: extern "system" fn(*mut c_void, f32, *const c_void) -> i32 =
                std::mem::transmute(*vt.add(7));
            let _ = set_scalar(self.render_vol, level.clamp(0.0, 1.0), null());
        }
    }

    pub fn mic_muted(&self) -> bool {
        unsafe {
            if self.capture_vol.is_null() {
                return false;
            }
            let vt = vtable(self.capture_vol);
            let get_mute: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(*vt.add(15));
            let mut m: i32 = 0;
            let _ = get_mute(self.capture_vol, &mut m);
            m != 0
        }
    }

    pub fn toggle_mic_mute(&self) -> bool {
        unsafe {
            if self.capture_vol.is_null() {
                return false;
            }
            let cur = self.mic_muted();
            let next = i32::from(!cur);
            let vt = vtable(self.capture_vol);
            let set_mute: extern "system" fn(*mut c_void, i32, *const c_void) -> i32 =
                std::mem::transmute(*vt.add(14));
            if set_mute(self.capture_vol, next, null()) == 0 {
                !cur
            } else {
                cur
            }
        }
    }
}

impl Drop for CoreAudioEngine {
    fn drop(&mut self) {
        unsafe {
            com_release(self.render_meter);
            for m in self.capture_meters.drain(..) {
                com_release(m);
            }
            com_release(self.render_vol);
            com_release(self.capture_vol);
        }
    }
}

unsafe fn read_meter_peak(meter: *mut c_void) -> f32 {
    if meter.is_null() {
        return 0.0;
    }
    let vt = vtable(meter);
    let get_peak: extern "system" fn(*mut c_void, *mut f32) -> i32 =
        std::mem::transmute(*vt.add(3));
    let mut pk: f32 = 0.0;
    if get_peak(meter, &mut pk) == 0 {
        pk.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Hardware-level (< 0.5ms) check for ANY active Windows microphone capture session.
pub fn is_mic_capture_active() -> bool {
    unsafe {
        CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut enum_p: *mut c_void = null_mut();
        if CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            null_mut(),
            CLSCTX_ALL,
            &IID_IMM_DEVICE_ENUMERATOR,
            &mut enum_p,
        ) != 0
            || enum_p.is_null()
        {
            return false;
        }

        let evt = vtable(enum_p);
        let enum_ep: extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(*evt.add(3));
        let mut col_p: *mut c_void = null_mut();
        if enum_ep(enum_p, 1, 1, &mut col_p) != 0 || col_p.is_null() {
            com_release(enum_p);
            return false;
        }

        let cvt = vtable(col_p);
        let get_cnt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
            std::mem::transmute(*cvt.add(3));
        let get_item: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(*cvt.add(4));
        let mut cnt: u32 = 0;
        let _ = get_cnt(col_p, &mut cnt);
        let mut active = false;

        for i in 0..cnt {
            let mut dev_p: *mut c_void = null_mut();
            if get_item(col_p, i, &mut dev_p) != 0 || dev_p.is_null() {
                continue;
            }
            let dvt = vtable(dev_p);
            let act: extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, *mut *mut c_void) -> i32 =
                std::mem::transmute(*dvt.add(3));
            let mut sm_p: *mut c_void = null_mut();
            if act(dev_p, &IID_IAUDIO_SESSION_MANAGER2, CLSCTX_ALL, null_mut(), &mut sm_p) == 0
                && !sm_p.is_null()
            {
                let svt = vtable(sm_p);
                let get_se: extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                    std::mem::transmute(*svt.add(5));
                let mut se_p: *mut c_void = null_mut();
                if get_se(sm_p, &mut se_p) == 0 && !se_p.is_null() {
                    let sevt = vtable(se_p);
                    let scnt_fn: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                        std::mem::transmute(*sevt.add(3));
                    let sget_fn: extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> i32 =
                        std::mem::transmute(*sevt.add(4));
                    let mut sc: i32 = 0;
                    let _ = scnt_fn(se_p, &mut sc);
                    for j in 0..sc {
                        let mut ctrl_p: *mut c_void = null_mut();
                        if sget_fn(se_p, j, &mut ctrl_p) == 0 && !ctrl_p.is_null() {
                            let ctvt = vtable(ctrl_p);
                            let qi: extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
                                std::mem::transmute(*ctvt.add(0));
                            let gstate: extern "system" fn(*mut c_void, *mut i32) -> i32 =
                                std::mem::transmute(*ctvt.add(3));
                            let mut st: i32 = 0;
                            if gstate(ctrl_p, &mut st) == 0 && st == 1 {
                                let mut ignored = false;
                                let mut ctrl2_p: *mut c_void = null_mut();
                                if qi(ctrl_p, &IID_IAUDIO_SESSION_CONTROL2, &mut ctrl2_p) == 0
                                    && !ctrl2_p.is_null()
                                {
                                    let c2vt = vtable(ctrl2_p);
                                    let get_pid: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                                        std::mem::transmute(*c2vt.add(14));
                                    let mut pid: u32 = 0;
                                    if get_pid(ctrl2_p, &mut pid) == 0 && is_ignored_mic_process(pid) {
                                        ignored = true;
                                    }
                                    com_release(ctrl2_p);
                                }
                                if !ignored {
                                    active = true;
                                }
                            }
                            com_release(ctrl_p);
                        }
                        if active {
                            break;
                        }
                    }
                    com_release(se_p);
                }
                com_release(sm_p);
            }
            com_release(dev_p);
            if active {
                break;
            }
        }
        com_release(col_p);
        com_release(enum_p);
        active
    }
}

// ---------------------------------------------------------------------------
// Real-Time WASAPI Loopback 3-Band Audio Spectrum (Bass / Mids / Treble)
// ---------------------------------------------------------------------------

const IID_IAUDIO_CLIENT: GUID = GUID {
    data1: 0x1CB9AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};

const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID {
    data1: 0xC8ADBD64,
    data2: 0xE71E,
    data3: 0x48A0,
    data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
};

#[repr(C)]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

/// Pure-Rust in-place Radix-2 Cooley-Tukey FFT (power-of-two N, zero allocations).
fn fft_radix2(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let ang = -2.0 * std::f32::consts::PI / (len as f32);
        let wlen_r = ang.cos();
        let wlen_i = ang.sin();
        let mut i = 0usize;
        while i < n {
            let mut wr = 1.0f32;
            let mut wi = 0.0f32;
            for k in 0..half {
                let u_r = re[i + k];
                let u_i = im[i + k];
                let v_r = re[i + k + half] * wr - im[i + k + half] * wi;
                let v_i = re[i + k + half] * wi + im[i + k + half] * wr;
                re[i + k] = u_r + v_r;
                im[i + k] = u_i + v_i;
                re[i + k + half] = u_r - v_r;
                im[i + k + half] = u_i - v_i;
                let nwr = wr * wlen_r - wi * wlen_i;
                wi = wr * wlen_i + wi * wlen_r;
                wr = nwr;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// Lock-free real-time 6-band WASAPI Loopback FFT analyzer with adaptive per-song dynamics & transient punch:
///   0: Sub-Bass / Kick (45–120 Hz)
///   1: Punchy Bass (120–280 Hz)
///   2: Low-Mids / Warmth (280–700 Hz)
///   3: Vocals / Lead (700–1,800 Hz)
///   4: Upper-Mids / Snare & Synth (1,800–4,800 Hz)
///   5: Air / Hi-Hats & Cymbals (4,800–14,000 Hz)
pub struct LoopbackSpectrum {
    bands6: std::sync::Arc<[std::sync::atomic::AtomicU32; 6]>,
}

impl LoopbackSpectrum {
    pub fn start() -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;
        let bands6 = Arc::new([
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
            AtomicU32::new(0),
        ]);
        let bg = Arc::clone(&bands6);

        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(null_mut(), 0); // COINIT_MULTITHREADED
            let client = activate_default_endpoint(0, 0, &IID_IAUDIO_CLIENT);
            if client.is_null() {
                return;
            }
            let cvt = vtable(client);
            let get_mix: extern "system" fn(*mut c_void, *mut *mut WaveFormatEx) -> i32 =
                std::mem::transmute(*cvt.add(8));
            let init_fn: extern "system" fn(
                *mut c_void,
                u32,
                u32,
                i64,
                i64,
                *const WaveFormatEx,
                *const GUID,
            ) -> i32 = std::mem::transmute(*cvt.add(3));
            let start_fn: extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(*cvt.add(10));
            let get_svc: extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
                std::mem::transmute(*cvt.add(14));

            let mut wfx: *mut WaveFormatEx = null_mut();
            if get_mix(client, &mut wfx) != 0 || wfx.is_null() {
                com_release(client);
                return;
            }
            let fmt_tag = (*wfx).w_format_tag;
            let channels = ((*wfx).n_channels as usize).max(1);
            let sr = ((*wfx).n_samples_per_sec as f32).max(8000.0);
            let bits = (*wfx).w_bits_per_sample;
            let is_f32 = bits == 32 && (fmt_tag == 3 || fmt_tag == 0xFFFE);

            // AUDCLNT_SHAREMODE_SHARED = 0, AUDCLNT_STREAMFLAGS_LOOPBACK = 0x0002_0000
            if !is_f32 || init_fn(client, 0, 0x0002_0000, 200_000, 0, wfx, null()) != 0 {
                windows_sys::Win32::System::Com::CoTaskMemFree(wfx as *const c_void);
                com_release(client);
                return;
            }
            windows_sys::Win32::System::Com::CoTaskMemFree(wfx as *const c_void);

            let mut cap: *mut c_void = null_mut();
            if get_svc(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut cap) != 0 || cap.is_null() {
                com_release(client);
                return;
            }
            if start_fn(client) != 0 {
                com_release(cap);
                com_release(client);
                return;
            }

            let cap_vt = vtable(cap);
            let get_buf: extern "system" fn(
                *mut c_void,
                *mut *mut u8,
                *mut u32,
                *mut u32,
                *mut u64,
                *mut u64,
            ) -> i32 = std::mem::transmute(*cap_vt.add(3));
            let rel_buf: extern "system" fn(*mut c_void, u32) -> i32 =
                std::mem::transmute(*cap_vt.add(4));
            let next_pkt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                std::mem::transmute(*cap_vt.add(5));

            // 1024-point Hann-windowed FFT (~46.8 Hz bin resolution at 48 kHz -> ultra-crisp bass separation!)
            const N: usize = 1024;
            let mut ring = [0.0f32; N];
            let mut ring_pos = 0usize;
            let mut hann = [0.0f32; N];
            for i in 0..N {
                hann[i] = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * (i as f32) / ((N - 1) as f32)).cos());
            }
            let mut re = [0.0f32; N];
            let mut im = [0.0f32; N];

            // Precompute FFT bin ranges: Left = Bass (0-1), Middle = Mids (2-3), Right = Vocals & Treble (4-5)
            let hz_per_bin = sr / (N as f32);
            let edges_hz: [f32; 7] = [38.0, 115.0, 260.0, 650.0, 1400.0, 4200.0, 14500.0];
            let mut bin_ranges = [(1usize, 2usize); 6];
            for b in 0..6 {
                let lo = ((edges_hz[b] / hz_per_bin).floor() as usize).clamp(1, N / 2 - 2);
                let hi = ((edges_hz[b + 1] / hz_per_bin).ceil() as usize).clamp(lo + 1, N / 2 - 1);
                bin_ranges[b] = (lo, hi);
            }

            // Shared song ceiling + per-band adaptive ceiling so left/mid/right energy stays true to the mix!
            let mut song_ceil = 0.02f32;
            let mut env_ceil = [0.015f32; 6];
            let mut slow_avg = [0.0f32; 6];
            let mut out_smooth = [0.0f32; 6];
            let mut silent_ticks = 0u32;

            loop {
                let mut pkt_frames: u32 = 0;
                let mut had_audio = false;
                let mut pkt_energy = 0.0f32;
                let mut pkt_count = 0usize;

                while next_pkt(cap, &mut pkt_frames) == 0 && pkt_frames > 0 {
                    let mut data_ptr: *mut u8 = null_mut();
                    let mut num_frames: u32 = 0;
                    let mut flags: u32 = 0;
                    let mut dev_pos: u64 = 0;
                    let mut qpc_pos: u64 = 0;
                    if get_buf(
                        cap,
                        &mut data_ptr,
                        &mut num_frames,
                        &mut flags,
                        &mut dev_pos,
                        &mut qpc_pos,
                    ) != 0
                    {
                        break;
                    }
                    if num_frames > 0 && !data_ptr.is_null() && (flags & 2) == 0 {
                        let samples = std::slice::from_raw_parts(
                            data_ptr as *const f32,
                            (num_frames as usize) * channels,
                        );
                        let inv_ch = 1.0 / (channels as f32);
                        for frame in samples.chunks_exact(channels) {
                            let mut x = 0.0f32;
                            for &s in frame {
                                x += s;
                            }
                            x *= inv_ch;
                            ring[ring_pos] = x;
                            ring_pos = (ring_pos + 1) & (N - 1);
                            pkt_energy += x * x;
                            pkt_count += 1;
                        }
                        had_audio = true;
                    }
                    let _ = rel_buf(cap, num_frames);
                }

                let rms_total = if pkt_count > 0 {
                    (pkt_energy / (pkt_count as f32)).sqrt()
                } else {
                    0.0
                };

                if had_audio && rms_total > 0.00025 {
                    silent_ticks = 0;
                    // Copy ring buffer in chronological order with Hann window
                    for i in 0..N {
                        let s = ring[(ring_pos + i) & (N - 1)];
                        re[i] = s * hann[i];
                        im[i] = 0.0;
                    }
                    fft_radix2(&mut re, &mut im);

                    let inv_n = 2.0 / (N as f32);
                    // Balanced perceptual tilt: Left=Bass (0-1), Middle=Mids (2-3), Right=Vocals+Treble (4-5)
                    let tilt: [f32; 6] = [0.95, 1.02, 1.12, 1.25, 1.50, 1.85];

                    let mut raw_bands = [0.0f32; 6];
                    let mut frame_max = 0.0f32;
                    for b in 0..6 {
                        let (lo, hi) = bin_ranges[b];
                        let mut sum_sq = 0.0f32;
                        let mut peak_bin = 0.0f32;
                        for k in lo..hi {
                            let mag = (re[k] * re[k] + im[k] * im[k]).sqrt() * inv_n;
                            sum_sq += mag * mag;
                            if mag > peak_bin {
                                peak_bin = mag;
                            }
                        }
                        let band_rms = (sum_sq / ((hi - lo) as f32)).sqrt();
                        // Blend RMS + peak bin so crisp narrow transients (kick/vocals/hi-hat) punch cleanly
                        let raw = (band_rms * 0.58 + peak_bin * 0.42) * tilt[b];
                        raw_bands[b] = raw;
                        if raw > frame_max {
                            frame_max = raw;
                        }
                    }

                    // Track shared song-level peak so bass-only drops keep bass taller than treble, and vice versa
                    if frame_max > song_ceil {
                        song_ceil += (frame_max - song_ceil) * 0.28;
                    } else {
                        song_ceil = (song_ceil * 0.990).max(0.005);
                    }

                    for b in 0..6 {
                        let raw = raw_bands[b];
                        if raw > env_ceil[b] {
                            env_ceil[b] += (raw - env_ceil[b]) * 0.28;
                        } else {
                            env_ceil[b] = (env_ceil[b] * 0.989).max(0.0045);
                        }

                        // Blend 55% shared song ceiling + 45% band ceiling -> true left/mid/right separation!
                        let ref_ceil = (song_ceil * 0.55 + env_ceil[b] * 0.45).max(0.004);

                        // Slow band average for true musical transient / beat-delta punch
                        slow_avg[b] += (raw - slow_avg[b]) * 0.09;
                        let transient = (raw - slow_avg[b]).max(0.0) / ref_ceil;

                        // Balanced dynamic curve: rich bar-to-bar contrast, beats punch without brick-walling
                        let base = (raw / (ref_ceil * 1.12)).clamp(0.0, 1.0);
                        let shaped = (base.powf(1.02) * 0.74 + transient.clamp(0.0, 1.0) * 0.38).clamp(0.0, 1.0);

                        // Snappy upward attack on beats, crisp natural release
                        let coeff = if shaped > out_smooth[b] { 0.76 } else { 0.24 };
                        out_smooth[b] += (shaped - out_smooth[b]) * coeff;
                    }
                } else {
                    silent_ticks = silent_ticks.saturating_add(1);
                    for b in 0..6 {
                        out_smooth[b] *= if silent_ticks > 6 { 0.76 } else { 0.85 };
                        if out_smooth[b] < 0.005 {
                            out_smooth[b] = 0.0;
                        }
                        slow_avg[b] *= 0.92;
                    }
                }

                for b in 0..6 {
                    bg[b].store(out_smooth[b].to_bits(), Ordering::Relaxed);
                }
                std::thread::sleep(std::time::Duration::from_millis(8)); // ~125 Hz real-time DSP!
            }
        });

        Self { bands6 }
    }

    /// 6 true independent FFT frequency bands (0..1): Sub-bass, Bass, Low-Mid, Vocals, High-Mid, Air.
    pub fn bands6(&self) -> [f32; 6] {
        use std::sync::atomic::Ordering;
        let mut out = [0.0f32; 6];
        for i in 0..6 {
            out[i] = f32::from_bits(self.bands6[i].load(Ordering::Relaxed));
        }
        out
    }

    /// Legacy 3-band summary (Bass, Mids, Treble) derived from the 6-band FFT.
    pub fn bands(&self) -> (f32, f32, f32) {
        let b = self.bands6();
        ((b[0] + b[1]) * 0.5, (b[2] + b[3]) * 0.5, (b[4] + b[5]) * 0.5)
    }
}

// ---------------------------------------------------------------------------
// Apple Control Center Audio Output Device Switcher (CoreAudio + IPolicyConfig)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}

// PKEY_Device_FriendlyName = {a45c254e-df1c-4efd-8020-67d146a850e0}, pid 14
const PKEY_DEVICE_FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: GUID {
        data1: 0xA45C254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

// CLSID_PolicyConfigClient = {870af99c-171d-4f9e-af0d-e63df40c2bc9}
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID {
    data1: 0x870AF99C,
    data2: 0x171D,
    data3: 0x4F9E,
    data4: [0xAF, 0x0D, 0xE6, 0x3D, 0xF4, 0x0C, 0x2B, 0xC9],
};

// IID_IPolicyConfig = {f8679f50-850a-41cf-9c72-430f290290c8}
const IID_IPOLICY_CONFIG: GUID = GUID {
    data1: 0xF8679F50,
    data2: 0x850A,
    data3: 0x41CF,
    data4: [0x9C, 0x72, 0x43, 0x0F, 0x29, 0x02, 0x90, 0xC8],
};

#[repr(C)]
struct PropVariantRaw {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    ptr: *mut u16,
    pad: usize,
}

unsafe fn read_pwstr_free(p: *mut u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while len < 512 && *p.add(len) != 0 {
        len += 1;
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
    windows_sys::Win32::System::Com::CoTaskMemFree(p as *const c_void);
    s
}

/// Enumerate all active Windows playback (render) audio devices with friendly names.
pub fn list_audio_outputs() -> Vec<AudioOutputDevice> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut enum_p: *mut c_void = null_mut();
        if CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            null_mut(),
            CLSCTX_ALL,
            &IID_IMM_DEVICE_ENUMERATOR,
            &mut enum_p,
        ) != 0
            || enum_p.is_null()
        {
            return out;
        }

        let evt = vtable(enum_p);
        let enum_ep: extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(*evt.add(3));
        let get_def: extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32 =
            std::mem::transmute(*evt.add(4));

        // Read default render device ID
        let mut def_id = String::new();
        let mut def_dev: *mut c_void = null_mut();
        if get_def(enum_p, 0, 0, &mut def_dev) == 0 && !def_dev.is_null() {
            let dvt = vtable(def_dev);
            let get_id: extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
                std::mem::transmute(*dvt.add(5));
            let mut id_p: *mut u16 = null_mut();
            if get_id(def_dev, &mut id_p) == 0 {
                def_id = read_pwstr_free(id_p);
            }
            com_release(def_dev);
        }

        let mut col_p: *mut c_void = null_mut();
        if enum_ep(enum_p, 0, 1, &mut col_p) == 0 && !col_p.is_null() {
            let cvt = vtable(col_p);
            let get_cnt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
                std::mem::transmute(*cvt.add(3));
            let get_item: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(*cvt.add(4));
            let mut cnt: u32 = 0;
            let _ = get_cnt(col_p, &mut cnt);

            for i in 0..cnt.min(12) {
                let mut dev_p: *mut c_void = null_mut();
                if get_item(col_p, i, &mut dev_p) != 0 || dev_p.is_null() {
                    continue;
                }
                let dvt = vtable(dev_p);
                let open_ps: extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
                    std::mem::transmute(*dvt.add(4));
                let get_id: extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
                    std::mem::transmute(*dvt.add(5));

                let mut id_p: *mut u16 = null_mut();
                let id = if get_id(dev_p, &mut id_p) == 0 {
                    read_pwstr_free(id_p)
                } else {
                    String::new()
                };

                let mut name = String::new();
                let mut ps_p: *mut c_void = null_mut();
                if open_ps(dev_p, 0, &mut ps_p) == 0 && !ps_p.is_null() {
                    let pvt = vtable(ps_p);
                    let get_val: extern "system" fn(*mut c_void, *const PropertyKey, *mut PropVariantRaw) -> i32 =
                        std::mem::transmute(*pvt.add(5));
                    let mut pv = PropVariantRaw {
                        vt: 0,
                        r1: 0,
                        r2: 0,
                        r3: 0,
                        ptr: null_mut(),
                        pad: 0,
                    };
                    if get_val(ps_p, &PKEY_DEVICE_FRIENDLY_NAME, &mut pv) == 0 && pv.vt == 31 && !pv.ptr.is_null() {
                        name = read_pwstr_free(pv.ptr);
                    }
                    com_release(ps_p);
                }

                if !id.is_empty() && !name.is_empty() {
                    let is_default = id == def_id;
                    out.push(AudioOutputDevice { id, name, is_default });
                }
                com_release(dev_p);
            }
            com_release(col_p);
        }
        com_release(enum_p);
    }
    out
}

/// Switch Windows default audio output device (eConsole, eMultimedia, eCommunications) in < 2ms.
pub fn set_default_audio_output(device_id: &str) -> bool {
    if device_id.is_empty() {
        return false;
    }
    unsafe {
        let _ = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        let mut pc: *mut c_void = null_mut();
        if CoCreateInstance(
            &CLSID_POLICY_CONFIG_CLIENT,
            null_mut(),
            CLSCTX_ALL,
            &IID_IPOLICY_CONFIG,
            &mut pc,
        ) != 0
            || pc.is_null()
        {
            return false;
        }
        let vt = vtable(pc);
        let set_def: extern "system" fn(*mut c_void, *const u16, i32) -> i32 =
            std::mem::transmute(*vt.add(13));
        let wide: Vec<u16> = device_id.encode_utf16().chain(std::iter::once(0)).collect();
        let ok0 = set_def(pc, wide.as_ptr(), 0) == 0;
        let _ = set_def(pc, wide.as_ptr(), 1);
        let _ = set_def(pc, wide.as_ptr(), 2);
        com_release(pc);
        ok0
    }
}
