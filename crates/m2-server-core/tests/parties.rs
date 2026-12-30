//! Parties (`docs/specs/server/parties.md`): inviting and asking to join,
//! why not, leaving and being sent away, members coming and going, a kill's
//! experience, gold and loot shared, the leader's roles, the party's chat,
//! and the books that teach Leadership. The content is made up: monsters
//! that never move by Shinsoo's start.

mod support;

use m2_content::{Content, Sources, parse};
use m2_protocol::profile::openm2::{
    AnswerParty, AskToJoinParty, ClientMessage, InviteToParty, LeaveGame, LeaveParty, PartyMember,
    RemoveFromParty, ServerMessage, SetPartyRole, SetPartyShare,
};
use m2_server_core::{Character, Config, ConnId, StoredItem, StoredSkill};
use support::Harness;

/// Shinsoo's start.
const START: (i32, i32) = (475_000, 966_100);
/// The vids: a hopper by the start, and one 45 m south of it.
const HOPPER: u32 = 1;
const FAR_HOPPER: u32 = 2;
/// Points.
const LEVEL: u8 = 1;
const EXP: u8 = 3;
const HP: u8 = 5;
const MAX_HP: u8 = 6;
const MAX_SP: u8 = 8;
const GOLD: u8 = 11;
const DEFENCE: u8 = 16;
const ATTACK_SPEED: u8 = 17;
const ATTACK: u8 = 18;
/// Items: one a hopper leaves, one that may not be given, and the books.
const PELT: u32 = 2002;
const HEIRLOOM: u32 = 2003;
/// A blade that always does the same damage.
const EVEN_BLADE: u32 = 2004;
const FIRST_BOOK: u32 = 2010;
const SECOND_BOOK: u32 = 2011;
/// Roles.
const ATTACKER: u8 = 2;
const TANK: u8 = 3;
const BUFFER: u8 = 4;
const SKILL_MASTER: u8 = 5;
const BERSERKER: u8 = 6;
const DEFENDER: u8 = 7;
const LEADERSHIP: u8 = 121;

const MONSTERS: &str = r#"format = 1

[[monster]]
vnum = 1001
name = "Grey Hopper"
kind = "monster"
level = 20
hp = 900
moves = false
experience = 1000
gold = [100, 100]
"#;

const ITEMS: &str = r#"format = 1

[[item]]
vnum = 2002
name = "Pelt"
kind = 5

[[item]]
vnum = 2003
name = "Heirloom"
kind = 5
anti_flags = 8192

[[item]]
vnum = 2004
name = "Even Blade"
kind = 1
wear_flags = 16
values = [0, 0, 0, 180, 180, 0]

[[item]]
vnum = 2010
name = "First Lessons"
kind = 3
subtype = 10
flags = 4
values = [0, 2, 0, 0, 0, 0]
teaches = 121

[[item]]
vnum = 2011
name = "Second Lessons"
kind = 3
subtype = 10
flags = 4
values = [2, 4, 0, 0, 0, 0]
teaches = 121
"#;

const SKILLS: &str = r#"format = 1

[[skill]]
vnum = 91
name = "Kind Word"
job = "shaman"
kind = "normal"
point = "att_grade"
amount = "5"
duration = "20"

[[skill]]
vnum = 121
name = "Leadership"
job = "passive"
"#;

const SPAWNS: &str = r#"format = 1

[[group]]
map = "test_map"
at = [150, 63]
monster = 1001

[[group]]
map = "test_map"
at = [150, 106]
monster = 1001
"#;

const DROPS: &str = "format = 1\n\n[[drop]]\nmonster = 1001\nitem = 2002\nchance = 100\n\n[[drop]]\nmonster = 1001\nitem = 2003\nchance = 100\n";

fn content() -> Content {
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"parties\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [512, 512]\n",
        ),
        ("monsters.toml", MONSTERS),
        ("items.toml", ITEMS),
        ("skills.toml", SKILLS),
        ("drops.toml", DROPS),
        (
            "training.toml",
            "format = 1\n\n[books]\nchance = 100\nwait = 600\n",
        ),
        ("spawns/field.toml", SPAWNS),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

fn harness(change: impl FnOnce(&mut Config)) -> Harness {
    let mut config = Config::default();
    change(&mut config);
    let mut h = Harness::with_content(config, content());
    h.quiet_ticks = true;
    h
}

/// `name`'s character of Shinsoo at `level`, changed in storage before it
/// enters.
fn player(h: &mut Harness, name: &str, level: u8, change: impl FnOnce(&mut Character)) -> ConnId {
    let game = h.join(name);
    h.empire(game, 1);
    h.create(game, 0, name, 0);
    h.close(game);
    let character = stored(h, name);
    character.level = level;
    change(character);
    enter(h, name)
}

/// `name`'s character with Leadership at `leadership`.
fn leader(h: &mut Harness, name: &str, leadership: u8) -> ConnId {
    player(h, name, 20, |c| {
        c.skills.push(StoredSkill {
            skill: LEADERSHIP,
            level: leadership,
            next_read: 0,
        });
    })
}

fn stored<'a>(h: &'a mut Harness, name: &str) -> &'a mut Character {
    let (_, character) = h
        .store
        .characters
        .values_mut()
        .find(|(_, c)| c.name == name)
        .unwrap();
    character
}

fn enter(h: &mut Harness, name: &str) -> ConnId {
    let game = h.join(name);
    h.select(game, 0);
    h.enter(game);
    game
}

fn vid(h: &Harness, conn: ConnId) -> u32 {
    h.client(conn).vid.unwrap()
}

fn invite(h: &mut Harness, conn: ConnId, other: ConnId) {
    let vid = vid(h, other);
    h.send(conn, ClientMessage::InviteToParty(InviteToParty { vid }));
}

fn ask_to_join(h: &mut Harness, conn: ConnId, other: ConnId) {
    let vid = vid(h, other);
    h.send(conn, ClientMessage::AskToJoinParty(AskToJoinParty { vid }));
}

fn answer(h: &mut Harness, conn: ConnId, name: &str, accept: bool) {
    let name = name.to_owned();
    h.send(
        conn,
        ClientMessage::AnswerParty(AnswerParty { name, accept }),
    );
}

/// `leader` invites `other`, who accepts.
fn take_in(h: &mut Harness, leader: ConnId, name: &str, other: ConnId) {
    invite(h, leader, other);
    answer(h, other, name, true);
}

fn leave(h: &mut Harness, conn: ConnId) {
    h.send(conn, ClientMessage::LeaveParty(LeaveParty));
}

fn send_away(h: &mut Harness, conn: ConnId, member: u16) {
    h.send(
        conn,
        ClientMessage::RemoveFromParty(RemoveFromParty { member }),
    );
}

fn give_role(h: &mut Harness, conn: ConnId, member: u16, role: u8) {
    h.send(
        conn,
        ClientMessage::SetPartyRole(SetPartyRole { member, role }),
    );
}

fn run_for(h: &mut Harness, ms: u64) {
    for _ in 0..ms / 100 {
        h.wait(100);
        h.tick();
    }
}

/// Hits `vid` once with each of `conns` in turn until it dies.
fn kill(h: &mut Harness, conns: &[ConnId], vid: u32) {
    for _ in 0..400 {
        for conn in conns {
            h.attack(*conn, vid);
            if h.server.mob_hp(vid, h.now).is_none() {
                return;
            }
        }
        h.wait(200);
    }
    panic!("{vid} still lives");
}

/// The members of `conn`'s party as it was told of them, by number; none
/// without a party.
fn members(h: &Harness, conn: ConnId) -> Vec<PartyMember> {
    let mut members: Vec<PartyMember> = Vec::new();
    for (_, message) in h.sent.iter().filter(|(to, _)| *to == conn) {
        match message {
            ServerMessage::Party(party) => members.clone_from(&party.members),
            ServerMessage::PartyMemberChanged(changed) => {
                let member = changed.member.clone();
                members.retain(|m| m.member != member.member);
                members.push(member);
            }
            ServerMessage::PartyMemberHealth(told) => {
                for member in members.iter_mut().filter(|m| m.member == told.member) {
                    member.health = told.health;
                }
            }
            ServerMessage::PartyMemberLeft(left) => members.retain(|m| m.member != left.member),
            ServerMessage::PartyEnded(_) => members.clear(),
            _ => {}
        }
    }
    members.sort_by_key(|m| m.member);
    members
}

fn names(h: &Harness, conn: ConnId) -> Vec<String> {
    members(h, conn).into_iter().map(|m| m.name).collect()
}

/// The last PartyNotice `conn` got: who and what.
fn notice(h: &Harness, conn: ConnId) -> Option<(String, u8)> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::PartyNotice(n) if *to == conn => Some((n.name.clone(), n.notice)),
        _ => None,
    })
}

/// The roles `conn` was last told it may give.
fn open_roles(h: &Harness, conn: ConnId) -> Vec<u8> {
    h.sent
        .iter()
        .rev()
        .find_map(|(to, message)| match message {
            ServerMessage::PartyRoles(r) if *to == conn => Some(r.roles.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The last line `conn` got of chat kind `kind`.
fn last_line(h: &Harness, conn: ConnId, kind: u8) -> Option<&str> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Chat(chat) if *to == conn && chat.kind == kind => Some(chat.text.as_str()),
        _ => None,
    })
}

#[test]
fn a_party_from_an_invitation_to_its_end() {
    let mut h = Harness::new();
    let alice = h.play("alice", "Alice", 1);
    let bob = h.play("bob", "Bob", 1);
    let carol = h.play("carol", "Carol", 1);
    h.log.clear();
    h.note("Alice invites Bob twice: he is asked once; he accepts, and they are a party");
    invite(&mut h, alice, bob);
    invite(&mut h, alice, bob);
    answer(&mut h, bob, "alice", true);
    h.note("Carol asks Bob's party to let her in: Alice, its leader, is asked and does");
    ask_to_join(&mut h, carol, bob);
    answer(&mut h, alice, "Carol", true);
    h.note("only Alice may share the experience evenly");
    h.send(
        bob,
        ClientMessage::SetPartyShare(SetPartyShare { share: 1 }),
    );
    h.send(
        alice,
        ClientMessage::SetPartyShare(SetPartyShare { share: 1 }),
    );
    h.note("Bob leaves; Alice sends Carol away, and the party ends: it would be hers alone");
    leave(&mut h, bob);
    send_away(&mut h, alice, 3);
    h.note("nothing of it is left");
    leave(&mut h, alice);
    insta::assert_snapshot!(h.log);
    for conn in [alice, bob, carol] {
        assert_eq!(members(&h, conn), []);
    }
}

#[test]
fn a_leader_ends_the_party_it_leaves() {
    let mut h = harness(|_| {});
    let conns = ["Alice", "Bob", "Carol"].map(|name| player(&mut h, name, 20, |_| {}));
    let [alice, bob, carol] = conns;
    take_in(&mut h, alice, "Alice", bob);
    take_in(&mut h, alice, "Alice", carol);
    assert_eq!(names(&h, carol), ["Alice", "Bob", "Carol"]);
    let ended = |h: &Harness, conn| {
        h.sent.iter().rev().find_map(|(to, message)| match message {
            ServerMessage::PartyEnded(e) if *to == conn => Some(e.reason),
            _ => None,
        })
    };
    // Another member's order does nothing, nor does sending oneself away.
    send_away(&mut h, bob, 3);
    send_away(&mut h, alice, 1);
    send_away(&mut h, alice, 9);
    assert_eq!(names(&h, alice).len(), 3);
    // Someone waiting to join hears that nobody will answer.
    let dave = player(&mut h, "Dave", 20, |_| {});
    ask_to_join(&mut h, dave, bob);
    leave(&mut h, alice);
    assert_eq!(
        conns.map(|conn| ended(&h, conn)),
        [Some(1), Some(0), Some(0)]
    );
    assert_eq!(notice(&h, dave), Some(("Alice".to_owned(), 12)));
    // They may make another at once.
    take_in(&mut h, bob, "Bob", alice);
    assert_eq!(names(&h, alice), ["Bob", "Alice"]);
}

#[test]
fn why_someone_is_not_taken_in() {
    let mut h = harness(|config| {
        config.max_party = 3;
        config.party_ask_burst = 100;
        config.max_party_asks = 1;
    });
    let alice = player(&mut h, "Alice", 50, |_| {});
    let bob = player(&mut h, "Bob", 20, |_| {});
    let carol = player(&mut h, "Carol", 19, |_| {});
    let dave = player(&mut h, "Dave", 80, |_| {});
    let erin = player(&mut h, "Erin", 81, |_| {});
    let zed = h.play("zed", "Zed", 2);
    let told = |h: &Harness, conn, name: &str, what| {
        assert_eq!(notice(h, conn), Some((name.to_owned(), what)), "{name}");
    };
    // Zed starts elsewhere, of another empire: unseen, then met.
    invite(&mut h, alice, zed);
    told(&h, alice, "", 3);
    invite(&mut h, alice, carol);
    told(&h, alice, "Carol", 8);
    invite(&mut h, alice, erin);
    told(&h, alice, "Erin", 8);
    // Nobody to join yet.
    ask_to_join(&mut h, bob, alice);
    told(&h, bob, "Alice", 5);
    // Bob declines, then lets it wait too long.
    invite(&mut h, alice, bob);
    told(&h, alice, "Bob", 1);
    answer(&mut h, bob, "Alice", false);
    told(&h, alice, "Bob", 11);
    invite(&mut h, alice, bob);
    run_for(&mut h, 30_100);
    told(&h, alice, "Bob", 12);
    told(&h, bob, "Alice", 13);
    answer(&mut h, bob, "Alice", true);
    told(&h, bob, "Alice", 13);
    assert_eq!(members(&h, bob), []);
    // One waits for Bob already: the next is too many.
    invite(&mut h, alice, bob);
    invite(&mut h, carol, bob);
    told(&h, carol, "Bob", 10);
    // Asking back accepts: Bob joins Alice's.
    invite(&mut h, bob, alice);
    assert_eq!(names(&h, bob), ["Alice", "Bob"]);
    // Bob only follows; he and Alice are in one.
    invite(&mut h, bob, carol);
    told(&h, bob, "Carol", 6);
    invite(&mut h, dave, bob);
    told(&h, dave, "Bob", 4);
    // The party of three is full, whoever asks.
    take_in(&mut h, alice, "Alice", dave);
    assert_eq!(names(&h, dave).len(), 3);
    let fay = player(&mut h, "Fay", 50, |_| {});
    invite(&mut h, alice, fay);
    told(&h, alice, "Fay", 7);
    ask_to_join(&mut h, fay, bob);
    told(&h, fay, "Alice", 7);
    // With its leader out of the game, there is nobody to ask.
    h.close(alice);
    ask_to_join(&mut h, fay, bob);
    told(&h, fay, "Alice", 14);
}

#[test]
fn another_empire_and_too_many_requests() {
    let mut h = harness(|config| {
        config.starts = [config.starts[0]; 3];
    });
    let alice = player(&mut h, "Alice", 1, |_| {});
    let zed = h.play("zed", "Zed", 2);
    invite(&mut h, alice, zed);
    assert_eq!(notice(&h, alice), Some(("Zed".to_owned(), 9)));
    for _ in 0..5 {
        invite(&mut h, alice, zed);
    }
    assert_eq!(notice(&h, alice), Some((String::new(), 10)));
    h.wait(10_000);
    invite(&mut h, alice, zed);
    assert_eq!(notice(&h, alice), Some(("Zed".to_owned(), 9)));
}

#[test]
fn asking_again_while_it_waits_is_no_other_request() {
    let mut h = harness(|_| {});
    let conns = ["Alice", "Bob", "Carol"].map(|name| player(&mut h, name, 20, |_| {}));
    let [alice, bob, carol] = conns;
    let asked = |h: &Harness, conn| {
        let asks = h
            .sent
            .iter()
            .filter(|(to, message)| *to == conn && matches!(message, ServerMessage::PartyAsked(_)));
        asks.count()
    };
    for _ in 0..20 {
        invite(&mut h, alice, bob);
        assert_eq!(notice(&h, alice), Some(("Bob".to_owned(), 1)));
    }
    assert_eq!(asked(&h, bob), 1);
    // Four more are left of the five in ten seconds.
    invite(&mut h, alice, carol);
    assert_eq!(notice(&h, alice), Some(("Carol".to_owned(), 1)));
    answer(&mut h, bob, "Alice", true);
    // To join, by whichever member; the leader is asked once.
    answer(&mut h, carol, "Alice", false);
    for other in [bob, alice].into_iter().cycle().take(20) {
        ask_to_join(&mut h, carol, other);
        assert_eq!(notice(&h, carol), Some(("Alice".to_owned(), 2)));
    }
    assert_eq!(asked(&h, alice), 1);
    // Once it is answered, asking is a request again.
    answer(&mut h, alice, "Carol", false);
    ask_to_join(&mut h, carol, bob);
    assert_eq!(asked(&h, alice), 2);
}

#[test]
fn members_come_and_go_and_the_last_takes_the_party_along() {
    let mut h = harness(|_| {});
    let alice = leader(&mut h, "Alice", 10);
    let bob = player(&mut h, "Bob", 20, |_| {});
    let carol = player(&mut h, "Carol", 20, |_| {});
    take_in(&mut h, alice, "Alice", bob);
    take_in(&mut h, alice, "Alice", carol);
    give_role(&mut h, alice, 2, ATTACKER);
    let near = members(&h, carol);
    assert_eq!(
        near.iter().map(|m| m.experience).collect::<Vec<_>>(),
        [24; 3]
    );
    // Bob goes to his characters and comes back with his role.
    h.send(bob, ClientMessage::LeaveGame(LeaveGame));
    let gone = &members(&h, carol)[1];
    assert_eq!((gone.vid, gone.role, gone.bonus), (0, ATTACKER, 0));
    assert_eq!(members(&h, carol)[0].experience, 12, "two are near now");
    h.select(bob, 0);
    h.enter(bob);
    let back = &members(&h, carol)[1];
    assert_eq!((back.vid, back.role), (vid(&h, bob), ATTACKER));
    assert!(back.bonus > 0);
    assert_eq!(members(&h, bob), members(&h, carol));
    // Without its leader in the game it gives nothing, and goes on.
    h.close(alice);
    assert!(
        members(&h, carol)
            .iter()
            .all(|m| m.experience == 0 && m.bonus == 0)
    );
    let alice = enter(&mut h, "Alice");
    assert_eq!(members(&h, alice), members(&h, bob));
    assert_eq!(members(&h, bob)[1].bonus, back.bonus);
    // All gone: nobody comes back to it.
    for conn in [alice, bob, carol] {
        h.close(conn);
    }
    let bob = enter(&mut h, "Bob");
    assert_eq!(members(&h, bob), []);
}

#[test]
fn a_kill_is_shared_by_level_or_evenly_and_more_together() {
    for (share, parts) in [(0, [560, 672]), (1, [560, 560])] {
        let mut h = harness(|_| {});
        let alice = player(&mut h, "Alice", 20, |_| {});
        let bob = player(&mut h, "Bob", 24, |_| {});
        take_in(&mut h, alice, "Alice", bob);
        h.send(alice, ClientMessage::SetPartyShare(SetPartyShare { share }));
        // Alice alone hits it: 1000 and 12 % more for the two of them. By
        // level 20 and 24 parts of 44; the hopper's level is Alice's, and
        // four below Bob's: 94 % for him.
        kill(&mut h, &[alice], HOPPER);
        let whole = 1_120u32;
        let parts = if share == 0 {
            [whole * 20 / 44, whole * 24 / 44]
        } else {
            parts
        };
        assert_eq!(h.point(alice, EXP), parts[0]);
        assert_eq!(h.point(bob, EXP), parts[1] * 94 / 100);
    }
}

#[test]
fn a_party_hurts_as_one_and_those_far_away_get_nothing() {
    let mut h = harness(|_| {});
    // The same weapons: everyone hits alike, so three to one is a party's
    // three parts of four.
    let conns = ["Alice", "Bob", "Carol", "Dave"].map(|name| player(&mut h, name, 20, |_| {}));
    let [alice, bob, carol, dave] = conns;
    take_in(&mut h, alice, "Alice", bob);
    take_in(&mut h, alice, "Alice", carol);
    h.send(
        alice,
        ClientMessage::SetPartyShare(SetPartyShare { share: 1 }),
    );
    // Carol walks 60 m off: out of the kill's reach and the leader's.
    h.walk(carol, 1, START.0 - 6_000, START.1);
    run_for(&mut h, 12_000);
    let mut damage = std::collections::BTreeMap::new();
    let before = h.sent.len();
    kill(&mut h, &[alice, bob, dave], HOPPER);
    for (to, message) in &h.sent[before..] {
        if let ServerMessage::Damage(d) = message
            && d.vid == HOPPER
        {
            *damage.entry(*to).or_insert(0u64) += u64::try_from(d.amount).unwrap();
        }
    }
    let whole: u64 = damage.values().sum();
    let party = damage[&alice] + damage[&bob];
    assert!(party > damage[&dave]);
    // A fifth to the party, which did the most, and its part of the rest.
    let shared = (200 + 800 * party / whole) * 112 / 100;
    assert_eq!(u64::from(h.point(alice, EXP)), shared / 2);
    assert_eq!(u64::from(h.point(bob, EXP)), shared / 2);
    assert_eq!(u64::from(h.point(dave, EXP)), 800 * damage[&dave] / whole);
    assert_eq!(h.point(carol, EXP), 0);
    // The far hopper, 43 m south of the leader, is in reach of both still.
    assert!(h.server.mob_hp(FAR_HOPPER, h.now).is_some());
}

#[test]
fn of_equal_claims_the_one_of_who_killed_it_comes_first() {
    // Carol hits twice, Alice and Bob of one party once each: as much
    // together. Who lands the last blow has the first fifth.
    for (last, party_first) in [("Bob", true), ("Carol", false)] {
        let mut h = harness(|_| {});
        let conns = ["Alice", "Bob", "Carol"].map(|name| {
            player(&mut h, name, 20, |c| {
                c.items.push(StoredItem {
                    slot: 94,
                    vnum: EVEN_BLADE,
                    count: 1,
                    ..StoredItem::default()
                });
            })
        });
        let [alice, bob, carol] = conns;
        take_in(&mut h, alice, "Alice", bob);
        h.send(
            alice,
            ClientMessage::SetPartyShare(SetPartyShare { share: 1 }),
        );
        let blows = if last == "Bob" {
            [carol, carol, alice, bob]
        } else {
            [alice, bob, carol, carol]
        };
        for conn in blows {
            assert!(h.server.mob_hp(HOPPER, h.now).is_some(), "it still lives");
            h.attack(conn, HOPPER);
            h.wait(1_000);
        }
        assert!(
            h.server.mob_hp(HOPPER, h.now).is_none(),
            "four blows kill it"
        );
        // 400 for each claim, and the fifth, 200; 12 % more for the party.
        let (party, alone) = if party_first { (600, 400) } else { (400, 600) };
        assert_eq!(h.point(carol, EXP), alone, "{last} last");
        for conn in [alice, bob] {
            assert_eq!(h.point(conn, EXP), party * 112 / 100 / 2, "{last} last");
        }
    }
}

#[test]
fn gold_is_shared_and_drops_take_turns() {
    let mut h = harness(|_| {});
    let alice = player(&mut h, "Alice", 20, |_| {});
    let bob = player(&mut h, "Bob", 20, |_| {});
    let carol = player(&mut h, "Carol", 20, |_| {});
    let dave = player(&mut h, "Dave", 20, |_| {});
    take_in(&mut h, alice, "Alice", bob);
    take_in(&mut h, alice, "Alice", carol);
    kill(&mut h, &[alice], HOPPER);
    let owners: Vec<(u32, String)> = h
        .sent
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::ItemOwnership(o) if *to == dave => Some((o.vid, o.owner.clone())),
            _ => None,
        })
        .collect();
    let ground = h.ground_seen(dave);
    let whose = |vnum| {
        let vid = ground.iter().find(|(_, v)| *v == vnum).unwrap().0;
        let owner = &owners.iter().find(|(v, _)| *v == vid).unwrap().1;
        (vid, owner.clone())
    };
    // The gold is hers who killed; the drops the members' in turn.
    let (gold, of) = whose(1);
    assert_eq!(of, "Alice");
    let (pelt, of) = whose(PELT);
    assert_eq!(of, "Alice");
    let (heirloom, of) = whose(HEIRLOOM);
    assert_eq!(of, "Bob");
    // Nobody else's yet; a fellow may take the gold, and all three share it,
    // what is left over the taker's.
    h.pick_up(dave, gold);
    assert_eq!(last_line(&h, dave, 1), Some("That is not yours yet."));
    h.pick_up(carol, gold);
    assert_eq!([alice, bob, carol].map(|c| h.point(c, GOLD)), [33, 33, 34]);
    // The pelt goes into Alice's bag, whoever bends for it.
    h.pick_up(bob, pelt);
    assert_eq!(last_line(&h, bob, 1), Some("You picked up Pelt for Alice."));
    assert_eq!(last_line(&h, alice, 1), Some("Bob picked up Pelt for you."));
    // What may not be given stays its owner's to take.
    h.pick_up(carol, heirloom);
    assert_eq!(last_line(&h, carol, 1), Some("That is not yours yet."));
    h.pick_up(bob, heirloom);
    assert_eq!(last_line(&h, bob, 1), Some("You picked up Heirloom."));
    for conn in [alice, bob, carol] {
        h.close(conn);
    }
    let bag = |h: &mut Harness, name: &str| -> Vec<u32> {
        stored(h, name).items.iter().map(|i| i.vnum).collect()
    };
    assert_eq!(bag(&mut h, "Alice"), [PELT]);
    assert_eq!(bag(&mut h, "Bob"), [HEIRLOOM]);
}

#[test]
fn a_full_bag_or_purse_leaves_it_to_who_picks_up() {
    let mut h = harness(|_| {});
    let full: Vec<StoredItem> = (0..90)
        .map(|slot| StoredItem {
            slot,
            vnum: HEIRLOOM,
            count: 1,
            ..StoredItem::default()
        })
        .collect();
    let alice = player(&mut h, "Alice", 20, |c| {
        c.items = full;
        c.gold = 2_000_000_000;
    });
    let bob = player(&mut h, "Bob", 20, |_| {});
    take_in(&mut h, alice, "Alice", bob);
    kill(&mut h, &[alice], HOPPER);
    let ground = h.ground_seen(bob);
    let vid = |vnum| ground.iter().find(|(_, v)| *v == vnum).unwrap().0;
    // Alice's half finds no room: Bob keeps it all. She can't take any.
    h.pick_up(alice, vid(1));
    assert_eq!(last_line(&h, alice, 1), Some("You cannot carry more gold."));
    h.pick_up(bob, vid(1));
    assert_eq!(
        (h.point(alice, GOLD), h.point(bob, GOLD)),
        (2_000_000_000, 100)
    );
    h.pick_up(bob, vid(PELT));
    assert_eq!(last_line(&h, bob, 1), Some("You picked up Pelt."));
    assert_eq!(
        last_line(&h, alice, 1),
        Some("Your bag is full: Bob picked up your Pelt.")
    );
}

#[test]
fn a_request_that_cannot_be_any_more_is_over_for_both() {
    let mut h = harness(|_| {});
    // Alice, 30 levels above Bob, goes up one before he accepts.
    let alice = player(&mut h, "Alice", 50, |c| c.exp = 1);
    let bob = player(&mut h, "Bob", 20, |_| {});
    invite(&mut h, alice, bob);
    let needs = h.point(alice, 4);
    h.close(alice);
    // She leaves instead: his question ends, and accepting tells him so.
    assert_eq!(notice(&h, bob), Some(("Alice".to_owned(), 13)));
    stored(&mut h, "Alice").exp = needs - 1;
    let alice = enter(&mut h, "Alice");
    invite(&mut h, alice, bob);
    kill(&mut h, &[alice], HOPPER);
    assert_eq!(h.point(alice, LEVEL), 51);
    answer(&mut h, bob, "Alice", true);
    assert_eq!(notice(&h, bob), Some(("Alice".to_owned(), 8)));
    assert_eq!(
        notice(&h, alice),
        Some(("Bob".to_owned(), 8)),
        "she waits no more"
    );
    assert_eq!(members(&h, bob), []);
    answer(&mut h, bob, "Alice", true);
    assert_eq!(notice(&h, bob), Some(("Alice".to_owned(), 13)));
}

#[test]
fn a_role_taken_from_who_just_walked_away_takes_its_bonus() {
    let mut h = harness(|_| {});
    let alice = leader(&mut h, "Alice", 40);
    let bob = player(&mut h, "Bob", 20, |_| {});
    let carol = player(&mut h, "Carol", 20, |_| {});
    take_in(&mut h, alice, "Alice", bob);
    take_in(&mut h, alice, "Alice", carol);
    let own = h.point(bob, MAX_HP);
    give_role(&mut h, alice, 2, TANK);
    assert_eq!(h.point(bob, MAX_HP), own + 1_500);
    // Out of the leader's reach, which no tick has looked at yet.
    h.walk(bob, 1, START.0 - 6_000, START.1);
    h.wait(20_000);
    give_role(&mut h, alice, 2, 0);
    assert_eq!(h.point(bob, MAX_HP), own);
    let told = &members(&h, carol)[1];
    assert_eq!((told.role, told.bonus, told.experience), (0, 0, 0));
}

#[test]
fn roles_open_with_leadership_and_give_near_the_leader() {
    let mut h = harness(|_| {});
    // No role below 10.
    let nine = leader(&mut h, "Nine", 9);
    let follower = player(&mut h, "Follower", 20, |_| {});
    take_in(&mut h, nine, "Nine", follower);
    assert_eq!(open_roles(&h, nine), Vec::<u8>::new());
    give_role(&mut h, nine, 2, ATTACKER);
    assert_eq!(notice(&h, nine), Some(("Follower".to_owned(), 15)));
    leave(&mut h, nine);

    let alice = leader(&mut h, "Alice", 40);
    let bob = player(&mut h, "Bob", 20, |_| {});
    let carol = player(&mut h, "Carol", 20, |_| {});
    let dave = player(&mut h, "Dave", 20, |_| {});
    for conn in [bob, carol, dave] {
        take_in(&mut h, alice, "Alice", conn);
    }
    let all = [
        ATTACKER,
        BERSERKER,
        TANK,
        BUFFER,
        SKILL_MASTER,
        DEFENDER,
        ATTACKER,
    ];
    assert_eq!(open_roles(&h, alice), all);
    // What each gives under a perfect master's leadership.
    let points = [HP, MAX_HP, MAX_SP, DEFENCE, ATTACK_SPEED, ATTACK];
    let own = points.map(|p| h.point(bob, p));
    for (role, point, by) in [
        (ATTACKER, ATTACK, 70),
        (BERSERKER, ATTACK_SPEED, 6),
        (TANK, MAX_HP, 1_500),
        (SKILL_MASTER, MAX_SP, 625),
        (DEFENDER, DEFENCE, 35),
    ] {
        give_role(&mut h, alice, 2, role);
        let mut expected = own;
        expected[points.iter().position(|p| *p == point).unwrap()] += by;
        assert_eq!(points.map(|p| h.point(bob, p)), expected, "role {role}");
        let told = &members(&h, carol)[1];
        assert_eq!((told.role, u32::from(told.bonus)), (role, by));
    }
    // A role is one member's, but the attacker's, which two may have.
    give_role(&mut h, alice, 3, DEFENDER);
    assert_eq!(notice(&h, alice), Some(("Carol".to_owned(), 15)));
    give_role(&mut h, alice, 2, ATTACKER);
    give_role(&mut h, alice, 3, ATTACKER);
    assert_eq!(open_roles(&h, alice), [6, 3, 4, 5, 7]);
    give_role(&mut h, alice, 4, ATTACKER);
    assert_eq!(notice(&h, alice), Some(("Dave".to_owned(), 15)));
    // Nobody gives the leader one, a follower gives none, and there is no
    // role 8.
    give_role(&mut h, alice, 1, TANK);
    give_role(&mut h, bob, 4, TANK);
    give_role(&mut h, alice, 4, 8);
    assert!(members(&h, dave)[3].role == 0 && members(&h, dave)[0].role == 1);
    // Away from the leader it gives nothing, and comes back with him.
    h.walk(bob, 1, START.0 - 5_500, START.1);
    run_for(&mut h, 16_000);
    assert_eq!(h.point(bob, ATTACK), own[5]);
    let told = members(&h, alice)[1].clone();
    assert_eq!((told.role, told.bonus, told.experience), (ATTACKER, 0, 0));
    assert_eq!(members(&h, alice)[0].experience, 24);
    // Another role given to him there gives nothing yet, but all hear of it.
    for role in [TANK, ATTACKER] {
        give_role(&mut h, alice, 2, role);
        let told = &members(&h, carol)[1];
        assert_eq!((told.role, told.bonus), (role, 0));
        assert_eq!(h.point(bob, MAX_HP), own[1]);
    }
    h.walk(bob, 1, START.0, START.1);
    run_for(&mut h, 16_000);
    assert_eq!(h.point(bob, ATTACK), own[5] + 70);
    // Taken back, and gone with the party.
    give_role(&mut h, alice, 2, 0);
    assert_eq!(h.point(bob, ATTACK), own[5]);
    let carols = h.point(carol, ATTACK);
    leave(&mut h, alice);
    assert_eq!(h.point(carol, ATTACK), carols - 70);
}

#[test]
fn a_buffers_skills_last_longer() {
    let mut h = harness(|_| {});
    let alice = leader(&mut h, "Alice", 40);
    // A shaman of the skill's group.
    let game = h.join("Mira");
    h.empire(game, 1);
    h.create(game, 0, "Mira", 3);
    h.close(game);
    let mira = stored(&mut h, "Mira");
    (mira.level, mira.skill_group) = (20, 1);
    mira.skills.push(StoredSkill {
        skill: 91,
        level: 1,
        next_read: 0,
    });
    let mira = enter(&mut h, "Mira");
    take_in(&mut h, alice, "Alice", mira);
    let seconds = |h: &Harness| {
        h.sent.iter().rev().find_map(|(to, message)| match message {
            ServerMessage::Affects(a) if *to == mira => a.affects.first().map(|a| a.seconds),
            _ => None,
        })
    };
    h.use_skill(mira, 91, None);
    assert_eq!(seconds(&h), Some(20));
    give_role(&mut h, alice, 2, BUFFER);
    h.use_skill(mira, 91, None);
    assert_eq!(seconds(&h), Some(70));
}

#[test]
fn a_party_together_an_hour_gets_more_still() {
    let mut h = harness(|config| config.party_long_time = 20_000);
    let alice = player(&mut h, "Alice", 20, |_| {});
    let bob = player(&mut h, "Bob", 20, |_| {});
    take_in(&mut h, alice, "Alice", bob);
    run_for(&mut h, 19_000);
    assert_eq!(members(&h, bob)[0].experience, 12);
    run_for(&mut h, 5_000);
    assert_eq!(members(&h, bob)[0].experience, 17);
    let line = "Your party has stayed together: 5% more experience.";
    assert_eq!(last_line(&h, bob, 1), Some(line));
}

#[test]
fn members_hear_of_health_and_levels_and_of_their_chat() {
    let mut h = harness(|_| {});
    let alice = player(&mut h, "Alice", 20, |c| c.exp = 405_990);
    let bob = player(&mut h, "Bob", 20, |c| c.hp = 1);
    let carol = player(&mut h, "Carol", 20, |_| {});
    take_in(&mut h, alice, "Alice", bob);
    // Bob's wounds close: his health is told, and only when it changed.
    assert_eq!(members(&h, alice)[1].health, 0);
    run_for(&mut h, 10_000);
    let health = members(&h, alice)[1].health;
    assert_eq!(
        u32::from(health),
        100 * h.point(bob, HP) / h.point(bob, MAX_HP)
    );
    assert!(health > 0);
    let mut told: Vec<u8> = Vec::new();
    for (to, message) in &h.sent {
        if let ServerMessage::PartyMemberHealth(t) = message
            && *to == alice
            && t.member == 2
        {
            told.push(t.health);
        }
    }
    let count = told.len();
    told.dedup();
    assert_eq!(told.len(), count);
    // Alice's level.
    kill(&mut h, &[alice], HOPPER);
    assert_eq!(h.point(alice, LEVEL), 21);
    assert_eq!(members(&h, bob)[0].level, 21);
    // The party's chat is its own; who is in none hears that.
    h.say(alice, 3, "over here");
    assert_eq!(last_line(&h, alice, 3), Some("Alice: over here"));
    assert_eq!(last_line(&h, bob, 3), Some("Alice: over here"));
    assert_eq!(last_line(&h, carol, 3), None);
    h.say(carol, 3, "hello");
    assert_eq!(last_line(&h, carol, 1), Some("You are in no party."));
}

#[test]
fn books_teach_leadership_from_the_first() {
    let mut h = harness(|_| {});
    let alice = player(&mut h, "Alice", 20, |c| {
        c.items = [(0, FIRST_BOOK, 5), (1, SECOND_BOOK, 5)]
            .map(|(slot, vnum, count)| StoredItem {
                slot,
                vnum,
                count,
                ..StoredItem::default()
            })
            .into();
    });
    let line = |h: &Harness| last_line(h, alice, 1).unwrap().to_owned();
    // The second book is too hard; the first needs no skill group.
    h.use_item(alice, 1);
    assert_eq!(line(&h), "This book is too hard for you yet.");
    h.use_item(alice, 0);
    assert_eq!(line(&h), "The book taught you: Leadership is 1 now.");
    h.use_item(alice, 0);
    assert_eq!(line(&h), "You can read about this skill again in 10 min.");
    h.wait(600_000);
    h.use_item(alice, 0);
    assert_eq!(line(&h), "The book taught you: Leadership is 2 now.");
    h.wait(600_000);
    h.use_item(alice, 0);
    assert_eq!(line(&h), "This book teaches you nothing new.");
    h.use_item(alice, 1);
    assert_eq!(line(&h), "The book taught you: Leadership is 3 now.");
    h.close(alice);
    let kept = stored(&mut h, "Alice");
    let known: Vec<(u8, u8)> = kept.skills.iter().map(|s| (s.skill, s.level)).collect();
    assert_eq!(known, [(LEADERSHIP, 3)]);
    let left: Vec<(u32, u8)> = kept.items.iter().map(|i| (i.vnum, i.count)).collect();
    assert_eq!(left, [(FIRST_BOOK, 3), (SECOND_BOOK, 4)]);
}

#[test]
fn party_messages_outside_the_game_close_the_connection() {
    let messages = [
        ClientMessage::InviteToParty(InviteToParty { vid: 1 }),
        ClientMessage::AskToJoinParty(AskToJoinParty { vid: 1 }),
        ClientMessage::AnswerParty(AnswerParty {
            name: "Bob".to_owned(),
            accept: true,
        }),
        ClientMessage::LeaveParty(LeaveParty),
        ClientMessage::RemoveFromParty(RemoveFromParty { member: 1 }),
        ClientMessage::SetPartyRole(SetPartyRole { member: 1, role: 2 }),
        ClientMessage::SetPartyShare(SetPartyShare { share: 1 }),
    ];
    for message in messages {
        let mut h = Harness::new();
        let alice = h.join("alice");
        h.send(alice, message.clone());
        assert!(h.client(alice).closed, "{message:?}");
    }
}
