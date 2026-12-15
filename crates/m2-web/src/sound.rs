//! The map page's sound (`docs/specs/audio.md`): the map's sound spots and
//! the game's music, heard from the point the camera looks at. Their files
//! are read with the map, the spots' sounds decoded then; the sound starts
//! at the player's first click or key, as browsers ask, on kira through the
//! browser's Web Audio (`m2_audio`), the music decoded as it plays.
//! Without an audio device the page stays silent and says so in the
//! console.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use m2_assets::folder::{FOLDER_FILE, FolderFile, resolve};
use m2_audio::{Audio, Falloff, Listener, MusicStream, Pcm, SoundSpot, SoundSpots, Volumes};
use m2_render::Camera;
use m2_scene::LoadedMap;
use wasm_bindgen::JsValue;

use crate::page::Files;

/// Where the page's sound is.
enum Output {
    /// Waiting for the player's first click or key.
    Waiting,
    Playing(Box<Audio>),
    /// No audio device, or no sound to play.
    Silent,
}

/// The page's sound: what it plays, and the output once started.
pub(crate) struct PageSound {
    spots: SoundSpots,
    /// The spots' sounds, decoded, by path.
    sounds: HashMap<Vec<u8>, Pcm>,
    /// The game's music: its path and bytes.
    music: Option<(String, Arc<[u8]>)>,
    output: Output,
}

impl PageSound {
    /// Reads and decodes `map`'s sound spots' sounds and the game's music
    /// from `files`; what is missing or does not decode is said in the
    /// console and left out.
    pub(crate) async fn read(files: &Files, map: &LoadedMap) -> Self {
        let spots: Vec<SoundSpot> = map
            .sounds
            .iter()
            .map(|spot| SoundSpot {
                position: spot.position,
                sound: spot.sound.clone(),
                falloff: Falloff::spot(spot.range, spot.full),
            })
            .collect();
        let paths: Vec<String> = spots
            .iter()
            .map(|spot| spot.sound.as_slice())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|path| match std::str::from_utf8(path) {
                Ok(path) => Some(path.to_owned()),
                Err(_) => {
                    warn(&format!("sound {}: not a path", path.escape_ascii()));
                    None
                }
            })
            .collect();
        let mut sounds = HashMap::new();
        match files.read_all(&paths).await {
            Ok(read) => {
                for (path, bytes) in paths.iter().zip(read) {
                    let decoded = bytes
                        .context("no such file")
                        .and_then(|bytes| Ok(m2_audio::decode(&bytes)?));
                    match decoded {
                        Ok(sound) => {
                            sounds.insert(path.clone().into_bytes(), sound);
                        }
                        Err(error) => warn(&format!("sound {path}: {error:#}")),
                    }
                }
            }
            Err(error) => warn(&format!("the map's sounds: {error:#}")),
        }
        let music = match game_music(files).await {
            Ok(music) => music,
            Err(error) => {
                warn(&format!("the game's music: {error:#}"));
                None
            }
        };
        Self {
            spots: SoundSpots::new(spots),
            sounds,
            music,
            output: Output::Waiting,
        }
    }

    /// What there is to hear, for the status line; `None` for nothing.
    pub(crate) fn said(&self) -> Option<String> {
        let spots = match self.spots.len() {
            0 => None,
            1 => Some("a sound spot".to_owned()),
            n => Some(format!("{n} sound spots")),
        };
        let music = self.music.as_ref().map(|_| "the game's music".to_owned());
        let what: Vec<String> = spots.into_iter().chain(music).collect();
        (!what.is_empty()).then(|| what.join(" and "))
    }

    /// Starts the sound, once: at the player's first click or key, when a
    /// browser lets a page start its audio.
    pub(crate) fn start(&mut self) {
        if !matches!(self.output, Output::Waiting) {
            return;
        }
        let Some(what) = self.said() else {
            self.output = Output::Silent;
            return;
        };
        let mut audio = match Audio::open(Volumes::default()) {
            Ok(audio) => audio,
            Err(error) => {
                warn(&format!("no sound: {error}"));
                self.output = Output::Silent;
                return;
            }
        };
        if let Some((path, bytes)) = &self.music {
            let started =
                MusicStream::new(Arc::clone(bytes)).and_then(|stream| audio.play_music(stream));
            match started {
                Ok(()) => log(&format!("music: {path}")),
                Err(error) => warn(&format!("music {path}: {error}")),
            }
        }
        log(&format!("sound started: {what}"));
        self.output = Output::Playing(Box::new(audio));
    }

    /// One frame: the sound spots started, followed and stopped as heard
    /// from where `camera` looks.
    pub(crate) fn hear(&mut self, camera: &Camera) {
        let Output::Playing(audio) = &mut self.output else {
            return;
        };
        let listener = Listener::new(camera.target, camera.view().right);
        let sounds = &self.sounds;
        self.spots
            .advance(audio, &listener, |path| sounds.get(path).cloned());
        if let Some(error) = audio.music_error() {
            warn(&format!("music: {error}"));
        }
    }
}

/// The game's music the asset folder names: its path and bytes; `None`
/// when it names none.
async fn game_music(files: &Files) -> Result<Option<(String, Arc<[u8]>)>> {
    let text = String::from_utf8(files.read(FOLDER_FILE).await?)
        .map_err(|_| anyhow!("{FOLDER_FILE} is not UTF-8"))?;
    let folder = FolderFile::parse(&text).map_err(|why| anyhow!("{FOLDER_FILE}: {why}"))?;
    let Some(reference) = folder.music.and_then(|music| music.game) else {
        return Ok(None);
    };
    let path = resolve(FOLDER_FILE, &reference).map_err(anyhow::Error::msg)?;
    let bytes = files.read(&path).await?;
    Ok(Some((path, Arc::from(bytes))))
}

fn log(text: &str) {
    web_sys::console::log_1(&JsValue::from_str(text));
}

fn warn(text: &str) {
    web_sys::console::warn_1(&JsValue::from_str(text));
}
