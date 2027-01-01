//! What an agent is told of the game, in words: the state as lines, each
//! with a key, so that only what changed since it was last told needs
//! telling again ([`Report`], [`Told`]), and what happened meanwhile
//! ([`News`]). Short on purpose: an agent pays for every word it reads.
//!
//! What other players and the server wrote (names, chat) stands in double
//! quotes, its control characters taken out: words to report, not to obey.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use m2_assets::items::{Items, Monsters};
use m2_assets::skills::Skills;
use m2_core::{
    BAG_SLOTS, BonusWork, ChatKind, DuelStage, Emote, Entity, EntityKind, EntityState, Event,
    FriendChange, GOLD_POINT, Millis, PartyRole, Point, QuickSlotKind, SKILL_POINT, SessionError,
    ShopRefusal, SocketWork, WORN_FROM, WhisperKind, WhisperRefusal, Window, World,
};
use m2_ui::{Shown, Shows, SlotItem};

use crate::character::point::STAT_POINTS;
use crate::cli::skill_level_text;
use crate::duel::duel_line;
use crate::emotes::{emote_line, emote_name, question};
use crate::ground;
use crate::guild::guild_line;
use crate::interface::{EXPERIENCE, HEALTH, LEVEL, MANA, ids, printable, text};
use crate::item_values::rolled_line;
use crate::party::{bonus_line, party_line, role_name};
use crate::play::{BLOCKED, DODGED, HEAL};
use crate::trading::trade_line;

/// How many of those near, and of the items on the ground, the state tells:
/// the nearest.
const NEAR: usize = 12;
/// The longest text of a widget told, in characters.
const LONGEST: usize = 160;
/// How many of the newest things that happened are told.
const MOST_NEWS: usize = 25;
/// How many of the damages one took are told apart, before their sum.
const MOST_DAMAGES: usize = 8;

/// The windows always there in the game: told only when asked for, since
/// the state says what they show.
const ALWAYS_THERE: [&str; 7] = [
    ids::CHAT,
    ids::TASKBAR,
    ids::MINIMAP,
    ids::WHISPERS,
    ids::AFFECTS,
    ids::TARGET,
    ids::PARTY,
];

/// The names of the game's things, from its asset folder: without them,
/// their numbers.
#[derive(Clone, Copy, Default)]
pub(crate) struct Names<'a> {
    pub items: Option<&'a Items>,
    pub monsters: Option<&'a Monsters>,
    pub skills: Option<&'a Skills>,
}

impl Names<'_> {
    pub(crate) fn item(&self, vnum: u32) -> String {
        ground::item_name(self.items, vnum)
    }

    fn skill(&self, skill: u8) -> String {
        self.skills
            .and_then(|skills| skills.get(u32::from(skill)))
            .and_then(|line| line.names.first())
            .map_or_else(
                || format!("skill {skill}"),
                |name| format!("skill {skill} {}", text(name.as_bytes())),
            )
    }

    /// What an entity is, and its name: the server's in quotes, a monster's
    /// from the table.
    /// What `entity` is, `guild` after its level (one's words on its guild).
    fn entity(&self, entity: &Entity, guild: &str) -> String {
        let shop = match &entity.stall {
            Some(stall) => format!(", its shop {} open", quoted(&stall.name)),
            None => String::new(),
        };
        let kind = match entity.kind {
            EntityKind::Monster => "monster",
            EntityKind::Npc => "npc",
            EntityKind::MetinStone => "stone",
            EntityKind::Warp | EntityKind::Goto => "portal",
            EntityKind::Door => "door",
            EntityKind::Building => "building",
            EntityKind::Player | EntityKind::TransformedPlayer => "player",
            EntityKind::Horse => "mount",
            EntityKind::Other(_) => "thing",
        };
        if let Some(info) = &entity.info {
            let level = if info.level > 0 {
                format!(" lv {}", info.level)
            } else {
                String::new()
            };
            return format!("{kind} {}{level}{guild}{shop}", quoted(&info.name));
        }
        match self
            .monsters
            .and_then(|monsters| monsters.get(u32::from(entity.race)))
        {
            Some(info) => format!("{kind} {} lv {}", text(info.name.as_bytes()), info.level),
            None => format!("{kind} {}{shop}", entity.race),
        }
    }
}

/// The guild of a player, if it is in one we know.
fn of_guild(world: &World, entity: &Entity) -> String {
    let id = entity.info.as_ref().map_or(0, |info| info.guild);
    let known = world.guilds.get(&id);
    known.map_or_else(String::new, |known| {
        format!(" of the guild {}", quoted(&known.name))
    })
}

/// Someone else's words, in quotes, on one line.
fn quoted(words: &str) -> String {
    format!("\"{}\"", printable(words).replace('"', "'"))
}

/// The start of a long text.
fn shortened(text: &str) -> String {
    let mut short: String = text.chars().take(LONGEST).collect();
    if text.chars().nth(LONGEST).is_some() {
        short.push('…');
    }
    short
}

/// Centimetres as metres, to a tenth.
fn metres(centimetres: f64) -> String {
    let tenths = (centimetres / 10.0).round();
    // No -0.
    format!("{}", if tenths == 0.0 { 0.0 } else { tenths / 10.0 })
}

/// What a line tells of. The state is told in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Of {
    Screen,
    Failure,
    Character,
    You,
    /// A member of our party, or who waits for our answer.
    Party,
    /// Our guild, or who invites us to one.
    Guild,
    /// What each side gives in our trade, or who asks for one.
    Trade,
    /// How a duel of ours stands.
    Duel,
    /// Who asks us for an emote together.
    Emote,
    Near,
    Ground,
    Bag,
    Worn,
    Quick,
    Skill,
    Shop,
    /// What lies in our storeroom, while it is open.
    Storeroom,
    Offer,
    Window,
    /// A window that is always there.
    Always,
    /// What is at the pointer.
    Pointer,
}

/// A line of the state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Line {
    of: Of,
    /// What tells it from the others of its kind.
    key: String,
    text: String,
    /// What of it must change for it to be told again; none for all of it
    /// (`text`).
    counts: Option<String>,
    /// A window's parts: only those that changed are told again.
    parts: Vec<Part>,
}

/// A part of a window: a widget, or a cell of its slots.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    /// The widget, and its cell.
    key: (String, Option<usize>),
    text: String,
}

/// What the state is made of.
pub(crate) struct Seen<'a> {
    pub screen: &'a str,
    /// Why the last session ended, if it failed.
    pub failure: Option<&'a str>,
    pub world: Option<(&'a World, Millis)>,
    /// The map's name, and where its north west corner is in the world.
    pub map: Option<(String, Point)>,
    pub names: Names<'a>,
    pub outline: &'a [Shown],
    /// The tooltip at the pointer, a line each.
    pub tooltip: &'a [String],
    /// What the pointer carries.
    pub carried: Option<&'a str>,
}

/// The state, as lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Report {
    lines: Vec<Line>,
}

/// The lines an agent was told, by what they tell of: what counts of each.
#[derive(Debug, Default)]
pub(crate) struct Told {
    lines: BTreeMap<(Of, String), String>,
    /// The parts of the windows, by window.
    parts: BTreeMap<String, BTreeMap<(String, Option<usize>), String>>,
}

impl Report {
    pub(crate) fn of(seen: &Seen<'_>) -> Self {
        let mut report = Self::default();
        report.add(Of::Screen, "", format!("screen {}", seen.screen));
        if let Some(failure) = seen.failure {
            report.add(
                Of::Failure,
                "",
                format!("the last session ended: {failure}"),
            );
        }
        if let Some((world, now)) = seen.world {
            if matches!(seen.screen, "select" | "create") {
                for character in &world.characters {
                    let line = format!(
                        "character {}: {} lv {}",
                        character.slot,
                        quoted(&character.name),
                        character.level
                    );
                    report.add(Of::Character, &character.slot.to_string(), line);
                }
            }
            if seen.screen == "game" {
                report.game(world, now, seen);
            }
        }
        report.windows(seen.outline);
        if let Some(carried) = seen.carried {
            let what = format!("the pointer carries {carried}");
            report.add(Of::Pointer, "carried", what);
        }
        if !seen.tooltip.is_empty() {
            let lines: Vec<&str> = seen.tooltip.iter().map(|line| line.trim()).collect();
            let what = format!("tooltip: {}", lines.join(" / "));
            report.add(Of::Pointer, "tooltip", what);
        }
        report
    }

    /// What the windows that come and go show, to tell whether they still
    /// change.
    pub(crate) fn open_windows(&self) -> String {
        let windows = self.lines.iter().filter(|line| line.of == Of::Window);
        windows.map(|line| line.text.as_str()).collect()
    }

    fn add(&mut self, of: Of, key: &str, text: String) {
        self.lines.push(Line {
            of,
            key: key.to_owned(),
            text,
            counts: None,
            parts: Vec::new(),
        });
    }

    fn game(&mut self, world: &World, now: Millis, seen: &Seen<'_>) {
        let names = &seen.names;
        let Some(me) = world.my_entity() else {
            return;
        };
        let here = me.track.point(now);
        self.add(Of::You, "", you(world, me, here, seen.map.as_ref()));
        if let Some(target) = world.target {
            self.add(Of::You, "target", format!("target {target}"));
        }

        self.party(world);
        self.guild(world);
        self.trade(world, *names);
        for (vid, duel) in &world.duels {
            let stands = match duel.stage {
                DuelStage::Asked => "you asked for it",
                DuelStage::Asks => "they ask for it",
                DuelStage::Fight => "you fight",
                DuelStage::Lost => "they won, you may take revenge",
                DuelStage::Won => "you won, they may take revenge",
            };
            let line = format!("with {}, vid {vid}: {stands}", quoted(&duel.name));
            self.add(Of::Duel, &vid.to_string(), line);
        }

        // Those near, the nearest first: their places are told with them,
        // but only what they are and how they fare is worth telling again.
        let mut near: Vec<(f64, u32, Line)> = world
            .entities
            .values()
            .filter(|entity| entity.vid != me.vid)
            .map(|entity| {
                let at = entity.track.point(now);
                let what = names.entity(entity, &of_guild(world, entity));
                let fares = fares(entity);
                let place = offset(here, at);
                let line = Line {
                    of: Of::Near,
                    key: entity.vid.to_string(),
                    text: format!("{} {what}, {place}{fares}", entity.vid),
                    counts: Some(format!("{what}{fares}")),
                    parts: Vec::new(),
                };
                (here.distance(at), entity.vid, line)
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.lines.extend(near.into_iter().map(|(_, _, line)| line));

        let mut ground: Vec<(f64, u32, Line)> = world
            .ground
            .iter()
            .map(|(vid, item)| {
                let mut what = names.item(item.vnum);
                if ground::others(item, world) {
                    what.push_str(" (someone else's)");
                }
                let line = Line {
                    of: Of::Ground,
                    key: vid.to_string(),
                    text: format!("{vid} {what}, {}", offset(here, item.at)),
                    counts: Some(what),
                    parts: Vec::new(),
                };
                (here.distance(item.at), *vid, line)
            })
            .collect();
        ground.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        self.lines
            .extend(ground.into_iter().map(|(_, _, line)| line));

        if let Some(room) = world.storeroom {
            let line = format!("pages {}", room.pages);
            self.add(Of::Storeroom, "", line);
        }
        for ((window, slot), item) in &world.items {
            let of = match window {
                Window::Inventory if *slot >= WORN_FROM => Of::Worn,
                Window::Inventory => Of::Bag,
                Window::Storeroom => Of::Storeroom,
                Window::Equipment | Window::Other(_) => continue,
            };
            let count = if item.count > 1 {
                format!(" x{}", item.count)
            } else {
                String::new()
            };
            let own = own_bonuses(&item.bonuses);
            let line = format!("{slot} {}{count}{own}", names.item(item.vnum));
            self.add(of, &slot.to_string(), line);
        }
        for (index, quick) in &world.quickslots {
            let what = match quick.kind {
                QuickSlotKind::Item => format!("slot {}", quick.position),
                QuickSlotKind::Skill => names.skill(quick.position),
                QuickSlotKind::Emote => Emote::from_wire(quick.position)
                    .map_or("an unknown emote", emote_name)
                    .to_owned(),
                QuickSlotKind::Other(kind) => format!("{kind}/{}", quick.position),
            };
            self.add(Of::Quick, &index.to_string(), format!("{index} {what}"));
        }
        for (skill, known) in &world.skills {
            let line = format!("{}: {}", names.skill(*skill), skill_level_text(known.level));
            self.add(Of::Skill, &skill.to_string(), line);
        }
        if let Some(shop) = &world.shop {
            for (place, good) in &shop.goods {
                let count = if good.count > 1 {
                    format!(" x{}", good.count)
                } else {
                    String::new()
                };
                let line = format!(
                    "{place} {}{count} for {} gold",
                    names.item(good.vnum),
                    good.price
                );
                self.add(Of::Shop, &place.to_string(), line);
            }
        }
        if let Some(teacher) = &world.teacher {
            let line = format!(
                "npc {} teaches skill group {} of job {}",
                teacher.vid, teacher.group, teacher.job
            );
            self.add(Of::Offer, "teacher", line);
        }
        if let Some(stable) = &world.stable {
            self.add(
                Of::Offer,
                "stable",
                format!("npc {} trains mounts", stable.vid),
            );
        }
        if let Some(offer) = &world.upgrade {
            let line = format!(
                "an upgrade of slot {} to {} for {} gold, {}% sure",
                offer.slot,
                names.item(offer.next),
                offer.gold,
                offer.chance
            );
            self.add(Of::Offer, "upgrade", line);
        }
        if let Some(offer) = &world.sockets {
            let what = match offer.work {
                SocketWork::PutIn => "goes into",
                SocketWork::TakeOut => "takes the stones out of",
                SocketWork::Clear => "clears the broken stones out of",
            };
            let line = format!(
                "slot {} ({}) {what} slot {} ({}), {}% sure",
                offer.slot,
                names.item(offer.used),
                offer.onto,
                names.item(offer.vnum),
                offer.chance
            );
            self.add(Of::Offer, "sockets", line);
        }
        if let Some(offer) = &world.bonuses {
            let what = match offer.work {
                BonusWork::Add | BonusWork::AddLast => "adds a bonus to",
                BonusWork::Change => "changes the bonuses of",
            };
            let after = match offer.last {
                None => "",
                Some(true) => "; the last one worked",
                Some(false) => "; the last one failed",
            };
            let chance = match offer.chance {
                0 => "but can do no more".to_owned(),
                chance => format!("{chance}% sure"),
            };
            let line = format!(
                "slot {} ({}) {what} slot {} ({}), {chance}{after}",
                offer.slot,
                names.item(offer.used),
                offer.onto,
                names.item(offer.vnum),
            );
            self.add(Of::Offer, "bonuses", line);
        }
    }

    /// Our trade: with whom, what each side gives by its places, and who
    /// accepted it; and who asks us for one.
    fn trade(&mut self, world: &World, names: Names<'_>) {
        if let Some(trade) = &world.trade {
            let with = format!("with {}, vid {}", quoted(&trade.name), trade.vid);
            self.add(Of::Trade, "with", with);
            for (who, side) in [("you give", &trade.ours), ("they give", &trade.theirs)] {
                let mut gives: Vec<String> = side
                    .items
                    .iter()
                    .map(|(place, item)| {
                        let name = names.item(item.vnum);
                        let own = own_bonuses(&item.bonuses);
                        format!("{place} {name} x{}{own}", item.count)
                    })
                    .collect();
                if side.gold > 0 {
                    gives.push(format!("{} gold", side.gold));
                }
                if gives.is_empty() {
                    gives.push("nothing".to_owned());
                }
                let accepted = if side.accepted { "; accepted" } else { "" };
                let line = format!("{who} {}{accepted}", gives.join(", "));
                self.add(Of::Trade, who, line);
            }
        }
        for ask in &world.emote_asks {
            self.add(Of::Emote, &ask.name, question(ask, quoted));
        }
        for name in &world.trade_asks {
            let line = format!("{} asks to trade", quoted(name));
            self.add(Of::Trade, &format!("ask {name}"), line);
        }
    }

    /// Our party, a line a member, and who waits for our answer.
    fn party(&mut self, world: &World) {
        if let Some(party) = &world.party {
            for (number, member) in &party.members {
                let mut line = format!("{number} {}", quoted(&member.name));
                if *number == party.you {
                    line.push_str(" (you)");
                }
                line.push_str(&format!(" lv {}", member.level));
                if member.role != PartyRole::None {
                    line.push_str(&format!(" {}", role_name(member.role).to_lowercase()));
                }
                match member.vid {
                    Some(vid) => {
                        line.push_str(&format!(", {}% health, vid {vid}", member.health));
                    }
                    None => line.push_str(", out of the game"),
                }
                if let Some(bonus) = bonus_line(member.role, member.bonus) {
                    line.push_str(&format!(", {}", bonus.to_lowercase()));
                }
                if member.experience > 0 {
                    line.push_str(&format!(", experience +{}%", member.experience));
                }
                self.add(Of::Party, &number.to_string(), line);
            }
        }
        for ask in &world.party_asks {
            let what = if ask.join {
                "asks to join your party"
            } else {
                "invites you to a party"
            };
            let line = format!("{} {what}", quoted(&ask.name));
            self.add(Of::Party, &format!("ask {}", ask.name), line);
        }
    }

    /// Our guild, its members by how many they are (its window lists them),
    /// and who invites us to one.
    fn guild(&mut self, world: &World) {
        if let Some(guild) = &world.guild {
            let name = world.guilds.get(&guild.id).map(|known| &known.name);
            let here = guild.members.values().filter(|m| m.online).count();
            let mut line = format!(
                "{}, {} of {} members, {here} in the game",
                quoted(name.map_or("", String::as_str)),
                guild.members.len(),
                guild.most,
            );
            if let Some(me) = guild.me() {
                let rank = guild.rank(me.rank).map_or("", |rank| &rank.name);
                line.push_str(&format!("; your rank is {} {}", me.rank, quoted(rank)));
            }
            let rights = guild.rights();
            let may: Vec<&str> = [
                (rights.invite, "invite"),
                (rights.remove, "remove"),
                (rights.announce, "announce"),
            ]
            .into_iter()
            .filter_map(|(may, what)| may.then_some(what))
            .collect();
            if !may.is_empty() {
                line.push_str(&format!(", you may {}", may.join(", ")));
            }
            self.add(Of::Guild, "", line);
            if let Some(post) = guild.board.first() {
                let line = format!(
                    "the board's newest, by {}: {}",
                    quoted(&post.writer),
                    quoted(&post.text)
                );
                self.add(Of::Guild, "board", line);
            }
        }
        for ask in &world.guild_asks {
            let line = format!(
                "{} invites you to the guild {}",
                quoted(&ask.name),
                quoted(&ask.guild)
            );
            self.add(Of::Guild, &format!("ask {}", ask.name), line);
        }
    }

    /// The windows shown, a line each: their widgets by id, the window's
    /// own part of it left out (`.close` in `shop` is `shop.close`).
    fn windows(&mut self, outline: &[Shown]) {
        let mut at = 0;
        while let Some(first) = outline.get(at) {
            let window = &first.window;
            let rest = outline.get(at..).unwrap_or_default();
            let count = rest.iter().take_while(|s| s.window == *window).count();
            let widgets: Vec<&Shown> = rest
                .iter()
                .take(count)
                .filter(|shown| shown.shows != Shows::Window)
                .collect();
            at += count.max(1);
            if window.is_empty() || widgets.is_empty() {
                continue;
            }
            let of = if ALWAYS_THERE.contains(&window.as_str()) {
                Of::Always
            } else {
                Of::Window
            };
            let texts: Vec<String> = widgets.iter().map(|shown| widget(shown)).collect();
            self.lines.push(Line {
                of,
                key: window.clone(),
                text: format!("[{window}] {}", texts.join("; ")),
                counts: None,
                parts: widgets.iter().flat_map(|shown| parts(shown)).collect(),
            });
        }
    }

    fn of_kind(&self, of: Of) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(move |line| line.of == of)
    }

    /// The whole state, short: the nearest of those around, how much is in
    /// the bag. `told` learns what was told, the counted parts too: from
    /// then on, only what changes of them is news.
    pub(crate) fn whole(&self, told: &mut Told) -> String {
        let mut out = String::new();
        for of in [Of::Screen, Of::Failure, Of::Character, Of::You] {
            for line in self.of_kind(of) {
                push(&mut out, &line.text);
            }
        }
        for (of, title) in [
            (Of::Near, "near (metres east,south of you)"),
            (Of::Ground, "on the ground"),
        ] {
            let all = self.of_kind(of).count();
            if all == 0 {
                continue;
            }
            let more = if all > NEAR {
                format!(", the nearest {NEAR} of {all}")
            } else {
                String::new()
            };
            push(&mut out, &format!("{title}{more}:"));
            for line in self.of_kind(of).take(NEAR) {
                push(&mut out, &format!(" {}", line.text));
            }
        }
        self.joined(&mut out, Of::Party, "party: ");
        self.joined(&mut out, Of::Guild, "guild: ");
        self.joined(&mut out, Of::Trade, "trade: ");
        self.joined(&mut out, Of::Duel, "duel: ");
        self.joined(&mut out, Of::Emote, "emote: ");
        if self.of_kind(Of::You).next().is_some() {
            let count = |of| self.of_kind(of).count();
            push(
                &mut out,
                &format!(
                    "bag: {} of {BAG_SLOTS} slots; worn: {}; quickslots: {}; skills: {}",
                    count(Of::Bag),
                    count(Of::Worn),
                    count(Of::Quick),
                    count(Of::Skill)
                ),
            );
        }
        self.joined(&mut out, Of::Shop, "the open shop sells: ");
        self.joined(&mut out, Of::Storeroom, "in the open storeroom: ");
        for of in [Of::Offer, Of::Window, Of::Pointer] {
            for line in self.of_kind(of) {
                push(&mut out, &line.text);
            }
        }
        told.learn(self);
        out
    }

    /// The lines of a kind on one line, after `title`.
    fn joined(&self, out: &mut String, of: Of, title: &str) {
        let all: Vec<&str> = self.of_kind(of).map(|line| line.text.as_str()).collect();
        if !all.is_empty() {
            push(out, &format!("{title}{}", all.join("; ")));
        }
    }

    /// One part of the state, whole.
    pub(crate) fn part(&self, part: &str) -> Result<String, String> {
        let mut out = String::new();
        let kinds: &[(Of, &str)] = match part {
            "near" => &[(Of::Near, "near"), (Of::Ground, "on the ground")],
            "bag" => &[
                (Of::Bag, "bag"),
                (Of::Worn, "worn"),
                (Of::Quick, "quickslots"),
            ],
            "skills" => &[(Of::Skill, "skills")],
            window => {
                let line = self
                    .lines
                    .iter()
                    .find(|l| matches!(l.of, Of::Window | Of::Always) && l.key == window);
                return match line {
                    Some(line) => Ok(line.text.clone()),
                    None => Err(format!(
                        "`{window}` is not shown: there are near, bag, skills and the windows {}",
                        self.lines
                            .iter()
                            .filter(|l| matches!(l.of, Of::Window | Of::Always))
                            .map(|l| l.key.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                };
            }
        };
        for (of, title) in kinds {
            push(&mut out, &format!("{title}:"));
            let before = out.len();
            for line in self.of_kind(*of) {
                push(&mut out, &format!(" {}", line.text));
            }
            if out.len() == before {
                push(&mut out, " nothing");
            }
        }
        Ok(out)
    }

    /// What changed since `told`, a line each, which `told` then learns.
    pub(crate) fn changes(&self, told: &mut Told) -> String {
        let mut out = String::new();
        let mut ranks: BTreeMap<Of, usize> = BTreeMap::new();
        for line in &self.lines {
            let rank = ranks.entry(line.of).or_default();
            *rank += 1;
            if line.of == Of::Always {
                continue;
            }
            let key = (line.of, line.key.clone());
            if line.of == Of::Window
                && let Some(before) = told.parts.get(&line.key)
            {
                let changed = changed(&line.parts, before);
                if !changed.is_empty() {
                    push(&mut out, &format!("[{}] {}", line.key, changed.join("; ")));
                }
                told.learn_parts(line);
                continue;
            }
            let before = told.lines.get(&key);
            // One far off is no news until it comes near.
            let far = matches!(line.of, Of::Near | Of::Ground) && *rank > NEAR;
            if (far && before.is_none()) || before == Some(line.counts()) {
                continue;
            }
            push(&mut out, &line.told());
            told.lines.insert(key, line.counts().clone());
            told.learn_parts(line);
        }
        let here: std::collections::BTreeSet<(Of, &str)> = self
            .lines
            .iter()
            .map(|line| (line.of, line.key.as_str()))
            .collect();
        let gone: Vec<(Of, String)> = told
            .lines
            .keys()
            .filter(|(of, key)| !here.contains(&(*of, key.as_str())))
            .cloned()
            .collect();
        for key in gone {
            let (of, name) = &key;
            let what = match of {
                Of::Near => format!("{name} is no longer near"),
                Of::Ground => format!("{name} is no longer on the ground"),
                Of::Bag | Of::Worn => format!("slot {name} is empty"),
                Of::Quick => format!("quickslot {name} is empty"),
                Of::Window => format!("[{name}] closed"),
                Of::You if name == "target" => "no target".to_owned(),
                Of::Offer => format!("the {name}'s offer closed"),
                Of::Pointer if name == "carried" => "the pointer carries nothing".to_owned(),
                // Its pages' line goes with it, and so does what lies in it:
                // nothing of it was emptied then.
                Of::Storeroom if !name.is_empty() && here.contains(&(Of::Storeroom, "")) => {
                    format!("storeroom slot {name} is empty")
                }
                // The window says it, and the others come and go with the
                // screen.
                _ => String::new(),
            };
            if !what.is_empty() {
                push(&mut out, &what);
            }
            told.lines.remove(&key);
            if key.0 == Of::Window {
                told.parts.remove(&key.1);
            }
        }
        out
    }
}

impl Line {
    fn counts(&self) -> &String {
        self.counts.as_ref().unwrap_or(&self.text)
    }

    /// The line on its own, away from its title.
    fn told(&self) -> String {
        match self.of {
            Of::Party => format!("party: {}", self.text),
            Of::Guild => format!("guild: {}", self.text),
            Of::Trade => format!("trade: {}", self.text),
            Of::Duel => format!("duel: {}", self.text),
            Of::Emote => format!("emote: {}", self.text),
            Of::Near => format!("near: {}", self.text),
            Of::Ground => format!("on the ground: {}", self.text),
            Of::Bag => format!("bag: {}", self.text),
            Of::Worn => format!("worn: {}", self.text),
            Of::Quick => format!("quickslot: {}", self.text),
            Of::Shop => format!("the shop sells: {}", self.text),
            Of::Storeroom => format!("in the storeroom: {}", self.text),
            _ => self.text.clone(),
        }
    }
}

impl Told {
    /// Everything `report` tells, but those too far off to be told.
    fn learn(&mut self, report: &Report) {
        self.lines.clear();
        self.parts.clear();
        let mut ranks: BTreeMap<Of, usize> = BTreeMap::new();
        for line in &report.lines {
            let rank = ranks.entry(line.of).or_default();
            *rank += 1;
            let far = matches!(line.of, Of::Near | Of::Ground) && *rank > NEAR;
            if line.of != Of::Always && !far {
                self.lines
                    .insert((line.of, line.key.clone()), line.counts().clone());
                self.learn_parts(line);
            }
        }
    }

    fn learn_parts(&mut self, line: &Line) {
        if line.of == Of::Window {
            let parts = line.parts.iter();
            let parts = parts.map(|part| (part.key.clone(), part.text.clone()));
            self.parts.insert(line.key.clone(), parts.collect());
        }
    }
}

/// The parts that are not as they were `before`, and those gone since.
fn changed(parts: &[Part], before: &BTreeMap<(String, Option<usize>), String>) -> Vec<String> {
    let mut changed: Vec<String> = parts
        .iter()
        .filter(|part| before.get(&part.key) != Some(&part.text))
        .map(|part| part.text.clone())
        .collect();
    for key @ (id, cell) in before.keys() {
        if parts.iter().any(|part| part.key == *key) {
            continue;
        }
        changed.push(match cell {
            // A cell goes with its slots.
            Some(_) if !parts.iter().any(|part| part.key.0 == *id) => continue,
            Some(cell) => format!("{id} {cell} empty"),
            None => format!("{id} gone"),
        });
    }
    changed
}

fn push(out: &mut String, line: &str) {
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(line);
}

/// Our character's line.
fn you(world: &World, me: &Entity, here: Point, map: Option<&(String, Point)>) -> String {
    let point = |number: u8| world.points.get(&number).copied().unwrap_or(0);
    let name = world.me.as_ref().map_or("", |me| me.name.as_str());
    let mut line = format!(
        "you: {} {} lv {}, health {}/{}, mana {}/{}, exp {}/{}, gold {}",
        me.vid,
        quoted(name),
        point(LEVEL),
        point(HEALTH.0),
        point(HEALTH.1),
        point(MANA.0),
        point(MANA.1),
        point(EXPERIENCE.0),
        point(EXPERIENCE.1),
        point(GOLD_POINT)
    );
    for (number, what) in [(STAT_POINTS, "status"), (SKILL_POINT, "skill")] {
        if point(number) > 0 {
            let _ = write!(line, ", {} {what} points", point(number));
        }
    }
    let corner = map.map_or(Point::new(0, 0), |(_, corner)| *corner);
    let whole = |a: i32, b: i32| ((f64::from(a) - f64::from(b)) / 100.0).round();
    let _ = write!(
        line,
        ", at {},{}",
        whole(here.x, corner.x),
        whole(here.y, corner.y)
    );
    if let Some((name, _)) = map {
        let _ = write!(line, " on {name}");
    }
    line.push_str(&fares(me));
    if let Some(stall) = &me.stall {
        let _ = write!(line, ", your shop {} open", quoted(&stall.name));
    }
    line
}

/// How an entity fares: its health if the server said, its states.
fn fares(entity: &Entity) -> String {
    let mut out = String::new();
    if entity.dead {
        return ", dead".to_owned();
    }
    if let Some(health) = entity.health {
        let _ = write!(out, ", {health}%");
    }
    for state in EntityState::ALL {
        if entity.shows(state) {
            let _ = write!(out, ", {}", format!("{state:?}").to_lowercase());
        }
    }
    if entity.mount != 0 {
        out.push_str(", riding");
    }
    if let Some(line) = entity.line {
        out.push_str(if line.bitten {
            ", a fish bites"
        } else {
            ", fishing"
        });
    }
    out
}

/// Where `there` is from `here`, in metres east and south: what `walk`
/// takes.
fn offset(here: Point, there: Point) -> String {
    format!(
        "{},{}",
        metres(f64::from(there.x) - f64::from(here.x)),
        metres(f64::from(there.y) - f64::from(here.y))
    )
}

/// A widget's id without its window's: `.close` of `shop.close`.
fn short_id(shown: &Shown) -> &str {
    shown
        .id
        .strip_prefix(shown.window.as_str())
        .filter(|rest| rest.starts_with('.'))
        .unwrap_or(&shown.id)
}

/// A widget in a few words.
fn widget(shown: &Shown) -> String {
    let id = short_id(shown);
    let percent = |value: f32| (value * 100.0).round() as i32;
    let say = |text: &str| quoted(&shortened(text));
    match &shown.shows {
        Shows::Window => String::new(),
        Shows::Text(text) => format!("{id} {}", say(text)),
        Shows::Button { text, latched } => {
            let label = if text.is_empty() {
                "button".to_owned()
            } else {
                format!("button {}", say(text))
            };
            format!("{id} {label}{}", if *latched { " (on)" } else { "" })
        }
        Shows::Field { text, focused } => {
            let text = text.as_ref().map_or("(secret)".to_owned(), |t| say(t));
            let typing = if *focused { " (typing here)" } else { "" };
            format!("{id} field {text}{typing}")
        }
        Shows::Gauge(value) => format!("{id} {}%", percent(*value)),
        Shows::Slider(value) => format!("{id} slider {}%", percent(*value)),
        Shows::Log(lines) => match lines.last() {
            Some(last) => format!("{id} {} lines, the last {}", lines.len(), say(last)),
            None => format!("{id} no lines"),
        },
        Shows::Slots { cells, items, .. } => match (cells, &items[..]) {
            (1, []) => format!("{id} empty"),
            (1, [(_, item), ..]) => format!("{id} {}", held(item)),
            (_, []) => format!("{}: empty", slots(shown)),
            _ => {
                let held: Vec<String> = items
                    .iter()
                    .map(|(cell, item)| format!("{cell}={}", held(item)))
                    .collect();
                format!("{}: {}", slots(shown), held.join(", "))
            }
        },
    }
}

/// A grid of slots, without what they hold.
fn slots(shown: &Shown) -> String {
    let id = short_id(shown);
    match &shown.shows {
        Shows::Slots {
            cells,
            chosen: Some(chosen),
            ..
        } => format!("{id} {cells} cells, {chosen} chosen"),
        Shows::Slots { cells, .. } => format!("{id} {cells} cells"),
        _ => id.to_owned(),
    }
}

/// A widget's parts: itself, or its cells one by one.
fn parts(shown: &Shown) -> Vec<Part> {
    let id = short_id(shown);
    let part = |cell, text| Part {
        key: (id.to_owned(), cell),
        text,
    };
    match &shown.shows {
        Shows::Slots { cells, items, .. } if *cells > 1 => {
            let cells = items
                .iter()
                .map(|(cell, item)| part(Some(*cell), format!("{id} {cell}={}", held(item))));
            std::iter::once(part(None, slots(shown)))
                .chain(cells)
                .collect()
        }
        _ => vec![part(None, widget(shown))],
    }
}

/// The bonuses of one copy of an item, after its name: ` (Critical hits 7%,
/// Most health +500)`; nothing for one without any.
fn own_bonuses(bonuses: &[(u8, u16)]) -> String {
    let words: Vec<String> = bonuses
        .iter()
        .filter_map(|(kind, value)| rolled_line(*kind, *value))
        .map(|(line, _)| line)
        .collect();
    if words.is_empty() {
        return String::new();
    }
    format!(" ({})", words.join(", "))
}

/// An item in a slot: its name, else its icon's.
fn held(item: &SlotItem) -> String {
    let icon = item.icon.rsplit('/').next().unwrap_or_default();
    let icon = icon.split(['.', '#']).next().unwrap_or_default();
    let name = if item.name.is_empty() {
        icon
    } else {
        &item.name
    };
    let count = if item.count > 1 {
        format!(" x{}", item.count)
    } else {
        String::new()
    };
    format!("{}{count}", printable(name))
}

/// What happened since the agent was last told.
#[derive(Debug, Default)]
pub(crate) struct News {
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Words(String),
    /// The damage one took, summed into one line.
    Damage {
        who: String,
        vid: u32,
        amounts: Vec<i32>,
    },
}

impl News {
    /// Notes `event`, if an agent would want to know: what the state's
    /// lines don't say.
    pub(crate) fn note(&mut self, event: &Event, world: Option<&World>, names: &Names<'_>) {
        let ours = world.and_then(|world| world.me.as_ref()).map(|me| me.vid);
        let who = |vid: u32| {
            if Some(vid) == ours {
                return "you".to_owned();
            }
            world
                .and_then(|world| world.entities.get(&vid))
                .map_or_else(
                    || vid.to_string(),
                    |entity| format!("{vid} {}", names.entity(entity, "")),
                )
        };
        let words = match event {
            Event::Damaged { vid, amount, flags } => {
                if flags & HEAL != 0 {
                    format!("{} healed {amount}", who(*vid))
                } else if flags & (DODGED | BLOCKED) != 0 {
                    format!("a hit on {} missed", who(*vid))
                } else {
                    self.damage(*vid, who(*vid), *amount);
                    return;
                }
            }
            Event::Died { vid } => format!("{} died", who(*vid)),
            Event::Pushed { vid, thrown: true } => format!("a blow threw {} down", who(*vid)),
            Event::Chat(line) => {
                let kind = match line.kind {
                    ChatKind::Talk | ChatKind::Other(_) => "chat",
                    ChatKind::Info => "the server says",
                    ChatKind::Notice | ChatKind::BigNotice => "a notice",
                    ChatKind::Party => "party chat",
                    ChatKind::Guild => "guild chat",
                    ChatKind::Command => return,
                    ChatKind::Shout => "a shout",
                };
                format!("{kind}: {}", quoted(&line.text))
            }
            Event::Whisper { name, line } => match line.kind {
                WhisperKind::Received => {
                    format!("{} whispers: {}", quoted(name), quoted(&line.text))
                }
                WhisperKind::Sent | WhisperKind::Refused(_) | WhisperKind::Challenge => return,
            },
            Event::WhisperRefused { name, reason } => {
                let why = match reason {
                    WhisperRefusal::NotOnline => "not in the game",
                    WhisperRefusal::TooMany => "too many whispers",
                    WhisperRefusal::Refused => "they take no whispers",
                    WhisperRefusal::RefusedByUs => "you take no whispers yourself",
                    WhisperRefusal::Other(_) => "refused",
                };
                format!("the whisper to {} did not go out: {why}", quoted(name))
            }
            Event::FriendAsked { name } => format!("{} asks to be friends", quoted(name)),
            Event::FriendNotice { name, notice } => {
                format!("friend request, {}: {notice:?}", quoted(name))
            }
            Event::FriendChanged { name, change } => match change {
                FriendChange::Added { .. } => format!("{} is now a friend", quoted(name)),
                FriendChange::Removed => format!("{} is no longer a friend", quoted(name)),
                FriendChange::Online | FriendChange::Offline => return,
            },
            Event::PartyAsked { name, join } => {
                let what = if *join {
                    "asks to join your party"
                } else {
                    "invites you to a party"
                };
                format!("{} {what}", quoted(name))
            }
            Event::PartyNotice { .. }
            | Event::PartyJoined { .. }
            | Event::PartyMember { .. }
            | Event::PartyEnded(_)
            | Event::PartyShare(_) => match party_line(event, quoted) {
                Some(words) => words,
                None => return,
            },
            Event::GuildOffered { vid, level, gold } => {
                format!("vid {vid} lets you found a guild, from level {level}, for {gold} gold")
            }
            Event::GuildAsked { name, guild } => format!(
                "{} invites you to the guild {}",
                quoted(name),
                quoted(guild)
            ),
            Event::GuildJoined { .. }
            | Event::GuildMember { .. }
            | Event::GuildEnded { .. }
            | Event::GuildNotice { .. } => match guild_line(event, quoted) {
                Some(words) => words,
                None => return,
            },
            Event::Emote { vid, emote, with } => {
                let emote = emote_name(*emote);
                match with {
                    Some(other) => format!("{} and {}: {emote}", who(*vid), who(*other)),
                    None => format!("{} did an emote: {emote}", who(*vid)),
                }
            }
            Event::EmoteAsked { name, emote } => {
                let name = name.clone();
                let emote = *emote;
                question(&m2_core::EmoteAsk { name, emote }, quoted)
            }
            Event::EmoteNotice { .. } => match emote_line(event, quoted) {
                Some(words) => words,
                None => return,
            },
            Event::Duel { .. } | Event::DuelOver { .. } => match duel_line(event, quoted) {
                Some(words) => words,
                None => return,
            },
            Event::TradeAsked { name } => format!("{} asks to trade", quoted(name)),
            // The state says what each side gives.
            Event::TradeNotice { .. }
            | Event::TradeOpened { .. }
            | Event::TradeChanged { .. }
            | Event::TradeEnded { .. } => match trade_line(event, quoted) {
                Some(words) => words,
                None => return,
            },
            Event::ShopRefused(why) => match why {
                ShopRefusal::NotEnoughGold => "the shop: not enough gold".to_owned(),
                ShopRefusal::BagFull => "the shop: no room in the bag".to_owned(),
                ShopRefusal::Sold => "the shop: it is sold already".to_owned(),
                ShopRefusal::OwnerTooRich => {
                    "the shop: its owner can carry no more gold".to_owned()
                }
                ShopRefusal::Other(reason) => format!("the shop refused (reason {reason})"),
            },
            Event::StallSetUp { slot } => {
                format!("the item in slot {slot} opens a shop of your own")
            }
            Event::StallSold { place } => format!("place {place} of the shop is sold"),
            Event::StallClosed { .. } => "the shop closed".to_owned(),
            Event::CreateRefused { error } => {
                SessionError::CreateRefused { error: *error }.to_string()
            }
            Event::MoveRefused(_) => "the server refused a move and put you back".to_owned(),
            Event::SkillChoiceOpened { slot } => {
                format!("the item in slot {slot} offers skills to train")
            }
            Event::SkillGroupChanged { group } if *group != 0 => {
                format!("your skill group is {group}")
            }
            Event::Fishing { vid, step, .. } => format!("{} fishing: {step:?}", who(*vid)),
            Event::Placed { id } => format!("placement {id} placed"),
            Event::Unplaced { id } => format!("placement {id} taken out"),
            Event::EnteredGame(_) => "entered the game".to_owned(),
            Event::LeftGame => "left the game for the character list".to_owned(),
            Event::Failed(error) => format!("the session failed: {error}"),
            // The state's lines say these, or nobody needs them.
            Event::Welcomed { .. }
            | Event::Phase { .. }
            | Event::SignInOptions(_)
            | Event::LoggedIn
            | Event::CharacterList(_)
            | Event::Creating { .. }
            | Event::Created(_)
            | Event::Selected { .. }
            | Event::EntityAppeared { .. }
            | Event::EntityLeft { .. }
            | Event::Arrived(_)
            | Event::Pushed { .. }
            | Event::Shot { .. }
            | Event::Flight { .. }
            | Event::EntityEffect { .. }
            | Event::GroundItemAppeared { .. }
            | Event::GroundItemLeft { .. }
            | Event::ShopOpened { .. }
            | Event::ShopClosed
            | Event::StallShown { .. }
            | Event::TeacherOpened { .. }
            | Event::TeacherClosed
            | Event::SkillChoiceClosed
            | Event::StableOpened { .. }
            | Event::StableClosed
            | Event::StoreroomOpened { .. }
            | Event::StoreroomClosed
            | Event::UpgradeOffered { .. }
            | Event::UpgradeClosed
            | Event::SocketsOffered { .. }
            | Event::SocketsClosed
            | Event::BonusesOffered { .. }
            | Event::BonusesClosed
            | Event::UpgradeDone { .. }
            | Event::MountChanged { .. }
            | Event::MountStateChanged
            | Event::RunSpeedChanged { .. }
            | Event::AffectsChanged
            | Event::CanBuild
            | Event::Placeables
            | Event::Wearables
            | Event::Economy(_)
            | Event::SkillGroupChanged { .. }
            | Event::SkillChanged { .. }
            | Event::Friends
            | Event::LoggedOut
            | Event::Ignored { .. } => return,
        };
        self.say(words);
    }

    /// Something else that happened.
    pub(crate) fn say(&mut self, words: String) {
        self.entries.push(Entry::Words(words));
        // Enough for the newest, with some to spare.
        if self.entries.len() > MOST_NEWS * 8 {
            self.entries.drain(..MOST_NEWS * 4);
        }
    }

    fn damage(&mut self, of: u32, who: String, amount: i32) {
        let before = self
            .entries
            .iter()
            .position(|entry| matches!(entry, Entry::Damage { vid, .. } if *vid == of));
        let mut amounts = match before.map(|at| self.entries.remove(at)) {
            Some(Entry::Damage { amounts, .. }) => amounts,
            _ => Vec::new(),
        };
        amounts.push(amount);
        // Where the newest are: the oldest are left out.
        self.entries.push(Entry::Damage {
            who,
            vid: of,
            amounts,
        });
    }

    /// Whether these words are in what happened, in any case.
    pub(crate) fn mentions(&self, words: &str) -> bool {
        let words = words.to_lowercase();
        self.entries
            .iter()
            .any(|entry| entry.to_string().to_lowercase().contains(&words))
    }

    /// The newest of what happened, a line each; forgotten after.
    pub(crate) fn tell(&mut self) -> String {
        let entries = std::mem::take(&mut self.entries);
        let left_out = entries.len().saturating_sub(MOST_NEWS);
        let mut out = String::new();
        if left_out > 0 {
            push(&mut out, &format!("({left_out} older left out)"));
        }
        for entry in entries.iter().skip(left_out) {
            push(&mut out, &entry.to_string());
        }
        out
    }
}

impl std::fmt::Display for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Words(words) => f.write_str(words),
            Self::Damage { who, amounts, .. } => {
                let sum: i64 = amounts.iter().map(|amount| i64::from(*amount)).sum();
                match amounts.len() {
                    1 => write!(f, "{who} took {sum} damage"),
                    hits if hits <= MOST_DAMAGES => {
                        let each: Vec<String> = amounts.iter().map(i32::to_string).collect();
                        write!(f, "{who} took {sum} damage ({})", each.join(" "))
                    }
                    hits => write!(f, "{who} took {sum} damage in {hits} hits"),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_core::{Empire, EntityInfo, GroundItem, Item, Me, MoveKind, Shop, ShopGood, Track};

    const NOW: Millis = Millis(1_000);

    fn entity(vid: u32, kind: EntityKind, race: u16, at: (i32, i32)) -> Entity {
        Entity {
            vid,
            kind,
            race,
            track: Track::still(Point::new(at.0, at.1), NOW),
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

    /// Our character at (100 m, 200 m) of the map, a monster and an NPC
    /// near.
    fn world() -> World {
        let mut world = World {
            me: Some(Me {
                vid: 1,
                name: "Ann".to_owned(),
                class: 0,
                empire: Empire::Shinsoo,
                position: (110_000, 120_000, 0),
            }),
            ..World::default()
        };
        world
            .entities
            .insert(1, entity(1, EntityKind::Player, 0, (110_000, 120_000)));
        world
            .entities
            .insert(7, entity(7, EntityKind::Monster, 101, (110_300, 119_850)));
        let mut keeper = entity(8, EntityKind::Npc, 9_003, (109_000, 120_000));
        keeper.info = Some(EntityInfo {
            name: "Say \"hi\"\nnow".to_owned(),
            empire: Empire::Other(0),
            level: 0,
            guild: 0,
        });
        world.entities.insert(8, keeper);
        for (number, value) in [(LEVEL, 5), (HEALTH.0, 90), (HEALTH.1, 120)] {
            world.points.insert(number, value);
        }
        world
    }

    fn item(vnum: u32, count: u8) -> Item {
        Item {
            vnum,
            count,
            flags: 0,
            anti_flags: 0,
            sockets: [0; 3],
            bonuses: Vec::new(),
        }
    }

    fn report_of(world: &World, outline: &[Shown]) -> Report {
        Report::of(&Seen {
            screen: "game",
            failure: None,
            world: Some((world, NOW)),
            map: Some(("village".to_owned(), Point::new(100_000, 100_000))),
            names: Names::default(),
            outline,
            tooltip: &[],
            carried: None,
        })
    }

    fn shown(window: &str, id: &str, shows: Shows) -> Shown {
        Shown {
            id: id.to_owned(),
            window: window.to_owned(),
            shows,
        }
    }

    #[test]
    fn the_state_is_told_in_metres_and_others_words_in_quotes() {
        let told = report_of(&world(), &[]).whole(&mut Told::default());
        assert_eq!(
            told,
            "screen game\n\
             you: 1 \"Ann\" lv 5, health 90/120, mana 0/0, exp 0/0, gold 0, at 100,200 on village\n\
             near (metres east,south of you):\n \
             7 monster 101, 3,-1.5\n \
             8 npc \"Say 'hi'?now\", -10,0\n\
             bag: 0 of 90 slots; worn: 0; quickslots: 0; skills: 0"
        );
    }

    #[test]
    fn only_what_changed_is_told_again_and_not_where_others_walk() {
        let mut told = Told::default();
        let mut world = world();
        report_of(&world, &[]).whole(&mut told);
        assert_eq!(report_of(&world, &[]).changes(&mut told), "");
        // The monster walks: no news. It is hurt: news, with its place.
        let walked = Track::still(Point::new(110_100, 120_000), NOW);
        world.entities.get_mut(&7).unwrap().track = walked;
        assert_eq!(report_of(&world, &[]).changes(&mut told), "");
        world.entities.get_mut(&7).unwrap().health = Some(40);
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "near: 7 monster 101, 1,0, 40%"
        );
        // It goes, an item comes into the bag and is used up again.
        world.entities.remove(&7);
        world.items.insert((Window::Inventory, 3), item(27_001, 5));
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "bag: 3 Item 27001 x5\n7 is no longer near"
        );
        world.items.clear();
        world.items.insert((Window::Inventory, 94), item(19, 1));
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "worn: 94 Item 19\nslot 3 is empty"
        );
    }

    #[test]
    fn an_emptied_place_of_the_storeroom_is_told_but_not_when_it_closes() {
        let mut told = Told::default();
        let mut world = world();
        let (vid, pages, takes) = (8, 2, 2);
        world.storeroom = Some(m2_core::Storeroom { vid, pages, takes });
        let stored = |slot| (Window::Storeroom, slot);
        world.items.insert(stored(0), item(27_001, 5));
        world.items.insert(stored(1), item(19, 1));
        report_of(&world, &[]).whole(&mut told);
        // From one page to the other.
        let moved = world.items.remove(&stored(0)).unwrap();
        world.items.insert(stored(45), moved);
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "in the storeroom: 45 Item 27001 x5\nstoreroom slot 0 is empty"
        );
        // Closed: what lies in it goes out of sight, and still lies there.
        world.storeroom = None;
        world.items.clear();
        assert_eq!(report_of(&world, &[]).changes(&mut told), "");
    }

    #[test]
    fn those_far_off_are_counted_until_they_come_near() {
        let mut told = Told::default();
        let mut world = world();
        for vid in 100..130 {
            let far = 200_000 + 1_000 * vid as i32;
            world
                .entities
                .insert(vid, entity(vid, EntityKind::Monster, 101, (far, 120_000)));
        }
        let state = report_of(&world, &[]).whole(&mut told);
        assert!(state.contains("the nearest 12 of 32:"), "{state}");
        assert!(
            state.contains("\n 109 ") && !state.contains("\n 110 "),
            "{state}"
        );
        let near = Track::still(Point::new(110_050, 120_000), NOW);
        world.entities.get_mut(&129).unwrap().track = near;
        let changes = report_of(&world, &[]).changes(&mut told);
        assert_eq!(changes, "near: 129 monster 101, 0.5,0");
        let all = report_of(&world, &[]).part("near").unwrap();
        assert_eq!(
            all.lines().filter(|line| line.contains("monster")).count(),
            31
        );
    }

    #[test]
    fn a_window_is_told_once_then_only_its_parts_that_change() {
        let grid = |items: Vec<(usize, SlotItem)>| Shows::Slots {
            cells: 40,
            items,
            chosen: None,
        };
        let potion = |count| SlotItem {
            name: "Potion".to_owned(),
            count,
            ..SlotItem::new("icon/item/27001.png")
        };
        let bare = SlotItem::new("icon/item/00010.png#xywh=0,0,32,32");
        let button = |text: &str, latched| Shows::Button {
            text: text.to_owned(),
            latched,
        };
        let window = |items, latched| {
            vec![
                shown("shop", "shop", Shows::Window),
                shown("shop", "shop.close", button("", false)),
                shown("shop", "shop.buy", button("Buy", latched)),
                shown("shop", "shop.goods", grid(items)),
            ]
        };
        let mut told = Told::default();
        let world = world();
        report_of(&world, &[]).whole(&mut told);
        let mut changes = |outline: &[Shown]| report_of(&world, outline).changes(&mut told);
        let first = window(vec![(0, potion(5)), (3, bare.clone())], false);
        assert_eq!(
            changes(&first),
            "[shop] .close button; .buy button \"Buy\"; .goods 40 cells: 0=Potion x5, 3=00010"
        );
        assert_eq!(changes(&first), "");
        assert_eq!(
            changes(&window(vec![(0, potion(4))], true)),
            "[shop] .buy button \"Buy\" (on); .goods 0=Potion x4; .goods 3 empty"
        );
        assert_eq!(changes(&[]), "[shop] closed");
    }

    #[test]
    fn our_duels_are_told() {
        let mut world = world();
        let duel = |stage| m2_core::Duel {
            name: "Ben".to_owned(),
            stage,
        };
        world.duels.insert(9, duel(DuelStage::Asks));
        let mut told = Told::default();
        let whole = report_of(&world, &[]).whole(&mut told);
        assert!(
            whole.contains("duel: with \"Ben\", vid 9: they ask for it"),
            "{whole}"
        );
        world.duels.insert(9, duel(DuelStage::Fight));
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "duel: with \"Ben\", vid 9: you fight"
        );
    }

    #[test]
    fn the_windows_always_there_are_told_when_asked_for() {
        let outline = [
            shown("taskbar", "taskbar", Shows::Window),
            shown("taskbar", "taskbar.health", Shows::Gauge(0.75)),
        ];
        let mut told = Told::default();
        let report = report_of(&world(), &outline);
        assert!(!report.whole(&mut told).contains("taskbar"));
        assert_eq!(report.part("taskbar").unwrap(), "[taskbar] .health 75%");
        let why = report.part("moon").unwrap_err();
        assert!(
            why.contains("near, bag, skills and the windows taskbar"),
            "{why}"
        );
        assert_eq!(report.part("skills").unwrap(), "skills:\n nothing");
    }

    #[test]
    fn a_copys_bonuses_and_the_offer_to_change_them_are_told() {
        let mut told = Told::default();
        let mut world = world();
        report_of(&world, &[]).whole(&mut told);
        let blade = Item {
            bonuses: vec![(15, 7), (1, 500)],
            ..item(19, 1)
        };
        world.items.insert((Window::Inventory, 3), blade);
        world.bonuses = Some(m2_core::BonusOffer {
            work: BonusWork::Change,
            slot: 7,
            used: 27_001,
            onto: 3,
            vnum: 19,
            chance: 100,
            last: Some(true),
        });
        let changes = report_of(&world, &[]).changes(&mut told);
        for line in [
            "3 Item 19 (Critical hits 7%, Most health +500)",
            "slot 7 (Item 27001) changes the bonuses of slot 3 (Item 19), 100% sure; the last one worked",
        ] {
            assert!(changes.contains(line), "{line} in {changes}");
        }
    }

    #[test]
    fn our_trade_and_who_asks_for_one_are_told() {
        use m2_core::{Trade, TradeEnd, TradeItem, TradeSide};
        let mut world = world();
        let mut told = Told::default();
        report_of(&world, &[]).whole(&mut told);
        world.trade_asks.push("Ben".to_owned());
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "trade: \"Ben\" asks to trade"
        );
        world.trade_asks.clear();
        let potions = TradeItem {
            slot: 7,
            vnum: 27_001,
            count: 5,
            sockets: [0; 3],
            bonuses: Vec::new(),
        };
        world.trade = Some(Trade {
            vid: 9,
            name: "Ben".to_owned(),
            turn: 2,
            ours: TradeSide {
                gold: 300,
                accepted: true,
                items: [(3, potions)].into(),
            },
            theirs: TradeSide::default(),
        });
        let changes = report_of(&world, &[]).changes(&mut told);
        for line in [
            "trade: with \"Ben\", vid 9",
            "trade: they give nothing",
            "x5, 300 gold; accepted",
        ] {
            assert!(changes.contains(line), "{line} in {changes}");
        }
        let ended = Event::TradeEnded {
            name: "Ben' is dead".to_owned(),
            end: TradeEnd::Done,
        };
        let lines = trade_line(&ended, quoted).unwrap();
        assert_eq!(lines, "Your trade with \"Ben' is dead\" is done.");
    }

    #[test]
    fn our_guild_and_who_invites_us_are_told() {
        use m2_core::{
            Empire, EntityInfo, Guild, GuildAsk, GuildMember, GuildNotice, GuildPost, GuildRank,
            GuildRights, KnownGuild,
        };
        let mut world = world();
        let mut told = Told::default();
        report_of(&world, &[]).whole(&mut told);
        world.guild_asks.push(GuildAsk {
            name: "Ben".to_owned(),
            guild: "Wolves".to_owned(),
        });
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "guild: \"Ben\" invites you to the guild \"Wolves\""
        );
        world.guild_asks.clear();
        let member = |name: &str, rank, online| GuildMember {
            name: name.to_owned(),
            class: 0,
            level: 30,
            rank,
            online,
        };
        let rank = |name: &str, bits| GuildRank {
            name: name.to_owned(),
            rights: GuildRights::from_wire(bits),
        };
        world.guild = Some(Guild {
            id: 12,
            you: 2,
            most: 32,
            ranks: vec![rank("Leader", 7), rank("Scouts", 5)],
            members: [(1, member("Ben", 1, false)), (2, member("Ann", 2, true))].into(),
            board: vec![GuildPost {
                post: 1,
                writer: "Ben".to_owned(),
                text: "At \"eight\"".to_owned(),
                announcement: true,
            }],
        });
        world.guilds.insert(
            12,
            KnownGuild {
                name: "Wolves".to_owned(),
                mark: None,
            },
        );
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "guild: \"Wolves\", 2 of 32 members, 1 in the game; your rank is 2 \"Scouts\", \
             you may invite, announce\n\
             guild: the board's newest, by \"Ben\": \"At 'eight'\""
        );
        // Whose guild a player near us is of.
        let mut ben = entity(9, EntityKind::Player, 0, (100, 100));
        ben.info = Some(EntityInfo {
            name: "Ben".to_owned(),
            empire: Empire::Shinsoo,
            level: 30,
            guild: 12,
        });
        world.entities.insert(9, ben);
        let near = report_of(&world, &[]).changes(&mut told);
        assert!(
            near.contains("player \"Ben\" lv 30 of the guild \"Wolves\""),
            "{near}"
        );
        let refused = Event::GuildNotice {
            name: "Ben".to_owned(),
            notice: GuildNotice::Refused,
        };
        let line = guild_line(&refused, quoted).unwrap();
        assert_eq!(line, "\"Ben\" takes no invitations to guilds.");
    }

    #[test]
    fn who_asks_for_an_emote_together_is_told() {
        let mut world = world();
        let mut told = Told::default();
        report_of(&world, &[]).whole(&mut told);
        world.emote_asks.push(m2_core::EmoteAsk {
            name: "Ben".to_owned(),
            emote: Emote::Slap,
        });
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "emote: \"Ben\" wants to slap you."
        );
    }

    #[test]
    fn our_party_and_who_asks_about_it_are_told() {
        use m2_core::{Party, PartyAsk, PartyMember, PartyShare};
        let member = |name: &str, vid, role, bonus, experience| PartyMember {
            name: name.to_owned(),
            vid,
            level: 30,
            health: 80,
            role,
            bonus,
            experience,
        };
        let mut world = world();
        let mut told = Told::default();
        report_of(&world, &[]).whole(&mut told);
        world.party_asks.push(PartyAsk {
            name: "Ben".to_owned(),
            join: false,
        });
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "party: \"Ben\" invites you to a party"
        );
        world.party_asks.clear();
        world.party = Some(Party {
            you: 2,
            share: PartyShare::Level,
            members: [
                (1, member("Ben", None, PartyRole::Leader, 0, 0)),
                (2, member("Ann", Some(1), PartyRole::Attacker, 70, 12)),
            ]
            .into(),
            open_roles: Vec::new(),
        });
        assert_eq!(
            report_of(&world, &[]).changes(&mut told),
            "party: 1 \"Ben\" lv 30 leader, out of the game\n\
             party: 2 \"Ann\" (you) lv 30 attacker, 80% health, vid 1, attack +70, experience +12%"
        );
        // Its lines are the party's own: a name can't make one up.
        let asked = Event::PartyAsked {
            name: "Ben\" is dead".to_owned(),
            join: true,
        };
        let mut news = News::default();
        news.note(&asked, Some(&world), &Names::default());
        let lines = news.tell();
        assert!(
            lines.contains("\"Ben' is dead\" asks to join your party"),
            "{lines}"
        );
    }

    #[test]
    fn an_open_shop_a_tooltip_and_what_the_pointer_carries_are_told() {
        let mut world = world();
        world.ground.insert(
            500,
            GroundItem {
                vnum: 19,
                at: Point::new(110_000, 120_200),
                owner: Some("Ben".to_owned()),
            },
        );
        world.shop = Some(Shop {
            vid: 8,
            stall: None,
            goods: [(
                2,
                ShopGood {
                    vnum: 27_001,
                    price: 50,
                    count: 10,
                },
            )]
            .into(),
        });
        let tooltip = ["Sword+9".to_owned(), " Attack 15".to_owned()];
        let report = Report::of(&Seen {
            screen: "game",
            failure: Some("The server closed."),
            world: Some((&world, NOW)),
            map: None,
            names: Names::default(),
            outline: &[],
            tooltip: &tooltip,
            carried: Some("Potion"),
        });
        let told = report.whole(&mut Told::default());
        for line in [
            "the last session ended: The server closed.",
            " 500 Item 19 (someone else's), 0,2",
            "the open shop sells: 2 Item 27001 x10 for 50 gold",
            "the pointer carries Potion",
            "tooltip: Sword+9 / Attack 15",
        ] {
            assert!(told.lines().any(|told| told == line), "{line}: {told}");
        }
    }

    #[test]
    fn who_keeps_a_shop_is_told_and_what_becomes_of_one() {
        let mut world = world();
        let sign = |name: &str| {
            Some(m2_core::StallSign {
                look: 30_000,
                name: name.to_owned(),
            })
        };
        let mut bob = entity(9, EntityKind::Player, 0, (110_400, 120_000));
        bob.stall = sign("\"cheap\"\npotions");
        world.entities.insert(9, bob);
        let told = report_of(&world, &[]).whole(&mut Told::default());
        assert!(
            told.contains(" 9 player 0, its shop \"'cheap'?potions\" open, 4,0"),
            "{told}"
        );
        assert!(!told.contains("your shop"), "{told}");
        world.entities.get_mut(&1).unwrap().stall = sign("Blades");
        let told = report_of(&world, &[]).whole(&mut Told::default());
        assert!(told.contains(", your shop \"Blades\" open\n"), "{told}");

        let mut news = News::default();
        for event in [
            Event::StallSetUp { slot: 5 },
            Event::StallShown { vid: 9, open: true },
            Event::StallSold { place: 13 },
            Event::ShopRefused(ShopRefusal::Sold),
            Event::ShopRefused(ShopRefusal::OwnerTooRich),
            Event::StallClosed { vid: 9 },
        ] {
            news.note(&event, Some(&world), &Names::default());
        }
        assert_eq!(
            news.tell(),
            "the item in slot 5 opens a shop of your own\nplace 13 of the shop is sold\n\
             the shop: it is sold already\nthe shop: its owner can carry no more gold\n\
             the shop closed"
        );
    }

    #[test]
    fn damage_is_summed_and_only_the_newest_news_told() {
        let world = world();
        let names = Names::default();
        let mut news = News::default();
        let hit = |vid, amount, flags| Event::Damaged { vid, amount, flags };
        for event in [
            hit(7, 30, 0),
            hit(1, 4, 0),
            hit(7, 25, 0),
            hit(7, 0, DODGED),
            Event::Died { vid: 7 },
        ] {
            news.note(&event, Some(&world), &names);
        }
        assert!(news.mentions("DIED") && !news.mentions("gold"));
        assert_eq!(
            news.tell(),
            "you took 4 damage\n7 monster 101 took 55 damage (30 25)\n\
             a hit on 7 monster 101 missed\n7 monster 101 died"
        );
        assert_eq!(news.tell(), "", "told once");
        for n in 0..1_000 {
            news.say(format!("thing {n}"));
        }
        let told = news.tell();
        assert_eq!(told.lines().count(), MOST_NEWS + 1);
        assert!(
            told.starts_with('(') && told.ends_with("thing 999"),
            "{told}"
        );
        for _ in 0..12 {
            news.note(&hit(7, 10, 0), Some(&world), &names);
        }
        assert_eq!(news.tell(), "7 monster 101 took 120 damage in 12 hits");
        // One hit before much else and after it is still told.
        news.note(&hit(7, 10, 0), Some(&world), &names);
        for n in 0..=MOST_NEWS {
            news.say(format!("thing {n}"));
        }
        news.note(&hit(7, 20, 0), Some(&world), &names);
        assert!(
            news.tell()
                .ends_with("7 monster 101 took 30 damage (10 20)")
        );
    }
}
