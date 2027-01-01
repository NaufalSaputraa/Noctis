use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{implement, Result, PCWSTR};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MediaTrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: f64,
    pub position_secs: f64,
    pub sampled_at: Option<Instant>,
}

impl MediaTrackInfo {
    pub fn estimated_position_secs(&self, now: Instant) -> f64 {
        let elapsed = self
            .sampled_at
            .map(|t| now.saturating_duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        let max_dur = if self.duration_secs > 0.0 {
            self.duration_secs
        } else {
            f64::MAX
        };
        (self.position_secs + elapsed).clamp(0.0, max_dur)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioSnapshot {
    pub peak: f32,
    pub smtc_playing: bool,
    pub device_available: bool,
    pub track: Option<MediaTrackInfo>,
}

#[implement(IMMNotificationClient)]
struct DeviceChangeNotifier {
    dirty: Arc<AtomicBool>,
}

impl IMMNotificationClient_Impl for DeviceChangeNotifier_Impl {
    fn OnDeviceStateChanged(&self, _pwstrdeviceid: &PCWSTR, _dwnewstate: DEVICE_STATE) -> Result<()> {
        self.dirty.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn OnDeviceAdded(&self, _pwstrdeviceid: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _pwstrdeviceid: &PCWSTR) -> Result<()> {
        self.dirty.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        flow: EDataFlow,
        _role: ERole,
        _pwstrdefaultdeviceid: &PCWSTR,
    ) -> Result<()> {
        if flow == eRender {
            self.dirty.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _pwstrdeviceid: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// Non-blocking background monitor reading WASAPI single-float peak amplitude
/// (with `IMMNotificationClient` auto-reconnect on device swap) and Windows SMTC playback state.
pub struct AudioMonitor {
    stop: Arc<AtomicBool>,
    peak_bits: Arc<AtomicU32>,
    smtc_playing: Arc<AtomicBool>,
    device_available: Arc<AtomicBool>,
    track: Arc<Mutex<Option<MediaTrackInfo>>>,
    worker: Option<JoinHandle<()>>,
}

impl AudioMonitor {
    pub fn start() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let peak_bits = Arc::new(AtomicU32::new(0.0_f32.to_bits()));
        let smtc_playing = Arc::new(AtomicBool::new(false));
        let device_available = Arc::new(AtomicBool::new(false));
        let track = Arc::new(Mutex::new(None));

        let stop_bg = Arc::clone(&stop);
        let peak_bg = Arc::clone(&peak_bits);
        let smtc_bg = Arc::clone(&smtc_playing);
        let dev_bg = Arc::clone(&device_available);
        let track_bg = Arc::clone(&track);

        let worker = thread::Builder::new()
            .name("pet-audio-monitor".to_string())
            .spawn(move || run_monitor_loop(stop_bg, peak_bg, smtc_bg, dev_bg, track_bg))
            .ok();

        Self {
            stop,
            peak_bits,
            smtc_playing,
            device_available,
            track,
            worker,
        }
    }

    pub fn snapshot(&self) -> AudioSnapshot {
        AudioSnapshot {
            peak: f32::from_bits(self.peak_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0),
            smtc_playing: self.smtc_playing.load(Ordering::Relaxed),
            device_available: self.device_available.load(Ordering::Relaxed),
            track: self.track.lock().ok().and_then(|g| g.clone()),
        }
    }
}

impl Drop for AudioMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_monitor_loop(
    stop: Arc<AtomicBool>,
    peak_bits: Arc<AtomicU32>,
    smtc_playing: Arc<AtomicBool>,
    device_available: Arc<AtomicBool>,
    track_slot: Arc<Mutex<Option<MediaTrackInfo>>>,
) {
    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();

        let dirty = Arc::new(AtomicBool::new(true));
        let enumerator: Option<IMMDeviceEnumerator> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
        let notifier: Option<IMMNotificationClient> = if enumerator.is_some() {
            let client: IMMNotificationClient = DeviceChangeNotifier {
                dirty: Arc::clone(&dirty),
            }
            .into();
            Some(client)
        } else {
            None
        };

        if let (Some(ref en), Some(ref notif)) = (&enumerator, &notifier) {
            let _ = en.RegisterEndpointNotificationCallback(notif);
        }

        let mut meter: Option<IAudioMeterInformation> = None;
        let mut last_smtc_poll = Instant::now() - Duration::from_secs(5);
        let mut last_audio_activity: Option<Instant> = None;
        let mut smtc_manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;

        while !stop.load(Ordering::Relaxed) {
            // Auto-reconnect WASAPI meter when default output device changes (e.g. IEM swap).
            if dirty.swap(false, Ordering::Relaxed) || meter.is_none() {
                meter = enumerator.as_ref().and_then(|en| acquire_peak_meter(en));
                device_available.store(meter.is_some(), Ordering::Relaxed);
            }

            let mut current_peak = 0.0_f32;
            if let Some(ref m) = meter {
                match m.GetPeakValue() {
                    Ok(peak) => {
                        current_peak = peak.clamp(0.0, 1.0);
                        peak_bits.store(current_peak.to_bits(), Ordering::Relaxed);
                    }
                    Err(_) => {
                        // Force reconnect on the next cycle without crashing or going silently dead.
                        meter = None;
                        dirty.store(true, Ordering::Relaxed);
                        peak_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
                        device_available.store(false, Ordering::Relaxed);
                    }
                }
            } else {
                peak_bits.store(0.0_f32.to_bits(), Ordering::Relaxed);
            }

            // Lazy-Init WinRT SMTC: only spin up WinRT when real audio is playing (`peak > 0.01`),
            // and release it after 30s of continuous silence to keep idle RAM strictly < 25 MB.
            if current_peak > 0.01 {
                last_audio_activity = Some(Instant::now());
            } else if current_peak <= 0.005 {
                if let Some(last) = last_audio_activity {
                    if last.elapsed() >= Duration::from_secs(30) {
                        smtc_manager = None;
                        last_audio_activity = None;
                        smtc_playing.store(false, Ordering::Relaxed);
                        if let Ok(mut guard) = track_slot.lock() {
                            *guard = None;
                        }
                    }
                }
            }

            let should_poll_smtc = current_peak > 0.01 || smtc_manager.is_some();
            if should_poll_smtc && last_smtc_poll.elapsed() >= Duration::from_secs(1) {
                last_smtc_poll = Instant::now();
                if smtc_manager.is_none() && current_peak > 0.01 {
                    smtc_manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                        .ok()
                        .and_then(|op| op.get().ok());
                }
                let session = smtc_manager
                    .as_ref()
                    .and_then(|mgr| mgr.GetCurrentSession().ok());
                let playing = session
                    .as_ref()
                    .and_then(|sess| sess.GetPlaybackInfo().ok())
                    .and_then(|info| info.PlaybackStatus().ok())
                    .is_some_and(|st| {
                        st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
                    });
                smtc_playing.store(playing, Ordering::Relaxed);

                let next_track = if playing {
                    session.as_ref().and_then(|sess| {
                        let props = sess.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
                        let title = props.Title().ok().map(|s| s.to_string()).unwrap_or_default();
                        let artist = props.Artist().ok().map(|s| s.to_string()).unwrap_or_default();
                        let album = props
                            .AlbumTitle()
                            .ok()
                            .map(|s| s.to_string())
                            .unwrap_or_default();
                        if title.trim().is_empty() && artist.trim().is_empty() {
                            return None;
                        }
                        let mut duration_secs = 0.0_f64;
                        let mut position_secs = 0.0_f64;
                        if let Ok(tl) = sess.GetTimelineProperties() {
                            let end_100ns = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
                            let pos_100ns = tl.Position().map(|t| t.Duration).unwrap_or(0);
                            duration_secs = (end_100ns as f64 / 10_000_000.0).max(0.0);
                            let raw_pos = (pos_100ns as f64 / 10_000_000.0).max(0.0);
                            let last_updated_100ns =
                                tl.LastUpdatedTime().map(|dt| dt.UniversalTime).unwrap_or(0);
                            let staleness = if last_updated_100ns > 0 {
                                let ft: FILETIME = GetSystemTimeAsFileTime();
                                let now_100ns =
                                    ((ft.dwHighDateTime as i64) << 32) | (ft.dwLowDateTime as i64);
                                ((now_100ns - last_updated_100ns) as f64 / 10_000_000.0)
                                    .clamp(0.0, 3600.0)
                            } else {
                                0.0
                            };
                            let max_dur = if duration_secs > 0.0 {
                                duration_secs
                            } else {
                                f64::MAX
                            };
                            position_secs = (raw_pos + staleness).clamp(0.0, max_dur);
                        }
                        Some(MediaTrackInfo {
                            title,
                            artist,
                            album,
                            duration_secs,
                            position_secs,
                            sampled_at: Some(Instant::now()),
                        })
                    })
                } else {
                    None
                };
                if let Ok(mut guard) = track_slot.lock() {
                    *guard = next_track;
                }
            } else if !should_poll_smtc {
                smtc_playing.store(false, Ordering::Relaxed);
                if let Ok(mut guard) = track_slot.lock() {
                    *guard = None;
                }
            }

            thread::sleep(Duration::from_millis(50));
        }

        drop(meter);
        if let (Some(ref en), Some(ref notif)) = (&enumerator, &notifier) {
            let _ = en.UnregisterEndpointNotificationCallback(notif);
        }
        drop(notifier);
        drop(enumerator);
        drop(smtc_manager);

        if com_ok {
            CoUninitialize();
        }
    }
}

unsafe fn acquire_peak_meter(enumerator: &IMMDeviceEnumerator) -> Option<IAudioMeterInformation> {
    let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
    device
        .Activate::<IAudioMeterInformation>(CLSCTX_ALL, None)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimated_position_advances_and_clamps_to_duration() {
        let base = Instant::now();
        let info = MediaTrackInfo {
            title: "Song".to_string(),
            artist: "Artist".to_string(),
            album: String::new(),
            duration_secs: 100.0,
            position_secs: 95.0,
            sampled_at: Some(base),
        };
        assert!((info.estimated_position_secs(base + Duration::from_secs(2)) - 97.0).abs() < 0.05);
        assert!((info.estimated_position_secs(base + Duration::from_secs(20)) - 100.0).abs() < 0.05);
    }
}
