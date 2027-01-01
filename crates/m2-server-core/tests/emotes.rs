//! Emotes (`docs/specs/server/emotes.md`): alone, between two players that
//! both want to, why not, and the requests a player refuses.

mod support;

use m2_content::{Content, Sources, WalkMap, parse};
use m2_protocol::profile::openm2::{
    AnswerEmote, AskFriend, AskToJoinParty, AskToTrade, ClientMessage, Emote, EntityEmote,
    InviteToParty, LeaveGame, SendWhisper, ServerMessage, SetRefusals,
};
use m2_server_core::{Character, Config, ConnId, StoredItem};
use support::Harness;

/// Shinsoo's start.
const START: (i32, i32) = (475_000, 966_100);
/// Emotes: alone, then two for two.
const CLAP: u8 = 1;
const JOY: u8 = 10;
const KISS: u8 = 51;
const SLAP: u8 = 53;
/// Notices.
const SENT: u8 = 1;
const NOT_FOUND: u8 = 2;
const TOO_FAR: u8 = 3;
const BUSY: u8 = 4;
const TOO_MANY: u8 = 5;
const DECLINED: u8 = 6;
const UNANSWERED: u8 = 7;
const ENDED: u8 = 8;
const REFUSED: u8 = 9;
const RIDING: u8 = 10;
const BLOCKED: u8 = 11;

const MOUNTS: &str = r#"format = 1

[mount]
summon = 2001

[[grade]]
grade = 1
look = 1201

[[level]]
level = 1
grade = 1
move_speed = 180
stamina = 30
"#;

fn content(walls: impl FnOnce(&mut WalkMap)) -> Content {
    let mut mask = WalkMap::open(256, 256).unwrap();
    walls(&mut mask);
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"emotes\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\nwalk = \"walk/test_map.png\"\n",
        ),
        (
            "monsters.toml",
            "format = 1\n\n[[monster]]\nvnum = 1201\nname = \"Pony\"\nkind = \"horse\"\n",
        ),
        (
            "items.toml",
            "format = 1\n\n[[item]]\nvnum = 2001\nname = \"Bell\"\nkind = 18\n",
        ),
        ("mounts.toml", MOUNTS),
    ] {
        sources.insert(path, text).unwrap();
    }
    sources
        .insert_walk("walk/test_map.png", mask.to_png(None).unwrap())
        .unwrap();
    parse(&sources).unwrap()
}

fn harness(change: impl FnOnce(&mut Config)) -> Harness {
    harness_in(content(|_| {}), change)
}

fn harness_in(content: Content, change: impl FnOnce(&mut Config)) -> Harness {
    let mut config = Config::default();
    change(&mut config);
    let mut h = Harness::with_content(config, content);
    h.quiet_ticks = true;
    h
}

/// `name`'s character of Shinsoo at `at`, in the game.
fn player(h: &mut Harness, name: &str, at: (i32, i32)) -> ConnId {
    player_with(h, name, at, |_| {})
}

fn player_with(
    h: &mut Harness,
    name: &str,
    at: (i32, i32),
    change: impl FnOnce(&mut Character),
) -> ConnId {
    let game = h.join(name);
    h.empire(game, 1);
    h.create(game, 0, name, 0);
    h.close(game);
    let mut all = h.store.characters.values_mut();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    (character.x, character.y) = at;
    change(character);
    let game = h.join(name);
    h.select(game, 0);
    h.enter(game);
    game
}

fn vid(h: &Harness, conn: ConnId) -> u32 {
    h.client(conn).vid.unwrap()
}

fn emote(h: &mut Harness, conn: ConnId, emote: u8, with: Option<ConnId>) {
    let vid = with.map_or(0, |other| vid(h, other));
    h.send(conn, ClientMessage::Emote(Emote { emote, vid }));
}

fn answer(h: &mut Harness, conn: ConnId, name: &str, emote: u8, accept: bool) {
    let answer = AnswerEmote {
        name: name.to_owned(),
        emote,
        accept,
    };
    h.send(conn, ClientMessage::AnswerEmote(answer));
}

/// The emotes `conn` was told of since the last look, then forgotten.
fn emotes(h: &mut Harness, conn: ConnId) -> Vec<EntityEmote> {
    let told = h.sent.iter().filter_map(|(to, message)| match message {
        ServerMessage::EntityEmote(emote) if *to == conn => Some(emote.clone()),
        _ => None,
    });
    let told = told.collect();
    h.sent
        .retain(|(to, message)| *to != conn || !matches!(message, ServerMessage::EntityEmote(_)));
    told
}

/// What `conn` last heard of a request: about whom, and what.
fn notice(h: &Harness, conn: ConnId) -> Option<(String, u8)> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::EmoteNotice(n) if *to == conn => Some((n.name.clone(), n.notice)),
        _ => None,
    })
}

/// Who `conn` was last asked by, and for what.
fn asked(h: &Harness, conn: ConnId) -> Option<(String, u8)> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::EmoteAsked(a) if *to == conn => Some((a.name.clone(), a.emote)),
        _ => None,
    })
}

fn of(name: &str, notice: u8) -> Option<(String, u8)> {
    Some((name.to_owned(), notice))
}

#[test]
fn one_alone_is_shown_to_all_who_see_it() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", START);
    let bob = player(&mut h, "Bob", (START.0 + 900, START.1));
    let far = player(&mut h, "Far", (START.0 + 12_000, START.1));
    emote(&mut h, ann, CLAP, None);
    let clap = EntityEmote {
        vid: vid(&h, ann),
        emote: CLAP,
        other: 0,
        x: START.0,
        y: START.1,
        walk: 0,
    };
    assert_eq!(emotes(&mut h, ann), std::slice::from_ref(&clap));
    assert_eq!(emotes(&mut h, bob), [clap]);
    assert_eq!(emotes(&mut h, far), []);
    // The next only after a second, and none there isn't.
    h.wait(900);
    emote(&mut h, ann, JOY, None);
    assert_eq!(emotes(&mut h, bob), []);
    h.wait(100);
    for none in [0, 19, KISS] {
        emote(&mut h, ann, none, None);
    }
    emote(&mut h, ann, JOY, Some(bob));
    assert_eq!(emotes(&mut h, bob), []);
    emote(&mut h, ann, JOY, None);
    assert_eq!(emotes(&mut h, bob).len(), 1);
    // One that walks stands still for it, where it is.
    h.wait(1_000);
    h.walk(ann, 1, START.0, START.1 + 450);
    h.wait(500);
    emote(&mut h, ann, CLAP, None);
    let stood = emotes(&mut h, bob);
    assert_eq!(stood.len(), 1);
    assert!((START.1 + 100..START.1 + 350).contains(&stood[0].y));
    h.wait(2_000);
    h.tick();
    h.walk(ann, 0, stood[0].x, stood[0].y);
    let refused = |h: &Harness| {
        let refused = |(_, m): &&_| matches!(m, ServerMessage::MoveRefused(_));
        h.sent.iter().filter(refused).count()
    };
    assert_eq!(refused(&h), 1, "only the one that stopped it");
}

#[test]
fn two_do_one_together_once_the_other_agrees() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", START);
    let bob = player(&mut h, "Bob", (START.0 + 400, START.1));
    let cid = player(&mut h, "Cid", (START.0, START.1 + 900));
    emote(&mut h, ann, KISS, Some(bob));
    assert_eq!(asked(&h, bob), of("Ann", KISS));
    assert_eq!(notice(&h, ann), of("Bob", SENT));
    assert_eq!(emotes(&mut h, cid), []);
    // Asked again it isn't; for another one it is, in the first's place.
    h.sent.clear();
    emote(&mut h, ann, KISS, Some(bob));
    assert_eq!((asked(&h, bob), notice(&h, ann)), (None, of("Bob", SENT)));
    emote(&mut h, ann, SLAP, Some(bob));
    assert_eq!(asked(&h, bob), of("Ann", SLAP));
    // Yes to the kiss is no yes to the slap, whose question stays.
    answer(&mut h, bob, "Ann", KISS, true);
    assert_eq!(notice(&h, bob), None);
    assert_eq!(emotes(&mut h, cid), []);
    answer(&mut h, bob, "Ann", SLAP, true);
    let slap = emotes(&mut h, cid);
    let expected = EntityEmote {
        vid: vid(&h, ann),
        emote: SLAP,
        other: vid(&h, bob),
        x: START.0 + 300,
        y: START.1,
        walk: slap[0].walk,
    };
    assert_eq!(slap, std::slice::from_ref(&expected));
    // 3 m at the run speed.
    assert!((400..1_000).contains(&slap[0].walk), "{}", slap[0].walk);
    assert_eq!(emotes(&mut h, ann), std::slice::from_ref(&expected));
    assert_eq!(emotes(&mut h, bob), [expected]);
    // Ann is there: her client's stop there changes nothing, and she walks
    // on from there.
    h.sent.clear();
    h.walk(ann, 0, START.0 + 300, START.1);
    h.wait(1_000);
    h.tick();
    h.walk(ann, 0, START.0 + 300, START.1);
    h.walk(ann, 1, START.0 + 300, START.1 + 300);
    let refused = h
        .sent
        .iter()
        .any(|(_, m)| matches!(m, ServerMessage::MoveRefused(_)));
    assert!(!refused);
    // Answered once: again, there is nothing to answer.
    answer(&mut h, bob, "Ann", SLAP, true);
    assert_eq!(notice(&h, bob), of("Ann", ENDED));
}

#[test]
fn asking_back_agrees_only_to_the_same_one() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", START);
    let bob = player(&mut h, "Bob", (START.0 + 100, START.1));
    emote(&mut h, ann, KISS, Some(bob));
    emote(&mut h, bob, SLAP, Some(ann));
    assert_eq!(asked(&h, ann), of("Bob", SLAP));
    assert_eq!(emotes(&mut h, bob), []);
    emote(&mut h, bob, KISS, Some(ann));
    let kiss = emotes(&mut h, bob);
    assert_eq!((kiss[0].vid, kiss[0].emote), (vid(&h, ann), KISS));
    // A metre apart already: nobody walks.
    assert_eq!((kiss[0].x, kiss[0].walk), (START.0, 0));
}

#[test]
fn a_request_ends_declined_unanswered_or_with_who_leaves() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", START);
    let bob = player(&mut h, "Bob", (START.0 + 200, START.1));
    emote(&mut h, ann, KISS, Some(bob));
    answer(&mut h, bob, "ann", KISS, false);
    assert_eq!(notice(&h, ann), of("Bob", DECLINED));
    emote(&mut h, ann, KISS, Some(bob));
    h.wait(29_000);
    h.tick();
    assert_eq!(notice(&h, ann), of("Bob", SENT));
    h.pong(ann);
    h.pong(bob);
    h.wait(1_000);
    h.tick();
    assert_eq!(notice(&h, ann), of("Bob", UNANSWERED));
    assert_eq!(notice(&h, bob), of("Ann", ENDED));
    emote(&mut h, ann, KISS, Some(bob));
    h.sent.clear();
    h.send(bob, ClientMessage::LeaveGame(LeaveGame));
    assert_eq!(notice(&h, ann), of("Bob", UNANSWERED));
    assert_eq!(notice(&h, bob), None);
    // Nobody we see, and too often.
    let nobody = ClientMessage::Emote(Emote {
        emote: KISS,
        vid: 9_999,
    });
    for expected in [NOT_FOUND, NOT_FOUND, NOT_FOUND, NOT_FOUND, TOO_MANY] {
        h.send(ann, nobody.clone());
        assert_eq!(notice(&h, ann), of("", expected));
    }
    h.wait(10_000);
    h.send(ann, nobody);
    assert_eq!(notice(&h, ann), of("", NOT_FOUND));
}

#[test]
fn at_most_five_wait_for_one_player() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", START);
    let names = ["Bob", "Cid", "Dee", "Eve", "Fay", "Gus"];
    let others: Vec<ConnId> = names
        .iter()
        .map(|name| player(&mut h, name, (START.0 + 100, START.1)))
        .collect();
    for other in &others[..5] {
        emote(&mut h, *other, KISS, Some(ann));
        assert_eq!(notice(&h, *other), of("Ann", SENT));
    }
    emote(&mut h, others[5], KISS, Some(ann));
    assert_eq!(notice(&h, others[5]), of("Ann", TOO_MANY));
    // One of the five asks for another in its first's place.
    emote(&mut h, others[4], SLAP, Some(ann));
    assert_eq!(notice(&h, others[4]), of("Ann", SENT));
    assert_eq!(asked(&h, ann), of("Fay", SLAP));
}

#[test]
fn both_must_be_near_on_foot_and_with_nothing_between() {
    // A wall two metres south of the start.
    let walls = |mask: &mut WalkMap| {
        for x in 0..256 {
            mask.set_blocked(x, 63, true);
        }
    };
    let mut h = harness_in(content(walls), |config| config.emote_ask_burst = 100);
    let ann = player(&mut h, "Ann", START);
    let bob = player(&mut h, "Bob", (START.0 + 501, START.1));
    emote(&mut h, ann, KISS, Some(bob));
    assert_eq!(notice(&h, ann), of("Bob", TOO_FAR));
    // Near enough as it asks, too far as it is answered: neither walks.
    h.go(bob, (START.0 + 501, START.1), (START.0 + 400, START.1));
    emote(&mut h, ann, KISS, Some(bob));
    assert_eq!(notice(&h, ann), of("Bob", SENT));
    h.go(bob, (START.0 + 400, START.1), (START.0 + 900, START.1));
    answer(&mut h, bob, "Ann", KISS, true);
    assert_eq!(notice(&h, ann), of("Bob", TOO_FAR));
    assert_eq!(notice(&h, bob), of("Ann", TOO_FAR));
    assert_eq!(emotes(&mut h, ann), []);
    // A wall between them.
    let cid = player(&mut h, "Cid", (START.0, START.1 + 400));
    emote(&mut h, ann, KISS, Some(cid));
    answer(&mut h, cid, "Ann", KISS, true);
    assert_eq!(notice(&h, ann), of("Cid", BLOCKED));
    assert_eq!(notice(&h, cid), of("Ann", BLOCKED));
    assert_eq!(emotes(&mut h, ann), []);
}

#[test]
fn none_from_a_mount() {
    let mut h = harness(|config| config.emote_ask_burst = 100);
    let rider = |character: &mut Character| {
        character.mount_level = 1;
        character.mount_stamina = 30;
        character.items = vec![StoredItem {
            slot: 0,
            vnum: 2001,
            count: 1,
            sockets: [0; 3],
            bonuses: Default::default(),
        }];
    };
    let ann = player_with(&mut h, "Ann", START, rider);
    let bob = player_with(&mut h, "Bob", (START.0 + 200, START.1), rider);
    emote(&mut h, bob, KISS, Some(ann));
    h.ride(ann, true);
    emote(&mut h, ann, CLAP, None);
    assert_eq!(notice(&h, ann), of("", RIDING));
    emote(&mut h, ann, KISS, Some(bob));
    assert_eq!(notice(&h, ann), of("", RIDING));
    assert_eq!(emotes(&mut h, bob), []);
    // Asked before, and asked now.
    answer(&mut h, ann, "Bob", KISS, true);
    assert_eq!(notice(&h, ann), of("Bob", RIDING));
    assert_eq!(notice(&h, bob), of("Ann", BUSY));
    h.sent.clear();
    emote(&mut h, bob, KISS, Some(ann));
    assert_eq!((asked(&h, ann), notice(&h, bob)), (None, of("Ann", BUSY)));
    // The one that asked got on since.
    h.wait(1_000);
    h.ride(ann, false);
    emote(&mut h, bob, KISS, Some(ann));
    h.ride(bob, true);
    answer(&mut h, ann, "Bob", KISS, true);
    assert_eq!(notice(&h, ann), of("Bob", BUSY));
    assert_eq!(notice(&h, bob), of("Ann", RIDING));
    assert_eq!(emotes(&mut h, ann), []);
}

/// Who sees only one of the two is told only of what it sees.
#[test]
fn at_the_edge_of_view_only_the_walk_shows() {
    let mut h = harness(|_| {});
    let radius = Config::default().view_radius;
    let margin = Config::default().view_margin;
    let ann = player(&mut h, "Ann", START);
    let bob = player(&mut h, "Bob", (START.0 + 400, START.1));
    // Dee is in reach of Ann's sight alone.
    let edge = START.0 - radius + 50;
    let dee = player(&mut h, "Dee", (edge, START.1));
    assert!(START.0 + 400 - edge > radius, "Bob is past it");
    let sees = |h: &Harness, who: ConnId| {
        let who = vid(h, who);
        h.sent.iter().any(|(to, message)| {
            matches!(message, ServerMessage::EntitySpawn(s) if *to == dee && s.vid == who)
        })
    };
    assert!(sees(&h, ann) && !sees(&h, bob), "margin {margin}");
    emote(&mut h, ann, KISS, Some(bob));
    h.sent.clear();
    answer(&mut h, bob, "Ann", KISS, true);
    assert_eq!(emotes(&mut h, dee), []);
    let ann_vid = vid(&h, ann);
    let walked = h.sent.iter().any(|(to, message)| {
        matches!(message, ServerMessage::EntityMove(m)
            if *to == dee && m.vid == ann_vid && m.x == START.0 + 300 && m.duration > 0)
    });
    assert!(walked);
}

#[test]
fn a_player_refuses_what_it_wants_to() {
    const BITS: [u8; 6] = [1, 2, 4, 8, 16, 32];
    // What Bob does to Ann, what it hears when she refuses it, and what
    // reaches her when she doesn't.
    fn heard(message: &ServerMessage) -> Option<(usize, bool)> {
        Some(match message {
            ServerMessage::TradeNotice(n) => (0, n.notice == 16),
            ServerMessage::FriendNotice(n) => (3, n.notice == 10),
            ServerMessage::WhisperRefused(w) => (4, w.reason == 3),
            ServerMessage::EmoteNotice(n) => (5, n.notice == REFUSED),
            _ => return None,
        })
    }
    fn party(message: &ServerMessage) -> Option<bool> {
        match message {
            ServerMessage::PartyNotice(n) => Some(n.notice == 16),
            _ => None,
        }
    }
    for (what, bit) in BITS.into_iter().enumerate() {
        for refused in [true, false] {
            let mut h = harness(|_| {});
            let ann = player(&mut h, "Ann", START);
            let bob = player(&mut h, "Bob", (START.0 + 200, START.1));
            let cid = player(&mut h, "Cid", (START.0 + 100, START.1));
            if what == 2 {
                // Ann leads a party Bob may ask to join.
                let invite = InviteToParty { vid: vid(&h, cid) };
                h.send(ann, ClientMessage::InviteToParty(invite));
                let yes = m2_protocol::profile::openm2::AnswerParty {
                    name: "Ann".to_owned(),
                    accept: true,
                };
                h.send(cid, ClientMessage::AnswerParty(yes));
            }
            let refusals = if refused { bit } else { !bit };
            h.send(ann, ClientMessage::SetRefusals(SetRefusals { refusals }));
            h.sent.clear();
            let ann_vid = vid(&h, ann);
            let name = "Ann".to_owned();
            let ask = match what {
                0 => ClientMessage::AskToTrade(AskToTrade { vid: ann_vid }),
                1 => ClientMessage::InviteToParty(InviteToParty { vid: ann_vid }),
                2 => ClientMessage::AskToJoinParty(AskToJoinParty { vid: ann_vid }),
                3 => ClientMessage::AskFriend(AskFriend { name }),
                4 => ClientMessage::SendWhisper(SendWhisper {
                    name,
                    text: "Hi".to_owned(),
                }),
                _ => ClientMessage::Emote(Emote {
                    emote: KISS,
                    vid: ann_vid,
                }),
            };
            h.send(bob, ask);
            let reached = h.sent.iter().filter(|(to, _)| *to == ann).count();
            assert_eq!(reached == 0, refused, "{what}");
            let mut told = h.sent.iter().filter(|(to, _)| *to == bob);
            let said_so = told.any(|(_, message)| {
                heard(message) == Some((what, true))
                    || ((1..=2).contains(&what) && party(message) == Some(true))
            });
            assert_eq!(said_so, refused, "{what}");
        }
    }
}

#[test]
fn refusing_whispers_we_send_none_and_a_new_game_refuses_nothing() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", START);
    let bob = player(&mut h, "Bob", (START.0 + 200, START.1));
    let whisper = |h: &mut Harness, conn, name: &str| {
        h.sent.clear();
        let whisper = SendWhisper {
            name: name.to_owned(),
            text: "Hi".to_owned(),
        };
        h.send(conn, ClientMessage::SendWhisper(whisper));
        h.sent.iter().find_map(|(to, message)| match message {
            ServerMessage::WhisperRefused(w) if *to == conn => Some(w.reason),
            _ => None,
        })
    };
    h.send(
        ann,
        ClientMessage::SetRefusals(SetRefusals { refusals: 16 }),
    );
    assert_eq!(whisper(&mut h, ann, "Bob"), Some(4));
    // Who asked first is answered: asking it back says yes all the same.
    emote(&mut h, bob, KISS, Some(ann));
    h.send(
        bob,
        ClientMessage::SetRefusals(SetRefusals { refusals: 32 }),
    );
    emote(&mut h, ann, KISS, Some(bob));
    assert_eq!(emotes(&mut h, ann).len(), 1);
    // Left and back.
    h.send(ann, ClientMessage::LeaveGame(LeaveGame));
    h.select(ann, 0);
    h.enter(ann);
    assert_eq!(whisper(&mut h, bob, "Ann"), None);
}

#[test]
fn outside_the_game_they_close_the_connection() {
    let name = "Ann".to_owned();
    let answer = AnswerEmote {
        name,
        emote: KISS,
        accept: true,
    };
    for message in [
        ClientMessage::Emote(Emote {
            emote: CLAP,
            vid: 0,
        }),
        ClientMessage::AnswerEmote(answer),
        ClientMessage::SetRefusals(SetRefusals { refusals: 1 }),
    ] {
        let mut h = harness(|_| {});
        let conn = h.join("ann");
        let out = h.send(conn, message);
        let closes = |effect: &m2_server_core::Effect| {
            matches!(effect, m2_server_core::Effect::Close { .. })
        };
        assert!(out.iter().any(closes));
    }
}
