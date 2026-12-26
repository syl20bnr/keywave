use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::Receiver,
    },
    time::{Duration, Instant},
};

use cpal::{
    Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

use super::{Cue, Engine, Sound};

pub(super) fn play(rx: &Receiver<()>, sound: &Sound) {
    while let Some(first) = sound.take_request() {
        let failed = Arc::new(AtomicBool::new(false));
        let Some(stream) = open(sound, first, &failed) else {
            return;
        };
        if stream.play().is_err() {
            return;
        }
        // Longer than a pending beat plus the entire three-beat cue. Release
        // the device while idle and pick up the default output on the next burst.
        loop {
            let woken = rx.recv_timeout(Duration::from_secs(3)).is_ok();
            if !woken && sound.held().is_none() {
                return;
            }
            if failed.load(Relaxed) {
                break;
            }
        }
    }
}

fn open(sound: &Sound, first: Cue, failed: &Arc<AtomicBool>) -> Option<Stream> {
    let device = cpal::default_host().default_output_device()?;
    let output = device.default_output_config().ok()?;
    let config = output.config();
    match output.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, sound, first, failed),
        SampleFormat::I16 => build::<i16>(&device, &config, sound, first, failed),
        SampleFormat::I32 => build::<i32>(&device, &config, sound, first, failed),
        SampleFormat::I64 => build::<i64>(&device, &config, sound, first, failed),
        SampleFormat::U8 => build::<u8>(&device, &config, sound, first, failed),
        _ => None,
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: &StreamConfig,
    sound: &Sound,
    first: Cue,
    failed: &Arc<AtomicBool>,
) -> Option<Stream> {
    let sound = sound.clone();
    let failed = failed.clone();
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    let mut engine = Engine::new(rate);
    engine.trigger(first);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], info| {
                let now = Instant::now();
                if let Some(cue) = sound.take_request() {
                    engine.trigger(cue);
                }
                engine.hold(sound.held());
                for frame in data.chunks_exact_mut(channels) {
                    let [l, r] = engine.next_frame().unwrap_or_default();
                    if channels == 1 {
                        frame[0] = T::from_sample((l + r) * 0.5);
                    } else {
                        frame[0] = T::from_sample(l);
                        frame[1] = T::from_sample(r);
                        frame[2..].fill(T::EQUILIBRIUM);
                    }
                }
                // The device plays what it already holds before this buffer.
                let time = info.timestamp();
                let wait = time.playback.duration_since(&time.callback);
                let length = data.len() as f64 / channels as f64 / f64::from(rate);
                let next = now + wait.unwrap_or_default() + Duration::from_secs_f64(length);
                engine.publish(&sound, next);
            },
            move |_| failed.store(true, Relaxed),
            None,
        )
        .ok()
}
