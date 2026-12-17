//! A map's sound spots: each a sound played over and over where it is,
//! started when the listener comes in reach, followed as it moves, and
//! stopped when it leaves.

use glam::Vec3;
use kira::backend::Backend;

use crate::decode::Pcm;
use crate::output::{Audio, LoopId};
use crate::spatial::{Falloff, Listener};

/// A sound spot, placed in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundSpot {
    /// Where it is, world centimetres.
    pub position: Vec3,
    /// The sound's path, as the caller reads it.
    pub sound: Vec<u8>,
    /// How far it is heard.
    pub falloff: Falloff,
}

#[derive(Debug)]
struct Spot {
    spot: SoundSpot,
    playing: Option<LoopId>,
}

/// A map's sound spots, and which of them play.
#[derive(Debug, Default)]
pub struct SoundSpots {
    spots: Vec<Spot>,
}

impl SoundSpots {
    /// Spots, none of them playing yet.
    pub fn new(spots: Vec<SoundSpot>) -> Self {
        Self {
            spots: spots
                .into_iter()
                .map(|spot| Spot {
                    spot,
                    playing: None,
                })
                .collect(),
        }
    }

    /// The spots.
    pub fn iter(&self) -> impl Iterator<Item = &SoundSpot> {
        self.spots.iter().map(|spot| &spot.spot)
    }

    /// How many spots there are.
    pub fn len(&self) -> usize {
        self.spots.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.spots.is_empty()
    }

    /// How many are playing.
    pub fn playing(&self) -> usize {
        self.spots
            .iter()
            .filter(|spot| spot.playing.is_some())
            .count()
    }

    /// Starts the spots `listener` comes in reach of, follows those it
    /// hears, and stops those it left, on `audio`. `sound` gives a spot's
    /// sound by its path; a spot without one stays silent.
    pub fn advance<B: Backend>(
        &mut self,
        audio: &mut Audio<B>,
        listener: &Listener,
        mut sound: impl FnMut(&[u8]) -> Option<Pcm>,
    ) {
        for spot in &mut self.spots {
            let heard = listener.hear(spot.spot.position, spot.spot.falloff);
            match (heard, spot.playing) {
                (Some(heard), None) => {
                    if let Some(pcm) = sound(&spot.spot.sound) {
                        spot.playing = audio.start_loop(&pcm, heard);
                    }
                }
                (Some(heard), Some(id)) => audio.set_loop(id, heard),
                (None, Some(id)) => {
                    audio.stop_loop(id);
                    spot.playing = None;
                }
                (None, None) => {}
            }
        }
    }

    /// Stops every spot that plays on `audio`.
    pub fn stop<B: Backend>(&mut self, audio: &mut Audio<B>) {
        for spot in &mut self.spots {
            if let Some(id) = spot.playing.take() {
                audio.stop_loop(id);
            }
        }
    }
}
