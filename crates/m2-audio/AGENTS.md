# m2-audio — rules for agents

`m2-audio` plays the client's sounds: WAV files (read by `m2_formats::wav`) and MP3 files (nanomp3) decoded into frames, how loud and on which side a sound is heard from where it is, a map's sound spots, and the output through kira on the system's audio device or a page's Web Audio. No clock, no window, no file I/O: the callers (`openm2 play`'s `world_sounds.rs`, the browser's `m2-web/src/sound.rs`) hand in bytes and say what plays when. The rules are in `docs/specs/audio.md`, the files in `docs/specs/formats/sound.md`, the choices in `docs/architecture.md` (Design choices).

## Layout
`src/`:
- `decode.rs`: `kind` (WAV or MP3 by their first bytes), `decode` (a whole sound into a `Pcm`, capped at `MAX_SOUND_FRAMES`), `from_wave`, `MusicStream` (an MP3 decoded while it plays: `read_frame` and `rewind`; kira's streaming `Decoder` on the desktop, silence past its end; `into_pcm` for tools).
- `music.rs`: music decoded where kira mixes it, for the browser, where kira has no streaming (`Frames`, the `InPlace` sound and its handle): an MP3 frame at a time, resampled, looped, faded. Unit tests with known frames.
- `spots.rs`: `SoundSpot`, `SoundSpots` (started, followed and stopped as the listener moves; the caller gives each spot's sound).
- `spatial.rs`: `Falloff` (full volume, then linearly to silence; `SOUND`, `spot`), `Listener` (`hear`: gain and side), `Heard`, `PAN`.
- `output.rs`: `Audio` (kira's manager and three tracks: sounds, loops, music; `play`, `start_loop`/`set_loop`/`stop_loop`, `play_music` (streamed on the desktop, in place in the browser), `play_music_in_place`, `stop_music`, `set_volumes`), `Volumes`, `LoopId`, `decibels`.
- `lib.rs`: `AudioError`; kira's backends re-exported (`DefaultBackend`, `MockBackend`).

`tests/audio.rs`: decoding (WAV from our writer, MP3 as silent frames written out by hand), the distance rules, the sound spots, and the output on kira's mock backend (set to 48 kHz for music in place: the mock runs at 1 Hz, which the music leaves silent).

## Rules
- **No panics:** `unwrap`, `expect`, indexing and `panic!` are denied in `src/`. Sound files are untrusted: return `AudioError`, cap what is decoded, and never let a stream answer kira with nothing (its decoder thread would ask forever).
- **No device in tests:** use `Audio::<MockBackend>::with_backend`. `Audio::open` only in `openm2` and the browser's page (at the player's first click or key: browsers start sound only then); without a device the caller goes on silent.
- **No binary fixtures:** build WAV files with `m2_formats::wav::write` and MP3 data from hand-written silent frames, as `tests/audio.rs` does.
- **Agents cannot hear.** Test what is decoded and started; leave how it sounds to the human (`play`'s window, `openm2 sound play`) and say so in the handoff.
- **kira stays behind this crate's API.** `m2-client` and `m2-web` use `Audio`, `Pcm`, `MusicStream`, `SoundSpots` and the spatial types, not kira directly, so kira can be upgraded or replaced in one place.
- **It builds for the browser too** (wasm32, cpal's Web Audio): kira has no streaming there, so streaming stays behind `#[cfg(not(target_arch = "wasm32"))]`, and `music.rs` mixes without allocating (its buffer is made once; only an error allocates). `just check` runs clippy on it for wasm32.
- **Licenses:** kira comes without its decoders (symphonia); `triple_buffer` is the one MPL-2.0 exception (`deny.toml`). A new audio dependency goes through `just deny` and, for a new license, a design choice in `docs/architecture.md`.
