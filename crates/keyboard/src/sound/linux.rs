use std::{
    io::{self, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    sync::mpsc::Receiver,
    thread,
    time::{Duration, Instant},
};

use super::{Cue, Engine, Sound};

const TIMEOUT: Duration = Duration::from_millis(500);

pub(super) fn play(rx: &Receiver<()>, sound: &Sound) {
    let Some(first) = sound.take_request() else {
        return;
    };
    // A burst has no known length, so use raw stereo PCM with all three players.
    let pipewire = ["--raw", "--rate=48000", "--channels=2", "--format=s16", "-"];
    let pulse = [
        "--raw",
        "--rate=48000",
        "--channels=2",
        "--format=s16le",
        "--latency-msec=20",
    ];
    let alsa = [
        "-N",
        "--file-type=raw",
        "--rate=48000",
        "--channels=2",
        "--format=S16_LE",
        "--buffer-time=40000",
    ];
    for (program, args) in [
        ("pw-play", pipewire.as_slice()),
        ("paplay", pulse.as_slice()),
        ("aplay", alsa.as_slice()),
    ] {
        // A socket lets us time out the write if the player stops reading stdin.
        let Ok((mut writer, input)) = UnixStream::pair() else {
            return;
        };
        if writer.set_write_timeout(Some(TIMEOUT)).is_err() {
            return;
        }
        let Ok(mut child) = Command::new(program)
            .args(args)
            .stdin(OwnedFd::from(input))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        // Limit fallback to startup, before the second note. During that
        // window leave any pending tap in the channel for the winning player.
        let retry_until = Instant::now() + Duration::from_millis(100);
        let retry = stream(rx, &mut writer, retry_until, sound, first).is_err()
            && Instant::now() < retry_until;
        drop(writer);
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(_)) if !retry => return,
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
            }
        }
    }
}

fn stream(
    rx: &Receiver<()>,
    writer: &mut UnixStream,
    retry_until: Instant,
    sound: &Sound,
    first: Cue,
) -> io::Result<()> {
    // The socket can buffer a whole beat. Pace 10 ms blocks with a small
    // cushion so new switches can still affect the upcoming notes.
    const BLOCK: Duration = Duration::from_millis(10);
    const FRAMES: usize = 48 * BLOCK.as_millis() as usize;
    const AHEAD: Duration = Duration::from_millis(30);
    let mut engine = Engine::new(48_000);
    engine.trigger(first);
    let mut queued_until = Instant::now();
    let mut pcm = [0; FRAMES * 4];
    loop {
        if Instant::now() >= retry_until
            && rx.try_recv().is_ok()
            && let Some(cue) = sound.take_request()
        {
            engine.trigger(cue);
        }
        engine.hold(sound.held());
        let mut len = 0;
        for _ in 0..FRAMES {
            let Some(samples) = engine.next_frame() else {
                break;
            };
            for sample in samples {
                let value = (sample * 32768.0).round() as i16;
                pcm[len..len + 2].copy_from_slice(&value.to_le_bytes());
                len += 2;
            }
        }
        writer.write_all(&pcm[..len])?;
        if len < pcm.len() {
            return Ok(());
        }
        let now = Instant::now();
        queued_until = queued_until.max(now) + BLOCK;
        engine.publish(sound, queued_until);
        thread::sleep(queued_until.saturating_duration_since(now + AHEAD));
    }
}
