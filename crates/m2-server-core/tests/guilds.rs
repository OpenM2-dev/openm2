//! Guilds (`docs/specs/server/guilds.md`): founding one, inviting, ranks
//! and their rights, leaving and being removed, the board, the mark, the
//! chat, who is told of what, and what storage holds of it all. Random
//! sessions with writes that land late or not at all leave every member's
//! client with the guild the server has, and storage too. The content is
//! made up, by Shinsoo's start.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use m2_content::{Content, Sources, parse};
use m2_protocol::profile::openm2::{
    AcceptTrade, AnswerGuild, AnswerTrade, AskToTrade, BuyFromStall, ClientMessage, DisbandGuild,
    DropGold, FoundGuild, GuildMember, GuildPost, GuildRank, InviteToGuild, LeaveGame, LeaveGuild,
    OfferGold, OpenStall, PostToGuild, RemoveFromGuild, RemoveGuildPost, ServerMessage,
    SetGuildMark, SetGuildRank, SetMemberRank, SetRefusals, ShopBuy, StallOffer, Talk,
};
use m2_server_core::{Config, ConnId, Event, Input, StoreRequest, StoredGuild, StoredItem};
use proptest::prelude::*;
use support::{EPOCH, Harness};

/// Shinsoo's start.
const START: (i32, i32) = (475_000, 966_100);
/// The registrar's vid, and that of an NPC with a shop.
const REGISTRAR: u32 = 1;
const GROCER: u32 = 2;
/// Items: one that opens a shop of a player's own, and a potion.
const BUNDLE: u32 = 2001;
const DROP: u32 = 3004;
/// What founding takes.
const LEVEL: u8 = 7;
const COST: u32 = 300;
/// The most members.
const MOST: usize = 4;
const GOLD: u8 = 11;
/// Rights.
const INVITE: u8 = 1;
const REMOVE: u8 = 2;
const ANNOUNCE: u8 = 4;
/// Chat's kinds.
const GUILD_CHAT: u8 = 4;
/// GuildNotice's notices.
const INVITED: u8 = 1;
const NOT_FOUND: u8 = 2;
const IN_GUILD: u8 = 3;
const NO_RIGHT: u8 = 4;
const FULL: u8 = 5;
const OTHER_EMPIRE: u8 = 6;
const TOO_MANY: u8 = 7;
const DECLINED: u8 = 8;
const UNANSWERED: u8 = 9;
const ENDED: u8 = 10;
const REFUSED: u8 = 11;
const BAD_NAME: u8 = 12;
const NAME_TAKEN: u8 = 13;
const LOW_LEVEL: u8 = 14;
const LITTLE_GOLD: u8 = 15;
const LEADS: u8 = 17;
/// GuildEnded's reasons.
const DISBANDED: u8 = 0;
const LEFT: u8 = 1;
const REMOVED: u8 = 2;

fn content() -> Content {
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"guilds\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n",
        ),
        (
            "monsters.toml",
            "format = 1\n\n[[monster]]\nvnum = 1001\nname = \"Warden Ode\"\nkind = \"npc\"\nmoves = false\n\n[[monster]]\nvnum = 1002\nname = \"Grocer Ilsa\"\nkind = \"npc\"\nmoves = false\n",
        ),
        (
            "items.toml",
            "format = 1\n\n[[item]]\nvnum = 2001\nname = \"Market Bundle\"\nkind = 3\nsubtype = 10\nflags = 4\nstall = 777\n\n[[item]]\nvnum = 3004\nname = \"Red Drop\"\nkind = 3\nflags = 4\nbuy_price = 5\nvalues = [100, 0, 0, 0, 0, 0]\n",
        ),
        (
            "shops.toml",
            "format = 1\n\n[[good]]\nnpc = 1002\nitem = 3004\n",
        ),
        (
            "guild.toml",
            "format = 1\n\n[guild]\nlevel = 7\ngold = 300\nmembers = 4\n\n[[registrar]]\nnpc = 1001\n",
        ),
        (
            "spawns/field.toml",
            "format = 1\n\n[[npc]]\nmap = \"test_map\"\nat = [152, 61]\nmonster = 1001\n\n[[npc]]\nmap = \"test_map\"\nat = [153, 61]\nmonster = 1002\n",
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

fn harness() -> Harness {
    let mut h = Harness::with_content(Config::default(), content());
    h.quiet_ticks = true;
    h
}

/// `name`, of an account of its own and of `empire`, made and in the game
/// with `level` and `gold`.
fn of_empire(h: &mut Harness, name: &str, empire: u8, level: u8, gold: u32) -> ConnId {
    let game = h.join(name);
    h.empire(game, empire);
    h.create(game, 0, name, 0);
    h.close(game);
    let mut all = h.store.characters.values_mut();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    (character.level, character.gold) = (level, gold);
    (character.x, character.y) = START;
    enters(h, name)
}

/// `name` at level 10 with 1,000 gold.
fn player(h: &mut Harness, name: &str) -> ConnId {
    of_empire(h, name, 1, 10, 1_000)
}

fn enters(h: &mut Harness, name: &str) -> ConnId {
    let game = h.join(name);
    h.select(game, 0);
    h.enter(game);
    game
}

fn vid(h: &Harness, conn: ConnId) -> u32 {
    h.client(conn).vid.unwrap()
}

fn found(h: &mut Harness, conn: ConnId, name: &str) {
    let name = name.to_owned();
    let found = FoundGuild {
        vid: REGISTRAR,
        name,
    };
    h.send(conn, ClientMessage::FoundGuild(found));
}

fn invite(h: &mut Harness, from: ConnId, to: ConnId) {
    let vid = vid(h, to);
    h.send(from, ClientMessage::InviteToGuild(InviteToGuild { vid }));
}

fn answer(h: &mut Harness, conn: ConnId, name: &str, accept: bool) {
    let name = name.to_owned();
    h.send(
        conn,
        ClientMessage::AnswerGuild(AnswerGuild { name, accept }),
    );
}

/// Ann's guild, `Dragons`, with these members besides her.
fn guild_with(h: &mut Harness, names: &[&str]) -> (ConnId, Vec<ConnId>) {
    let ann = player(h, "Ann");
    found(h, ann, "Dragons");
    let others = names
        .iter()
        .map(|name| {
            let other = player(h, name);
            invite(h, ann, other);
            answer(h, other, "Ann", true);
            other
        })
        .collect();
    (ann, others)
}

/// What a client knows of its guild, from what it was sent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct View {
    guild: u32,
    you: u16,
    ranks: Vec<GuildRank>,
    members: BTreeMap<u16, GuildMember>,
    board: Vec<GuildPost>,
}

/// The guild `conn` was told of, as it stands.
fn view(h: &Harness, conn: ConnId) -> Option<View> {
    let mut view: Option<View> = None;
    for (_, message) in h.sent.iter().filter(|(to, _)| *to == conn) {
        match message {
            ServerMessage::Phase(p) if p.phase < 3 => view = None,
            ServerMessage::Guild(guild) => {
                assert_eq!(usize::from(guild.most), MOST);
                view = Some(View {
                    guild: guild.guild,
                    you: guild.you,
                    ranks: guild.ranks.clone(),
                    members: guild
                        .members
                        .iter()
                        .map(|m| (m.member, m.clone()))
                        .collect(),
                    board: Vec::new(),
                });
            }
            ServerMessage::GuildEnded(_) => {
                assert!(view.take().is_some(), "a guild that ended was none");
            }
            ServerMessage::GuildMemberChanged(changed) => {
                let view = view.as_mut().expect("of a guild");
                let member = changed.member.clone();
                view.members.insert(member.member, member);
            }
            ServerMessage::GuildMemberLeft(left) => {
                let view = view.as_mut().expect("of a guild");
                assert!(view.members.remove(&left.member).is_some());
            }
            ServerMessage::GuildRankChanged(changed) => {
                let view = view.as_mut().expect("of a guild");
                view.ranks[usize::from(changed.rank) - 1] = changed.now.clone();
            }
            ServerMessage::GuildBoard(board) => {
                view.as_mut().expect("of a guild").board = board.posts.clone();
            }
            _ => {}
        }
    }
    view
}

/// The number of `name` in the guild `conn` knows.
fn number(h: &Harness, conn: ConnId, name: &str) -> u16 {
    let view = view(h, conn).unwrap();
    let mut all = view.members.values();
    all.find(|member| member.name == name).unwrap().member
}

/// Its members as `conn` knows them: name, rank and whether in the game.
fn members(h: &Harness, conn: ConnId) -> Vec<(String, u8, bool)> {
    let view = view(h, conn).unwrap();
    view.members
        .values()
        .map(|m| (m.name.clone(), m.rank, m.online))
        .collect()
}

fn member(name: &str, rank: u8, online: bool) -> (String, u8, bool) {
    (name.to_owned(), rank, online)
}

/// The last GuildNotice `conn` got.
fn notice(h: &Harness, conn: ConnId) -> Option<(String, u8)> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::GuildNotice(told) if *to == conn => Some((told.name.clone(), told.notice)),
        _ => None,
    })
}

fn said(name: &str, notice: u8) -> Option<(String, u8)> {
    Some((name.to_owned(), notice))
}

/// What `conn` was last told the guild of `vid` is, by its number, and that
/// it knew its name by then.
fn guild_seen(h: &Harness, conn: ConnId, vid: u32) -> u32 {
    let (mut known, mut guild) = (BTreeSet::new(), 0);
    for (_, message) in h.sent.iter().filter(|(to, _)| *to == conn) {
        match message {
            ServerMessage::GuildShown(shown) => {
                known.insert(shown.guild);
            }
            ServerMessage::EntityInfo(info) if info.vid == vid => guild = info.guild,
            ServerMessage::EntityUpdate(update) if update.vid == vid => guild = update.guild,
            _ => continue,
        }
        assert!(
            guild == 0 || known.contains(&guild),
            "guild {guild} came unnamed"
        );
    }
    guild
}

/// The last GuildEnded `conn` got.
fn ended(h: &Harness, conn: ConnId) -> Option<u8> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::GuildEnded(ended) if *to == conn => Some(ended.reason),
        _ => None,
    })
}

fn stored_gold(h: &Harness, name: &str) -> u32 {
    let mut all = h.store.characters.values();
    all.find(|(_, c)| c.name == name).unwrap().1.gold
}

/// The guilds storage holds: names, and who is in them with their ranks.
fn stored(h: &Harness) -> Vec<(String, Vec<(String, u8)>)> {
    h.store
        .guilds()
        .into_iter()
        .map(|guild| {
            let members = guild.members.into_iter().map(|m| (m.name, m.rank));
            (guild.name, members.collect())
        })
        .collect()
}

fn guild_writes(h: &Harness) -> usize {
    let guilds = |what: &StoreRequest| matches!(what, StoreRequest::SaveGuilds { .. });
    h.held.iter().filter(|(_, what)| guilds(what)).count()
}

// Founding.

#[test]
fn a_guild_is_founded_at_a_registrar() {
    let mut h = harness();
    let ann = player(&mut h, "Ann");
    let bob = player(&mut h, "Bob");
    h.talk(ann, REGISTRAR);
    let offer = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::GuildOffer(offer) if *to == ann => Some(offer.clone()),
        _ => None,
    });
    let offer = offer.unwrap();
    assert_eq!(
        (offer.vid, offer.level, offer.gold),
        (REGISTRAR, LEVEL, COST)
    );

    found(&mut h, ann, "Dragons");
    assert_eq!(h.point(ann, GOLD), 700);
    let mine = view(&h, ann).unwrap();
    assert_eq!(members(&h, ann), [member("Ann", 1, true)]);
    assert_eq!(mine.ranks.len(), 15);
    assert_eq!(mine.ranks[0].rights, INVITE | REMOVE | ANNOUNCE);
    assert!(mine.ranks[1..].iter().all(|rank| rank.rights == 0));
    assert_eq!(mine.board, []);
    // Who sees her hears its name first, and sees her in it.
    let her = vid(&h, ann);
    assert_eq!(guild_seen(&h, ann, her), mine.guild);
    assert_eq!(guild_seen(&h, bob, her), mine.guild);
    assert!(h.events.contains(&Event::GuildJoined {
        guild: mine.guild,
        character: 1,
        founded: true,
    }));
    // The guild and what it cost are stored in one write.
    assert_eq!(
        stored(&h),
        [("Dragons".to_owned(), vec![("Ann".to_owned(), 1)])]
    );
    assert_eq!(stored_gold(&h, "Ann"), 700);

    // She is in one now: the registrar says so, and so does a second try.
    h.talk(ann, REGISTRAR);
    assert_eq!(notice(&h, ann), said("", IN_GUILD));
    found(&mut h, ann, "Others");
    assert_eq!(h.point(ann, GOLD), 700);
    // The character list names it, and a newcomer is shown it at once.
    h.send(ann, ClientMessage::LeaveGame(LeaveGame));
    let listed = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::CharacterList(list) if *to == ann => Some(list.characters.clone()),
        _ => None,
    });
    assert_eq!(listed.unwrap()[0].guild, "Dragons");
    h.select(ann, 0);
    h.enter(ann);
    let cid = player(&mut h, "Cid");
    assert_eq!(guild_seen(&h, cid, vid(&h, ann)), mine.guild);
    assert_eq!(guild_seen(&h, bob, vid(&h, ann)), mine.guild);
}

#[test]
fn what_no_guild_is_founded_with() {
    let mut h = harness();
    let low = of_empire(&mut h, "Low", 1, LEVEL - 1, 1_000);
    found(&mut h, low, "Dragons");
    assert_eq!(notice(&h, low), said("", LOW_LEVEL));
    let poor = of_empire(&mut h, "Poor", 1, LEVEL, COST - 1);
    found(&mut h, poor, "Dragons");
    assert_eq!(notice(&h, poor), said("", LITTLE_GOLD));
    let ann = of_empire(&mut h, "Ann", 1, LEVEL, COST);
    for name in ["", "D", "Two Words", "ThirteenChars", "Drägons", "D!"] {
        found(&mut h, ann, name);
        assert_eq!(notice(&h, ann), said("", BAD_NAME), "{name:?}");
    }
    found(&mut h, ann, "Dragons");
    assert_eq!(h.point(ann, GOLD), 0);
    let bob = player(&mut h, "Bob");
    found(&mut h, bob, "dRAGONS");
    assert_eq!(notice(&h, bob), said("", NAME_TAKEN));
    // Away from the registrar nothing is founded, nor at what is none.
    h.go(bob, START, (START.0, START.1 + 3_000));
    found(&mut h, bob, "Wolves");
    let at_ann = FoundGuild {
        vid: vid(&h, ann),
        name: "Wolves".to_owned(),
    };
    h.send(bob, ClientMessage::FoundGuild(at_ann));
    assert_eq!(h.point(bob, GOLD), 1_000);
    assert!(view(&h, bob).is_none());
    assert_eq!(stored(&h).len(), 1);
}

// Inviting.

#[test]
fn a_player_joins_by_invitation() {
    let mut h = harness();
    let (ann, _) = guild_with(&mut h, &[]);
    let bob = player(&mut h, "Bob");
    invite(&mut h, ann, bob);
    assert_eq!(notice(&h, ann), said("Bob", INVITED));
    let asked = |h: &Harness| {
        let asks = h.sent.iter().filter_map(|(to, message)| match message {
            ServerMessage::GuildAsked(ask) if *to == bob => {
                Some((ask.name.clone(), ask.guild.clone()))
            }
            _ => None,
        });
        asks.collect::<Vec<_>>()
    };
    assert_eq!(asked(&h), [("Ann".to_owned(), "Dragons".to_owned())]);
    // Asked again, she hears so, and he isn't asked twice.
    invite(&mut h, ann, bob);
    assert_eq!(asked(&h).len(), 1);
    answer(&mut h, bob, "Ann", true);
    let both = [member("Ann", 1, true), member("Bob", 15, true)];
    assert_eq!(members(&h, ann), both);
    assert_eq!(members(&h, bob), both);
    assert_eq!(view(&h, bob).unwrap().you, number(&h, ann, "Bob"));
    let guild = view(&h, ann).unwrap().guild;
    assert_eq!(guild_seen(&h, ann, vid(&h, bob)), guild);
    let all = vec![("Ann".to_owned(), 1), ("Bob".to_owned(), 15)];
    assert_eq!(stored(&h), [("Dragons".to_owned(), all)]);

    // Declined, unanswered, and answered when there is nothing to answer.
    let cid = player(&mut h, "Cid");
    invite(&mut h, ann, cid);
    answer(&mut h, cid, "ann", false);
    assert_eq!(notice(&h, ann), said("Cid", DECLINED));
    answer(&mut h, cid, "Ann", true);
    assert_eq!(notice(&h, cid), said("Ann", ENDED));
    invite(&mut h, ann, cid);
    h.wait(30_000);
    h.tick();
    assert_eq!(notice(&h, ann), said("Cid", UNANSWERED));
    assert_eq!(notice(&h, cid), said("Ann", ENDED));
    // Who asked leaves the game first.
    invite(&mut h, ann, cid);
    h.close(ann);
    assert_eq!(notice(&h, cid), said("Ann", ENDED));
    assert!(view(&h, cid).is_none());
}

#[test]
fn who_may_not_be_invited() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob"]);
    let bob = others[0];
    invite(&mut h, ann, bob);
    assert_eq!(notice(&h, ann), said("Bob", IN_GUILD));
    h.send(
        ann,
        ClientMessage::InviteToGuild(InviteToGuild { vid: 999 }),
    );
    assert_eq!(notice(&h, ann), said("", NOT_FOUND));
    // His rank may not.
    let cid = player(&mut h, "Cid");
    invite(&mut h, bob, cid);
    assert_eq!(notice(&h, bob), said("", NO_RIGHT));
    // Another empire's, and one that takes no invitations.
    let dee = of_empire(&mut h, "Dee", 2, 10, 0);
    invite(&mut h, ann, dee);
    assert_eq!(notice(&h, ann), said("Dee", OTHER_EMPIRE));
    h.send(
        cid,
        ClientMessage::SetRefusals(SetRefusals { refusals: 64 }),
    );
    invite(&mut h, ann, cid);
    assert_eq!(notice(&h, ann), said("Cid", REFUSED));
    // Who is in no guild invites nobody.
    invite(&mut h, cid, dee);
    assert_eq!(notice(&h, cid), None);
    // Five in ten seconds.
    h.wait(10_000);
    for _ in 0..5 {
        invite(&mut h, ann, dee);
    }
    assert_eq!(notice(&h, ann), said("Dee", OTHER_EMPIRE));
    invite(&mut h, ann, dee);
    assert_eq!(notice(&h, ann), said("", TOO_MANY));
}

#[test]
fn a_guild_fills_up_and_an_invitation_may_come_too_late() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob", "Cid"]);
    let (dee, eve) = (player(&mut h, "Dee"), player(&mut h, "Eve"));
    invite(&mut h, ann, dee);
    invite(&mut h, ann, eve);
    answer(&mut h, dee, "Ann", true);
    assert_eq!(members(&h, ann).len(), MOST);
    answer(&mut h, eve, "Ann", true);
    assert_eq!(notice(&h, eve), said("Ann", FULL));
    assert_eq!(notice(&h, ann), said("Eve", FULL));
    assert!(view(&h, eve).is_none());
    // One goes: there is room, but the next to ask is no member any more by
    // the time the answer comes.
    let bob = others[0];
    let rank = SetGuildRank {
        rank: 15,
        name: "Member".to_owned(),
        rights: INVITE,
    };
    h.send(ann, ClientMessage::SetGuildRank(rank));
    h.send(others[1], ClientMessage::LeaveGuild(LeaveGuild));
    invite(&mut h, bob, eve);
    assert_eq!(notice(&h, bob), said("Eve", INVITED));
    let member = number(&h, ann, "Bob");
    h.send(
        ann,
        ClientMessage::RemoveFromGuild(RemoveFromGuild { member }),
    );
    assert_eq!(notice(&h, eve), said("Bob", ENDED));
    answer(&mut h, eve, "Bob", true);
    assert!(view(&h, eve).is_none());
    // Invited by a guild, in another by then.
    invite(&mut h, ann, eve);
    found(&mut h, eve, "Wolves");
    assert_eq!(notice(&h, ann), said("Eve", UNANSWERED));
    assert_eq!(view(&h, eve).unwrap().members.len(), 1);
}

#[test]
fn who_lost_the_right_lets_nobody_in() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob"]);
    let (bob, cid) = (others[0], player(&mut h, "Cid"));
    let may = |h: &mut Harness, rights| {
        let rank = SetGuildRank {
            rank: 15,
            name: "Member".to_owned(),
            rights,
        };
        h.send(ann, ClientMessage::SetGuildRank(rank));
    };
    may(&mut h, INVITE);
    invite(&mut h, bob, cid);
    may(&mut h, 0);
    answer(&mut h, cid, "Bob", true);
    assert_eq!(notice(&h, cid), said("Bob", ENDED));
    assert_eq!(notice(&h, bob), said("Cid", UNANSWERED));
    assert_eq!(members(&h, ann).len(), 2);
}

// Ranks.

#[test]
fn the_leader_names_ranks_and_gives_them() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob", "Cid"]);
    let (bob, cid) = (others[0], others[1]);
    let officer = SetGuildRank {
        rank: 2,
        name: "Old Guard".to_owned(),
        rights: REMOVE | 0x80,
    };
    h.send(ann, ClientMessage::SetGuildRank(officer.clone()));
    for conn in [ann, bob, cid] {
        let rank = view(&h, conn).unwrap().ranks[1].clone();
        // Rights there aren't are left out.
        assert_eq!((rank.name.as_str(), rank.rights), ("Old Guard", REMOVE));
    }
    // Only she may, and no rank is called nothing.
    h.send(bob, ClientMessage::SetGuildRank(officer.clone()));
    assert_eq!(notice(&h, bob), said("", NO_RIGHT));
    let nameless = SetGuildRank {
        name: " ".to_owned(),
        ..officer.clone()
    };
    h.send(ann, ClientMessage::SetGuildRank(nameless));
    assert_eq!(notice(&h, ann), said("", BAD_NAME));
    for rank in [0, 16] {
        let none = SetGuildRank {
            rank,
            ..officer.clone()
        };
        h.send(ann, ClientMessage::SetGuildRank(none));
    }
    // Her own has another name, and every right still.
    let own = SetGuildRank {
        rank: 1,
        name: "Chief".to_owned(),
        rights: 0,
    };
    h.send(ann, ClientMessage::SetGuildRank(own));
    let rank = view(&h, cid).unwrap().ranks[0].clone();
    assert_eq!((rank.name.as_str(), rank.rights), ("Chief", 7));

    // Bob gets the rank, and may remove now: anyone but her, and not
    // himself.
    let (his, cids, hers) = (
        number(&h, ann, "Bob"),
        number(&h, ann, "Cid"),
        number(&h, ann, "Ann"),
    );
    let give = |member, rank| ClientMessage::SetMemberRank(SetMemberRank { member, rank });
    h.send(ann, give(his, 2));
    assert_eq!(members(&h, cid)[1], member("Bob", 2, true));
    h.send(bob, give(cids, 2));
    assert_eq!(notice(&h, bob), said("", NO_RIGHT));
    for (who, rank) in [(hers, 3), (his, 0), (his, 16), (99, 2)] {
        h.send(ann, give(who, rank));
    }
    let remove = |member| ClientMessage::RemoveFromGuild(RemoveFromGuild { member });
    for who in [hers, his, 99] {
        h.send(bob, remove(who));
    }
    assert_eq!(members(&h, ann).len(), 3);
    h.send(bob, remove(cids));
    assert_eq!(ended(&h, cid), Some(REMOVED));
    assert_eq!(
        members(&h, ann),
        [member("Ann", 1, true), member("Bob", 2, true)]
    );
    assert_eq!(guild_seen(&h, ann, vid(&h, cid)), 0);
}

#[test]
fn a_leader_hands_the_guild_on() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob"]);
    let bob = others[0];
    h.send(ann, ClientMessage::LeaveGuild(LeaveGuild));
    assert_eq!(notice(&h, ann), said("", LEADS));
    let give = SetMemberRank {
        member: number(&h, ann, "Bob"),
        rank: 1,
    };
    h.send(ann, ClientMessage::SetMemberRank(give));
    for conn in [ann, bob] {
        assert_eq!(
            members(&h, conn),
            [member("Ann", 15, true), member("Bob", 1, true)]
        );
    }
    h.send(ann, ClientMessage::DisbandGuild(DisbandGuild));
    assert_eq!(notice(&h, ann), said("", NO_RIGHT));
    h.send(ann, ClientMessage::LeaveGuild(LeaveGuild));
    assert_eq!(ended(&h, ann), Some(LEFT));
    assert_eq!(members(&h, bob), [member("Bob", 1, true)]);
    assert_eq!(
        stored(&h),
        [("Dragons".to_owned(), vec![("Bob".to_owned(), 1)])]
    );
}

#[test]
fn a_guild_ends_for_those_out_of_the_game_too() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob", "Cid"]);
    h.close(others[1]);
    assert_eq!(members(&h, ann)[2], member("Cid", 15, false));
    // One out of the game may be removed.
    h.close(others[0]);
    let his = number(&h, ann, "Bob");
    h.send(
        ann,
        ClientMessage::RemoveFromGuild(RemoveFromGuild { member: his }),
    );
    assert_eq!(members(&h, ann).len(), 2);
    let bob = enters(&mut h, "Bob");
    assert!(view(&h, bob).is_none());
    h.send(ann, ClientMessage::DisbandGuild(DisbandGuild));
    assert_eq!(ended(&h, ann), Some(DISBANDED));
    assert_eq!(guild_seen(&h, bob, vid(&h, ann)), 0);
    let cid = enters(&mut h, "Cid");
    assert!(view(&h, cid).is_none());
    assert_eq!(stored(&h), []);
    // Its name is free again.
    found(&mut h, bob, "Dragons");
    assert_eq!(members(&h, bob), [member("Bob", 1, true)]);
    assert_eq!(stored(&h).len(), 1);
}

#[test]
fn members_come_go_and_grow() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob"]);
    h.close(others[0]);
    assert_eq!(members(&h, ann)[1], member("Bob", 15, false));
    let bob = enters(&mut h, "Bob");
    for conn in [ann, bob] {
        assert_eq!(members(&h, conn)[1], member("Bob", 15, true));
    }
    // He is no newcomer: she was told that he is in the game, no more.
    let whole = h
        .sent
        .iter()
        .filter(|(to, message)| *to == ann && matches!(message, ServerMessage::Guild(_)));
    assert_eq!(whole.count(), 1);
}

// The board, the mark and the chat.

fn post(text: &str, announcement: bool) -> ClientMessage {
    let text = text.to_owned();
    ClientMessage::PostToGuild(PostToGuild { text, announcement })
}

fn board(h: &Harness, conn: ConnId) -> Vec<(String, String, bool)> {
    let view = view(h, conn).unwrap();
    view.board
        .into_iter()
        .map(|post| (post.writer, post.text, post.announcement))
        .collect()
}

#[test]
fn the_board_holds_the_last_twelve_messages() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob", "Cid"]);
    let (bob, cid) = (others[0], others[1]);
    h.send(bob, post("  Hi all ", false));
    h.send(ann, post("War at eight", true));
    let both = [
        ("Ann".to_owned(), "War at eight".to_owned(), true),
        ("Bob".to_owned(), "Hi all".to_owned(), false),
    ];
    for conn in [ann, bob, cid] {
        assert_eq!(board(&h, conn), both);
    }
    // An announcement takes the right; a message, something to say.
    h.send(bob, post("Me too", true));
    assert_eq!(notice(&h, bob), said("", NO_RIGHT));
    for nothing in ["", "   ", "a\tb", &"x".repeat(51)] {
        h.send(bob, post(nothing, false));
    }
    assert_eq!(board(&h, ann).len(), 2);
    // Fifty letters of any kind.
    h.send(bob, post(&"ß".repeat(50), false));
    assert_eq!(board(&h, ann).len(), 3);

    // One's own goes, and any for the leader.
    let number = |h: &Harness, place: usize| view(h, ann).unwrap().board[place].post;
    let take = |post| ClientMessage::RemoveGuildPost(RemoveGuildPost { post });
    let (latest, hers) = (number(&h, 0), number(&h, 1));
    h.send(cid, take(latest));
    assert_eq!(notice(&h, cid), said("", NO_RIGHT));
    h.send(bob, take(hers));
    assert_eq!(notice(&h, bob), said("", NO_RIGHT));
    h.send(bob, take(latest));
    assert_eq!(board(&h, cid), both);
    h.send(bob, take(latest));
    h.send(ann, take(number(&h, 1)));
    assert_eq!(board(&h, cid), both[..1]);

    h.wait(10_000);
    for n in 0..13 {
        h.send(bob, post(&format!("Line {n}"), false));
    }
    let lines: Vec<String> = board(&h, cid).into_iter().map(|(_, t, _)| t).collect();
    let last: Vec<String> = (1..13).rev().map(|n| format!("Line {n}")).collect();
    assert_eq!(lines, last);
    assert_eq!(h.store.guilds().remove(0).posts.len(), 12);
}

#[test]
fn a_member_is_heard_thirty_times_in_ten_seconds() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob"]);
    let bob = others[0];
    for n in 0..30 {
        h.send(bob, post(&format!("Line {n}"), false));
    }
    assert_eq!(notice(&h, bob), None);
    h.send(bob, post("One more", false));
    assert_eq!(notice(&h, bob), said("", TOO_MANY));
    assert_eq!(board(&h, ann)[0].1, "Line 29");
    h.wait(10_000);
    h.send(bob, post("Later", false));
    assert_eq!(board(&h, ann)[0].1, "Later");
}

/// The mark `conn` was last shown of guild `id`.
fn mark(h: &Harness, conn: ConnId, id: u32) -> Option<Vec<u8>> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::GuildShown(shown) if *to == conn && shown.guild == id => {
            Some(shown.mark.clone())
        }
        _ => None,
    })
}

#[test]
fn a_mark_is_shown_to_all_who_know_the_guild() {
    let mut h = harness();
    let far = player(&mut h, "Far");
    h.go(far, START, (START.0, START.1 + 15_000));
    let (ann, others) = guild_with(&mut h, &["Bob"]);
    let bob = others[0];
    let eve = player(&mut h, "Eve");
    let id = view(&h, ann).unwrap().guild;
    assert_eq!(mark(&h, eve, id), Some(Vec::new()));
    let pixels: Vec<u8> = (0..768).map(|n| (n % 251) as u8).collect();
    let set = |mark: &[u8]| {
        ClientMessage::SetGuildMark(SetGuildMark {
            mark: mark.to_vec(),
        })
    };
    h.send(bob, set(&pixels));
    assert_eq!(notice(&h, bob), said("", NO_RIGHT));
    h.send(ann, set(&pixels[1..]));
    assert_eq!(mark(&h, eve, id), Some(Vec::new()));
    h.send(ann, set(&pixels));
    for conn in [ann, bob, eve] {
        assert_eq!(mark(&h, conn, id).as_ref(), Some(&pixels));
    }
    // Who never saw one of it hears nothing, until it does.
    assert_eq!(mark(&h, far, id), None);
    h.go(far, (START.0, START.1 + 15_000), START);
    h.wait(1_000);
    h.tick();
    assert_eq!(mark(&h, far, id).as_ref(), Some(&pixels));
    assert_eq!(h.store.guilds().remove(0).mark, pixels);
    // Taken away.
    h.send(ann, set(&[]));
    assert_eq!(mark(&h, far, id), Some(Vec::new()));
}

#[test]
fn a_guilds_chat_goes_to_its_members_wherever_they_are() {
    let mut h = harness();
    let (ann, others) = guild_with(&mut h, &["Bob"]);
    let bob = others[0];
    let eve = player(&mut h, "Eve");
    h.go(bob, START, (START.0, START.1 + 15_000));
    let heard = |h: &Harness, conn| {
        let lines = h.sent.iter().filter_map(|(to, message)| match message {
            ServerMessage::Chat(chat) if *to == conn && chat.kind == GUILD_CHAT => {
                Some(chat.text.clone())
            }
            _ => None,
        });
        lines.collect::<Vec<_>>()
    };
    h.say(ann, GUILD_CHAT, "Hello");
    assert_eq!(heard(&h, ann), ["Ann: Hello"]);
    assert_eq!(heard(&h, bob), ["Ann: Hello"]);
    assert!(heard(&h, eve).is_empty());
    h.say(eve, GUILD_CHAT, "Hello");
    assert!(heard(&h, eve).is_empty());
    let told = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Chat(chat) if *to == eve => Some(chat.text.clone()),
        _ => None,
    });
    assert_eq!(told.as_deref(), Some("You are in no guild."));
}

// Storage.

#[test]
fn guilds_come_back_after_a_restart() {
    let mut h = harness();
    let (ann, _) = guild_with(&mut h, &["Bob", "Cid"]);
    h.send(ann, post("Hello", false));
    let rank = SetGuildRank {
        rank: 3,
        name: "Scouts".to_owned(),
        rights: INVITE,
    };
    h.send(ann, ClientMessage::SetGuildRank(rank));
    let give = SetMemberRank {
        member: number(&h, ann, "Cid"),
        rank: 3,
    };
    h.send(ann, ClientMessage::SetMemberRank(give));
    let before = view(&h, ann).unwrap();
    let guilds = plain(h.server.guilds());
    h.step(Input::Shutdown);
    h.restart_server(content(), EPOCH + 60);
    assert_eq!(plain(h.server.guilds()), guilds);

    let cid = enters(&mut h, "Cid");
    let after = view(&h, cid).unwrap();
    assert_eq!(
        (after.guild, after.ranks, after.board),
        (before.guild, before.ranks, before.board)
    );
    let expected = [
        member("Ann", 1, false),
        member("Cid", 3, true),
        member("Bob", 15, false),
    ];
    let mut now = members(&h, cid);
    now.sort_by_key(|(_, rank, _)| *rank);
    assert_eq!(now, expected);
    // The next guild gets a number of its own.
    let eve = player(&mut h, "Eve");
    found(&mut h, eve, "Wolves");
    assert_ne!(view(&h, eve).unwrap().guild, before.guild);
}

#[test]
fn a_guild_deleted_accounts_left_empty_ends() {
    let mut h = harness();
    let (_, _) = guild_with(&mut h, &["Bob"]);
    h.step(Input::Shutdown);
    let id = *h.store.guilds.keys().next().unwrap();
    let guild = h.store.guilds.get_mut(&id).unwrap();
    let name = guild.name.clone();
    // Its leader's account goes: Bob leads it then.
    guild.members.retain(|member| member.rank != 1);
    h.restart_server(content(), EPOCH + 60);
    let bob = enters(&mut h, "Bob");
    assert_eq!(members(&h, bob), [member("Bob", 1, true)]);
    h.send(bob, post("Still here", false));
    h.step(Input::Shutdown);
    // His goes too.
    h.store.guilds.get_mut(&id).unwrap().members.clear();
    h.restart_server(content(), EPOCH + 120);
    h.tick();
    assert_eq!(stored(&h), []);
    // Its name is free, its number isn't used again.
    let eve = player(&mut h, "Eve");
    found(&mut h, eve, &name);
    assert_ne!(view(&h, eve).unwrap().guild, id);
    assert_eq!(stored(&h).len(), 1);
}

#[test]
fn one_write_at_a_time_holds_all_that_changed() {
    let mut h = harness();
    let ann = player(&mut h, "Ann");
    let bob = player(&mut h, "Bob");
    h.hold_saves = true;
    found(&mut h, ann, "Dragons");
    assert_eq!(guild_writes(&h), 1);
    // While it is under way the rest waits, and goes together.
    found(&mut h, bob, "Wolves");
    h.send(ann, post("One", false));
    h.send(ann, post("Two", false));
    assert_eq!(guild_writes(&h), 1);
    assert_eq!(stored(&h), []);
    h.land(0, true);
    assert_eq!(stored_gold(&h, "Ann"), 700);
    assert_eq!(stored_gold(&h, "Bob"), 1_000);
    assert_eq!((stored(&h).len(), guild_writes(&h)), (1, 1));
    assert_eq!(h.store.guilds().remove(0).posts.len(), 0);
    h.land(0, true);
    assert_eq!(stored_gold(&h, "Bob"), 700);
    assert_eq!((stored(&h).len(), guild_writes(&h)), (2, 0));
    assert_eq!(h.store.guilds().remove(0).posts.len(), 2);
}

#[test]
fn a_write_that_fails_is_made_again() {
    let mut h = harness();
    let ann = player(&mut h, "Ann");
    h.fail_saves = true;
    found(&mut h, ann, "Dragons");
    assert_eq!(stored(&h), []);
    assert_eq!(stored_gold(&h, "Ann"), 1_000);
    // Not at once.
    h.fail_saves = false;
    h.wait(4_000);
    h.tick();
    assert_eq!(stored(&h), []);
    h.wait(1_000);
    h.tick();
    assert_eq!(stored(&h).len(), 1);
    assert_eq!(stored_gold(&h, "Ann"), 700);
    // Nor does one wait when the server stops.
    h.fail_saves = true;
    h.send(ann, ClientMessage::DisbandGuild(DisbandGuild));
    h.fail_saves = false;
    assert_eq!(stored(&h).len(), 1);
    h.step(Input::Shutdown);
    assert_eq!(stored(&h), []);
}

#[test]
fn a_login_waits_until_what_a_guild_cost_is_stored() {
    let mut h = harness();
    let ann = player(&mut h, "Ann");
    h.hold_saves = true;
    found(&mut h, ann, "Dragons");
    h.close(ann);
    // Her save as she left is kept back: on its own it would take her gold
    // for a guild that isn't there.
    assert_eq!((h.held.len(), guild_writes(&h)), (1, 1));
    let again = h.join("Ann");
    let listed = |h: &Harness| {
        let list = |(to, message): &(ConnId, ServerMessage)| {
            *to == again && matches!(message, ServerMessage::CharacterList(_))
        };
        h.sent.iter().any(list)
    };
    // The guild is there, and paid for. Then that save goes, and is waited
    // for too.
    h.land(0, true);
    assert_eq!((stored(&h).len(), stored_gold(&h, "Ann")), (1, 700));
    assert_eq!((h.held.len(), guild_writes(&h)), (1, 0));
    assert!(!listed(&h));
    h.land(0, true);
    assert!(listed(&h));
    h.select(again, 0);
    h.enter(again);
    assert_eq!(h.point(again, GOLD), 700);
    assert_eq!(members(&h, again), [member("Ann", 1, true)]);
}

#[test]
fn who_left_before_its_guild_was_stored_pays_with_it() {
    let mut h = harness();
    let ann = player(&mut h, "Ann");
    h.hold_saves = true;
    found(&mut h, ann, "Dragons");
    // Whatever would save her alone waits for the guild: gold dropped, the
    // save of everyone now and then, and leaving.
    h.send(ann, ClientMessage::DropGold(DropGold { amount: 100 }));
    for _ in 0..40 {
        h.pong(ann);
        h.wait(8_000);
        h.tick();
    }
    h.close(ann);
    let again = h.join("Ann");
    assert_eq!((h.held.len(), guild_writes(&h)), (1, 1));
    // The write fails: the guild comes with what she had as she left.
    h.land(0, false);
    assert_eq!(stored_gold(&h, "Ann"), 1_000);
    assert!(h.server.owes_storage());
    h.pong(again);
    h.wait(5_000);
    h.tick();
    assert_eq!((h.held.len(), guild_writes(&h)), (1, 1));
    h.land(0, true);
    assert_eq!((stored(&h).len(), stored_gold(&h, "Ann")), (1, 600));
    assert!(h.held.is_empty() && !h.server.owes_storage());
    h.select(again, 0);
    h.enter(again);
    assert_eq!(h.point(again, GOLD), 600);
}

#[test]
fn who_founds_two_in_a_row_pays_for_both() {
    let mut h = harness();
    let ann = player(&mut h, "Ann");
    h.hold_saves = true;
    found(&mut h, ann, "Dragons");
    h.send(ann, ClientMessage::DisbandGuild(DisbandGuild));
    found(&mut h, ann, "Wolves");
    h.close(ann);
    // The first write has the first alone; the second is still owed for.
    h.land(0, true);
    assert_eq!((stored(&h).len(), stored_gold(&h, "Ann")), (1, 700));
    assert_eq!((h.held.len(), guild_writes(&h)), (1, 1));
    h.land(0, true);
    assert_eq!(
        stored(&h),
        [("Wolves".to_owned(), vec![("Ann".to_owned(), 1)])]
    );
    assert_eq!(stored_gold(&h, "Ann"), 400);
    assert!(h.held.is_empty());
}

/// The last info line `conn` got.
fn last_line(h: &Harness, conn: ConnId) -> Option<&str> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Chat(chat) if *to == conn && chat.kind == 1 => Some(chat.text.as_str()),
        _ => None,
    })
}

#[test]
fn nothing_changes_hands_with_who_still_owes_for_a_guild() {
    let wait = Some("Not now: try again in a moment.");
    let mut h = harness();
    let bob = player(&mut h, "Bob");
    let ann = player(&mut h, "Ann");
    h.hold_saves = true;
    found(&mut h, ann, "Dragons");
    let other = vid(&h, bob);
    h.send(ann, ClientMessage::AskToTrade(AskToTrade { vid: other }));
    let answer = AnswerTrade {
        name: "Ann".to_owned(),
        accept: true,
    };
    h.send(bob, ClientMessage::AnswerTrade(answer));
    h.send(ann, ClientMessage::OfferGold(OfferGold { gold: 50 }));
    let accept = |h: &mut Harness| {
        for conn in [ann, bob] {
            let turn = h.sent.iter().rev().find_map(|(to, message)| match message {
                ServerMessage::Trade(trade) if *to == conn => Some(trade.turn),
                _ => None,
            });
            let turn = turn.unwrap();
            h.send(conn, ClientMessage::AcceptTrade(AcceptTrade { turn }));
        }
    };
    accept(&mut h);
    assert_eq!((last_line(&h, ann), last_line(&h, bob)), (wait, wait));
    assert_eq!((h.point(ann, GOLD), h.point(bob, GOLD)), (700, 1_000));
    // Once the guild is stored, the same trade is done.
    h.land(0, true);
    accept(&mut h);
    assert_eq!((h.point(ann, GOLD), h.point(bob, GOLD)), (650, 1_050));
    h.release_saves();
    assert_eq!(
        (stored_gold(&h, "Ann"), stored_gold(&h, "Bob")),
        (650, 1_050)
    );
}

#[test]
fn a_players_shop_sells_nothing_to_who_still_owes_for_a_guild() {
    let mut h = harness();
    let item = |slot, vnum, count| StoredItem {
        slot,
        vnum,
        count,
        sockets: [0; 3],
        bonuses: Default::default(),
    };
    let bob = player(&mut h, "Bob");
    h.close(bob);
    let mut all = h.store.characters.values_mut();
    let (_, character) = all.find(|(_, c)| c.name == "Bob").unwrap();
    character.items = vec![item(0, BUNDLE, 1), item(1, DROP, 5)];
    let bob = enters(&mut h, "Bob");
    let goods = vec![StallOffer {
        place: 0,
        slot: 1,
        vnum: DROP,
        count: 5,
        price: 40,
    }];
    let name = "Drops".to_owned();
    h.send(
        bob,
        ClientMessage::OpenStall(OpenStall {
            slot: 0,
            name,
            goods,
        }),
    );
    let ann = player(&mut h, "Ann");
    h.hold_saves = true;
    found(&mut h, ann, "Dragons");
    let seller = vid(&h, bob);
    h.send(ann, ClientMessage::Talk(Talk { vid: seller }));
    let stall = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::StallOpened(opened) if *to == ann => Some(opened.stall),
        _ => None,
    });
    let buy = BuyFromStall {
        stall: stall.unwrap(),
        place: 0,
    };
    h.send(ann, ClientMessage::BuyFromStall(buy.clone()));
    assert_eq!(h.point(ann, GOLD), 700);
    let wait = "Not now: try again in a moment.";
    assert_eq!(last_line(&h, ann), Some(wait));
    assert_ne!(last_line(&h, bob), Some(wait));
    h.land(0, true);
    h.send(ann, ClientMessage::BuyFromStall(buy));
    assert_eq!(h.point(ann, GOLD), 660);
}

#[test]
fn a_registrar_takes_the_place_of_a_shop_only_with_an_offer() {
    let mut h = harness();
    let ann = player(&mut h, "Ann");
    let talk = |h: &mut Harness, vid| h.send(ann, ClientMessage::Talk(Talk { vid }));
    let buy = |h: &mut Harness| {
        h.send(ann, ClientMessage::ShopBuy(ShopBuy { position: 0 }));
        h.point(ann, GOLD)
    };
    talk(&mut h, GROCER);
    assert_eq!(buy(&mut h), 995);
    talk(&mut h, REGISTRAR);
    assert_eq!(buy(&mut h), 995, "the offer closed it");
    found(&mut h, ann, "Dragons");
    // In a guild it is only told so: the shop stays open.
    talk(&mut h, GROCER);
    talk(&mut h, REGISTRAR);
    assert_eq!(notice(&h, ann), said("", IN_GUILD));
    assert_eq!(buy(&mut h), 690);
}

// Anything at all.

const NAMES: [&str; 6] = ["Ann", "Bob", "Cid", "Dee", "Eve", "Fay"];
const GUILDS: [&str; 3] = ["Dragons", "dragons", "Wolves"];

#[derive(Debug, Clone)]
enum Act {
    Found(usize, usize),
    Invite(usize, usize),
    Answer(usize, usize, bool),
    Leave(usize),
    Disband(usize),
    Remove(usize, u16),
    Rank(usize, u16, u8),
    Name(usize, u8, u8),
    Post(usize, bool),
    Unpost(usize, u32),
    Mark(usize, u8),
    Come(usize),
    Go(usize),
    Wait(u64),
    /// The first write under way lands, or fails.
    Land(bool),
    Restart,
}

fn act() -> impl Strategy<Value = Act> {
    let who = 0..NAMES.len();
    let number = || 1..8u16;
    prop_oneof![
        3 => (who.clone(), 0..GUILDS.len()).prop_map(|(a, n)| Act::Found(a, n)),
        6 => (who.clone(), who.clone()).prop_map(|(a, b)| Act::Invite(a, b)),
        8 => (who.clone(), who.clone(), prop::bool::weighted(0.9))
            .prop_map(|(a, b, yes)| Act::Answer(a, b, yes)),
        2 => who.clone().prop_map(Act::Leave),
        1 => who.clone().prop_map(Act::Disband),
        2 => (who.clone(), number()).prop_map(|(a, n)| Act::Remove(a, n)),
        3 => (who.clone(), number(), 1..5u8).prop_map(|(a, n, r)| Act::Rank(a, n, r)),
        2 => (who.clone(), 1..17u8, 0..8u8).prop_map(|(a, r, rights)| Act::Name(a, r, rights)),
        2 => (who.clone(), any::<bool>()).prop_map(|(a, yes)| Act::Post(a, yes)),
        1 => (who.clone(), 1..6u32).prop_map(|(a, n)| Act::Unpost(a, n)),
        1 => (who.clone(), 0..3u8).prop_map(|(a, n)| Act::Mark(a, n)),
        4 => who.clone().prop_map(Act::Come),
        2 => who.prop_map(Act::Go),
        1 => (0..40_000u64).prop_map(Act::Wait),
        4 => prop::bool::weighted(0.8).prop_map(Act::Land),
        1 => Just(Act::Restart),
    ]
}

/// Lets every write land, the ones that wait for another or for time too;
/// those `playing` stay in the game meanwhile.
fn settle(h: &mut Harness, playing: &BTreeMap<usize, ConnId>) {
    for _ in 0..4 {
        for conn in playing.values() {
            h.pong(*conn);
        }
        while !h.held.is_empty() {
            h.land(0, true);
        }
        h.wait(6_000);
        h.tick();
    }
    assert!(h.held.is_empty());
}

/// What `guilds` are, whatever a level is by now.
fn plain(mut guilds: Vec<StoredGuild>) -> Vec<StoredGuild> {
    for guild in &mut guilds {
        guild.members.sort_by_key(|member| member.character);
    }
    guilds
}

/// What storage holds at any time is paid for, and nothing was paid for
/// that it never held, but for guilds that ended before it could:
/// `founded` are all there were, by number and who founded each, and `held`
/// the places there of those storage ever had.
fn check_paid(h: &Harness, founded: &[(u32, String)], held: &mut BTreeSet<usize>) {
    // A number is used again only once a server starts without its guild.
    let places = |guilds: Vec<StoredGuild>| -> BTreeSet<usize> {
        let place = |id| founded.iter().rposition(|(guild, _)| *guild == id);
        guilds.iter().filter_map(|guild| place(guild.id)).collect()
    };
    held.extend(places(h.store.guilds()));
    let there = places(h.server.guilds());
    for name in NAMES {
        let theirs = |place: &usize| founded[*place].1 == name;
        let least = held.iter().filter(|place| theirs(place)).count();
        let ended = (0..founded.len())
            .filter(theirs)
            .filter(|place| !held.contains(place) && !there.contains(place));
        let most = least + ended.count();
        let paid = (1_000 - stored_gold(h, name)) / COST;
        let paid = usize::try_from(paid).unwrap();
        assert!(
            (least..=most).contains(&paid),
            "{name}: {least} {paid} {most}"
        );
    }
}

/// Everyone in the game knows its guild as the server has it, nobody is in
/// two, each has one leader, and each sees the others in theirs.
fn check(h: &Harness, playing: &BTreeMap<usize, ConnId>) {
    let guilds = h.server.guilds();
    let mut of: BTreeMap<String, &StoredGuild> = BTreeMap::new();
    for guild in &guilds {
        assert!((1..=MOST).contains(&guild.members.len()));
        let leaders = guild.members.iter().filter(|m| m.rank == 1);
        assert_eq!(leaders.count(), 1, "{guild:?}");
        for member in &guild.members {
            assert!(of.insert(member.name.clone(), guild).is_none(), "in two");
        }
    }
    let names: BTreeSet<String> = guilds.iter().map(|g| g.name.to_lowercase()).collect();
    assert_eq!(names.len(), guilds.len());
    for (who, conn) in playing {
        let known = view(h, *conn);
        let guild = of.get(NAMES[*who]);
        assert_eq!(known.is_some(), guild.is_some(), "{}", NAMES[*who]);
        if let (Some(known), Some(guild)) = (known, guild) {
            assert_eq!(known.guild, guild.id);
            assert_eq!(known.members[&known.you].name, NAMES[*who]);
            let theirs: BTreeMap<String, (u8, u8, bool)> = known
                .members
                .values()
                .map(|m| (m.name.clone(), (m.rank, m.level, m.online)))
                .collect();
            let real: BTreeMap<String, (u8, u8, bool)> = guild
                .members
                .iter()
                .map(|m| {
                    let online = playing.keys().any(|who| NAMES[*who] == m.name);
                    (m.name.clone(), (m.rank, m.level, online))
                })
                .collect();
            assert_eq!(theirs, real);
            let ranks: Vec<(String, u8)> = known
                .ranks
                .into_iter()
                .map(|r| (r.name, r.rights))
                .collect();
            let real: Vec<(String, u8)> = guild
                .ranks
                .iter()
                .map(|r| (r.name.clone(), r.rights))
                .collect();
            assert_eq!(ranks, real);
            let posts: Vec<u32> = known.board.iter().rev().map(|p| p.post).collect();
            let real: Vec<u32> = guild.posts.iter().map(|p| p.id).collect();
            assert_eq!(posts, real);
            assert_eq!(mark(h, *conn, guild.id).as_ref(), Some(&guild.mark));
        }
        for (other, theirs) in playing {
            let guild = of.get(NAMES[*other]).map_or(0, |guild| guild.id);
            assert_eq!(guild_seen(h, *conn, vid(h, *theirs)), guild);
        }
    }
}

fn run(acts: &[Act]) {
    let mut h = harness();
    let mut playing = BTreeMap::new();
    for (who, name) in NAMES.iter().enumerate() {
        playing.insert(who, player(&mut h, name));
    }
    h.hold_saves = true;
    let mut founded = Vec::new();
    let mut held = BTreeSet::new();
    for act in acts {
        let on = |who: &usize| playing.get(who).copied();
        match act {
            Act::Found(who, name) => {
                if let Some(conn) = on(who) {
                    let before = h.events.len();
                    found(&mut h, conn, GUILDS[*name]);
                    for event in &h.events[before..] {
                        if let Event::GuildJoined {
                            guild,
                            founded: true,
                            ..
                        } = event
                        {
                            founded.push((*guild, NAMES[*who].to_owned()));
                        }
                    }
                }
            }
            Act::Invite(who, other) => {
                if let (Some(conn), Some(other)) = (on(who), on(other)) {
                    invite(&mut h, conn, other);
                }
            }
            Act::Answer(who, other, yes) => {
                if let Some(conn) = on(who) {
                    answer(&mut h, conn, NAMES[*other], *yes);
                }
            }
            Act::Come(who) => {
                if !playing.contains_key(who) {
                    // Its last save must land before it may come.
                    settle(&mut h, &playing);
                    let conn = enters(&mut h, NAMES[*who]);
                    playing.insert(*who, conn);
                }
            }
            Act::Go(who) => {
                if let Some(conn) = playing.remove(who) {
                    h.close(conn);
                }
            }
            Act::Wait(ms) => {
                for conn in playing.values() {
                    h.pong(*conn);
                }
                h.wait(*ms);
                h.tick();
            }
            Act::Land(well) => {
                if !h.held.is_empty() {
                    h.land(0, *well);
                }
            }
            Act::Restart => {
                h.step(Input::Shutdown);
                playing.clear();
                settle(&mut h, &playing);
                let guilds = plain(h.server.guilds());
                h.restart_server(content(), EPOCH + 60);
                h.now = m2_server_core::Millis(1_000);
                assert_eq!(plain(h.server.guilds()), guilds);
            }
            Act::Leave(who)
            | Act::Disband(who)
            | Act::Remove(who, _)
            | Act::Rank(who, ..)
            | Act::Name(who, ..)
            | Act::Post(who, _)
            | Act::Unpost(who, _)
            | Act::Mark(who, _) => {
                let Some(conn) = on(who) else {
                    continue;
                };
                let message = match act {
                    Act::Leave(_) => ClientMessage::LeaveGuild(LeaveGuild),
                    Act::Disband(_) => ClientMessage::DisbandGuild(DisbandGuild),
                    Act::Remove(_, member) => {
                        ClientMessage::RemoveFromGuild(RemoveFromGuild { member: *member })
                    }
                    Act::Rank(_, member, rank) => ClientMessage::SetMemberRank(SetMemberRank {
                        member: *member,
                        rank: *rank,
                    }),
                    Act::Name(_, rank, rights) => ClientMessage::SetGuildRank(SetGuildRank {
                        rank: *rank,
                        name: format!("Rank {rights}"),
                        rights: *rights,
                    }),
                    Act::Post(_, yes) => post("Hello", *yes),
                    Act::Unpost(_, post) => {
                        ClientMessage::RemoveGuildPost(RemoveGuildPost { post: *post })
                    }
                    Act::Mark(_, colour) => ClientMessage::SetGuildMark(SetGuildMark {
                        mark: if *colour == 0 {
                            Vec::new()
                        } else {
                            vec![*colour; 768]
                        },
                    }),
                    _ => continue,
                };
                h.send(conn, message);
            }
        }
        check(&h, &playing);
        check_paid(&h, &founded, &mut held);
    }
    // In the end storage has what the server has, and every guild was paid
    // for once.
    for conn in playing.values() {
        h.close(*conn);
    }
    settle(&mut h, &BTreeMap::new());
    assert_eq!(plain(h.store.guilds()), plain(h.server.guilds()));
    let gold: u32 = NAMES.iter().map(|name| stored_gold(&h, name)).sum();
    assert_eq!(gold, 6_000 - COST * u32::try_from(founded.len()).unwrap());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(150))]

    #[test]
    fn random_guilds_are_the_same_to_everyone(acts in prop::collection::vec(act(), 1..90)) {
        run(&acts);
    }
}
