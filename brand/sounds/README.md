# Keywave switch sounds

Each folder contains the same ten musical phrases with a different synth sound.
Matching filenames share the same notes and timing. Keywave embeds all five
banks and picks each new phrase at random from the vibe saved on this computer.
Use **Settings → Input → Vibe** to preview a bank before saving it.
[Single Saw](single-saw) is the default for profiles without a saved vibe.

| Vibe | Sound |
| --- | --- |
| [Groove](groove) | Rolling bass and a plucked trance lead |
| [Single Saw](single-saw) | A single, focused sawtooth lead |
| [Supersaw](supersaw) | Seven detuned saw voices spread across the stereo field |
| [Overdrive](overdrive) | Saturated supersaws with a sweeping resonant filter |
| [Buzzsaw](buzzsaw) | Hard-clipped, wavefolded leads and distorted upper bass over a clean sub |

Each phrase follows Afterburn’s five sixteenth-note attacks at 132 BPM and
resolves to F♯ on the fifth. A complete file spans three beats, including
the release.

During rapid switches the [playback engine](../../crates/keyboard/src/sound/engine.rs)
plays the first four notes, then crossfades into a new phrase over 8 ms on
the next beat. Multiple switches within that beat request just one handoff.
If the resolving note has already started, the next phrase can enter on any
sixteenth note. An uninterrupted cue keeps its full release.

The WAVs use 48 kHz stereo, signed 16-bit PCM and 65,455 frames per cue.
Keep the standard 44-byte header without extra metadata. The engine reads
the bytes after that header as raw PCM.
