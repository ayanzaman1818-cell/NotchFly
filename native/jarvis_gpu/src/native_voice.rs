//! Pure-Rust Native VoiceOS Engine (Hold-to-Dictate + Voice Orb + Groq Whisper + Apple Intelligence Polish).
//! Captures 16 kHz 16-bit mono PCM via native Windows `winmm.dll` (`waveIn*`) without blocking the 144Hz GPU thread,
//! transcribes via Groq Whisper (`whisper-large-v3-turbo`) over native `winhttp.dll`, and supports instant paste.

#![allow(dead_code)]

use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::local_ai;
use crate::winhttp::https_request;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[repr(C)]
struct WaveFormatEx {
    format_tag: u16,
    channels: u16,
    samples_per_sec: u32,
    avg_bytes_per_sec: u32,
    block_align: u16,
    bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WaveHdr {
    data: *mut u8,
    buffer_length: u32,
    bytes_recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut WaveHdr,
    reserved: usize,
}

const WAVE_MAPPER: u32 = u32::MAX;
const WAVE_FORMAT_PCM: u16 = 1;
const WHDR_DONE: u32 = 0x0000_0001;

#[repr(C)]
struct WaveInCapsW {
    mid: u16,
    pid: u16,
    driver_version: u32,
    pname: [u16; 32],
    formats: u32,
    channels: u16,
    reserved1: u16,
}

#[link(name = "winmm")]
extern "system" {
    fn waveInGetNumDevs() -> u32;
    fn waveInGetDevCapsW(dev_id: usize, pwic: *mut WaveInCapsW, cbwic: u32) -> u32;
    fn waveInOpen(
        hwi: *mut *mut c_void,
        dev_id: u32,
        pwfx: *const WaveFormatEx,
        cb: usize,
        inst: usize,
        flags: u32,
    ) -> u32;
    fn waveInPrepareHeader(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveInUnprepareHeader(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveInAddBuffer(hwi: *mut c_void, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveInStart(hwi: *mut c_void) -> u32;
    fn waveInStop(hwi: *mut c_void) -> u32;
    fn waveInReset(hwi: *mut c_void) -> u32;
    fn waveInClose(hwi: *mut c_void) -> u32;
}

#[derive(Clone, Debug)]
pub struct VoiceOutcome {
    pub text: String,
    pub is_dictate: bool,
    pub error: Option<String>,
}

pub struct NativeVoiceEngine {
    recording: Arc<AtomicBool>,
    transcribing: Arc<AtomicBool>,
    stop_req: Arc<AtomicBool>,
    cancel_req: Arc<AtomicBool>,
    live_rms: Arc<AtomicU32>,
    outcomes: Arc<Mutex<Vec<VoiceOutcome>>>,
    pub last_transcript: String,
}

impl NativeVoiceEngine {
    pub fn new() -> Self {
        Self {
            recording: Arc::new(AtomicBool::new(false)),
            transcribing: Arc::new(AtomicBool::new(false)),
            stop_req: Arc::new(AtomicBool::new(false)),
            cancel_req: Arc::new(AtomicBool::new(false)),
            live_rms: Arc::new(AtomicU32::new(0)),
            outcomes: Arc::new(Mutex::new(Vec::new())),
            last_transcript: String::new(),
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::Relaxed)
    }

    pub fn is_transcribing(&self) -> bool {
        self.transcribing.load(Ordering::Relaxed)
    }

    pub fn live_mic_rms(&self) -> f32 {
        f32::from_bits(self.live_rms.load(Ordering::Relaxed))
    }

    pub fn start_recording(&self, groq_key: String, polish_style: usize, is_dictate: bool) {
        self.start_recording_inner(groq_key, polish_style, is_dictate, false);
    }

    /// Hands-free / tap Ask J.A.R.V.I.S. command capture: auto-stops after you finish speaking (VAD).
    pub fn start_vad_recording(&self, groq_key: String, polish_style: usize) {
        self.start_recording_inner(groq_key, polish_style, false, true);
    }

    fn start_recording_inner(&self, groq_key: String, polish_style: usize, is_dictate: bool, use_vad: bool) {
        if self.recording.swap(true, Ordering::SeqCst) {
            return;
        }
        self.stop_req.store(false, Ordering::SeqCst);
        self.cancel_req.store(false, Ordering::SeqCst);

        let rec = Arc::clone(&self.recording);
        let trans = Arc::clone(&self.transcribing);
        let stop = Arc::clone(&self.stop_req);
        let cancel = Arc::clone(&self.cancel_req);
        let live_rms = Arc::clone(&self.live_rms);
        let out_q = Arc::clone(&self.outcomes);

        thread::spawn(move || {
            let pcm = record_pcm_multi_mic(&stop, &live_rms, use_vad);
            live_rms.store(0.0f32.to_bits(), Ordering::Relaxed);

            if cancel.load(Ordering::SeqCst) || pcm.len() < 3200 {
                rec.store(false, Ordering::SeqCst);
                return; // cancelled or < 0.1s tap, ignore
            }
            // Mark transcribing BEFORE clearing recording so the notch smoothly transitions Listening -> Thinking with zero flicker
            trans.store(true, Ordering::SeqCst);
            rec.store(false, Ordering::SeqCst);

            let wav = build_wav_16k_mono(&pcm);
            let outcome = if groq_key.trim().is_empty() {
                VoiceOutcome {
                    text: String::new(),
                    is_dictate,
                    error: Some("Add Groq API Key in Settings → General for Whisper Voice".into()),
                }
            } else {
                match transcribe_groq_whisper(&wav, groq_key.trim()) {
                    Some(raw) if !raw.trim().is_empty() => {
                        let polished = apply_polish(&raw, polish_style);
                        VoiceOutcome {
                            text: polished,
                            is_dictate,
                            error: None,
                        }
                    }
                    _ => VoiceOutcome {
                        text: String::new(),
                        is_dictate,
                        error: Some("Couldn't transcribe audio — check Groq key or mic".into()),
                    },
                }
            };
            if let Ok(mut g) = out_q.lock() {
                g.push(outcome);
            }
            trans.store(false, Ordering::SeqCst);
        });
    }

    pub fn stop_recording(&self) {
        self.stop_req.store(true, Ordering::SeqCst);
    }

    pub fn cancel_recording(&self) {
        self.cancel_req.store(true, Ordering::SeqCst);
        self.stop_req.store(true, Ordering::SeqCst);
    }

    pub fn pop_outcome(&mut self) -> Option<VoiceOutcome> {
        let item = self.outcomes.lock().ok().and_then(|mut g| {
            if g.is_empty() {
                None
            } else {
                Some(g.remove(0))
            }
        });
        if let Some(ref o) = item {
            if !o.text.is_empty() {
                self.last_transcript = o.text.clone();
            }
        }
        item
    }
}

fn pcm_rms(pcm: &[u8]) -> f32 {
    if pcm.len() < 4 {
        return 0.0;
    }
    let mut sum_sq: f64 = 0.0;
    let mut count: usize = 0;
    for ch in pcm.chunks_exact(2) {
        let s = i16::from_le_bytes([ch[0], ch[1]]) as f64 / 32768.0;
        sum_sq += s * s;
        count += 1;
    }
    if count == 0 {
        0.0
    } else {
        (sum_sq / count as f64).sqrt() as f32
    }
}

fn is_virtual_cable_name(name: &str) -> bool {
    let low = name.to_lowercase();
    low.contains("cable output") || low.contains("vb-audio") || low.contains("voicemeeter")
}

fn list_preferred_mic_ids() -> Vec<u32> {
    let mut dev_ids: Vec<u32> = Vec::new();
    unsafe {
        let num = waveInGetNumDevs().min(8);
        let mut real_devs = Vec::new();
        let mut virt_devs = Vec::new();
        for id in 0..num {
            let mut caps: WaveInCapsW = std::mem::zeroed();
            let ok = waveInGetDevCapsW(id as usize, &mut caps, std::mem::size_of::<WaveInCapsW>() as u32) == 0;
            let name = if ok {
                let len = caps.pname.iter().position(|&c| c == 0).unwrap_or(caps.pname.len());
                String::from_utf16_lossy(&caps.pname[..len])
            } else {
                String::new()
            };
            if is_virtual_cable_name(&name) {
                virt_devs.push(id);
            } else {
                real_devs.push(id);
            }
        }
        if !real_devs.is_empty() {
            dev_ids.extend(real_devs);
        } else {
            dev_ids.push(WAVE_MAPPER);
            dev_ids.extend(virt_devs);
        }
    }
    dev_ids
}

/// Capture simultaneously from ALL real hardware microphones (plus WAVE_MAPPER fallback)
/// and pick the stream with the highest voice energy — so JARVIS ALWAYS hears you even when
/// Discord / voice chat is actively using a secondary USB/headset microphone!
/// When `use_vad` is true, automatically stops 1.15s after speech ends.
fn record_pcm_multi_mic(stop: &AtomicBool, live_rms: &AtomicU32, use_vad: bool) -> Vec<u8> {
    struct ActiveMic {
        hwi: *mut c_void,
        b0: Box<[u8; 3200]>,
        b1: Box<[u8; 3200]>,
        h0: Box<WaveHdr>,
        h1: Box<WaveHdr>,
        pcm: Vec<u8>,
    }

    const CHUNK: usize = 3200; // 100 ms at 16kHz 16-bit mono
    let wfx = WaveFormatEx {
        format_tag: WAVE_FORMAT_PCM,
        channels: 1,
        samples_per_sec: 16000,
        avg_bytes_per_sec: 32000,
        block_align: 2,
        bits_per_sample: 16,
        cb_size: 0,
    };

    let dev_ids = list_preferred_mic_ids();
    let hdr_sz = std::mem::size_of::<WaveHdr>() as u32;
    let mut mics: Vec<ActiveMic> = Vec::new();

    unsafe {
        for dev_id in dev_ids {
            let mut hwi: *mut c_void = null_mut();
            if waveInOpen(&mut hwi, dev_id, &wfx, 0, 0, 0) != 0 || hwi.is_null() {
                continue;
            }
            let mut b0 = Box::new([0u8; CHUNK]);
            let mut b1 = Box::new([0u8; CHUNK]);
            let mut h0 = Box::new(WaveHdr {
                data: b0.as_mut_ptr(),
                buffer_length: CHUNK as u32,
                bytes_recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: null_mut(),
                reserved: 0,
            });
            let mut h1 = Box::new(WaveHdr {
                data: b1.as_mut_ptr(),
                buffer_length: CHUNK as u32,
                bytes_recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: null_mut(),
                reserved: 0,
            });
            waveInPrepareHeader(hwi, h0.as_mut(), hdr_sz);
            waveInPrepareHeader(hwi, h1.as_mut(), hdr_sz);
            waveInAddBuffer(hwi, h0.as_mut(), hdr_sz);
            waveInAddBuffer(hwi, h1.as_mut(), hdr_sz);
            waveInStart(hwi);
            mics.push(ActiveMic {
                hwi,
                b0,
                b1,
                h0,
                h1,
                pcm: Vec::with_capacity(16000 * 2 * 10),
            });
        }

        if mics.is_empty() {
            return Vec::new();
        }

        let started = Instant::now();
        let mut saw_speech = false;
        let mut last_speech = Instant::now();
        let max_bytes = if use_vad { 16000 * 2 * 10 } else { 16000 * 2 * 45 };

        while !stop.load(Ordering::Relaxed) && mics[0].pcm.len() < max_bytes {
            let mut frame_rms = 0.0f32;
            for m in &mut mics {
                if (m.h0.flags & WHDR_DONE) != 0 {
                    let n = (m.h0.bytes_recorded as usize).min(CHUNK);
                    frame_rms = frame_rms.max(pcm_rms(&m.b0[..n]));
                    m.pcm.extend_from_slice(&m.b0[..n]);
                    m.h0.bytes_recorded = 0;
                    m.h0.flags &= !WHDR_DONE;
                    waveInAddBuffer(m.hwi, m.h0.as_mut(), hdr_sz);
                }
                if (m.h1.flags & WHDR_DONE) != 0 {
                    let n = (m.h1.bytes_recorded as usize).min(CHUNK);
                    frame_rms = frame_rms.max(pcm_rms(&m.b1[..n]));
                    m.pcm.extend_from_slice(&m.b1[..n]);
                    m.h1.bytes_recorded = 0;
                    m.h1.flags &= !WHDR_DONE;
                    waveInAddBuffer(m.hwi, m.h1.as_mut(), hdr_sz);
                }
            }
            if frame_rms > 0.0 {
                live_rms.store(frame_rms.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
            }
            if use_vad {
                if frame_rms > 0.014 {
                    saw_speech = true;
                    last_speech = Instant::now();
                }
                let elapsed = started.elapsed().as_secs_f32();
                if saw_speech && last_speech.elapsed().as_secs_f32() >= 1.15 && elapsed >= 1.2 {
                    break;
                }
                if !saw_speech && elapsed >= 4.2 {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(15));
        }

        let mut best_pcm = Vec::new();
        let mut best_rms = -1.0f32;
        for mut m in mics {
            waveInStop(m.hwi);
            waveInReset(m.hwi);
            if m.h0.bytes_recorded > 0 {
                let n = (m.h0.bytes_recorded as usize).min(CHUNK);
                m.pcm.extend_from_slice(&m.b0[..n]);
            }
            if m.h1.bytes_recorded > 0 {
                let n = (m.h1.bytes_recorded as usize).min(CHUNK);
                m.pcm.extend_from_slice(&m.b1[..n]);
            }
            waveInUnprepareHeader(m.hwi, m.h0.as_mut(), hdr_sz);
            waveInUnprepareHeader(m.hwi, m.h1.as_mut(), hdr_sz);
            waveInClose(m.hwi);

            let r = pcm_rms(&m.pcm);
            if !m.pcm.is_empty() && r > best_rms {
                best_rms = r;
                best_pcm = m.pcm;
            }
        }
        best_pcm
    }
}

/// Always-on offline "JARVIS" / "Hey JARVIS" wake-word listener that streams the loudest active
/// real hardware microphone (works across Brio / USB / headset mics even during Discord voice chat!)
/// into either:
///   - Workstream B: openWakeWord `hey_jarvis` + Silero VAD ONNX (`services/neural_wake.py`, gated by flag)
///   - Legacy fallback: Windows System.Speech SAPI over stdin (`JarvisPcmStream`)
pub struct NativeWakeListener {
    enabled: Arc<AtomicBool>,
    neural_mode: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    triggered: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl NativeWakeListener {
    pub fn start(initial_enabled: bool, initial_neural: bool, threshold: f32, patience: u32) -> Self {
        let enabled = Arc::new(AtomicBool::new(initial_enabled));
        let neural_mode = Arc::new(AtomicBool::new(initial_neural));
        let paused = Arc::new(AtomicBool::new(false));
        let triggered = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));

        let en_bg = Arc::clone(&enabled);
        let nm_bg = Arc::clone(&neural_mode);
        let pa_bg = Arc::clone(&paused);
        let tr_bg = Arc::clone(&triggered);
        let st_bg = Arc::clone(&stop);

        thread::spawn(move || {
            let ps_script = r#"
Add-Type -AssemblyName System.Speech
Add-Type -TypeDefinition @"
using System;
using System.IO;
public class JarvisPcmStream : Stream {
    private readonly Stream _inner;
    private long _pos = 0;
    public JarvisPcmStream(Stream inner) { _inner = inner; }
    public override bool CanRead { get { return true; } }
    public override bool CanSeek { get { return true; } }
    public override bool CanWrite { get { return false; } }
    public override long Length { get { return long.MaxValue; } }
    public override long Position { get { return _pos; } set { _pos = value; } }
    public override void Flush() {}
    public override long Seek(long offset, SeekOrigin origin) { return _pos; }
    public override void SetLength(long value) {}
    public override void Write(byte[] b, int o, int c) {}
    public override int Read(byte[] buffer, int offset, int count) {
        int total = 0;
        while (total < count) {
            int n = _inner.Read(buffer, offset + total, count - total);
            if (n <= 0) return total;
            total += n;
            _pos += n;
        }
        return total;
    }
}
"@
$recs = [System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers()
if (-not $recs -or $recs.Count -eq 0) { Write-Output 'NO_SAPI'; exit 1 }
$eng = New-Object System.Speech.Recognition.SpeechRecognitionEngine($recs[0])
$gb = New-Object System.Speech.Recognition.GrammarBuilder
$gb.Culture = $recs[0].Culture
$choices = New-Object System.Speech.Recognition.Choices(@('jarvis','hey jarvis','ok jarvis','okay jarvis'))
$gb.Append($choices)
$gWake = New-Object System.Speech.Recognition.Grammar($gb)
$gWake.Name = 'wake'
$gWake.Priority = 127
$eng.LoadGrammar($gWake)
$gbBg = New-Object System.Speech.Recognition.GrammarBuilder
$gbBg.Culture = $recs[0].Culture
$bgChoices = New-Object System.Speech.Recognition.Choices(@('service','travis','garbage','nervous','purpose','harvest','surface','hello','okay','yeah','wait','what','bro','nice','good','dude','man','sorry','thanks','please','really','actually'))
$gbBg.Append($bgChoices)
$gBg = New-Object System.Speech.Recognition.Grammar($gbBg)
$gBg.Name = 'bg'
$gBg.Weight = 0.65
$eng.LoadGrammar($gBg)
$eng.BabbleTimeout = [TimeSpan]::FromSeconds(0)
$eng.InitialSilenceTimeout = [TimeSpan]::FromSeconds(0)
$eng.EndSilenceTimeout = [TimeSpan]::FromMilliseconds(220)
$fmt = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(16000, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono)
$stream = New-Object JarvisPcmStream([Console]::OpenStandardInput())
$eng.SetInputToAudioStream($stream, $fmt)
Register-ObjectEvent -InputObject $eng -EventName SpeechRecognized -SourceIdentifier 'JarvisWake' | Out-Null
$eng.RecognizeAsync([System.Speech.Recognition.RecognizeMode]::Multiple)
Write-Output 'WAKE_READY'; [Console]::Out.Flush()
while ($true) {
    $ev = Wait-Event -SourceIdentifier 'JarvisWake' -Timeout 2
    if ($ev) {
        $res = $ev.SourceEventArgs.Result
        Remove-Event -EventIdentifier $ev.EventIdentifier -ErrorAction SilentlyContinue
        if ($res -and $res.Grammar -and $res.Grammar.Name -eq 'wake') {
            $txt = $res.Text.ToLower()
            $minConf = if ($txt -eq 'jarvis') { 0.78 } else { 0.64 }
            if ($res.Confidence -ge $minConf) {
                Write-Output ('WAKE|' + $res.Text)
                [Console]::Out.Flush()
            }
        }
    }
}
"#;
            let mut neural_fallback_sapi = false;
            while !st_bg.load(Ordering::Relaxed) {
                if !en_bg.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(400));
                    continue;
                }

                let want_neural = nm_bg.load(Ordering::Relaxed) && !neural_fallback_sapi;
                let spawned = if want_neural {
                    let script_path = find_neural_wake_script();
                    if let Some(sp) = script_path {
                        let th_s = format!("{:.2}", threshold.clamp(0.20, 0.90));
                        let pat_s = patience.clamp(1, 5).to_string();
                        Command::new("python")
                            .creation_flags(CREATE_NO_WINDOW)
                            .args([
                                "-u",
                                &sp.to_string_lossy(),
                                "--threshold",
                                &th_s,
                                "--patience",
                                &pat_s,
                            ])
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::null())
                            .spawn()
                            .ok()
                    } else {
                        None
                    }
                } else {
                    None
                };

                let used_neural = spawned.is_some();
                let mut child = match spawned {
                    Some(c) => c,
                    None => {
                        let Ok(c) = Command::new("powershell")
                            .creation_flags(CREATE_NO_WINDOW)
                            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps_script])
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::null())
                            .spawn()
                        else {
                            thread::sleep(Duration::from_secs(3));
                            continue;
                        };
                        c
                    }
                };

                let Some(mut stdin) = child.stdin.take() else {
                    let _ = child.kill();
                    thread::sleep(Duration::from_secs(2));
                    continue;
                };
                let Some(stdout) = child.stdout.take() else {
                    let _ = child.kill();
                    thread::sleep(Duration::from_secs(2));
                    continue;
                };

                let child_alive = Arc::new(AtomicBool::new(true));
                let neural_failed = Arc::new(AtomicBool::new(false));
                let alive_r = Arc::clone(&child_alive);
                let nf_r = Arc::clone(&neural_failed);
                let en_r = Arc::clone(&en_bg);
                let pa_r = Arc::clone(&pa_bg);
                let tr_r = Arc::clone(&tr_bg);

                // Stdout reader thread
                let reader_jh = thread::spawn(move || {
                    let mut last_wake = Instant::now() - Duration::from_secs(5);
                    let mut saw_ready = false;
                    let reader = BufReader::new(stdout);
                    for line in reader.lines().map_while(Result::ok) {
                        let s = line.trim();
                        if s == "WAKE_READY" {
                            saw_ready = true;
                            continue;
                        }
                        if s == "NO_SAPI" || s.starts_with("NO_NEURAL") {
                            if s.starts_with("NO_NEURAL") {
                                nf_r.store(true, Ordering::SeqCst);
                            }
                            break;
                        }
                        if s.starts_with("WAKE|")
                            && en_r.load(Ordering::Relaxed)
                            && !pa_r.load(Ordering::Relaxed)
                            && last_wake.elapsed() >= Duration::from_millis(2400)
                        {
                            last_wake = Instant::now();
                            tr_r.store(true, Ordering::SeqCst);
                        }
                    }
                    if used_neural && !saw_ready {
                        nf_r.store(true, Ordering::SeqCst);
                    }
                    alive_r.store(false, Ordering::SeqCst);
                });

                // Stream loudest real hardware mic PCM (16kHz mono) into wake worker stdin!
                stream_multi_mic_to_sapi(
                    &mut stdin,
                    &st_bg,
                    &en_bg,
                    &nm_bg,
                    used_neural,
                    &pa_bg,
                    &child_alive,
                );

                drop(stdin);
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader_jh.join();
                if used_neural && neural_failed.load(Ordering::SeqCst) {
                    neural_fallback_sapi = true;
                } else if !nm_bg.load(Ordering::Relaxed) {
                    neural_fallback_sapi = false;
                }
                if !st_bg.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(500));
                }
            }
        });

        Self {
            enabled,
            neural_mode,
            paused,
            triggered,
            stop,
        }
    }

    pub fn set_enabled(&self, en: bool) {
        self.enabled.store(en, Ordering::Relaxed);
    }

    pub fn set_neural_mode(&self, neural: bool) {
        self.neural_mode.store(neural, Ordering::Relaxed);
    }

    pub fn set_paused(&self, p: bool) {
        self.paused.store(p, Ordering::Relaxed);
    }

    pub fn take_wake(&self) -> bool {
        self.triggered.swap(false, Ordering::SeqCst)
    }
}

impl Drop for NativeWakeListener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn find_neural_wake_script() -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..6 {
            if let Some(dir) = cur {
                let p = dir.join("services").join("neural_wake.py");
                if p.is_file() {
                    return Some(p);
                }
                cur = dir.parent().map(|p| p.to_path_buf());
            }
        }
    }
    let fallback = std::path::PathBuf::from(r"g:\jarvis\services\neural_wake.py");
    if fallback.is_file() {
        Some(fallback)
    } else {
        None
    }
}

fn stream_multi_mic_to_sapi(
    stdin: &mut impl Write,
    stop: &AtomicBool,
    enabled: &AtomicBool,
    neural_mode: &AtomicBool,
    used_neural: bool,
    paused: &AtomicBool,
    child_alive: &AtomicBool,
) {
    struct WakeMic {
        hwi: *mut c_void,
        b0: Box<[u8; 3200]>,
        b1: Box<[u8; 3200]>,
        h0: Box<WaveHdr>,
        h1: Box<WaveHdr>,
        latest: [u8; 3200],
        latest_len: usize,
        ema_rms: f32,
        fresh: bool,
    }

    const CHUNK: usize = 3200; // 100 ms at 16kHz 16-bit mono
    let wfx = WaveFormatEx {
        format_tag: WAVE_FORMAT_PCM,
        channels: 1,
        samples_per_sec: 16000,
        avg_bytes_per_sec: 32000,
        block_align: 2,
        bits_per_sample: 16,
        cb_size: 0,
    };

    let dev_ids = list_preferred_mic_ids();
    let hdr_sz = std::mem::size_of::<WaveHdr>() as u32;
    let mut mics: Vec<WakeMic> = Vec::new();
    let silence = [0u8; CHUNK];

    unsafe {
        for dev_id in dev_ids {
            let mut hwi: *mut c_void = null_mut();
            if waveInOpen(&mut hwi, dev_id, &wfx, 0, 0, 0) != 0 || hwi.is_null() {
                continue;
            }
            let mut b0 = Box::new([0u8; CHUNK]);
            let mut b1 = Box::new([0u8; CHUNK]);
            let mut h0 = Box::new(WaveHdr {
                data: b0.as_mut_ptr(),
                buffer_length: CHUNK as u32,
                bytes_recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: null_mut(),
                reserved: 0,
            });
            let mut h1 = Box::new(WaveHdr {
                data: b1.as_mut_ptr(),
                buffer_length: CHUNK as u32,
                bytes_recorded: 0,
                user: 0,
                flags: 0,
                loops: 0,
                next: null_mut(),
                reserved: 0,
            });
            waveInPrepareHeader(hwi, h0.as_mut(), hdr_sz);
            waveInPrepareHeader(hwi, h1.as_mut(), hdr_sz);
            waveInAddBuffer(hwi, h0.as_mut(), hdr_sz);
            waveInAddBuffer(hwi, h1.as_mut(), hdr_sz);
            waveInStart(hwi);
            mics.push(WakeMic {
                hwi,
                b0,
                b1,
                h0,
                h1,
                latest: [0u8; CHUNK],
                latest_len: 0,
                ema_rms: 0.0,
                fresh: false,
            });
        }

        if mics.is_empty() {
            return;
        }

        let mut active_idx: usize = 0;
        let mut next_tick = Instant::now() + Duration::from_millis(100);
        while !stop.load(Ordering::Relaxed)
            && enabled.load(Ordering::Relaxed)
            && child_alive.load(Ordering::Relaxed)
            && neural_mode.load(Ordering::Relaxed) == used_neural
        {
            // Drain all completed hardware mic buffers without writing immediately
            // (writing on every mic completion would double-speed the stream when 2+ mics exist!).
            for m in &mut mics {
                if (m.h0.flags & WHDR_DONE) != 0 {
                    let n = (m.h0.bytes_recorded as usize).min(CHUNK);
                    if n > 0 {
                        let r = pcm_rms(&m.b0[..n]);
                        m.ema_rms = m.ema_rms * 0.65 + r * 0.35;
                        m.latest[..n].copy_from_slice(&m.b0[..n]);
                        m.latest_len = n;
                        m.fresh = true;
                    }
                    m.h0.bytes_recorded = 0;
                    m.h0.flags &= !WHDR_DONE;
                    waveInAddBuffer(m.hwi, m.h0.as_mut(), hdr_sz);
                }
                if (m.h1.flags & WHDR_DONE) != 0 {
                    let n = (m.h1.bytes_recorded as usize).min(CHUNK);
                    if n > 0 {
                        let r = pcm_rms(&m.b1[..n]);
                        m.ema_rms = m.ema_rms * 0.65 + r * 0.35;
                        m.latest[..n].copy_from_slice(&m.b1[..n]);
                        m.latest_len = n;
                        m.fresh = true;
                    }
                    m.h1.bytes_recorded = 0;
                    m.h1.flags &= !WHDR_DONE;
                    waveInAddBuffer(m.hwi, m.h1.as_mut(), hdr_sz);
                }
            }

            // Emit strictly ONE 100ms (3200-byte) 16kHz chunk per 100ms tick from the loudest mic.
            let now = Instant::now();
            if now >= next_tick {
                next_tick = now + Duration::from_millis(100);
                // Switch active mic only if another mic is clearly louder (1.35x hysteresis)
                let cur_rms = mics[active_idx].ema_rms;
                for (idx, m) in mics.iter().enumerate() {
                    if m.fresh && m.ema_rms > cur_rms * 1.35 + 0.002 {
                        active_idx = idx;
                    }
                }
                let chosen = &mut mics[active_idx];
                if chosen.fresh && chosen.latest_len > 0 {
                    let n = chosen.latest_len;
                    chosen.fresh = false;
                    let to_write = if paused.load(Ordering::Relaxed) {
                        &silence[..n]
                    } else {
                        &chosen.latest[..n]
                    };
                    if stdin.write_all(to_write).is_err() || stdin.flush().is_err() {
                        break;
                    }
                } else {
                    // Fallback to any mic that produced a fresh chunk this tick
                    if let Some(m) = mics.iter_mut().find(|m| m.fresh && m.latest_len > 0) {
                        let n = m.latest_len;
                        m.fresh = false;
                        let to_write = if paused.load(Ordering::Relaxed) {
                            &silence[..n]
                        } else {
                            &m.latest[..n]
                        };
                        if stdin.write_all(to_write).is_err() || stdin.flush().is_err() {
                            break;
                        }
                    }
                }
            } else {
                thread::sleep(Duration::from_millis(12));
            }
        }

        for mut m in mics {
            waveInStop(m.hwi);
            waveInReset(m.hwi);
            waveInUnprepareHeader(m.hwi, m.h0.as_mut(), hdr_sz);
            waveInUnprepareHeader(m.hwi, m.h1.as_mut(), hdr_sz);
            waveInClose(m.hwi);
        }
    }
}

fn build_wav_16k_mono(pcm: &[u8]) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

fn transcribe_groq_whisper(wav: &[u8], api_key: &str) -> Option<String> {
    let boundary = "----JarvisVoiceBoundary7f9a2";
    let mut body = Vec::with_capacity(wav.len() + 512);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-large-v3-turbo\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"voice.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let auth = format!("Bearer {api_key}");
    let ct = format!("multipart/form-data; boundary={boundary}");
    let resp = https_request(
        "api.groq.com",
        "/openai/v1/audio/transcriptions",
        "POST",
        &[("Authorization", &auth), ("Content-Type", &ct)],
        Some(&body),
        12000,
    )?;
    let val: serde_json::Value = serde_json::from_slice(&resp).ok()?;
    val.get("text").and_then(|t| t.as_str()).map(|s| s.trim().to_string())
}

fn apply_polish(raw: &str, style: usize) -> String {
    let clean = raw.trim();
    match style {
        0 => clean.to_string(), // Raw verbatim
        1 => {
            // Light: strip leading filler words and ensure clean capitalization
            let mut s = clean.to_string();
            for filler in ["Um, ", "Uh, ", "um, ", "uh, ", "Like, "] {
                s = s.replace(filler, "");
            }
            s.trim().to_string()
        }
        2 => {
            // Pro: polish via local AI if available, else Light
            local_ai::chat_completion_sync(&format!(
                "Rewrite the following dictated text cleanly and professionally in 1-2 sentences. Output ONLY the rewritten text:\n\n{clean}"
            ))
            .unwrap_or_else(|| clean.to_string())
        }
        _ => {
            // Code: preserve identifiers via local AI if available
            local_ai::chat_completion_sync(&format!(
                "Clean up this developer voice dictation while preserving all code identifiers, filenames, and paths. Output ONLY the cleaned text:\n\n{clean}"
            ))
            .unwrap_or_else(|| clean.to_string())
        }
    }
}

/// Inject Ctrl+V via Win32 `keybd_event` to paste dictated text directly into the active window.
pub fn inject_ctrl_v() {
    extern "system" {
        fn keybd_event(bvk: u8, bscan: u8, dwflags: u32, dwextrainfo: usize);
    }
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const VK_CTRL: u8 = 0x11;
    const VK_V_KEY: u8 = 0x56;
    unsafe {
        keybd_event(VK_CTRL, 0, 0, 0);
        keybd_event(VK_V_KEY, 0, 0, 0);
        keybd_event(VK_V_KEY, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_CTRL, 0, KEYEVENTF_KEYUP, 0);
    }
    let _ = null::<u8>();
}
