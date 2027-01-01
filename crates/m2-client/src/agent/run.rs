//! An agent's requests carried out, a frame at a time ([`Runner::turn`]):
//! its steps one after another, each until it is done, fails or takes too
//! long, and the replies. What the steps act on is a [`Player`]: the game
//! with its windows, or a session alone.
//!
//! While the player has the game (they clicked or typed in its window), the
//! agent may look but not act: its steps stop, and it waits with `wait
//! player` until it is given the game back.

use std::collections::VecDeque;
use std::time::Duration;

use m2_core::{Command, EntityKind, Event, Millis, Point, World};
use m2_ui::Shown;
use web_time::Instant;

use super::report::{Names, News, Report, Seen, Told};
use super::steps::{Press, Step, Target, Until, Who};
use super::{Answer, Ask, CANCELLED, Reply, Request, Requests};

/// After the last step, how long the server and the windows have to answer
/// it before the agent is told what changed.
const SETTLE: Duration = Duration::from_millis(300);
/// Longer while a window still fills in (Build mode draws its pictures over
/// some frames): until it is still for this long, at most this long in all.
const STILL: Duration = Duration::from_millis(150);
const SETTLE_AT_MOST: Duration = Duration::from_secs(2);
/// How long a click waits for its widget to be there and free, as after a
/// step that opens its window.
const PATIENCE: Duration = Duration::from_secs(3);
/// How long an errand has to begin before it counts as over: the session
/// takes the walk a moment after it is asked.
const BEGIN: Duration = Duration::from_millis(400);
/// How long an errand may take.
const WALK_LIMIT: Duration = Duration::from_secs(120);
const FIGHT_LIMIT: Duration = Duration::from_secs(90);
const REACH_LIMIT: Duration = Duration::from_secs(30);
/// How long an NPC has to answer, and an item to leave the ground, once our
/// character is there.
const ANSWER: Duration = Duration::from_secs(2);
/// A walk that ends this near its goal got there, in centimetres.
const THERE: f64 = 100.0;

/// Something our character is sent to do that takes a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Errand {
    /// Walk to a point, around walls.
    Walk(Point),
    /// Go for a foe and hit it until it is dead.
    Attack(u32),
    /// Go to an NPC and talk to it.
    Talk(u32),
    /// Go to an item on the ground and pick it up.
    PickUp(u32),
}

/// Why a place can't be clicked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Missed {
    pub why: String,
    /// It may be in a moment: a window is opening.
    pub may_pass: bool,
}

impl Missed {
    /// It never will.
    pub(crate) fn never(why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            may_pass: false,
        }
    }
}

/// What carries out an agent's steps.
pub(crate) trait Player {
    /// The world now, if a session runs.
    fn world(&mut self) -> Option<(World, Millis)>;
    /// What happened since the last call.
    fn events(&mut self) -> Vec<Event>;
    /// The screen shown: one of `steps::SCREENS`.
    fn screen(&self) -> &'static str;
    /// Why the last session ended, if it failed.
    fn failure(&self) -> Option<String>;
    /// The map's name, and where its north west corner is in the world.
    fn map(&self) -> Option<(String, Point)>;
    /// The names of the game's things.
    fn names(&self) -> Names<'_>;
    /// What the windows show.
    fn outline(&self) -> Vec<Shown>;
    /// Where on the screen `target` is, if a player could click it there.
    fn spot(&mut self, target: &Target) -> Result<(f32, f32), Missed>;
    /// Where on the screen the slider `id` has `value`.
    fn slider(&mut self, id: &str, value: f32) -> Result<(f32, f32), Missed>;
    /// The tooltip at the pointer, a line each.
    fn tooltip(&self) -> Vec<String>;
    /// What the pointer carries.
    fn carried(&self) -> Option<String>;
    /// Moves the pointer.
    fn point(&mut self, at: (f32, f32));
    /// Whether the pointer still glides to where it was last moved, for
    /// whoever watches.
    fn gliding(&self) -> bool {
        false
    }
    /// A button of the pointer goes down or comes up.
    fn button(&mut self, right: bool, down: bool);
    /// Shift is held from now on, or let go of.
    fn shift(&mut self, held: bool);
    /// Turns the wheel.
    fn wheel(&mut self, notches: f32) -> Result<(), String>;
    /// A key goes down or comes up.
    fn key(&mut self, key: &Press, down: bool) -> Result<(), String>;
    /// Types into the field that has the keyboard, in place of what is there
    /// if `replace`.
    /// Fails with [`NO_FIELD`] without one, or where it didn't take all.
    fn type_text(&mut self, text: &str, replace: bool) -> Result<(), String>;
    /// Says a line in the chat.
    fn say(&mut self, text: &str) -> Result<(), String>;
    /// Turns and moves the camera: degrees, degrees, metres.
    fn camera(
        &mut self,
        yaw: Option<f32>,
        pitch: Option<f32>,
        distance: Option<f32>,
    ) -> Result<(), String>;
    /// Sends our character on an errand, off any other.
    fn begin(&mut self, errand: Errand) -> Result<(), String>;
    /// Whether our character is still on `errand`; its walk is the world's
    /// to say.
    fn on(&self, errand: Errand) -> bool;
    /// Off any errand; keys and buttons let go of.
    fn stop(&mut self);
    /// Uses a skill, at `at` or at the target.
    fn skill(&mut self, skill: u8, at: Option<u32>) -> Result<(), String>;
    /// Whether that skill still runs up to its foe, as some do before they
    /// are used. Fails, saying why, if it came to nothing on the way.
    fn charging(&mut self) -> Result<bool, String>;
    /// Asks something of the session.
    fn send(&mut self, command: Command) -> Result<(), String>;
}

/// Why text can't be typed where no field has the keyboard.
pub(crate) const NO_FIELD: &str = "no field has the keyboard: click one first";

/// What the caller does after a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    /// Goes on.
    Continue,
    /// Ends the game: the agent asked for it.
    Stop,
}

/// The agent's side of a running game.
pub(crate) struct Runner {
    requests: Requests,
    /// Asked while something else was under way.
    queue: VecDeque<Request>,
    doing: Option<Doing>,
    /// A picture asked for, by the request of this number: the next frame
    /// drawn is it.
    picture: Option<(u64, Option<String>, Answer)>,
    /// Asked to end the game: answered when it has.
    stopping: Option<Answer>,
    told: Told,
    news: News,
    /// The player took the game over.
    taken: bool,
}

/// Steps under way.
struct Doing {
    /// Their request's number.
    id: u64,
    steps: VecDeque<Step>,
    /// How many are done.
    done: usize,
    total: usize,
    now: Option<Now>,
    /// Since when every step is done.
    since_done: Option<Instant>,
    /// What the windows showed then, and since when.
    windows: Option<(String, Instant)>,
    answer: Answer,
}

/// The step under way.
struct Now {
    step: Step,
    since: Instant,
    /// How far it is: each step counts its own.
    phase: u8,
    /// Since when it is in this phase.
    phase_since: Instant,
    /// Whom it is about, once known.
    vid: Option<u32>,
    /// Where it goes.
    goal: Option<Point>,
    /// Whether an NPC answered it with a guild to found, or why not.
    answered: bool,
}

/// How a step goes, after a look at it.
enum Progress {
    /// Under way.
    Going,
    /// Done.
    Done,
}

impl Runner {
    pub(crate) fn new(requests: Requests) -> Self {
        Self {
            requests,
            queue: VecDeque::new(),
            doing: None,
            picture: None,
            stopping: None,
            told: Told::default(),
            news: News::default(),
            taken: false,
        }
    }

    /// Whether the player has the game.
    pub(crate) fn is_taken(&self) -> bool {
        self.taken
    }

    /// The step under way, for whoever watches.
    pub(crate) fn step(&self) -> Option<String> {
        let now = self.doing.as_ref()?.now.as_ref()?;
        Some(now.step.to_string())
    }

    /// The player clicked or typed: the game is theirs, and the agent's
    /// steps stop.
    pub(crate) fn take(&mut self, player: &mut dyn Player) {
        if self.taken {
            return;
        }
        self.taken = true;
        player.stop();
        self.news.say("the player took the game over".to_owned());
        if let Some(doing) = self.doing.take() {
            // A wait for the player goes on: it is what the agent should do.
            let waits = |now: &Now| matches!(now.step, Step::Wait(Until::Player, _));
            if doing.now.as_ref().is_some_and(waits) {
                self.doing = Some(doing);
            } else {
                self.finish(
                    player,
                    doing,
                    Some(
                        "the player took the game over: `wait player` waits until you have it back"
                            .to_owned(),
                    ),
                );
            }
        }
    }

    /// The player gives the game back.
    pub(crate) fn give_back(&mut self, player: &mut dyn Player) {
        if self.taken {
            self.taken = false;
            player.stop();
            self.news.say("the player gave the game back".to_owned());
        }
    }

    /// A frame of the agent's: before the game's own.
    pub(crate) fn turn(&mut self, player: &mut dyn Player) -> Turn {
        let events = player.events();
        if !events.is_empty() {
            let world = player.world().map(|(world, _)| world);
            for event in &events {
                self.news.note(event, world.as_ref(), &player.names());
            }
            // Of a guild to found the world keeps nothing.
            let answers = |event: &Event| match event {
                Event::GuildOffered { .. } => true,
                Event::GuildNotice { name, .. } => name.is_empty(),
                _ => false,
            };
            if events.iter().any(answers)
                && let Some(now) = self.doing.as_mut().and_then(|doing| doing.now.as_mut())
            {
                now.answered = true;
            }
        }
        while let Some(request) = (self.requests)() {
            match request.ask {
                // At once, whatever is under way.
                Ask::Stop => {
                    self.stopping = Some(request.answer);
                    return Turn::Stop;
                }
                Ask::Cancel(id) => {
                    self.cancel(player, id);
                    (request.answer)(Ok(Reply::Text(CANCELLED.to_owned())));
                }
                _ => self.queue.push_back(request),
            }
        }
        if let Some(doing) = self.doing.take() {
            self.go_on(player, doing);
            return Turn::Continue;
        }
        if self.picture.is_some() {
            return Turn::Continue;
        }
        let Some(Request { id, ask, answer }) = self.queue.pop_front() else {
            return Turn::Continue;
        };
        match ask {
            Ask::Look(part) => {
                let reply = self.look(player, part.as_deref());
                answer(reply.map(Reply::Text));
            }
            Ask::Do(steps) => {
                let doing = Doing {
                    id,
                    done: 0,
                    total: steps.len(),
                    steps: steps.into(),
                    now: None,
                    since_done: None,
                    windows: None,
                    answer,
                };
                self.go_on(player, doing);
            }
            Ask::Picture(of) => self.picture = Some((id, of, answer)),
            // Heard above.
            Ask::Cancel(_) | Ask::Stop => {}
        }
        Turn::Continue
    }

    /// Takes back the requests of the number `id`, in the order they came.
    fn cancel(&mut self, player: &mut dyn Player, id: u64) {
        let mut answers = Vec::new();
        if let Some(doing) = self.doing.take_if(|doing| doing.id == id) {
            player.stop();
            answers.push(doing.answer);
        }
        if let Some((_, _, answer)) = self.picture.take_if(|(of, ..)| *of == id) {
            answers.push(answer);
        }
        let (gone, kept): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(|request| request.id == id);
        self.queue = kept;
        answers.extend(gone.into_iter().map(|request| request.answer));
        for answer in answers {
            answer(Err(CANCELLED.to_owned()));
        }
    }

    /// The picture asked for, once: what of it, and who hears it.
    pub(crate) fn take_picture(&mut self) -> Option<(Option<String>, Answer)> {
        self.picture.take().map(|(_, of, answer)| (of, answer))
    }

    /// The game ended, for `why`: whoever still waits hears it.
    pub(crate) fn ended(&mut self, why: &str) {
        if let Some(answer) = self.stopping.take() {
            answer(Ok(Reply::Text("the game ended".to_owned())));
        }
        let waiting = self.doing.take().map(|doing| doing.answer);
        let picture = self.picture.take().map(|(_, _, answer)| answer);
        let queued = std::mem::take(&mut self.queue);
        let queued = queued.into_iter().map(|request| request.answer);
        for answer in waiting.into_iter().chain(picture).chain(queued) {
            answer(Err(why.to_owned()));
        }
    }

    fn look(&mut self, player: &mut dyn Player, part: Option<&str>) -> Result<String, String> {
        let report = report(player);
        if let Some(part) = part {
            return report.part(part);
        }
        let mut out = report.whole(&mut self.told);
        if self.taken {
            out.push_str("\nthe player has the game: `wait player` waits until you have it back");
        }
        let news = self.news.tell();
        if !news.is_empty() {
            out.push_str("\nsince you last looked:\n");
            out.push_str(&news);
        }
        Ok(out)
    }

    /// Another look at the steps under way.
    fn go_on(&mut self, player: &mut dyn Player, mut doing: Doing) {
        if doing.now.is_none() {
            let Some(step) = doing.steps.pop_front() else {
                // All done: the last one's consequences come in, until the
                // windows are still.
                let since = *doing.since_done.get_or_insert_with(Instant::now);
                let windows = report(player).open_windows();
                let still = match &doing.windows {
                    Some((last, at)) if *last == windows => at.elapsed() >= STILL,
                    _ => {
                        doing.windows = Some((windows, Instant::now()));
                        false
                    }
                };
                let waited = since.elapsed();
                if waited >= SETTLE_AT_MOST || (waited >= SETTLE && still) {
                    self.finish(player, doing, None);
                } else {
                    self.doing = Some(doing);
                }
                return;
            };
            if self.taken && !matches!(step, Step::Wait(Until::Player, _)) {
                doing.steps.push_front(step);
                self.finish(
                    player,
                    doing,
                    Some(
                        "the player has the game: `wait player` waits until you have it back"
                            .to_owned(),
                    ),
                );
                return;
            }
            let begun = Instant::now();
            doing.now = Some(Now {
                step,
                since: begun,
                phase: 0,
                phase_since: begun,
                vid: None,
                goal: None,
                answered: false,
            });
        }
        let Some(now) = &mut doing.now else {
            return;
        };
        match self.look_at(player, now) {
            Ok(Progress::Going) => self.doing = Some(doing),
            Ok(Progress::Done) => {
                doing.now = None;
                doing.done += 1;
                self.doing = Some(doing);
            }
            Err(why) => {
                player.stop();
                self.finish(player, doing, Some(why));
            }
        }
    }

    /// The steps are over: the agent hears how far they got, and what
    /// changed.
    fn finish(&mut self, player: &mut dyn Player, doing: Doing, failed: Option<String>) {
        let Doing {
            done,
            total,
            now,
            steps,
            answer,
            ..
        } = doing;
        let mut out = match (&failed, total) {
            (None, 1) => "done".to_owned(),
            (None, _) => format!("done, all {total}"),
            (Some(why), _) => {
                let step = now.map(|now| now.step).or_else(|| steps.front().cloned());
                let step = step.map_or(String::new(), |step| format!(" (`{step}`)"));
                format!("step {} of {total}{step} failed: {why}", done + 1)
            }
        };
        let changes = report(player).changes(&mut self.told);
        let news = self.news.tell();
        for part in [changes, news] {
            if !part.is_empty() {
                out.push('\n');
                out.push_str(&part);
            }
        }
        answer(match failed {
            None => Ok(Reply::Text(out)),
            Some(_) => Err(out),
        });
    }

    /// A look at the step under way: begins it, sees whether it is done.
    fn look_at(&mut self, player: &mut dyn Player, now: &mut Now) -> Result<Progress, String> {
        let going = Ok(Progress::Going);
        let done = Ok(Progress::Done);
        match now.step.clone() {
            Step::Point(at) => {
                if now.phase == 0 {
                    return match reached(player, &at, now)? {
                        Some(spot) => {
                            player.point(spot);
                            now.next();
                            going
                        }
                        None => going,
                    };
                }
                // A frame more: what is under the pointer shows its
                // tooltip.
                if player.gliding() {
                    return going;
                }
                if now.phase == 1 {
                    now.next();
                    return going;
                }
                done
            }
            Step::Click { at, right, shift } => match now.phase {
                0 => {
                    if let Some(spot) = reached(player, &at, now)? {
                        player.point(spot);
                        now.next();
                    }
                    going
                }
                1 if player.gliding() => going,
                1 => {
                    if shift {
                        player.shift(true);
                    }
                    player.button(right, true);
                    now.next();
                    going
                }
                2 => {
                    player.button(right, false);
                    if !shift {
                        return done;
                    }
                    now.next();
                    going
                }
                // Let go once the window has seen the click.
                _ => {
                    player.shift(false);
                    done
                }
            },
            Step::Set { id, value } => match now.phase {
                0 => {
                    let spot = player.slider(&id, value);
                    if let Some(spot) = in_reach(spot, now)? {
                        player.point(spot);
                        now.next();
                    }
                    going
                }
                1 if player.gliding() => going,
                1 => {
                    player.button(false, true);
                    now.next();
                    going
                }
                _ => {
                    player.button(false, false);
                    done
                }
            },
            Step::Fill { id, text } => match now.phase {
                0 => {
                    let field = Target::Widget { id, cell: None };
                    if let Some(spot) = reached(player, &field, now)? {
                        player.point(spot);
                        now.next();
                    }
                    going
                }
                1 if player.gliding() => going,
                1 => {
                    player.button(false, true);
                    now.next();
                    going
                }
                _ => {
                    player.button(false, false);
                    player
                        .type_text(&text, true)
                        .map(|()| Progress::Done)
                        .map_err(|why| {
                            // It was clicked just now.
                            if why == NO_FIELD {
                                "it is no field".to_owned()
                            } else {
                                why
                            }
                        })
                }
            },
            Step::Drag { from, to } => match now.phase {
                0 => {
                    if let Some(spot) = reached(player, &from, now)? {
                        player.point(spot);
                        now.next();
                    }
                    going
                }
                1 | 3 if player.gliding() => going,
                1 => {
                    player.button(false, true);
                    now.next();
                    going
                }
                2 => {
                    if let Some(spot) = reached(player, &to, now)? {
                        player.point(spot);
                        now.next();
                    }
                    going
                }
                _ => {
                    player.button(false, false);
                    done
                }
            },
            Step::Wheel(notches) => player.wheel(notches).map(|()| Progress::Done),
            Step::Type(text) => player.type_text(&text, false).map(|()| Progress::Done),
            Step::Say(text) => player.say(&text).map(|()| Progress::Done),
            Step::Key(key) => {
                if now.phase == 0 {
                    player.key(&key, true)?;
                    now.next();
                    return going;
                }
                player.key(&key, false)?;
                done
            }
            Step::Hold(key, time) => {
                if now.phase == 0 {
                    player.key(&key, true)?;
                    now.next();
                }
                if now.phase_since.elapsed().as_secs_f64() < time {
                    return going;
                }
                player.key(&key, false)?;
                done
            }
            Step::Camera {
                yaw,
                pitch,
                distance,
            } => player.camera(yaw, pitch, distance).map(|()| Progress::Done),
            Step::Walk(..) | Step::Goto(..) => self.walk(player, now),
            Step::Attack(who) => self.attack(player, now, who),
            Step::Talk(who) => self.talk(player, now, who),
            Step::PickUp(who) => self.pick_up(player, now, who),
            Step::Target(who) => {
                let (world, at) = in_game(player)?;
                let vid = whom(&world, at, who, |entity| {
                    world.can_fight(entity) || !entity.dead && entity.kind == EntityKind::Npc
                })
                .ok_or("there is nobody near to target")?;
                if !world.entities.contains_key(&vid) {
                    return Err(format!("{vid} is not near"));
                }
                player.send(Command::Target { vid })?;
                done
            }
            Step::Skill(..) if now.phase > 0 => {
                in_game(player)?;
                if player.charging()? { going } else { done }
            }
            Step::Skill(skill, who) => {
                let (world, at) = in_game(player)?;
                let vid = match who {
                    None => None,
                    Some(who) => Some(
                        whom(&world, at, who, |e| world.can_fight(e))
                            .ok_or("there is no foe near")?,
                    ),
                };
                player.skill(skill, vid)?;
                now.next();
                going
            }
            Step::Use(slot) => {
                let (world, _) = in_game(player)?;
                holds(&world, slot)?;
                let window = m2_core::Window::Inventory;
                player.send(Command::UseItem { window, slot })?;
                done
            }
            Step::Drop(slot) => {
                let (world, _) = in_game(player)?;
                let count = holds(&world, slot)?;
                player.send(Command::Drop { slot, count })?;
                done
            }
            Step::Buy(position) => {
                let (world, _) = in_game(player)?;
                let shop = world.shop.as_ref().ok_or("no shop is open: talk first")?;
                if !shop.goods.contains_key(&position) {
                    return Err(format!("the shop sells nothing in place {position}"));
                }
                let stall = shop.stall.as_ref().map(|stall| stall.number);
                player.send(Command::Buy { position, stall })?;
                done
            }
            Step::Sell(slot) => {
                let (world, _) = in_game(player)?;
                if world.shop.is_none() {
                    return Err("no shop is open: talk first".to_owned());
                }
                holds(&world, slot)?;
                player.send(Command::Sell { slot, count: None })?;
                done
            }
            Step::Restart { town } => {
                let (world, _) = in_game(player)?;
                let dead = world.my_entity().is_some_and(|me| me.dead);
                if now.phase == 0 {
                    if !dead {
                        return Err("you are not dead".to_owned());
                    }
                    player.send(Command::Restart { town })?;
                    now.next();
                    return going;
                }
                if !dead {
                    return done;
                }
                if now.since.elapsed() > REACH_LIMIT {
                    return Err("the server did not bring you back to life".to_owned());
                }
                going
            }
            Step::Wait(until, most) => self.wait(player, now, &until, most),
        }
    }

    fn walk(&mut self, player: &mut dyn Player, now: &mut Now) -> Result<Progress, String> {
        let (world, at) = in_game(player)?;
        let me = alive(&world)?;
        let here = me.track.point(at);
        let Some(goal) = now.goal else {
            let centimetres = |metres: f64| (metres * 100.0).round() as i32;
            let from = match now.step {
                Step::Goto(..) => player.map().map_or(Point::new(0, 0), |(_, corner)| corner),
                _ => here,
            };
            let (Step::Walk(x, y) | Step::Goto(x, y)) = now.step else {
                return Ok(Progress::Done);
            };
            let goal = Point::new(
                from.x.saturating_add(centimetres(x)),
                from.y.saturating_add(centimetres(y)),
            );
            if here.distance(goal) < 1.0 {
                return Ok(Progress::Done);
            }
            player.begin(Errand::Walk(goal))?;
            now.goal = Some(goal);
            now.next();
            return Ok(Progress::Going);
        };
        let walking = me.track.is_walking(at) || world.path.is_some();
        if walking || now.phase_since.elapsed() < BEGIN {
            if now.since.elapsed() > WALK_LIMIT {
                return Err("still walking after two minutes".to_owned());
            }
            return Ok(Progress::Going);
        }
        let short = here.distance(goal);
        if short > THERE {
            return Err(format!(
                "stopped {:.0} m short: walls, or the server, are in the way",
                short / 100.0
            ));
        }
        Ok(Progress::Done)
    }

    fn attack(
        &mut self,
        player: &mut dyn Player,
        now: &mut Now,
        who: Who,
    ) -> Result<Progress, String> {
        let (world, at) = in_game(player)?;
        alive(&world)?;
        let Some(vid) = now.vid else {
            let vid =
                whom(&world, at, who, |e| world.can_fight(e)).ok_or("there is no foe near")?;
            match world.entities.get(&vid) {
                None => return Err(format!("{vid} is not near")),
                Some(foe) if !world.can_fight(foe) => return Err(format!("{vid} can't be fought")),
                Some(_) => {}
            }
            player.begin(Errand::Attack(vid))?;
            now.vid = Some(vid);
            now.next();
            return Ok(Progress::Going);
        };
        if world.entities.get(&vid).is_none_or(|foe| foe.dead) {
            player.stop();
            return Ok(Progress::Done);
        }
        if now.phase_since.elapsed() > BEGIN && !player.on(Errand::Attack(vid)) {
            return Err(format!("{vid} can't be reached"));
        }
        if now.since.elapsed() > FIGHT_LIMIT {
            return Err(format!(
                "{vid} is not dead after {} s",
                FIGHT_LIMIT.as_secs()
            ));
        }
        Ok(Progress::Going)
    }

    fn talk(
        &mut self,
        player: &mut dyn Player,
        now: &mut Now,
        who: Who,
    ) -> Result<Progress, String> {
        let (world, at) = in_game(player)?;
        alive(&world)?;
        let Some(vid) = now.vid else {
            let talks =
                |entity: &m2_core::Entity| entity.kind == EntityKind::Npc || entity.stall.is_some();
            let vid = whom(&world, at, who, talks).ok_or("there is no NPC near")?;
            if !world.entities.contains_key(&vid) {
                return Err(format!("{vid} is not near"));
            }
            player.begin(Errand::Talk(vid))?;
            now.vid = Some(vid);
            now.next();
            return Ok(Progress::Going);
        };
        if player.on(Errand::Talk(vid)) {
            if now.since.elapsed() > REACH_LIMIT {
                return Err(format!("{vid} can't be reached"));
            }
            now.phase_since = Instant::now();
            return Ok(Progress::Going);
        }
        let answered = now.answered
            || world.shop.as_ref().is_some_and(|shop| shop.vid == vid)
            || world.teacher.is_some_and(|teacher| teacher.vid == vid)
            || world
                .stable
                .as_ref()
                .is_some_and(|stable| stable.vid == vid)
            || world.storeroom.is_some_and(|room| room.vid == vid);
        if answered {
            return Ok(Progress::Done);
        }
        if now.phase_since.elapsed() > ANSWER {
            self.news.say(format!("{vid} opened nothing"));
            return Ok(Progress::Done);
        }
        Ok(Progress::Going)
    }

    fn pick_up(
        &mut self,
        player: &mut dyn Player,
        now: &mut Now,
        who: Who,
    ) -> Result<Progress, String> {
        let (world, at) = in_game(player)?;
        let me = alive(&world)?;
        let Some(vid) = now.vid else {
            let here = me.track.point(at);
            let vid = match who {
                Who::Number(vid) => vid,
                Who::Nearest => {
                    crate::ground::nearest_item(&world, here, &std::collections::BTreeSet::new())
                        .ok_or("there is nothing on the ground near that you may take")?
                }
            };
            if !world.ground.contains_key(&vid) {
                return Err(format!("no item {vid} is on the ground near"));
            }
            player.begin(Errand::PickUp(vid))?;
            now.vid = Some(vid);
            now.next();
            return Ok(Progress::Going);
        };
        if !world.ground.contains_key(&vid) {
            return Ok(Progress::Done);
        }
        if player.on(Errand::PickUp(vid)) {
            if now.since.elapsed() > REACH_LIMIT {
                return Err(format!("{vid} can't be reached"));
            }
            now.phase_since = Instant::now();
            return Ok(Progress::Going);
        }
        if now.phase_since.elapsed() > ANSWER {
            return Err(format!(
                "{vid} is still on the ground: not yours, no room in the bag, or out of reach"
            ));
        }
        Ok(Progress::Going)
    }

    fn wait(
        &mut self,
        player: &mut dyn Player,
        now: &Now,
        until: &Until,
        most: f64,
    ) -> Result<Progress, String> {
        let late = now.since.elapsed().as_secs_f64() >= most;
        let shown = |player: &mut dyn Player, id: &str| {
            player
                .outline()
                .iter()
                .any(|shown| shown.id == id || shown.window == id)
        };
        let is_so = match until {
            Until::Time => {
                return Ok(if late {
                    Progress::Done
                } else {
                    Progress::Going
                });
            }
            Until::Screen(screens) => screens.split('|').any(|s| s == player.screen()),
            Until::Shown(id) => shown(player, id),
            Until::Hidden(id) => !shown(player, id),
            Until::Words(words) => self.news.mentions(words),
            Until::Gone(vid) => player.world().is_none_or(|(world, _)| {
                !world.ground.contains_key(vid)
                    && world.entities.get(vid).is_none_or(|entity| entity.dead)
            }),
            Until::Player => !self.taken,
        };
        if is_so {
            return Ok(Progress::Done);
        }
        if late {
            return Err(format!(
                "not so after {most} s; the screen is {}",
                player.screen()
            ));
        }
        Ok(Progress::Going)
    }
}

impl Now {
    fn next(&mut self) {
        self.phase = self.phase.saturating_add(1);
        self.phase_since = Instant::now();
    }
}

/// The state as whatever plays shows it now.
fn report(player: &mut dyn Player) -> Report {
    let world = player.world();
    let failure = player.failure();
    let outline = player.outline();
    let tooltip = player.tooltip();
    let carried = player.carried();
    Report::of(&Seen {
        screen: player.screen(),
        failure: failure.as_deref(),
        world: world.as_ref().map(|(world, now)| (world, *now)),
        map: player.map(),
        names: player.names(),
        outline: &outline,
        tooltip: &tooltip,
        carried: carried.as_deref(),
    })
}

/// Where `target` is, once a player could click it.
fn reached(
    player: &mut dyn Player,
    target: &Target,
    now: &Now,
) -> Result<Option<(f32, f32)>, String> {
    in_reach(player.spot(target), now)
}

/// The spot, or none yet: a window may take a moment to open.
fn in_reach(spot: Result<(f32, f32), Missed>, now: &Now) -> Result<Option<(f32, f32)>, String> {
    match spot {
        Ok(spot) => Ok(Some(spot)),
        Err(missed) if missed.may_pass && now.phase_since.elapsed() < PATIENCE => Ok(None),
        Err(missed) => Err(missed.why),
    }
}

/// The world, while our character is in the game.
fn in_game(player: &mut dyn Player) -> Result<(World, Millis), String> {
    let screen = player.screen();
    match player.world() {
        Some((world, now)) if screen == "game" && world.my_entity().is_some() => Ok((world, now)),
        _ => Err(format!("you are not in the game: the screen is {screen}")),
    }
}

fn alive(world: &World) -> Result<&m2_core::Entity, String> {
    world
        .my_entity()
        .filter(|me| !me.dead)
        .ok_or_else(|| "you are dead: `restart here` or `restart town`".to_owned())
}

/// How many the bag's or a worn slot holds.
fn holds(world: &World, slot: u16) -> Result<u8, String> {
    world
        .items
        .get(&(m2_core::Window::Inventory, slot))
        .map(|item| item.count)
        .ok_or_else(|| format!("slot {slot} is empty"))
}

/// The one of this number, or the nearest `fits` lets through; never our
/// own character.
fn whom(
    world: &World,
    now: Millis,
    who: Who,
    fits: impl Fn(&m2_core::Entity) -> bool,
) -> Option<u32> {
    let me = world.my_entity()?;
    let here = me.track.point(now);
    match who {
        Who::Number(vid) => Some(vid),
        Who::Nearest => world
            .entities
            .values()
            .filter(|entity| entity.vid != me.vid && fits(entity))
            .min_by(|a, b| {
                let far = |entity: &m2_core::Entity| here.distance(entity.track.point(now));
                far(a).total_cmp(&far(b))
            })
            .map(|entity| entity.vid),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use m2_core::{Empire, Me, MoveKind, Track};

    use super::*;

    /// Plays nothing: notes what it is asked, and shows what the test sets.
    #[derive(Default)]
    struct Fake {
        did: Vec<String>,
        world: Option<World>,
        /// What a window shows, by id; the others may still open.
        spots: Vec<&'static str>,
        /// How often a spot was asked for.
        asked: u32,
        /// What it says of a skill on its way, one look after another.
        charge: VecDeque<Result<bool, String>>,
        /// What happens as it is asked next.
        events: Vec<Event>,
        /// Whether its errands are over as they begin.
        arrived: bool,
    }

    impl Fake {
        /// In the game, our character standing at 0, 0.
        fn in_game() -> Self {
            let mut world = World {
                me: Some(Me {
                    vid: 1,
                    name: "Ann".to_owned(),
                    class: 0,
                    empire: Empire::Shinsoo,
                    position: (0, 0, 0),
                }),
                ..World::default()
            };
            world.entities.insert(1, someone(1, EntityKind::Player, 0));
            world
                .entities
                .insert(7, someone(7, EntityKind::Monster, 500));
            world
                .entities
                .insert(8, someone(8, EntityKind::Monster, 200));
            world.entities.insert(9, someone(9, EntityKind::Npc, 100));
            Self {
                world: Some(world),
                ..Self::default()
            }
        }
    }

    fn someone(vid: u32, kind: EntityKind, east: i32) -> m2_core::Entity {
        m2_core::Entity {
            vid,
            kind,
            race: 101,
            track: Track::still(Point::new(east, 0), Millis(0)),
            angle: 0,
            z: 0,
            action: MoveKind::Wait,
            argument: 0,
            move_speed: 100,
            attack_speed: 100,
            state: 0,
            affects: 0,
            parts: [0; 4],
            dead: false,
            health: None,
            info: None,
            mount: 0,
            skills: Vec::new(),
            line: None,
            fall: None,
            attacked: None,
            emote: None,
            stall: None,
        }
    }

    impl Player for Fake {
        fn world(&mut self) -> Option<(World, Millis)> {
            Some((self.world.clone()?, Millis(10_000)))
        }
        fn events(&mut self) -> Vec<Event> {
            std::mem::take(&mut self.events)
        }
        fn screen(&self) -> &'static str {
            if self.world.is_some() {
                "game"
            } else {
                "login"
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
        fn spot(&mut self, target: &Target) -> Result<(f32, f32), Missed> {
            self.asked += 1;
            match target {
                Target::Widget { id, .. } if self.spots.contains(&id.as_str()) => Ok((1.0, 2.0)),
                Target::Widget { id, .. } if id == "later" => {
                    if self.asked > 3 {
                        return Ok((3.0, 4.0));
                    }
                    Err(Missed {
                        why: "not yet".to_owned(),
                        may_pass: true,
                    })
                }
                _ => Err(Missed::never("no such thing")),
            }
        }
        fn slider(&mut self, _id: &str, _value: f32) -> Result<(f32, f32), Missed> {
            Ok((5.0, 6.0))
        }
        fn point(&mut self, (x, y): (f32, f32)) {
            self.did.push(format!("point {x},{y}"));
        }
        fn button(&mut self, right: bool, down: bool) {
            let button = if right { "right" } else { "left" };
            let way = if down { "down" } else { "up" };
            self.did.push(format!("{button} {way}"));
        }
        fn shift(&mut self, held: bool) {
            let way = if held { "down" } else { "up" };
            self.did.push(format!("shift {way}"));
        }
        fn wheel(&mut self, _notches: f32) -> Result<(), String> {
            Ok(())
        }
        fn key(&mut self, key: &Press, down: bool) -> Result<(), String> {
            let way = if down { "down" } else { "up" };
            self.did.push(format!("{key} {way}"));
            Ok(())
        }
        fn type_text(&mut self, text: &str, replace: bool) -> Result<(), String> {
            if !replace {
                return Err(NO_FIELD.to_owned());
            }
            if text.len() > 8 {
                return Err("it took only 8".to_owned());
            }
            self.did.push(format!("fill {text}"));
            Ok(())
        }
        fn say(&mut self, text: &str) -> Result<(), String> {
            self.did.push(format!("say {text}"));
            Ok(())
        }
        fn camera(
            &mut self,
            _yaw: Option<f32>,
            _pitch: Option<f32>,
            _distance: Option<f32>,
        ) -> Result<(), String> {
            Ok(())
        }
        fn begin(&mut self, errand: Errand) -> Result<(), String> {
            self.did.push(format!("{errand:?}"));
            Ok(())
        }
        fn on(&self, _errand: Errand) -> bool {
            !self.arrived
        }
        fn stop(&mut self) {
            self.did.push("stop".to_owned());
        }
        fn skill(&mut self, skill: u8, at: Option<u32>) -> Result<(), String> {
            self.did.push(format!("skill {skill} {at:?}"));
            Ok(())
        }
        fn charging(&mut self) -> Result<bool, String> {
            self.charge.pop_front().unwrap_or(Ok(false))
        }
        fn send(&mut self, command: Command) -> Result<(), String> {
            self.did.push(format!("{command:?}"));
            Ok(())
        }
    }

    type Heard = Rc<RefCell<Vec<Result<Reply, String>>>>;

    /// A runner, what it is asked next, and what it replied.
    fn runner() -> (Runner, Rc<RefCell<VecDeque<Request>>>, Heard) {
        let asks: Rc<RefCell<VecDeque<Request>>> = Rc::default();
        let next = Rc::clone(&asks);
        let runner = Runner::new(Box::new(move || next.borrow_mut().pop_front()));
        (runner, asks, Rc::default())
    }

    fn ask(asks: &Rc<RefCell<VecDeque<Request>>>, heard: &Heard, ask: Ask) {
        ask_as(0, asks, heard, ask);
    }

    /// Asks with the request's number.
    fn ask_as(number: u64, asks: &Rc<RefCell<VecDeque<Request>>>, heard: &Heard, ask: Ask) {
        let heard = Rc::clone(heard);
        asks.borrow_mut().push_back(Request {
            id: number,
            ask,
            answer: Box::new(move |reply| heard.borrow_mut().push(reply)),
        });
    }

    fn steps(lines: &[&str]) -> Ask {
        Ask::Do(
            lines
                .iter()
                .map(|line| Step::parse(line).unwrap())
                .collect(),
        )
    }

    /// Turns until there are `replies`, for a few seconds at most.
    fn turn_until(runner: &mut Runner, player: &mut Fake, heard: &Heard, replies: usize) {
        let since = Instant::now();
        while heard.borrow().len() < replies {
            assert!(since.elapsed() < Duration::from_secs(8), "{:?}", player.did);
            assert_eq!(runner.turn(player), Turn::Continue);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn text(reply: &Result<Reply, String>) -> &str {
        match reply {
            Ok(Reply::Text(text)) | Err(text) => text,
            Ok(Reply::Picture { text, .. }) => text,
        }
    }

    #[test]
    fn steps_are_done_in_order_and_a_click_waits_for_its_window() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake {
            spots: vec!["menu"],
            ..Fake::in_game()
        };
        ask(
            &asks,
            &heard,
            steps(&[
                "click menu",
                "rclick later 3",
                "click later 3 shift",
                "key i",
                "set volume 0.5",
                "fill menu 1",
            ]),
        );
        turn_until(&mut runner, &mut player, &heard, 1);
        assert_eq!(
            player.did,
            [
                "point 1,2",
                "left down",
                "left up",
                "point 3,4",
                "right down",
                "right up",
                "point 3,4",
                "shift down",
                "left down",
                "left up",
                "shift up",
                "i down",
                "i up",
                "point 5,6",
                "left down",
                "left up",
                "point 1,2",
                "left down",
                "left up",
                "fill 1",
            ]
        );
        assert!(text(&heard.borrow()[0]).starts_with("done, all 6"));
    }

    #[test]
    fn a_wait_for_several_screens_ends_at_any_of_them() {
        for (screens, comes) in [
            ("game", true),
            ("select|game", true),
            ("game|create", true),
            ("select|create", false),
        ] {
            let (mut runner, asks, heard) = runner();
            let mut player = Fake::in_game();
            let line = format!("wait screen={screens} 0.05");
            ask(&asks, &heard, steps(&[&line]));
            turn_until(&mut runner, &mut player, &heard, 1);
            assert_eq!(heard.borrow()[0].is_ok(), comes, "{line}");
        }
    }

    #[test]
    fn the_first_step_that_fails_ends_them_and_is_named() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake::in_game();
        let began = Instant::now();
        ask(&asks, &heard, steps(&["say hi", "click nope", "say bye"]));
        turn_until(&mut runner, &mut player, &heard, 1);
        assert!(began.elapsed() < Duration::from_secs(1), "at once");
        let heard = heard.borrow();
        assert!(heard[0].is_err());
        let told = text(&heard[0]);
        assert!(
            told.starts_with("step 2 of 3 (`click nope`) failed: no such thing"),
            "{told}"
        );
        assert_eq!(player.did, ["say hi", "stop"]);
    }

    #[test]
    fn an_errand_ends_with_what_it_was_for() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake::in_game();
        ask(&asks, &heard, steps(&["attack nearest"]));
        for _ in 0..3 {
            runner.turn(&mut player);
        }
        assert_eq!(player.did, ["Attack(8)"], "the nearest foe, not the NPC");
        assert!(heard.borrow().is_empty());
        let world = player.world.as_mut().unwrap();
        world.entities.get_mut(&8).unwrap().dead = true;
        turn_until(&mut runner, &mut player, &heard, 1);
        assert!(text(&heard.borrow()[0]).starts_with("done"));

        for (step, says) in [
            ("attack 9", "9 can't be fought"),
            ("attack 99", "99 is not near"),
            ("pickup nearest", "nothing on the ground"),
            ("use 3", "slot 3 is empty"),
            ("buy 0", "no shop is open"),
            ("restart here", "you are not dead"),
            ("type hi", "no field"),
        ] {
            heard.borrow_mut().clear();
            ask(&asks, &heard, steps(&[step]));
            turn_until(&mut runner, &mut player, &heard, 1);
            let heard = heard.borrow();
            assert!(text(&heard[0]).contains(says), "{step}: {:?}", heard[0]);
        }
        player.world = None;
        heard.borrow_mut().clear();
        ask(&asks, &heard, steps(&["walk 3,0"]));
        turn_until(&mut runner, &mut player, &heard, 1);
        let heard = heard.borrow();
        assert!(
            text(&heard[0]).contains("the screen is login"),
            "{:?}",
            heard[0]
        );
    }

    #[test]
    fn the_player_takes_the_game_and_gives_it_back() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake::in_game();
        ask(&asks, &heard, steps(&["attack nearest", "say done"]));
        runner.turn(&mut player);
        assert_eq!(runner.step().as_deref(), Some("attack nearest"));
        runner.take(&mut player);
        assert!(runner.is_taken());
        assert_eq!(player.did.last().map(String::as_str), Some("stop"));
        let first = heard.borrow_mut().pop().unwrap();
        assert!(first.is_err());
        assert!(
            text(&first).contains("step 1 of 2 (`attack nearest`) failed: the player took"),
            "{first:?}"
        );

        // It may look, but not act.
        ask(&asks, &heard, Ask::Look(None));
        ask(&asks, &heard, steps(&["say hi"]));
        turn_until(&mut runner, &mut player, &heard, 2);
        assert!(text(&heard.borrow()[0]).contains("the player has the game"));
        assert!(text(&heard.borrow()[1]).contains("`wait player`"));
        assert!(!player.did.contains(&"say hi".to_owned()));

        // It waits until it has the game back, and goes on.
        heard.borrow_mut().clear();
        ask(&asks, &heard, steps(&["wait player 5", "say hi"]));
        for _ in 0..3 {
            runner.turn(&mut player);
        }
        assert!(heard.borrow().is_empty());
        runner.give_back(&mut player);
        turn_until(&mut runner, &mut player, &heard, 1);
        let told = heard.borrow();
        assert!(text(&told[0]).contains("the player gave the game back"));
        assert_eq!(player.did.last().map(String::as_str), Some("say hi"));
    }

    #[test]
    fn the_nearest_to_talk_to_may_be_a_player_that_keeps_a_shop() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake::in_game();
        let world = player.world.as_mut().unwrap();
        // Nearer than the NPC: one that keeps a shop, and nearer one that
        // keeps none.
        let mut keeper = someone(10, EntityKind::Player, 50);
        keeper.stall = Some(m2_core::StallSign {
            look: 30_000,
            name: "Blades".to_owned(),
        });
        world.entities.insert(10, keeper);
        world
            .entities
            .insert(11, someone(11, EntityKind::Player, 20));
        ask(&asks, &heard, steps(&["talk nearest"]));
        for _ in 0..3 {
            runner.turn(&mut player);
        }
        assert_eq!(player.did, ["Talk(10)"]);
    }

    #[test]
    fn a_talk_about_a_guild_to_found_is_answered() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake {
            arrived: true,
            ..Fake::in_game()
        };
        ask(&asks, &heard, steps(&["talk 9"]));
        runner.turn(&mut player);
        assert!(heard.borrow().is_empty());
        player.events.push(Event::GuildOffered {
            vid: 9,
            level: 40,
            gold: 200_000,
        });
        turn_until(&mut runner, &mut player, &heard, 1);
        let heard = heard.borrow();
        let told = text(&heard[0]);
        assert!(told.contains("vid 9 lets you found a guild"), "{told}");
        assert!(!told.contains("opened nothing"), "{told}");
    }

    #[test]
    fn a_field_too_short_for_the_text_is_told() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake {
            spots: vec!["menu"],
            ..Fake::in_game()
        };
        ask(&asks, &heard, steps(&["fill menu 123456789"]));
        turn_until(&mut runner, &mut player, &heard, 1);
        let told = heard.borrow();
        assert!(text(&told[0]).contains("failed: it took only 8"));
    }

    #[test]
    fn a_skill_that_runs_up_to_its_foe_is_done_when_it_is_used() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake {
            charge: [Ok(true), Ok(true), Ok(false)].into(),
            ..Fake::in_game()
        };
        ask(&asks, &heard, steps(&["skill 5 nearest", "say used"]));
        turn_until(&mut runner, &mut player, &heard, 1);
        assert_eq!(player.did, ["skill 5 Some(8)", "say used"]);
        assert!(player.charge.is_empty(), "the next step waited for it");

        // It comes to nothing on the way: the step fails, and says why.
        player.did.clear();
        player.charge = [Ok(true), Err("no mana".to_owned())].into();
        ask(&asks, &heard, steps(&["skill 5 nearest", "say used"]));
        turn_until(&mut runner, &mut player, &heard, 2);
        let told = heard.borrow();
        assert!(
            text(&told[1]).starts_with("step 1 of 2 (`skill 5 nearest`) failed: no mana"),
            "{:?}",
            told[1]
        );
        assert_eq!(player.did, ["skill 5 Some(8)", "stop"]);
    }

    #[test]
    fn only_the_request_named_is_taken_back() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake::in_game();
        ask_as(1, &asks, &heard, steps(&["wait 0.05", "say one"]));
        ask_as(2, &asks, &heard, Ask::Picture(None));
        ask_as(3, &asks, &heard, steps(&["say three"]));
        runner.turn(&mut player);
        // One that waits its turn: the steps under way go on.
        ask_as(9, &asks, &heard, Ask::Cancel(3));
        runner.turn(&mut player);
        assert!(player.did.is_empty(), "{:?}", player.did);
        turn_until(&mut runner, &mut player, &heard, 3);
        assert_eq!(player.did, ["say one"]);
        // The picture, before the frame that would be it.
        runner.turn(&mut player);
        ask_as(9, &asks, &heard, Ask::Cancel(2));
        runner.turn(&mut player);
        assert!(runner.take_picture().is_none());
        // One that was answered: nothing.
        ask_as(4, &asks, &heard, steps(&["wait 60"]));
        ask_as(9, &asks, &heard, Ask::Cancel(1));
        runner.turn(&mut player);
        assert!(runner.step().is_some());
        // The steps under way.
        ask_as(9, &asks, &heard, Ask::Cancel(4));
        runner.turn(&mut player);
        assert_eq!(player.did, ["say one", "stop"]);
        let told: Vec<String> = heard.borrow().iter().map(|r| text(r).to_owned()).collect();
        assert_eq!(told[..2], ["cancelled"; 2]);
        assert!(told[2].starts_with("done, all 2"), "{told:?}");
        assert_eq!(told[3..], ["cancelled"; 5]);
    }

    #[test]
    fn cancelling_and_stopping_do_not_wait_for_the_steps() {
        let (mut runner, asks, heard) = runner();
        let mut player = Fake::in_game();
        ask(&asks, &heard, steps(&["wait 60"]));
        ask(&asks, &heard, Ask::Look(None));
        runner.turn(&mut player);
        ask(&asks, &heard, Ask::Cancel(0));
        runner.turn(&mut player);
        let told: Vec<String> = heard.borrow().iter().map(|r| text(r).to_owned()).collect();
        assert_eq!(told, ["cancelled"; 3]);

        heard.borrow_mut().clear();
        ask(&asks, &heard, steps(&["wait 60"]));
        runner.turn(&mut player);
        ask(&asks, &heard, Ask::Stop);
        assert_eq!(runner.turn(&mut player), Turn::Stop);
        runner.ended("it ended");
        let told: Vec<String> = heard.borrow().iter().map(|r| text(r).to_owned()).collect();
        assert_eq!(told, ["the game ended", "it ended"]);
    }
}
