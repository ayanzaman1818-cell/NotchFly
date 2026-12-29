//! Native Windows WASAPI Loopback Audio Capture feeding 20ms mono frames into `VocalAnalyzer`.
//!
//! Runs on a dedicated background thread with automatic recovery if the default playback device
//! switches (e.g., speakers <-> headphones). Zero external audio drivers required.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

use crate::dsp::{VocalAnalyzer, VocalFeatures};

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

/// Lock-free-friendly handle to the background WASAPI loopback vocal analyzer.
pub struct LoopbackVocalCapture {
    latest: Arc<Mutex<VocalFeatures>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl LoopbackVocalCapture {
    pub fn start() -> Self {
        let latest = Arc::new(Mutex::new(VocalFeatures {
            amplitude_scale: 1.0,
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));

        let latest_bg = Arc::clone(&latest);
        let stop_bg = Arc::clone(&stop);

        let worker = thread::Builder::new()
            .name("notch-lyrics-wasapi".to_string())
            .spawn(move || {
                capture_loop(latest_bg, stop_bg);
            })
            .ok();

        Self {
            latest,
            stop,
            worker,
        }
    }

    pub fn snapshot(&self) -> VocalFeatures {
        self.latest
            .lock()
            .map(|g| *g)
            .unwrap_or(VocalFeatures {
                amplitude_scale: 1.0,
                ..Default::default()
            })
    }
}

impl Drop for LoopbackVocalCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn capture_loop(latest: Arc<Mutex<VocalFeatures>>, stop: Arc<AtomicBool>) {
    unsafe {
        let _ = CoInitializeEx(null(), COINIT_MULTITHREADED as u32);
    }

    while !stop.load(Ordering::Relaxed) {
        let exited_cleanly = unsafe { run_loopback_session(&latest, &stop) };
        if stop.load(Ordering::Relaxed) {
            break;
        }
        // Reset features while re-acquiring audio endpoint (e.g. headphone plug/unplug)
        if let Ok(mut g) = latest.lock() {
            *g = VocalFeatures {
                amplitude_scale: 1.0,
                ..Default::default()
            };
        }
        thread::sleep(Duration::from_millis(if exited_cleanly { 150 } else { 500 }));
    }

    unsafe {
        CoUninitialize();
    }
}

unsafe fn activate_default_render_audio_client() -> *mut c_void {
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
    // IMMDeviceEnumerator::GetDefaultAudioEndpoint(eRender=0, eMultimedia=1)
    let get_def: extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32 =
        std::mem::transmute(*evt.add(4));
    let mut dev_p: *mut c_void = null_mut();
    let hr = get_def(enum_p, 0, 1, &mut dev_p);
    com_release(enum_p);
    if hr != 0 || dev_p.is_null() {
        return null_mut();
    }

    let dvt = vtable(dev_p);
    let activate: extern "system" fn(
        *mut c_void,
        *const GUID,
        u32,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32 = std::mem::transmute(*dvt.add(3));
    let mut client: *mut c_void = null_mut();
    let hr2 = activate(dev_p, &IID_IAUDIO_CLIENT, CLSCTX_ALL, null_mut(), &mut client);
    com_release(dev_p);
    if hr2 != 0 {
        null_mut()
    } else {
        client
    }
}

unsafe fn run_loopback_session(
    latest: &Arc<Mutex<VocalFeatures>>,
    stop: &Arc<AtomicBool>,
) -> bool {
    let client = activate_default_render_audio_client();
    if client.is_null() {
        return false;
    }

    let cvt = vtable(client);
    let init_fn: extern "system" fn(
        *mut c_void,
        i32,
        u32,
        i64,
        i64,
        *const WaveFormatEx,
        *const GUID,
    ) -> i32 = std::mem::transmute(*cvt.add(3));
    let get_mix: extern "system" fn(*mut c_void, *mut *mut WaveFormatEx) -> i32 =
        std::mem::transmute(*cvt.add(8));
    let start_fn: extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(*cvt.add(10));
    let stop_fn: extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(*cvt.add(11));
    let get_svc: extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
        std::mem::transmute(*cvt.add(14));

    let mut wfx: *mut WaveFormatEx = null_mut();
    if get_mix(client, &mut wfx) != 0 || wfx.is_null() {
        com_release(client);
        return false;
    }

    let fmt_tag = (*wfx).w_format_tag;
    let channels = ((*wfx).n_channels as usize).max(1);
    let sample_rate = (*wfx).n_samples_per_sec.max(8000);
    let bits = (*wfx).w_bits_per_sample;
    let is_f32 = bits == 32 && (fmt_tag == 3 || fmt_tag == 0xFFFE);
    let is_i16 = bits == 16 && (fmt_tag == 1 || fmt_tag == 0xFFFE);

    // AUDCLNT_SHAREMODE_SHARED = 0, AUDCLNT_STREAMFLAGS_LOOPBACK = 0x0002_0000
    // Buffer duration = 40ms (400_000 in 100ns units) for smooth 20ms frame delivery
    let init_ok = (is_f32 || is_i16)
        && init_fn(client, 0, 0x0002_0000, 400_000, 0, wfx, null()) == 0;
    CoTaskMemFree(wfx as *const c_void);

    if !init_ok {
        com_release(client);
        return false;
    }

    let mut cap: *mut c_void = null_mut();
    if get_svc(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut cap) != 0 || cap.is_null() {
        com_release(client);
        return false;
    }
    if start_fn(client) != 0 {
        com_release(cap);
        com_release(client);
        return false;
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
    let rel_buf: extern "system" fn(*mut c_void, u32) -> i32 = std::mem::transmute(*cap_vt.add(4));
    let next_pkt: extern "system" fn(*mut c_void, *mut u32) -> i32 =
        std::mem::transmute(*cap_vt.add(5));

    let mut analyzer = VocalAnalyzer::new(sample_rate);
    let frame_size = analyzer.frame_size();
    let mut accum: Vec<f32> = Vec::with_capacity(frame_size * 2);
    let mut silent_polls: u32 = 0;

    while !stop.load(Ordering::Relaxed) {
        let mut pkt_frames: u32 = 0;
        let mut got_packet = false;
        let mut device_invalidated = false;

        loop {
            let hr_next = next_pkt(cap, &mut pkt_frames);
            if hr_next != 0 {
                // AUDCLNT_E_DEVICE_INVALIDATED (0x88890004) or similar
                device_invalidated = true;
                break;
            }
            if pkt_frames == 0 {
                break;
            }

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
                device_invalidated = true;
                break;
            }

            got_packet = true;
            let is_silent = (flags & 0x2) != 0 || data_ptr.is_null();
            let n_frames = num_frames as usize;

            if is_silent {
                accum.resize(accum.len() + n_frames, 0.0);
            } else if is_f32 {
                let samples = std::slice::from_raw_parts(data_ptr as *const f32, n_frames * channels);
                let inv_ch = 1.0 / (channels as f32);
                for frame in samples.chunks_exact(channels) {
                    let mut mono = 0.0f32;
                    for &s in frame {
                        mono += s;
                    }
                    accum.push(mono * inv_ch);
                }
            } else if is_i16 {
                let samples = std::slice::from_raw_parts(data_ptr as *const i16, n_frames * channels);
                let inv = 1.0 / (32768.0 * channels as f32);
                for frame in samples.chunks_exact(channels) {
                    let mut mono = 0.0f32;
                    for &s in frame {
                        mono += s as f32;
                    }
                    accum.push(mono * inv);
                }
            }

            let _ = rel_buf(cap, num_frames);

            // Process every complete 20ms frame
            while accum.len() >= frame_size {
                let features = analyzer.process_frame(&accum[..frame_size]);
                accum.drain(..frame_size);
                if let Ok(mut g) = latest.lock() {
                    *g = features;
                }
            }
        }

        if device_invalidated {
            break;
        }

        if got_packet {
            silent_polls = 0;
        } else {
            // In loopback mode, WASAPI yields 0 packets when no audio is playing at all.
            // Feed a 20ms zero frame periodically so vocal_active & auto-collapse decay smoothly.
            silent_polls = silent_polls.saturating_add(1);
            if silent_polls >= 3 {
                silent_polls = 0;
                let zeros = vec![0.0f32; frame_size];
                let features = analyzer.process_frame(&zeros);
                if let Ok(mut g) = latest.lock() {
                    *g = features;
                }
            }
        }

        thread::sleep(Duration::from_millis(8));
    }

    let _ = stop_fn(client);
    com_release(cap);
    com_release(client);
    true
}
