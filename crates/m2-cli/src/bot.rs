//! `openm2 bot`: a headless client that logs in, creates its character if
//! asked, enters the game, says its lines, uses and drops the items it is
//! told to, fights a monster if told to, picks up what lies at its feet if
//! told to, buys and sells in an NPC's shop if told to, learns a teacher's
//! skill group if told to, levels and uses skills if told to, whispers and
//! makes or ends friendships if told to, makes or joins a party if told to,
//! walks where it is told, stays a while and logs out.
//! Used as an end-to-end test of protocol, core and net together, against
//! openm2's own server.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Args, ValueEnum};
use m2_client::cli::{ServerArgs, open_capture, parse_walk, print_event, shown, stamp};
use m2_core::{
    CharacterChoice, CharacterClass, ChatKind, Command, Empire, EntityKind, Event, FriendNotice,
    GOLD_POINT, Millis, NewCharacter, Point, SHOP_PLACES, Session, SessionConfig, Stage,
    WhisperKind, WhisperRefusal, Window, valid_character_name,
};
use m2_net::Controller;

/// Walks start when our character appears in the world, or this long after
/// entering if the server never shows it.
const WALK_WAIT_MS: u64 = 2_000;

/// `--fight` gives up waiting for a monster this long after entering.
const FOE_WAIT_MS: u64 = 10_000;

/// `--fight` gives up a fight after this long.
const FIGHT_LIMIT_MS: u64 = 60_000;

/// The bot attacks a monster no farther than this, in centimetres, and walks
/// up to [`STAND_OFF`] from it when it is farther: about a warrior's reach
/// with a sword (`combat.md`).
const REACH: f64 = 180.0;
const STAND_OFF: f64 = 100.0;

/// The bot's rhythm without motion data: a swing a second, hitting 200 ms
/// in, as a warrior's first one-handed combo motion does (1 s long, its hit
/// starting at 0.19 s in the human's client).
const SWING_MS: u64 = 1_000;
const HIT_MS: u64 = 200;

/// Combo steps the bot cycles through.
const COMBO_STEPS: u8 = 4;

/// `--restart` comes back to life this long after dying.
const RESTART_DELAY_MS: u64 = 3_000;

/// `--drop` and `--drop-gold` wait this long after entering, for the
/// server's items.
const DROP_WAIT_MS: u64 = 2_000;

/// `--pick-up` takes what lies this close to our character, in centimetres.
const PICK_UP_REACH: f64 = 300.0;

/// `--shop` gives up waiting for an NPC, or for its shop, this long after
/// entering.
const SHOP_WAIT_MS: u64 = 10_000;

/// `--skill` uses its first skill this long after entering (for the
/// server's skill levels, and a monster to appear), and each next one this
/// long after the last.
const SKILL_WAIT_MS: u64 = 2_000;

/// A skill's motion hits a monster no farther than this, in centimetres,
/// this long after it starts: about Three-Way Cut's reach and first hit
/// (its first attack sphere, 2 m ahead and 1.2 m wide, at 0.16 s).
const SKILL_REACH: f64 = 300.0;
const SKILL_HIT_MS: u64 = 160;

/// `--whisper` and `--befriend` try again this long after the server said
/// nobody of that name is in the game, until this long after entering:
/// another bot started at the same time may still be on its way in.
const SOCIAL_RETRY_MS: u64 = 1_000;
const SOCIAL_WAIT_MS: u64 = 10_000;

/// `--invite` leaves this long between two invitations: the server takes
/// five in ten seconds.
const INVITE_EVERY_MS: u64 = 2_100;

/// Arguments of `openm2 bot`.
#[derive(Debug, Args)]
pub struct BotArgs {
    #[command(flatten)]
    server: ServerArgs,
    /// Sign in with the server's provider of this id (`openm2-server`'s
    /// providers file): the bot prints the address to open in a browser,
    /// and waits for it; `key` signs in with the device's own key
    #[arg(long, value_name = "ID")]
    provider: String,
    /// The device's key file, for `--provider key` (default:
    /// device-key.pem beside OPENM2_SETTINGS); made when there is none
    #[arg(long = "device-key", value_name = "FILE")]
    device_key: Option<PathBuf>,
    /// Character slot to play (0-3); default: the first character
    #[arg(long, conflicts_with = "create")]
    slot: Option<u8>,
    /// Play the character with this name, creating it first if the account
    /// has none by that name (1-24 ASCII letters and digits)
    #[arg(long, value_name = "NAME")]
    create: Option<String>,
    /// Class and gender of a character made by --create
    #[arg(long, value_enum, default_value_t = ClassArg::WarriorMale, requires = "create")]
    class: ClassArg,
    /// Empire for --create when the account has no characters yet; an account
    /// with characters keeps its empire
    #[arg(long, value_enum, default_value_t = EmpireArg::Shinsoo, requires = "create")]
    empire: EmpireArg,
    /// Say this in normal chat after entering the game (repeatable); slash
    /// commands work too, e.g. `/skillgroup 1` chooses a skill group
    #[arg(long)]
    say: Vec<String>,
    /// After entering and saying its lines, use the item in this slot of
    /// the inventory (repeatable): put it on, or take it off from slot 90 up
    #[arg(long = "use", value_name = "SLOT")]
    uses: Vec<u16>,
    /// 2 s after entering, drop the item in this slot of the bag, the whole
    /// stack (repeatable)
    #[arg(long = "drop", value_name = "SLOT")]
    drops: Vec<u16>,
    /// 2 s after entering, drop this much gold
    #[arg(long, value_name = "AMOUNT")]
    drop_gold: Option<u32>,
    /// Pick up every item that appears on the ground within 3 m of our
    /// character: what it dropped, what a monster it killed left
    #[arg(long)]
    pick_up: bool,
    /// Fight the first monster that appears after entering: walk up to it
    /// and attack until it dies, for at most 60 s. Walks wait until the
    /// fight is over
    #[arg(long)]
    fight: bool,
    /// When our character dies, come back to life where it fell 3 s later
    #[arg(long)]
    restart: bool,
    /// After the stay, leave the game for the character list once and
    /// enter again (the character the login picked), then stay again and
    /// log out
    #[arg(long)]
    change_character: bool,
    /// Talk to the first NPC that appears after entering: its shop opens if
    /// it has one. Then buy and sell what --buy and --sell say, and close
    /// the shop
    #[arg(long)]
    shop: bool,
    /// When the shop opens, buy what lies in this place of it, 0-39
    /// (repeatable)
    #[arg(long = "buy", value_name = "PLACE", requires = "shop")]
    buys: Vec<u8>,
    /// When the shop opens, sell the item in this slot of the bag, the whole
    /// stack (repeatable)
    #[arg(long = "sell", value_name = "SLOT", requires = "shop")]
    sells: Vec<u16>,
    /// Talk to the first NPC that appears after entering, and learn its
    /// skill group when it shows what it teaches (a teacher of
    /// `teachers.toml`)
    #[arg(long, conflicts_with = "shop")]
    learn: bool,
    /// Talk to the first NPC that appears after entering, and train our
    /// mount once when it shows what it trains (a stable of `mounts.toml`)
    #[arg(long, conflicts_with_all = ["shop", "learn"])]
    train: bool,
    /// Get on our mount as soon as we have one (with `--say "/mount 1"` for
    /// a game master); the walks are ridden
    #[arg(long)]
    ride: bool,
    /// After entering (with --learn, once the group is learned), spend a
    /// skill point on this skill (repeatable; the skill's number, e.g. 1
    /// for the warrior's Three-Way Cut)
    #[arg(long = "skill-up", value_name = "SKILL")]
    skill_ups: Vec<u8>,
    /// After entering, spend a status point on this stat (repeatable; its
    /// point number: 12 strength, 13 vitality, 14 dexterity, 15
    /// intelligence)
    #[arg(long = "raise-status", value_name = "POINT", value_parser = clap::value_parser!(u8).range(12..=15))]
    raise_statuses: Vec<u8>,
    /// 2 s after entering, use this skill at the nearest monster (walking up
    /// to it first when it is farther than 3 m) and hit it, or where it
    /// faces without one (repeatable, 2 s apart)
    #[arg(long = "skill", value_name = "SKILL")]
    skills: Vec<u8>,
    /// After entering, whisper TEXT to the character NAME: NAME=TEXT
    /// (repeatable). The bot prints that it went out, never the text; while
    /// nobody of that name is in the game it tries again every second, for
    /// 10 s after entering
    #[arg(long = "whisper", value_name = "NAME=TEXT", value_parser = parse_whisper)]
    whispers: Vec<(String, String)>,
    /// After entering, ask the character NAME to be our friend (repeatable),
    /// trying again as --whisper does while it is not in the game
    #[arg(long = "befriend", value_name = "NAME", value_parser = parse_name)]
    befriends: Vec<String>,
    /// Accept every friend request
    #[arg(long)]
    accept_friends: bool,
    /// After entering, end the friendship with the character NAME
    /// (repeatable)
    #[arg(long = "unfriend", value_name = "NAME", value_parser = parse_name)]
    unfriends: Vec<String>,
    /// Invite the character NAME to our party once we see it (repeatable)
    #[arg(long = "invite", value_name = "NAME", value_parser = parse_name)]
    invites: Vec<String>,
    /// Accept every invitation to a party, and every request to join ours
    #[arg(long)]
    accept_party: bool,
    /// After entering, walk this many metres east and south: DX,DY
    /// (repeatable; each walk starts where the last one ended)
    #[arg(long, value_name = "DX,DY", value_parser = parse_walk, allow_hyphen_values = true)]
    walk: Vec<(i32, i32)>,
    /// Seconds to stay in the game before logging out, counted after the
    /// last walk
    #[arg(long, default_value_t = 5.0)]
    stay: f64,
    /// Write every message to this .m2cap file (tickets and providers' codes
    /// blanked)
    #[arg(long)]
    capture: Option<PathBuf>,
    /// Print the final world state
    #[arg(long)]
    dump_state: bool,
}

/// `--class` values.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum ClassArg {
    WarriorMale,
    WarriorFemale,
    NinjaMale,
    NinjaFemale,
    SuraMale,
    SuraFemale,
    ShamanMale,
    ShamanFemale,
}

impl From<ClassArg> for CharacterClass {
    fn from(class: ClassArg) -> Self {
        match class {
            ClassArg::WarriorMale => CharacterClass::WarriorMale,
            ClassArg::WarriorFemale => CharacterClass::WarriorFemale,
            ClassArg::NinjaMale => CharacterClass::NinjaMale,
            ClassArg::NinjaFemale => CharacterClass::NinjaFemale,
            ClassArg::SuraMale => CharacterClass::SuraMale,
            ClassArg::SuraFemale => CharacterClass::SuraFemale,
            ClassArg::ShamanMale => CharacterClass::ShamanMale,
            ClassArg::ShamanFemale => CharacterClass::ShamanFemale,
        }
    }
}

/// `--empire` values.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum EmpireArg {
    /// Red
    Shinsoo,
    /// Yellow
    Chunjo,
    /// Blue
    Jinno,
}

impl From<EmpireArg> for Empire {
    fn from(empire: EmpireArg) -> Self {
        match empire {
            EmpireArg::Shinsoo => Empire::Shinsoo,
            EmpireArg::Chunjo => Empire::Chunjo,
            EmpireArg::Jinno => Empire::Jinno,
        }
    }
}

/// `--whisper` values: a character's name, `=`, and a chat line.
fn parse_whisper(text: &str) -> Result<(String, String), String> {
    let (name, line) = text
        .split_once('=')
        .ok_or_else(|| "a whisper is NAME=TEXT".to_owned())?;
    let name = parse_name(name)?;
    if line.is_empty() || line.len() > 512 || line.chars().any(char::is_control) {
        return Err("a whisper's text is 1 to 512 bytes, without control characters".to_owned());
    }
    Ok((name, line.to_owned()))
}

/// `--befriend` and `--unfriend` values: a character's name.
fn parse_name(name: &str) -> Result<String, String> {
    if valid_character_name(name) {
        Ok(name.to_owned())
    } else {
        Err(format!(
            "`{name}` is no character's name: 1 to 24 ASCII letters and digits"
        ))
    }
}

/// Something `--whisper` or `--befriend` asks of another player, and when
/// to try it again: `None` while the server has not answered.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Social {
    Whisper { name: String, text: String },
    Befriend { name: String },
}

impl Social {
    fn name(&self) -> &str {
        match self {
            Social::Whisper { name, .. } | Social::Befriend { name } => name,
        }
    }

    fn command(&self) -> Command {
        match self.clone() {
            Social::Whisper { name, text } => Command::Whisper { name, text },
            Social::Befriend { name } => Command::AskFriend { name },
        }
    }
}

/// A monster the bot fights.
#[derive(Debug, Clone, Copy)]
struct Foe {
    vid: u32,
    /// When the fight began.
    since: Millis,
    /// Where it was at the last update.
    at: Point,
    /// True while walking up to it.
    approaching: bool,
    /// The combo step of the last swing, 1 to [`COMBO_STEPS`].
    combo: u8,
    /// When the next swing may start.
    next_swing: Millis,
    /// When the swing in progress hits.
    hit_at: Option<Millis>,
}

/// Where the bot is with `--fight`.
#[derive(Debug, Clone, Copy)]
enum Fight {
    /// Not asked, or over.
    Off,
    /// Waiting for a monster to appear.
    Waiting,
    /// Fighting.
    On(Foe),
}

/// Where the bot is with `--shop` or `--learn`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shopping {
    /// Not asked, or over.
    Off,
    /// Waiting for an NPC to appear.
    Waiting,
    /// Talked to this NPC; waiting for its shop.
    Talking(u32),
    /// The shop is open: its goods are printed, then the next tick buys,
    /// sells and closes it.
    Open {
        /// True once its goods are printed.
        printed: bool,
    },
}

/// Prints events and drives the scenario: say the lines, fight, shop, walk,
/// wait, log out.
struct Bot {
    say: Vec<String>,
    /// Inventory slots whose items to use.
    uses: Vec<u16>,
    /// Bag slots whose items to drop, and gold to drop, once the server
    /// sent them.
    drops: Vec<u16>,
    drop_gold: Option<u32>,
    /// The counts of the bag's stacks, and our gold, as the world last had
    /// them.
    stacks: BTreeMap<u16, u8>,
    gold: u32,
    /// `--pick-up`.
    pick_up: bool,
    /// Walks still to do, in metres, first one last.
    walks: Vec<(i32, i32)>,
    /// Where the next walk starts.
    position: Option<Point>,
    /// Our vid and when we entered.
    entered: Option<(u32, Millis)>,
    /// True once the walks began.
    walking: bool,
    stay_ms: u64,
    /// When the stay began: after entering and the last walk.
    staying_since: Option<Millis>,
    leaving: bool,
    fight: Fight,
    /// Where our character was at the last update.
    here: Option<Point>,
    /// `--restart`.
    restart: bool,
    /// `--change-character`, until it is done.
    change_character: bool,
    /// When our character died, while it lies dead.
    dead_since: Option<Millis>,
    shopping: Shopping,
    /// `--learn`: the NPC talked to is a teacher.
    learn: bool,
    /// `--train`: the NPC talked to is a stable.
    train: bool,
    /// `--ride`, until we asked to get on.
    ride: bool,
    /// Shop places to buy and bag slots to sell, once the shop is open.
    buys: Vec<u8>,
    sells: Vec<u16>,
    /// Skills to level once in the game.
    skill_ups: Vec<u8>,
    /// Stats to raise once in the game.
    raise_statuses: Vec<u8>,
    /// Skills to use, first one last, and when the next may be.
    skills: Vec<u8>,
    next_skill: Option<Millis>,
    /// The monster nearest to us at the last update, and where it was.
    nearest: Option<(u32, Point)>,
    /// A skill's hit to tell: the skill, the monster and when.
    skill_hit: Option<(u8, u32, Millis)>,
    /// True while walking up to a monster to use a skill on it.
    skill_walking: bool,
    /// `--whisper` and `--befriend` not done yet, and when to try each
    /// again.
    socials: Vec<(Social, Option<Millis>)>,
    /// `--accept-friends`.
    accept_friends: bool,
    /// `--unfriend`, until entering.
    unfriends: Vec<String>,
    /// `--invite`, until each is invited, those of them we see now, and
    /// when the next may be invited.
    invites: Vec<String>,
    to_invite: Vec<(String, u32)>,
    next_invite: Millis,
    /// `--accept-party`.
    accept_party: bool,
}

impl Bot {
    /// The server answered a whisper or a friend request to `name`: done,
    /// or (`again`) to be tried again a second later while the wait lasts.
    fn social_answered(&mut self, now: Millis, whisper: bool, name: &str, again: bool) {
        let waited = self
            .entered
            .is_some_and(|(_, at)| now.since(at) >= SOCIAL_WAIT_MS);
        let Some(index) = self.socials.iter().position(|(social, retry)| {
            retry.is_none()
                && matches!(social, Social::Whisper { .. }) == whisper
                && social.name().eq_ignore_ascii_case(name)
        }) else {
            return;
        };
        if again && !waited {
            if let Some((_, retry)) = self.socials.get_mut(index) {
                *retry = Some(now.plus(SOCIAL_RETRY_MS));
            }
        } else {
            self.socials.remove(index);
            if again {
                println!(
                    "{} {} is not in the game: giving up",
                    stamp(now),
                    shown(name)
                );
            }
        }
    }

    /// The whispers and requests whose time to try again has come.
    fn social_retries(&mut self, now: Millis) -> Vec<Command> {
        let mut commands = Vec::new();
        for (social, retry) in &mut self.socials {
            if retry.is_some_and(|at| now >= at) {
                *retry = None;
                commands.push(social.command());
            }
        }
        commands
    }

    /// The next walk, or the start of the stay when there is none. Both
    /// wait for a fight to end.
    fn next_walk(&mut self, now: Millis) -> Vec<Command> {
        if !matches!(self.fight, Fight::Off) {
            return Vec::new();
        }
        let (Some((dx, dy)), Some(from)) = (self.walks.pop(), self.position) else {
            self.staying_since = Some(now);
            return Vec::new();
        };
        let to = Point::new(
            from.x.saturating_add(dx.saturating_mul(100)),
            from.y.saturating_add(dy.saturating_mul(100)),
        );
        println!(
            "{} walking from ({}, {}) to ({}, {})",
            stamp(now),
            from.x,
            from.y,
            to.x,
            to.y
        );
        self.position = Some(to);
        vec![Command::MoveTo { path: vec![to] }]
    }

    /// Starts fighting `vid`, standing at `at`.
    fn engage(&mut self, now: Millis, vid: u32, at: Point) -> Vec<Command> {
        println!("{} fighting vid {vid}", stamp(now));
        self.fight = Fight::On(Foe {
            vid,
            since: now,
            at,
            approaching: false,
            combo: 0,
            next_swing: now,
            hit_at: None,
        });
        let mut commands = vec![Command::Target { vid }];
        commands.extend(self.approach());
        commands
    }

    /// Walks up to the foe if it is out of reach.
    fn approach(&mut self) -> Option<Command> {
        let (Fight::On(foe), Some(here)) = (&mut self.fight, self.here) else {
            return None;
        };
        let distance = here.distance(foe.at);
        if distance <= REACH {
            return None;
        }
        let t = (distance - STAND_OFF) / distance;
        let to = Point::new(
            (f64::from(here.x) + (f64::from(foe.at.x) - f64::from(here.x)) * t).round() as i32,
            (f64::from(here.y) + (f64::from(foe.at.y) - f64::from(here.y)) * t).round() as i32,
        );
        foe.approaching = true;
        Some(Command::MoveTo { path: vec![to] })
    }

    /// A walk is over: a skill walked up for is used, a fight's approach
    /// ends, or the next walk starts.
    fn walk_ended(&mut self, now: Millis) -> Vec<Command> {
        if self.skill_walking {
            self.skill_walking = false;
            self.next_skill = Some(now);
            return Vec::new();
        }
        match &mut self.fight {
            Fight::On(foe) => {
                foe.approaching = false;
                Vec::new()
            }
            _ => self.next_walk(now),
        }
    }

    /// Ends the fight; the walks and the stay go on from where we are.
    fn end_fight(&mut self, now: Millis, why: &str) -> Vec<Command> {
        println!("{} fight over: {why}", stamp(now));
        self.fight = Fight::Off;
        if self.here.is_some() {
            self.position = self.here;
        }
        self.next_walk(now)
    }

    /// Swings, hits and closes in, as the time comes.
    fn fight_tick(&mut self, now: Millis) -> Vec<Command> {
        let Fight::On(foe) = &mut self.fight else {
            return Vec::new();
        };
        if now.since(foe.since) >= FIGHT_LIMIT_MS {
            return self.end_fight(now, "it did not die in time");
        }
        if foe.approaching {
            return Vec::new();
        }
        if let Some(hit) = foe.hit_at {
            if now >= hit {
                foe.hit_at = None;
                return vec![Command::Hit {
                    vid: foe.vid,
                    skill: 0,
                }];
            }
            return Vec::new();
        }
        let (foe_at, combo) = (foe.at, foe.combo % COMBO_STEPS + 1);
        if let Some(walk) = self.approach() {
            return vec![walk];
        }
        let (Fight::On(foe), Some(here)) = (&mut self.fight, self.here) else {
            return Vec::new();
        };
        if now < foe.next_swing {
            return Vec::new();
        }
        foe.combo = combo;
        foe.hit_at = Some(now.plus(HIT_MS));
        foe.next_swing = now.plus(SWING_MS);
        vec![Command::Attack {
            angle: here.angle_to(foe_at),
            combo,
        }]
    }

    /// `--drop` and `--drop-gold`, once.
    fn drop_things(&mut self, now: Millis) -> Vec<Command> {
        let mut commands = Vec::new();
        for slot in self.drops.drain(..) {
            match self.stacks.get(&slot) {
                Some(&count) => {
                    println!("{} dropping {count} from slot {slot}", stamp(now));
                    commands.push(Command::Drop { slot, count });
                }
                None => println!("{} nothing to drop in slot {slot}", stamp(now)),
            }
        }
        if let Some(amount) = self.drop_gold.take() {
            println!("{} dropping {amount} gold of {}", stamp(now), self.gold);
            commands.push(Command::DropGold { amount });
        }
        commands
    }

    /// `--skill`: uses the next skill, facing the nearest monster (its
    /// hit follows if it is in reach).
    fn use_skill(&mut self, now: Millis) -> Vec<Command> {
        let Some(skill) = self.skills.pop() else {
            return Vec::new();
        };
        self.next_skill = Some(now.plus(SKILL_WAIT_MS));
        let here = self.here.unwrap_or_default();
        let (angle, target) = match self.nearest {
            Some((vid, at)) if here.distance(at) > SKILL_REACH => {
                // Too far: walk up to it, and use the skill on arriving.
                println!("{} walking up to vid {vid} for skill {skill}", stamp(now));
                self.skills.push(skill);
                self.skill_walking = true;
                let distance = here.distance(at);
                let t = (distance - STAND_OFF) / distance;
                let to = Point::new(
                    (f64::from(here.x) + (f64::from(at.x) - f64::from(here.x)) * t).round() as i32,
                    (f64::from(here.y) + (f64::from(at.y) - f64::from(here.y)) * t).round() as i32,
                );
                return vec![Command::MoveTo { path: vec![to] }];
            }
            Some((vid, at)) => {
                println!("{} using skill {skill} at vid {vid}", stamp(now));
                self.skill_hit = Some((skill, vid, now.plus(SKILL_HIT_MS)));
                (here.angle_to(at), Some(vid))
            }
            None => {
                println!("{} using skill {skill}", stamp(now));
                (0, None)
            }
        };
        vec![Command::UseSkill {
            skill,
            angle,
            target,
            motion: None,
            to: None,
        }]
    }

    /// `--buy` and `--sell` in the open shop, then closes it.
    fn shop_things(&mut self, now: Millis) -> Vec<Command> {
        let mut commands = Vec::new();
        for position in self.buys.drain(..) {
            println!("{} buying place {position}", stamp(now));
            commands.push(Command::Buy {
                position,
                stall: None,
            });
        }
        for slot in self.sells.drain(..) {
            println!("{} selling slot {slot}", stamp(now));
            commands.push(Command::Sell { slot, count: None });
        }
        println!("{} closing the shop", stamp(now));
        commands.push(Command::CloseShop);
        commands
    }
}

impl Controller for Bot {
    fn on_event(&mut self, now: Millis, event: &Event) -> Vec<Command> {
        print_event(now, event);
        match event {
            Event::EnteredGame(me) => {
                self.position = me
                    .as_ref()
                    .map(|me| Point::new(me.position.0, me.position.1));
                self.entered = me.as_ref().map(|me| (me.vid, now));
                let mut commands: Vec<Command> = self
                    .say
                    .drain(..)
                    .map(|text| Command::Chat {
                        kind: ChatKind::Talk,
                        text,
                    })
                    .collect();
                commands.extend(self.uses.drain(..).map(|slot| Command::UseItem {
                    window: Window::Inventory,
                    slot,
                }));
                // With --learn the points wait for the group.
                if !self.learn {
                    commands.extend(
                        self.skill_ups
                            .drain(..)
                            .map(|skill| Command::SkillUp { skill }),
                    );
                }
                commands.extend(
                    self.raise_statuses
                        .drain(..)
                        .map(|point| Command::RaiseStatus { point }),
                );
                commands.extend(self.socials.iter().map(|(social, _)| social.command()));
                commands.extend(
                    self.unfriends
                        .drain(..)
                        .map(|name| Command::RemoveFriend { name }),
                );
                if self.walks.is_empty() || me.is_none() {
                    commands.extend(self.next_walk(now));
                }
                commands
            }
            Event::Whisper { name, line } if line.kind == WhisperKind::Sent => {
                self.social_answered(now, true, name, false);
                Vec::new()
            }
            Event::WhisperRefused { name, reason } => {
                let again = *reason == WhisperRefusal::NotOnline;
                self.social_answered(now, true, name, again);
                Vec::new()
            }
            Event::FriendNotice { name, notice } => {
                let again = *notice == FriendNotice::NotOnline;
                self.social_answered(now, false, name, again);
                Vec::new()
            }
            Event::FriendAsked { name } if self.accept_friends => {
                println!("{} accepting {}", stamp(now), shown(name));
                vec![Command::AnswerFriend {
                    name: name.clone(),
                    accept: true,
                }]
            }
            Event::PartyAsked { name, .. } if self.accept_party => {
                println!("{} accepting {}", stamp(now), shown(name));
                vec![Command::AnswerParty {
                    name: name.clone(),
                    accept: true,
                }]
            }
            // Our own character: the server has placed us, walks can start.
            Event::EntityAppeared { vid, at, .. }
                if self.entered.is_some_and(|(me, _)| me == *vid) && !self.walking =>
            {
                self.walking = true;
                self.position = Some(*at);
                self.here = Some(*at);
                self.next_walk(now)
            }
            Event::EntityAppeared {
                vid,
                kind: EntityKind::Monster,
                at,
                ..
            } if matches!(self.fight, Fight::Waiting) && self.entered.is_some() => {
                self.engage(now, *vid, *at)
            }
            // Where we are now, before the world is looked at again: from
            // where we were, a fight would walk up to where we stand already,
            // and no walk would end.
            Event::Arrived(at) => {
                self.here = Some(*at);
                self.walk_ended(now)
            }
            // The server put us back: the walk is over where it has us.
            Event::MoveRefused(at) => {
                self.position = Some(*at);
                self.here = Some(*at);
                self.walk_ended(now)
            }
            Event::Died { vid } if self.entered.is_some_and(|(me, _)| me == *vid) => {
                self.dead_since = Some(now);
                match self.fight {
                    Fight::On(_) => self.end_fight(now, "we died"),
                    _ => Vec::new(),
                }
            }
            Event::Died { vid } | Event::EntityLeft { vid } if matches!(self.fight, Fight::On(foe) if foe.vid == *vid) => {
                self.end_fight(now, "the monster is gone")
            }
            Event::EntityAppeared {
                vid,
                kind: EntityKind::Npc,
                ..
            } if self.shopping == Shopping::Waiting && self.entered.is_some() => {
                println!("{} talking to vid {vid}", stamp(now));
                self.shopping = Shopping::Talking(*vid);
                vec![Command::Talk { vid: *vid }]
            }
            Event::ShopOpened { vid } if self.shopping == Shopping::Talking(*vid) => {
                self.shopping = Shopping::Open { printed: false };
                Vec::new()
            }
            Event::SkillGroupChanged { group } if self.learn && *group != 0 => self
                .skill_ups
                .drain(..)
                .map(|skill| Command::SkillUp { skill })
                .collect(),
            Event::StableOpened { vid }
                if self.train && self.shopping == Shopping::Talking(*vid) =>
            {
                println!("{} training our mount at vid {vid}", stamp(now));
                self.shopping = Shopping::Off;
                vec![Command::TrainMount { vid: *vid }, Command::CloseStable]
            }
            Event::MountStateChanged if self.ride => {
                println!("{} getting on our mount", stamp(now));
                self.ride = false;
                vec![Command::Ride { ride: true }]
            }
            Event::TeacherOpened { vid }
                if self.learn && self.shopping == Shopping::Talking(*vid) =>
            {
                println!("{} learning the skill group of vid {vid}", stamp(now));
                self.shopping = Shopping::Off;
                vec![
                    Command::LearnSkillGroup { vid: *vid },
                    Command::CloseTeacher,
                ]
            }
            Event::GroundItemAppeared { vid, at, .. } if self.pick_up => match self.here {
                Some(here) if here.distance(*at) <= PICK_UP_REACH => {
                    println!("{} picking up vid {vid}", stamp(now));
                    vec![Command::PickUp { vid: *vid }]
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn on_update(&mut self, now: Millis, session: &Session) {
        let world = session.world();
        if let Some(me) = world.my_entity() {
            self.here = Some(me.track.point(now));
            if !me.dead {
                self.dead_since = None;
            }
        }
        if let Fight::On(foe) = &mut self.fight
            && let Some(entity) = world.entities.get(&foe.vid)
        {
            foe.at = entity.track.point(now);
        }
        let here = self.here.unwrap_or_default();
        self.nearest = world
            .entities
            .values()
            .filter(|e| e.kind == EntityKind::Monster && !e.dead)
            .map(|e| (e.vid, e.track.point(now)))
            .min_by(|a, b| here.distance(a.1).total_cmp(&here.distance(b.1)));
        self.stacks = world
            .items
            .iter()
            .filter(|((window, _), _)| *window == Window::Inventory)
            .map(|((_, slot), item)| (*slot, item.count))
            .collect();
        self.gold = world.points.get(&GOLD_POINT).copied().unwrap_or(0);
        let me = world.me.as_ref().map(|me| me.vid);
        let named = |name: &String| {
            let player = world.entities.values().find(|entity| {
                // An NPC may have a player's name.
                let player = matches!(
                    entity.kind,
                    EntityKind::Player | EntityKind::TransformedPlayer
                );
                let info = entity.info.as_ref();
                player
                    && Some(entity.vid) != me
                    && info.is_some_and(|info| info.name.eq_ignore_ascii_case(name))
            })?;
            Some((name.clone(), player.vid))
        };
        // The first named is the last here, taken from the end.
        self.to_invite = self.invites.iter().rev().filter_map(named).collect();
        if self.shopping == (Shopping::Open { printed: false })
            && let Some(shop) = &world.shop
        {
            self.shopping = Shopping::Open { printed: true };
            for (place, good) in &shop.goods {
                println!(
                    "{}   place {place}: item {} x{} for {} gold",
                    stamp(now),
                    good.vnum,
                    good.count,
                    good.price
                );
            }
        }
    }

    fn on_tick(&mut self, now: Millis) -> Vec<Command> {
        let retries = self.social_retries(now);
        if !retries.is_empty() {
            return retries;
        }
        if now >= self.next_invite
            && let Some((name, vid)) = self.to_invite.pop()
        {
            self.invites.retain(|other| *other != name);
            self.next_invite = now.plus(INVITE_EVERY_MS);
            return vec![Command::InviteToParty { vid }];
        }
        if self.restart
            && let Some(died) = self.dead_since
            && now.since(died) >= RESTART_DELAY_MS
        {
            self.dead_since = None;
            println!("{} restarting where we fell", stamp(now));
            return vec![Command::Restart { town: false }];
        }
        if let Some((_, entered)) = self.entered
            && (!self.drops.is_empty() || self.drop_gold.is_some())
            && now.since(entered) >= DROP_WAIT_MS
        {
            return self.drop_things(now);
        }
        if let Some((_, entered)) = self.entered
            && matches!(self.fight, Fight::Waiting)
            && now.since(entered) >= FOE_WAIT_MS
        {
            return self.end_fight(now, "no monster appeared");
        }
        if self.shopping == (Shopping::Open { printed: true }) {
            self.shopping = Shopping::Off;
            return self.shop_things(now);
        }
        if let Some((skill, vid, at)) = self.skill_hit
            && now >= at
        {
            self.skill_hit = None;
            println!("{} skill {skill} hit vid {vid}", stamp(now));
            return vec![Command::Hit { vid, skill }];
        }
        if let Some((_, entered)) = self.entered
            && !self.skills.is_empty()
            && !self.skill_walking
            && now.since(entered) >= SKILL_WAIT_MS
            && self.next_skill.is_none_or(|at| now >= at)
        {
            return self.use_skill(now);
        }
        if let Some((_, entered)) = self.entered
            && matches!(self.shopping, Shopping::Waiting | Shopping::Talking(_))
            && now.since(entered) >= SHOP_WAIT_MS
        {
            let why = match self.shopping {
                Shopping::Talking(_) if self.learn => "no teacher opened",
                Shopping::Talking(_) if self.train => "no stable opened",
                Shopping::Talking(_) => "no shop opened",
                _ => "no NPC appeared",
            };
            println!("{} shopping over: {why}", stamp(now));
            self.shopping = Shopping::Off;
        }
        if matches!(self.fight, Fight::On(_)) {
            return self.fight_tick(now);
        }
        if let Some((_, entered)) = self.entered
            && !self.walking
            && !self.walks.is_empty()
            && now.since(entered) >= WALK_WAIT_MS
        {
            self.walking = true;
            return self.next_walk(now);
        }
        match self.staying_since {
            // Those we see are all invited first.
            Some(at)
                if !self.leaving && now.since(at) >= self.stay_ms && self.to_invite.is_empty() =>
            {
                if std::mem::take(&mut self.change_character) {
                    // Entering again starts the stay over.
                    println!("{} changing character", stamp(now));
                    self.staying_since = None;
                    self.entered = None;
                    self.walking = false;
                    return vec![Command::ChangeCharacter];
                }
                self.leaving = true;
                vec![Command::Logout]
            }
            _ => Vec::new(),
        }
    }

    /// Prints where to sign in: a human opens it, the tests play the
    /// browser.
    fn sign_in(&mut self, provider: &str, url: &str) -> bool {
        use std::io::Write as _;
        println!("to sign in ({}), open: {url}", shown(provider));
        let _ = std::io::stdout().flush();
        true
    }
}

/// Runs the bot. Exit code 0 after a clean logout, 1 if the session failed.
pub fn run(mut args: BotArgs) -> Result<ExitCode> {
    args.server.resolve()?;
    if let Some(line) = args.say.iter().find(|line| line.len() > 512) {
        anyhow::bail!(
            "--say: a chat line is at most 512 bytes, not {}",
            line.len()
        );
    }
    let say = args.say.clone();
    let stay_ms = if args.stay.is_finite() && args.stay >= 0.0 {
        // Whole milliseconds are plenty; the cast saturates for huge values.
        (args.stay * 1000.0) as u64
    } else {
        anyhow::bail!("--stay must be a number of seconds, 0 or more");
    };
    let character = match (&args.create, args.slot) {
        (Some(name), _) => CharacterChoice::Create(
            NewCharacter::new(name, args.class.into(), args.empire.into()).context("--create")?,
        ),
        (None, Some(slot)) => CharacterChoice::Slot(slot),
        (None, None) => CharacterChoice::First,
    };

    let mut config = SessionConfig::provider(&args.provider).context("--provider")?;
    config.character = character;
    let with_key = config.signs_with_key();
    let mut session = Session::new(config);

    let mut capture = args.capture.as_deref().map(open_capture).transpose()?;
    let mut net = args.server.net_config();
    if with_key {
        let settings = std::env::var_os(m2_client::settings::ENV).map(PathBuf::from);
        net.device_key = Some(m2_client::key::load(
            args.device_key.as_deref(),
            settings.as_deref(),
        )?);
    }
    if let Some(place) = args.buys.iter().find(|place| **place >= SHOP_PLACES) {
        anyhow::bail!(
            "--buy {place}: a shop's places are 0 to {}",
            SHOP_PLACES - 1
        );
    }
    let mut bot = Bot {
        say,
        uses: args.uses.clone(),
        drops: args.drops.clone(),
        drop_gold: args.drop_gold,
        stacks: BTreeMap::new(),
        gold: 0,
        pick_up: args.pick_up,
        walks: args.walk.iter().rev().copied().collect(),
        position: None,
        entered: None,
        walking: false,
        stay_ms,
        staying_since: None,
        leaving: false,
        fight: if args.fight {
            Fight::Waiting
        } else {
            Fight::Off
        },
        here: None,
        restart: args.restart,
        change_character: args.change_character,
        dead_since: None,
        shopping: if args.shop || args.learn || args.train {
            Shopping::Waiting
        } else {
            Shopping::Off
        },
        learn: args.learn,
        train: args.train,
        ride: args.ride,
        buys: args.buys.clone(),
        sells: args.sells.clone(),
        skill_ups: args.skill_ups.clone(),
        raise_statuses: args.raise_statuses.clone(),
        skills: args.skills.iter().rev().copied().collect(),
        next_skill: None,
        nearest: None,
        skill_hit: None,
        skill_walking: false,
        socials: args
            .whispers
            .iter()
            .map(|(name, text)| Social::Whisper {
                name: name.clone(),
                text: text.clone(),
            })
            .chain(
                args.befriends
                    .iter()
                    .map(|name| Social::Befriend { name: name.clone() }),
            )
            .map(|social| (social, None))
            .collect(),
        accept_friends: args.accept_friends,
        unfriends: args.unfriends.clone(),
        invites: args.invites.clone(),
        to_invite: Vec::new(),
        next_invite: Millis(0),
        accept_party: args.accept_party,
    };
    let traffic = m2_net::run(&mut session, &net, &mut bot, capture.as_mut())?;
    println!(
        "traffic: sent {} bytes, received {} over {} connection(s), {} resumed (TLS included)",
        traffic.sent, traffic.received, traffic.connections, traffic.resumed
    );

    if args.dump_state {
        println!("{:#?}", session.world());
    }
    match session.stage() {
        Stage::LoggedOut => Ok(ExitCode::SUCCESS),
        stage => {
            match session.error() {
                Some(error) => eprintln!("error: {error}"),
                None => eprintln!("error: the session stopped while {stage}"),
            }
            Ok(ExitCode::FAILURE)
        }
    }
}
