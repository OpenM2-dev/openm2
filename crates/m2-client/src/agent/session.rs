//! An agent's session without the game: no windows, no pictures and none of
//! the game's files (`docs/specs/agent.md`, "Without the game's files").
//! The steps that need a window say so; the others go to the session, as
//! `openm2 bot` does it: walks go straight, since the maps' walls are in
//! the files, and swings keep the bot's rhythm, since the motions are too.
//! For what the server does, on any machine: a test's, CI's.

use std::thread;
use std::time::Duration;

use anyhow::Result;
use m2_core::{
    CharacterChoice, ChatKind, Command, Entity, Event, Millis, NewCharacter, Point, SessionConfig,
    Stage, World,
};
use m2_ui::Shown;

use super::Requests;
use super::report::Names;
use super::run::{Errand, Missed, Player, Runner, Turn};
use super::steps::{Press, Target};
use crate::ground::Gatherer;
use crate::net::Connection;
use crate::play::PlayArgs;
use crate::shop::Talker;
use crate::walls;

/// How often the session is looked at.
const TICK: Duration = Duration::from_millis(15);
/// Why a step that needs the windows fails.
const NO_WINDOWS: &str =
    "there are no windows: the game runs without its files (start `openm2 agent` with --assets)";

/// A foe is hit no farther than this, in centimetres, and walked up to
/// [`STAND_OFF`] from it when it is farther: about a warrior's reach with a
/// sword (`combat.md`).
const REACH: f64 = 180.0;
const STAND_OFF: f64 = 100.0;
/// A swing a second, hitting 200 ms in, as a warrior's first one-handed
/// combo motion does.
const SWING_MS: u64 = 1_000;
const HIT_MS: u64 = 200;
/// The combo's steps, one after another.
const COMBO_STEPS: u8 = 4;
/// A skill hits a foe no farther than this, this long after it starts.
const SKILL_REACH: f64 = 300.0;
const SKILL_HIT_MS: u64 = 160;

/// Plays a session for an agent: signed in with the device's key to the
/// server of `args`, with `character`, made first if the account lacks it.
/// Returns once it ended: the agent asked for it, or the session did.
pub fn run(mut args: PlayArgs, character: NewCharacter, requests: Requests) -> Result<()> {
    args.agent = true;
    args.server.resolve()?;
    let mut config = SessionConfig::device_key();
    config.character = CharacterChoice::Create(character);
    let connection = Connection::start(&args, args.server.net_config(), config, 1)?;
    let mut alone = Alone {
        connection,
        now: None,
        stage: Stage::Idle,
        fighter: Swings::default(),
        talker: Talker::default(),
        gatherer: Gatherer::default(),
    };
    let mut runner = Runner::new(requests);
    let ended = loop {
        if alone.look()? {
            break alone.connection.finish();
        }
        if runner.turn(&mut alone) == Turn::Stop {
            break alone.connection.finish();
        }
        if let Some((_, answer)) = runner.take_picture() {
            answer(Err(NO_WINDOWS.to_owned()));
        }
        alone.errands();
        thread::sleep(TICK);
    };
    runner.ended(&match ended {
        Some(why) => format!("the session ended: {why} `start` begins another"),
        None => "the session ended: `start` begins another".to_owned(),
    });
    Ok(())
}

/// A session, and the errands our character is on.
struct Alone {
    connection: Connection,
    /// The world at the last look.
    now: Option<(World, Millis)>,
    stage: Stage,
    fighter: Swings,
    talker: Talker,
    gatherer: Gatherer,
}

impl Alone {
    /// Looks at the session. True once it ended.
    fn look(&mut self) -> Result<bool> {
        let snapshot = self.connection.snapshot()?;
        for event in &snapshot.events {
            if let Event::MoveRefused(at) = event {
                self.talker.refused(*at);
                self.gatherer.refused(*at);
                self.fighter.refused(*at);
            }
        }
        self.stage = snapshot.stage;
        self.now = Some((snapshot.world, snapshot.now));
        Ok(snapshot.finished)
    }

    /// What the errands ask of the session now.
    fn errands(&mut self) {
        let Some((world, now)) = &self.now else {
            return;
        };
        let mut commands = self.fighter.frame(world, *now);
        commands.extend(self.talker.frame(world, *now, None));
        commands.extend(self.gatherer.frame(world, *now, None));
        for command in commands {
            self.connection.remote.send(command);
        }
    }

    /// Off any errand. A skill that was used still hits.
    fn off_errands(&mut self) {
        self.fighter.stop();
        self.talker.stop();
        self.gatherer.stop();
    }

    fn me(&self) -> Result<(&Entity, Millis), String> {
        self.now
            .as_ref()
            .and_then(|(world, now)| Some((world.my_entity()?, *now)))
            .ok_or_else(|| "your character is not in the world yet".to_owned())
    }
}

impl Player for Alone {
    fn world(&mut self) -> Option<(World, Millis)> {
        self.now.clone()
    }

    fn events(&mut self) -> Vec<Event> {
        self.connection.heard()
    }

    fn screen(&self) -> &'static str {
        match self.stage {
            Stage::Idle
            | Stage::Auth
            | Stage::SigningIn
            | Stage::Joining
            | Stage::LoggedOut
            | Stage::Failed => "login",
            Stage::Selecting => "select",
            Stage::Creating => "create",
            Stage::InGame if self.me().is_ok() => "game",
            Stage::Loading | Stage::InGame | Stage::Leaving => "loading",
        }
    }

    fn failure(&self) -> Option<String> {
        None
    }

    fn map(&self) -> Option<(String, Point)> {
        None
    }

    fn names(&self) -> Names<'_> {
        Names::default()
    }

    fn outline(&self) -> Vec<Shown> {
        Vec::new()
    }

    fn tooltip(&self) -> Vec<String> {
        Vec::new()
    }

    fn carried(&self) -> Option<String> {
        None
    }

    fn spot(&mut self, _target: &Target) -> Result<(f32, f32), Missed> {
        Err(Missed::never(NO_WINDOWS))
    }

    fn slider(&mut self, _id: &str, _value: f32) -> Result<(f32, f32), Missed> {
        Err(Missed::never(NO_WINDOWS))
    }

    fn point(&mut self, _at: (f32, f32)) {}

    fn button(&mut self, _right: bool, _down: bool) {}

    fn shift(&mut self, _held: bool) {}

    fn wheel(&mut self, _notches: f32) -> Result<(), String> {
        Err(NO_WINDOWS.to_owned())
    }

    fn key(&mut self, _key: &Press, _down: bool) -> Result<(), String> {
        Err(NO_WINDOWS.to_owned())
    }

    fn type_text(&mut self, _text: &str, _replace: bool) -> Result<(), String> {
        Err(NO_WINDOWS.to_owned())
    }

    fn say(&mut self, text: &str) -> Result<(), String> {
        self.send(Command::Chat {
            kind: ChatKind::Talk,
            text: text.to_owned(),
        })
    }

    fn camera(
        &mut self,
        _yaw: Option<f32>,
        _pitch: Option<f32>,
        _distance: Option<f32>,
    ) -> Result<(), String> {
        Err(NO_WINDOWS.to_owned())
    }

    fn begin(&mut self, errand: Errand) -> Result<(), String> {
        self.off_errands();
        match errand {
            Errand::Walk(to) => return self.send(Command::MoveTo { path: vec![to] }),
            Errand::Attack(vid) => self.fighter.go_for(vid),
            Errand::Talk(vid) => self.talker.go_to(vid),
            Errand::PickUp(vid) => self.gatherer.go_for(vid),
        }
        Ok(())
    }

    fn on(&self, errand: Errand) -> bool {
        match errand {
            Errand::Walk(_) => false,
            Errand::Attack(vid) => self.fighter.foe == Some(vid),
            Errand::Talk(vid) => self.talker.npc() == Some(vid),
            Errand::PickUp(vid) => self.gatherer.item() == Some(vid),
        }
    }

    fn stop(&mut self) {
        self.off_errands();
        // The walk under way is the session's.
        let _ = self.send(Command::Stop);
    }

    fn skill(&mut self, skill: u8, at: Option<u32>) -> Result<(), String> {
        let (me, now) = self.me()?;
        let learned = self.now.as_ref().and_then(|(w, _)| w.skills.get(&skill));
        if learned.is_none_or(|skill| skill.level == 0) {
            return Err(format!("skill {skill} is not learned"));
        }
        let here = me.track.point(now);
        let target = at.or_else(|| self.now.as_ref().and_then(|(world, _)| world.target));
        let foe = target.and_then(|vid| {
            let (world, _) = self.now.as_ref()?;
            let foe = world
                .entities
                .get(&vid)
                .filter(|foe| world.can_fight(foe))?;
            Some((vid, foe.track.point(now)))
        });
        let angle = foe.map_or(me.angle, |(_, there)| here.angle_to(there));
        if foe.is_some_and(|(_, there)| here.distance(there) > SKILL_REACH) {
            return Err("the foe is too far: walk up to it first".to_owned());
        }
        self.send(Command::UseSkill {
            skill,
            angle,
            target: foe.map(|(vid, _)| vid),
            motion: None,
            to: None,
        })?;
        if let Some((vid, _)) = foe {
            self.fighter.skill = Some((skill, vid, now.plus(SKILL_HIT_MS)));
        }
        Ok(())
    }

    fn charging(&mut self) -> Result<bool, String> {
        // Without the motions no skill runs anywhere.
        Ok(false)
    }

    fn send(&mut self, command: Command) -> Result<(), String> {
        if self.connection.remote.send(command) {
            Ok(())
        } else {
            Err("no session runs".to_owned())
        }
    }
}

/// Our side of a fight, without the motions.
#[derive(Debug, Default)]
struct Swings {
    foe: Option<u32>,
    /// It was made the target.
    targeted: bool,
    /// Where our walk to it ends, and where it stood then.
    aimed: Option<(Point, Point)>,
    combo: u8,
    /// When the next swing may start.
    next: Millis,
    /// When the swing in progress hits.
    hit: Option<Millis>,
    /// A skill's hit to tell: the skill, the foe and when.
    skill: Option<(u8, u32, Millis)>,
}

impl Swings {
    fn go_for(&mut self, vid: u32) {
        self.stop();
        self.foe = Some(vid);
    }

    /// Off the foe. A skill used before still hits when its time comes.
    fn stop(&mut self) {
        *self = Self {
            skill: self.skill.take(),
            ..Self::default()
        };
    }

    /// The server put us at `at`: as near as we get while the foe stays.
    fn refused(&mut self, at: Point) {
        if let Some((end, _)) = &mut self.aimed {
            *end = at;
        }
    }

    /// One look: walks up to the foe, swings and hits as the time comes.
    fn frame(&mut self, world: &World, now: Millis) -> Vec<Command> {
        let mut out = Vec::new();
        if let Some((skill, vid, _)) = self.skill.take_if(|(_, _, at)| now >= *at) {
            out.push(Command::Hit { vid, skill });
        }
        let Some(vid) = self.foe else {
            return out;
        };
        let (Some(foe), Some(me)) = (
            world.entities.get(&vid).filter(|foe| world.can_fight(foe)),
            world.my_entity().filter(|me| !me.dead),
        ) else {
            self.foe = None;
            return out;
        };
        if !std::mem::replace(&mut self.targeted, true) {
            out.push(Command::Target { vid });
        }
        if self.hit.is_some_and(|at| now >= at) {
            self.hit = None;
            out.push(Command::Hit { vid, skill: 0 });
        }
        let (here, there) = (me.track.point(now), foe.track.point(now));
        let walking = me.track.is_walking(now);
        if here.distance(there) > REACH {
            if let Some((end, aimed)) = self.aimed
                && aimed == there
            {
                if walking {
                    return out;
                }
                if end.distance(here) < walls::NOWHERE {
                    // As near as we get, and not in reach.
                    self.foe = None;
                    return out;
                }
            }
            let path = walls::path_short_of(None, here, there, STAND_OFF);
            if let Some(&end) = path.last() {
                self.aimed = Some((end, there));
                out.push(Command::MoveTo { path });
            }
            return out;
        }
        if walking {
            out.push(Command::Stop);
            return out;
        }
        if now >= self.next && self.hit.is_none() {
            self.combo = self.combo % COMBO_STEPS + 1;
            self.next = now.plus(SWING_MS);
            self.hit = Some(now.plus(HIT_MS));
            out.push(Command::Attack {
                angle: here.angle_to(there),
                combo: self.combo,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skills_hit_comes_though_another_errand_began() {
        let mut swings = Swings {
            skill: Some((1, 7, Millis(500))),
            ..Swings::default()
        };
        swings.go_for(8);
        swings.stop();
        let world = World::default();
        assert_eq!(swings.frame(&world, Millis(499)), []);
        assert_eq!(
            swings.frame(&world, Millis(500)),
            [Command::Hit { vid: 7, skill: 1 }]
        );
        assert_eq!(swings.frame(&world, Millis(501)), []);
    }
}
