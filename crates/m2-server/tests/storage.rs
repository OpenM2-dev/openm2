//! Storage's rules (`docs/specs/server/storage.md`), the same for every
//! store: in memory and in a save's folder always, in Postgres when
//! `OPENM2_TEST_DATABASE_URL` is set. And a character found where it was
//! left after a restart, with a real client on a server backed by a save or
//! by Postgres.

mod support;

use std::thread;

use m2_content::{Rolled, RolledBonus, Start, StartItem};
use m2_core::{
    CharacterChoice, CharacterClass, Command, Empire, EntityKind, Event, Millis, NewCharacter,
    Point, Session, Stage, Window,
};
use m2_net::Controller;
use m2_server::store::{FileStore, OpenError, PgStore, SaveError, Store, WORLD_FILE};
use m2_server_core::{
    Account, AccountId, Character, CreateRefusal, Economy, Grown, KeptDrop, KeptGood, Loot,
    PlaceKind, Placement, QuickSlot, Save, StoreAnswer, StoreRequest, StoredFriend, StoredGuild,
    StoredGuildMember, StoredItem, StoredPost, StoredRank, StoredSkill,
};
use sqlx::Row as _;
use support::{As, Harness, Schema};

/// These bonuses, a number and what it adds each, as a copy of an item has
/// them.
fn rolled(bonuses: &[(u8, u16)]) -> Rolled {
    let bonuses = bonuses.iter();
    Rolled::of(bonuses.map(|&(kind, value)| RolledBonus { kind, value }))
}

/// The issuer of the providers' players in [`check_rules`].
const ISSUER: &str = "https://id.example";

fn character(slot: u8, name: &str) -> Character {
    Character {
        id: 0,
        slot,
        name: name.to_owned(),
        class: 7,
        level: 1,
        st: 3,
        ht: 4,
        dx: 3,
        iq: 6,
        x: 963_400,
        y: 278_200,
        empire: 3,
        playtime: 0,
        hp: 1_000,
        sp: 500,
        exp: 0,
        gold: 0,
        stat_points: 0,
        skill_points: 0,
        saves: 0,
        items: vec![
            StoredItem {
                slot: 0,
                vnum: 27_001,
                count: 5,
                sockets: [0; 3],
                bonuses: Default::default(),
            },
            StoredItem {
                slot: 94,
                vnum: 7_000_000,
                count: 1,
                // A fishing pole's points and bait.
                sockets: [12, 0, 27_801],
                bonuses: rolled(&[(15, 8)]),
            },
        ],
        quickslots: Vec::new(),
        skill_group: 0,
        skills: Vec::new(),
        read_bonus: 0,
        friends: Vec::new(),
        mount_level: 0,
        mount_stamina: 0,
        mount_skill_points: 0,
        incognito: false,
        quarters: 0,
        grown: None,
        guard: 0,
    }
}

/// Every rule of storage, on one store.
fn check_rules(harness: &Harness, store: &Store) {
    let run = |request| harness.runtime.block_on(store.handle(request));

    // Accounts: one of their own for each provider's player at the first
    // sign-in, found again by issuer and subject, never by name.
    let identity = |issuer: &str, subject: &str| match run(StoreRequest::IdentityLogin {
        provider: "example".to_owned(),
        issuer: issuer.to_owned(),
        subject: subject.to_owned(),
    }) {
        StoreAnswer::LoginChecked(result) => result.unwrap(),
        other => panic!("{other:?}"),
    };
    let player = identity(ISSUER, "player-1");
    assert_eq!(player.name, "example:nixzoi2rkfeta");
    assert_eq!(player.empire, None);
    assert_eq!(identity(ISSUER, "player-1"), player);
    let other = identity(ISSUER, "player-2");
    assert_ne!(other.id, player.id);
    let elsewhere = identity("https://other.example", "player-1");
    assert_ne!(elsewhere.id, player.id);
    let account = |subject: &str| -> Account { identity(ISSUER, subject) };
    let alice = account("alice").id;
    let bob = account("bob").id;

    // Characters: unique names without case, four at most, slots unique.
    let create =
        |account: AccountId, character: Character| match run(StoreRequest::CreateCharacter {
            account,
            character,
        }) {
            StoreAnswer::CharacterCreated(result) => result,
            other => panic!("{other:?}"),
        };
    let mage = create(alice, character(2, "Mage")).unwrap();
    assert_ne!(mage.id, 0);
    assert_eq!(mage.items, character(2, "Mage").items);
    assert_eq!(
        create(bob, character(0, "MAGE")),
        Err(CreateRefusal::NameTaken)
    );
    assert_eq!(
        create(alice, character(2, "Other")),
        Err(CreateRefusal::NoRoom)
    );
    for (slot, name) in [(0, "First"), (1, "Second"), (3, "Third")] {
        create(alice, character(slot, name)).unwrap();
    }
    assert_eq!(
        create(alice, character(0, "Fifth")),
        Err(CreateRefusal::NoRoom)
    );
    // The account took its first character's empire.
    assert_eq!(account("alice").empire, Some(3));
    assert_eq!(account("bob").empire, None);

    // Loading: an account's own characters, by slot.
    let load_all = |account| match run(StoreRequest::LoadCharacters { account }) {
        StoreAnswer::Characters(result) => result.unwrap(),
        other => panic!("{other:?}"),
    };
    let load = |account| load_all(account).characters;
    let names: Vec<(u8, String)> = load(alice).into_iter().map(|c| (c.slot, c.name)).collect();
    assert_eq!(
        names,
        [
            (0, "First".to_owned()),
            (1, "Second".to_owned()),
            (2, "Mage".to_owned()),
            (3, "Third".to_owned())
        ]
    );
    assert!(load(bob).is_empty());
    // A new character's items are stored with it.
    let loaded = load(alice).into_iter().find(|c| c.id == mage.id).unwrap();
    assert_eq!(loaded, mage);

    // Saving: everything but the name, class, slot and empire, the items,
    // quickslots and skills in place of the stored ones, only for the
    // owner, and only a save counted higher than the one stored.
    let moved = Character {
        x: 964_400,
        y: 278_300,
        playtime: 66,
        level: 12,
        st: 9,
        hp: 0,
        sp: 7,
        exp: 4_000_000_000,
        gold: 123,
        stat_points: 33,
        skill_points: 11,
        saves: 2,
        name: "Renamed".to_owned(),
        class: 1,
        slot: 0,
        empire: 1,
        items: vec![
            StoredItem {
                slot: 3,
                vnum: 27_001,
                count: 200,
                sockets: [0; 3],
                bonuses: Default::default(),
            },
            StoredItem {
                slot: 90,
                vnum: 11_200,
                count: 1,
                sockets: [0; 3],
                bonuses: Default::default(),
            },
            StoredItem {
                slot: 65_535,
                vnum: u32::MAX,
                count: 255,
                sockets: [u32::MAX, 1, u32::MAX],
                bonuses: rolled(&[(u8::MAX, u16::MAX), (1, 1), (2, 500), (3, 4), (4, 5)]),
            },
        ],
        quickslots: vec![
            QuickSlot {
                index: 0,
                kind: 1,
                position: 3,
            },
            QuickSlot {
                index: 31,
                kind: 2,
                position: 255,
            },
        ],
        skill_group: 2,
        skills: vec![
            StoredSkill {
                skill: 1,
                level: 40,
                next_read: 1_800_003_600,
            },
            StoredSkill {
                skill: 16,
                level: 20,
                next_read: 0,
            },
            // A wait past the protocol's 32 bits is kept.
            StoredSkill {
                skill: 254,
                level: 1,
                next_read: 5_000_000_000,
            },
        ],
        read_bonus: 25,
        // The widest a mount's numbers go.
        mount_level: 255,
        mount_stamina: 65_535,
        mount_skill_points: 255,
        incognito: true,
        quarters: 3,
        grown: Some(Grown { hp: 443, sp: 219 }),
        guard: u32::MAX,
        ..mage.clone()
    };
    let save_with = |account, character, storeroom| {
        let save = Save {
            account,
            character,
            storeroom,
        };
        match run(StoreRequest::SaveCharacter { save }) {
            StoreAnswer::Saved(result) => result,
            other => panic!("{other:?}"),
        }
    };
    let save = |account, character| save_with(account, character, None);
    save(alice, moved.clone()).unwrap();
    assert!(
        save(
            bob,
            Character {
                saves: 3,
                ..mage.clone()
            }
        )
        .is_err()
    );
    let stored = || load(alice).into_iter().find(|c| c.id == mage.id).unwrap();
    assert_eq!(
        stored(),
        Character {
            name: "Mage".to_owned(),
            class: 7,
            slot: 2,
            empire: 3,
            ..moved.clone()
        }
    );
    // An older save, or the same one again, changes nothing (its items
    // neither) and is no error.
    for saves in [1, 2] {
        save(
            alice,
            Character {
                saves,
                x: 1,
                items: Vec::new(),
                ..moved.clone()
            },
        )
        .unwrap();
        assert_eq!(stored().x, 964_400);
        assert_eq!(stored().items, moved.items);
        assert_eq!(stored().skills, moved.skills);
        assert_eq!(stored().mount_stamina, 65_535);
    }
    save(
        alice,
        Character {
            saves: 3,
            x: 1,
            items: Vec::new(),
            quickslots: Vec::new(),
            skill_group: 0,
            skills: Vec::new(),
            mount_level: 1,
            mount_stamina: 0,
            mount_skill_points: 0,
            ..moved.clone()
        },
    )
    .unwrap();
    assert_eq!((stored().x, stored().saves), (1, 3));
    let mount = |c: Character| (c.mount_level, c.mount_stamina, c.mount_skill_points);
    assert_eq!(mount(stored()), (1, 0, 0));
    assert!(stored().items.is_empty() && stored().quickslots.is_empty());
    assert!(stored().skills.is_empty() && stored().skill_group == 0);
    // Other characters keep their items.
    let first = load(alice).into_iter().find(|c| c.name == "First").unwrap();
    assert_eq!(first.items, character(0, "First").items);

    // Friends: one friendship both ways, loaded with each side by name in
    // lowercase; adding it again, or the other way round, changes nothing;
    // saves and new characters never write friends; either side ends it,
    // and ending one that is not there is no error; never with oneself,
    // nor made with a character that does not exist.
    let friendship = |what| match run(what) {
        StoreAnswer::FriendshipWritten(result) => result,
        other => panic!("{other:?}"),
    };
    let add = |characters| friendship(StoreRequest::AddFriendship { characters });
    let end = |characters| friendship(StoreRequest::RemoveFriendship { characters });
    let bobby = create(
        bob,
        Character {
            friends: vec![StoredFriend {
                id: mage.id,
                name: "Mage".to_owned(),
                account: alice,
            }],
            ..character(0, "bobby")
        },
    )
    .unwrap();
    assert!(bobby.friends.is_empty());
    let friends_of = |account, id| -> Vec<StoredFriend> {
        let loaded = load(account).into_iter().find(|c| c.id == id).unwrap();
        loaded.friends
    };
    assert!(friends_of(bob, bobby.id).is_empty());
    add([mage.id, bobby.id]).unwrap();
    add([bobby.id, mage.id]).unwrap();
    add([bobby.id, first.id]).unwrap();
    let as_friend = |id, name: &str, account| StoredFriend {
        id,
        name: name.to_owned(),
        account,
    };
    assert_eq!(
        friends_of(alice, mage.id),
        [as_friend(bobby.id, "bobby", bob)]
    );
    assert_eq!(
        friends_of(bob, bobby.id),
        [
            as_friend(first.id, "First", alice),
            as_friend(mage.id, "Mage", alice)
        ]
    );
    save(
        alice,
        Character {
            saves: 4,
            friends: Vec::new(),
            ..stored()
        },
    )
    .unwrap();
    assert_eq!(friends_of(alice, mage.id).len(), 1);
    // Two characters saved together, of two accounts: both or neither, the
    // older of the two skipped as by itself.
    let together_with = |saves: [(AccountId, Character, Option<Vec<StoredItem>>); 2]| {
        let saves = saves.map(|(account, character, storeroom)| Save {
            account,
            character,
            storeroom,
        });
        let saves = saves.into();
        match run(StoreRequest::SaveTogether { saves }) {
            StoreAnswer::Saved(result) => result,
            other => panic!("{other:?}"),
        }
    };
    let together = |characters: [(AccountId, Character); 2]| {
        together_with(characters.map(|(account, character)| (account, character, None)))
    };
    let bobbys = || load(bob).into_iter().find(|c| c.id == bobby.id).unwrap();
    let holding = |c: Character, saves, vnum| Character {
        saves,
        gold: vnum,
        items: vec![StoredItem {
            slot: 3,
            vnum,
            count: 1,
            sockets: [0; 3],
            bonuses: Default::default(),
        }],
        ..c
    };
    let has = |c: Character| (c.saves, c.gold, c.items.first().map(|i| i.vnum));
    let hers = holding(stored(), 5, 19);
    let his = holding(bobbys(), 5, 29);
    together([(alice, hers.clone()), (bob, his.clone())]).unwrap();
    assert_eq!(has(stored()), (5, 19, Some(19)));
    assert_eq!(has(bobbys()), (5, 29, Some(29)));
    // One of them is not that account's: the other is not written either,
    // whichever comes first.
    for (hers_of, his_of) in [(alice, alice), (bob, bob)] {
        let hers = holding(hers.clone(), 9, 39);
        let his = holding(his.clone(), 9, 49);
        assert!(together([(hers_of, hers), (his_of, his)]).is_err());
        assert_eq!(has(stored()), (5, 19, Some(19)));
        assert_eq!(has(bobbys()), (5, 29, Some(29)));
    }
    let older = holding(hers.clone(), 4, 39);
    together([(bob, holding(his, 6, 49)), (alice, older)]).unwrap();
    assert_eq!(has(stored()), (5, 19, Some(19)));
    assert_eq!(has(bobbys()), (6, 49, Some(49)));

    // The storeroom: an account's, loaded with its characters, and written
    // with whichever of them is saved, only when that save is a newer one,
    // in place of what lay there, and left as it is by a save without one.
    let room = |account| load_all(account).storeroom;
    let lies = |slot, vnum, count| StoredItem {
        slot,
        vnum,
        count,
        sockets: [0, 1, u32::MAX],
        bonuses: rolled(&[(17, 9), (1, u16::MAX)]),
    };
    let full = vec![lies(0, 19, 1), lies(134, u32::MAX, 255)];
    assert_eq!((room(alice), room(bob)), (Vec::new(), Vec::new()));
    save_with(alice, holding(stored(), 6, 19), Some(full.clone())).unwrap();
    assert_eq!((room(alice), room(bob)), (full.clone(), Vec::new()));
    // An older save, or one without a storeroom, changes nothing of it.
    save_with(alice, holding(stored(), 6, 19), Some(Vec::new())).unwrap();
    save(alice, holding(stored(), 7, 19)).unwrap();
    assert_eq!(room(alice), full);
    // Nobody's save writes another account's.
    assert!(save_with(bob, holding(stored(), 9, 19), Some(vec![lies(1, 5, 1)])).is_err());
    assert_eq!((room(alice), room(bob)), (full.clone(), Vec::new()));
    // Another of its characters', in place of the first's.
    let first = || load(alice).into_iter().find(|c| c.name == "First").unwrap();
    let less = vec![lies(7, 19, 3)];
    save_with(alice, holding(first(), 1, 9), Some(less.clone())).unwrap();
    assert_eq!(room(alice), less);
    // Two accounts' at once, both or neither.
    let his = vec![lies(2, 5, 6)];
    let two = |saves, bobs_of| {
        together_with([
            (alice, holding(stored(), saves, 19), Some(full.clone())),
            (bobs_of, holding(bobbys(), saves, 49), Some(his.clone())),
        ])
    };
    assert!(two(20, alice).is_err());
    assert_eq!((room(alice), room(bob)), (less, Vec::new()));
    two(20, bob).unwrap();
    assert_eq!((room(alice), room(bob)), (full.clone(), his.clone()));
    // Emptied.
    save_with(bob, holding(bobbys(), 21, 49), Some(Vec::new())).unwrap();
    assert_eq!((room(alice), room(bob)), (full, Vec::new()));
    let first = first();

    end([bobby.id, mage.id]).unwrap();
    assert!(friends_of(alice, mage.id).is_empty());
    assert_eq!(
        friends_of(bob, bobby.id),
        [as_friend(first.id, "First", alice)]
    );
    end([mage.id, bobby.id]).unwrap();
    end([mage.id, 999_999]).unwrap();
    assert!(add([mage.id, mage.id]).is_err());
    assert!(end([mage.id, mage.id]).is_err());
    assert!(add([mage.id, 999_999]).is_err());
    assert!(friends_of(alice, mage.id).is_empty());

    // Placements (Build mode): the whole list in place of the stored one,
    // read back by number; a save and memory keep them, a database refuses
    // them and keeps none.
    let placements = vec![
        Placement {
            id: 3,
            kind: PlaceKind::Pack(7),
            at: (-100, 300),
            rotation: None,
            count: 2,
            radius: 800,
            respawn: 60,
        },
        Placement {
            id: 1,
            kind: PlaceKind::Npc(9001),
            at: (100, 200),
            rotation: Some(90),
            count: 1,
            radius: 0,
            respawn: 0,
        },
    ];
    let kept = |placements| match run(StoreRequest::SavePlacements { placements }) {
        StoreAnswer::PlacementsSaved(result) => result,
        other => panic!("{other:?}"),
    };
    let stored = || harness.runtime.block_on(store.placements());
    if matches!(store, Store::Postgres(_)) {
        assert!(kept(placements).is_err());
        assert!(stored().is_empty());
    } else {
        kept(placements.clone()).unwrap();
        let mut by_number = placements;
        by_number.sort_by_key(|placement| placement.id);
        assert_eq!(stored(), by_number);
        kept(Vec::new()).unwrap();
        assert!(stored().is_empty());
        kept(by_number.clone()).unwrap();
        assert_eq!(stored(), by_number);
    }

    // The world's own economy (Build mode), likewise whole.
    let economy = economy();
    let kept = |economy| match run(StoreRequest::SaveEconomy { economy }) {
        StoreAnswer::EconomySaved(result) => result,
        other => panic!("{other:?}"),
    };
    let stored = || harness.runtime.block_on(store.economy());
    if matches!(store, Store::Postgres(_)) {
        assert!(kept(economy).is_err());
        assert!(stored().is_empty());
    } else {
        kept(Economy::default()).unwrap();
        assert!(stored().is_empty());
        kept(economy.clone()).unwrap();
        assert_eq!(stored(), economy);
    }

    check_guild_rules(harness, store);
}

/// A guild called `name` of these characters, the first its leader, as
/// storage gives it back.
fn guild(id: u32, name: &str, members: &[&Character]) -> StoredGuild {
    let members = (1..).zip(members).map(|(rank, c)| StoredGuildMember {
        character: c.id,
        name: c.name.clone(),
        class: c.class,
        level: c.level,
        rank,
    });
    StoredGuild {
        id,
        name: name.to_owned(),
        ranks: (0..15)
            .map(|n| StoredRank {
                name: format!("Rank {n}"),
                rights: n,
            })
            .collect(),
        members: members.collect(),
        posts: Vec::new(),
        mark: Vec::new(),
    }
}

/// Guilds: whole in place of the stored ones, all of a write or none, with
/// who paid; nobody in two, and no two of a name. Leaves one.
fn check_guild_rules(harness: &Harness, store: &Store) {
    let run = |request| harness.runtime.block_on(store.handle(request));
    let person = |subject: &str| {
        let login = run(StoreRequest::IdentityLogin {
            provider: "example".to_owned(),
            issuer: ISSUER.to_owned(),
            subject: subject.to_owned(),
        });
        let StoreAnswer::LoginChecked(Ok(account)) = login else {
            panic!("{login:?}");
        };
        let created = run(StoreRequest::CreateCharacter {
            account: account.id,
            character: character(0, subject),
        });
        let StoreAnswer::CharacterCreated(Ok(character)) = created else {
            panic!("{created:?}");
        };
        (account.id, character)
    };
    let (ada, ann) = person("Ada");
    let (_, bea) = person("Bea");
    let (_, cleo) = person("Cleo");
    let write = |guilds: &[&StoredGuild], gone: &[u32], saves: Vec<Save>| match run(
        StoreRequest::SaveGuilds {
            guilds: guilds.iter().copied().cloned().collect(),
            gone: gone.to_vec(),
            saves,
        },
    ) {
        StoreAnswer::GuildsSaved(result) => result,
        other => panic!("{other:?}"),
    };
    let stored = || {
        let mut guilds = harness.runtime.block_on(store.guilds()).unwrap();
        for guild in &mut guilds {
            guild.members.sort_by_key(|member| member.rank);
        }
        guilds
    };
    let gold = || match run(StoreRequest::LoadCharacters { account: ada }) {
        StoreAnswer::Characters(Ok(loaded)) => loaded.characters[0].gold,
        other => panic!("{other:?}"),
    };
    let paid = |account, gold, saves| Save {
        account,
        character: Character {
            gold,
            saves,
            ..ann.clone()
        },
        storeroom: None,
    };
    assert_eq!(stored(), []);

    // A guild and who paid for it.
    let mut dragons = guild(7, "Dragons", &[&ann, &bea]);
    write(&[&dragons], &[], vec![paid(ada, 77, 1)]).unwrap();
    assert_eq!((stored(), gold()), (vec![dragons.clone()], 77));
    // Neither, when who paid is no character of that account.
    let wolves = guild(u32::MAX, "Wolves", &[&cleo]);
    let (bob, _) = person("Bob2");
    assert!(write(&[&wolves], &[7], vec![paid(bob, 5, 2)]).is_err());
    assert_eq!((stored(), gold()), (vec![dragons.clone()], 77));

    // Whole in place of the one stored: the ranks, a member gone, messages
    // in their order and the mark.
    let post = |id, writer: &Character, text: &str| StoredPost {
        id,
        writer: writer.id,
        name: writer.name.clone(),
        text: text.to_owned(),
        announcement: id == 3,
    };
    dragons.ranks[4].name = "Old Guard".to_owned();
    dragons.posts = vec![post(3, &bea, "Hi"), post(4, &ann, &"ß".repeat(50))];
    dragons.mark = (0..768).map(|n| (n % 256) as u8).collect();
    write(&[&dragons, &wolves], &[], Vec::new()).unwrap();
    assert_eq!(stored(), [dragons.clone(), wolves.clone()]);
    dragons.members.pop();
    dragons.posts.remove(0);
    dragons.mark.clear();
    write(&[&dragons], &[], Vec::new()).unwrap();
    assert_eq!(stored(), [dragons.clone(), wolves.clone()]);

    // What a guild may not be: of a name another has, of a character in
    // another guild, or of one there isn't. Nothing of such a write is kept.
    let same_name = guild(9, "WOLVES", &[&bea]);
    let in_two = guild(9, "Bears", &[&cleo]);
    let mut nobody = guild(9, "Bears", &[&bea]);
    nobody.members[0].character = 999_999;
    let mut ghost = guild(9, "Bears", &[&bea]);
    ghost.posts = vec![StoredPost {
        writer: 999_999,
        ..post(1, &bea, "Boo")
    }];
    for wrong in [&same_name, &in_two, &nobody, &ghost] {
        assert!(write(&[wrong], &[7], Vec::new()).is_err(), "{wrong:?}");
        assert_eq!(stored(), [dragons.clone(), wolves.clone()]);
    }

    // One that goes from a guild into another, in one write, whichever of
    // the two comes first; and a name that is free as its guild ends.
    let none_left = guild(7, "Dragons", &[&ann, &cleo]);
    write(&[&none_left], &[wolves.id], Vec::new()).unwrap();
    assert_eq!(stored(), [none_left]);
    let without = guild(7, "Dragons", &[&ann]);
    let bears = guild(9, "Bears", &[&cleo, &bea]);
    write(&[&bears, &without], &[12_345], Vec::new()).unwrap();
    assert_eq!(stored(), [without.clone(), bears]);
    let again = guild(10, "bears", &[&bea]);
    write(&[&again], &[9], Vec::new()).unwrap();
    assert_eq!(stored(), [without, again]);
    write(&[&dragons], &[10], Vec::new()).unwrap();
    assert_eq!(stored(), [dragons]);
}

/// A shop, one without goods, a monster's loot and a start.
fn economy() -> Economy {
    Economy {
        shops: [
            (
                9001,
                vec![KeptGood {
                    item: 27_001,
                    count: 5,
                    price: 100,
                }],
            ),
            (9002, Vec::new()),
        ]
        .into(),
        loots: [(
            101,
            Loot {
                gold: [1, 9],
                gold_chance: 500_000,
                drops: vec![KeptDrop {
                    item: 10,
                    count: 1,
                    chance: 1,
                }],
            },
        )]
        .into(),
        start: Some(Start {
            level: 5,
            gold: 1_000,
            items: vec![StartItem {
                item: 10,
                count: 1,
                races: vec![0, 4],
                wear: true,
            }],
        }),
    }
}

#[test]
fn storage_in_memory_follows_the_rules() {
    let harness = Harness::new();
    let store = harness.memory();
    check_rules(&harness, &store);
}

/// An empty folder for a save, made for one test.
fn save_folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("openm2-save-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn storage_in_a_save_follows_the_rules() {
    let harness = Harness::new();
    let dir = save_folder("rules");
    let store = Store::File(FileStore::open(&dir).unwrap());
    check_rules(&harness, &store);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_save_comes_back_the_same_when_it_is_opened_again() {
    let harness = Harness::new();
    let dir = save_folder("again");
    let file = FileStore::open(&dir).unwrap();
    check_rules(&harness, &Store::File(file.clone()));
    let characters = harness.runtime.block_on(file.characters());
    assert!(!characters.is_empty());
    let accounts: std::collections::BTreeSet<u64> =
        characters.iter().map(|(account, _)| account.0).collect();
    let store = Store::File(file);
    let load = |store: &Store, account: u64| {
        harness
            .runtime
            .block_on(store.handle(StoreRequest::LoadCharacters {
                account: AccountId(account),
            }))
    };
    let before: Vec<StoreAnswer> = accounts.iter().map(|a| load(&store, *a)).collect();
    drop(store);
    assert!(dir.join(WORLD_FILE).is_file());

    let text = std::fs::read_to_string(dir.join(WORLD_FILE)).unwrap();
    assert!(text.contains("\"format\": 5"), "bonuses' of items");
    let again = FileStore::open(&dir).unwrap();
    assert_eq!(harness.runtime.block_on(again.characters()), characters);
    let placements = harness.runtime.block_on(again.placements());
    assert_eq!(
        placements.iter().map(|p| p.id).collect::<Vec<_>>(),
        [1, 3],
        "the two check_rules leaves"
    );
    assert_eq!(harness.runtime.block_on(again.economy()), economy());
    let guilds = harness.runtime.block_on(again.guilds());
    let names: Vec<&str> = guilds.iter().map(|guild| guild.name.as_str()).collect();
    assert_eq!(names, ["Dragons"], "the one check_rules leaves");
    assert_eq!(guilds[0].posts[0].name, "Ada");
    let again = Store::File(again);
    let after: Vec<StoreAnswer> = accounts.iter().map(|a| load(&again, *a)).collect();
    assert_eq!(after, before);
    drop(again);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn one_server_at_a_time_holds_a_save() {
    let dir = save_folder("held");
    let first = FileStore::open(&dir).unwrap();
    let error = FileStore::open(&dir).unwrap_err();
    assert!(matches!(error, SaveError::Held { .. }), "{error}");
    drop(first);
    let again = FileStore::open(&dir).unwrap();
    drop(again);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_damaged_or_newer_save_is_refused_and_left_as_it_is() {
    let dir = save_folder("damaged");
    std::fs::create_dir_all(&dir).unwrap();
    let world = dir.join(WORLD_FILE);
    std::fs::write(&world, "not a save").unwrap();
    let error = FileStore::open(&dir).unwrap_err();
    assert!(matches!(error, SaveError::Damaged { .. }), "{error}");
    assert!(error.to_string().contains(WORLD_FILE), "{error}");
    assert_eq!(std::fs::read_to_string(&world).unwrap(), "not a save");

    std::fs::write(&world, r#"{"format": 6}"#).unwrap();
    let error = FileStore::open(&dir).unwrap_err();
    assert!(
        matches!(error, SaveError::Newer { format: 6, .. }),
        "{error}"
    );

    // A write that never finished is dropped; the save before it stands.
    std::fs::remove_file(&world).unwrap();
    std::fs::write(dir.join("world.json.tmp"), "half a save").unwrap();
    let store = FileStore::open(&dir).unwrap();
    assert!(!dir.join("world.json.tmp").exists());
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn storage_in_postgres_follows_the_rules() {
    let harness = Harness::new();
    let Some(schema) = Schema::create(&harness) else {
        return;
    };
    let store = harness.postgres(&schema);
    check_rules(&harness, &store);
    harness.runtime.block_on(store.close());
    schema.drop(&harness);
}

#[test]
fn migrations_run_once_and_refuse_a_newer_database() {
    let harness = Harness::new();
    let Some(schema) = Schema::create(&harness) else {
        return;
    };
    harness.runtime.block_on(async {
        let store = PgStore::connect_with(schema.options()).await.unwrap();
        assert_eq!(
            store.migrate().await.unwrap(),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
        );
        assert!(store.migrate().await.unwrap().is_empty());
        // A server that knows fewer migrations than the database has.
        let mut conn =
            <sqlx::postgres::PgConnection as sqlx::Connection>::connect_with(&schema.options())
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO openm2_migrations (version, name) VALUES (999, 'from the future')",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        assert!(matches!(store.migrate().await, Err(OpenError::TooNew(999))));
        store.close().await;
    });
    schema.drop(&harness);
}

/// One server at a time runs a database's world: a second waits for the
/// first to let go, and a lock whose connection closes is let go.
#[test]
fn one_server_at_a_time_holds_the_world() {
    let harness = Harness::new();
    let Some(schema) = Schema::create(&harness) else {
        return;
    };
    harness.runtime.block_on(async {
        let first = PgStore::connect_with(schema.options()).await.unwrap();
        let second = PgStore::connect_with(schema.options()).await.unwrap();
        let world = first.try_lock_world().await.unwrap().expect("a free world");
        assert!(second.try_lock_world().await.unwrap().is_none());

        let waiter = second.clone();
        let waiting = tokio::spawn(async move { waiter.lock_world().await });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!waiting.is_finished(), "the second server waits");
        world.release().await;
        let world = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
            .await
            .expect("the second server gets the world")
            .unwrap()
            .unwrap();
        assert!(first.try_lock_world().await.unwrap().is_none());

        drop(world);
        let mut taken = None;
        for _ in 0..50 {
            taken = first.try_lock_world().await.unwrap();
            if taken.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        taken.expect("a dropped lock is let go").release().await;
        first.close().await;
        second.close().await;
    });
    schema.drop(&harness);
}

/// The migrations before players signed in only with providers.
const BEFORE_PROVIDERS_ONLY: [(i32, &str); 5] = [
    (
        1,
        include_str!("../src/store/migrations/0001_accounts_and_characters.sql"),
    ),
    (
        2,
        include_str!("../src/store/migrations/0002_points_and_saves.sql"),
    ),
    (
        3,
        include_str!("../src/store/migrations/0003_items_and_quickslots.sql"),
    ),
    (4, include_str!("../src/store/migrations/0004_skills.sql")),
    (
        5,
        include_str!("../src/store/migrations/0005_identities.sql"),
    ),
];

/// A friendship goes with either character: an account deleted (as
/// migration 6 deleted some) takes its characters' friendships with it, and
/// its characters out of their guilds.
#[test]
fn deleting_an_account_ends_its_characters_friendships() {
    let harness = Harness::new();
    let Some(schema) = Schema::create(&harness) else {
        return;
    };
    let store = harness.postgres(&schema);
    let run = |request| harness.runtime.block_on(store.handle(request));
    let account = |subject: &str| match run(StoreRequest::IdentityLogin {
        provider: "example".to_owned(),
        issuer: ISSUER.to_owned(),
        subject: subject.to_owned(),
    }) {
        StoreAnswer::LoginChecked(result) => result.unwrap().id,
        other => panic!("{other:?}"),
    };
    let create = |account, name| match run(StoreRequest::CreateCharacter {
        account,
        character: character(0, name),
    }) {
        StoreAnswer::CharacterCreated(result) => result.unwrap(),
        other => panic!("{other:?}"),
    };
    let (alice, bob) = (account("alice"), account("bob"));
    let (ann, ben) = (create(alice, "Ann"), create(bob, "Ben"));
    let added = run(StoreRequest::AddFriendship {
        characters: [ann.id, ben.id],
    });
    assert_eq!(added, StoreAnswer::FriendshipWritten(Ok(())));
    let kept = run(StoreRequest::SaveGuilds {
        guilds: vec![guild(1, "Dragons", &[&ann, &ben])],
        gone: Vec::new(),
        saves: Vec::new(),
    });
    assert_eq!(kept, StoreAnswer::GuildsSaved(Ok(())));
    harness.runtime.block_on(async {
        let mut conn =
            <sqlx::postgres::PgConnection as sqlx::Connection>::connect_with(&schema.options())
                .await
                .unwrap();
        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(i64::try_from(bob.0).unwrap())
            .execute(&mut conn)
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM friendships")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(left, 0);
    });
    match run(StoreRequest::LoadCharacters { account: alice }) {
        StoreAnswer::Characters(Ok(loaded)) => {
            assert!(loaded.characters.iter().all(|c| c.friends.is_empty()));
        }
        other => panic!("{other:?}"),
    }
    let guilds = harness.runtime.block_on(store.guilds()).unwrap();
    assert_eq!(guilds, [guild(1, "Dragons", &[&ann])]);
    harness.runtime.block_on(store.close());
    schema.drop(&harness);
}

#[test]
fn migration_6_deletes_the_password_accounts_and_their_characters() {
    let harness = Harness::new();
    let Some(schema) = Schema::create(&harness) else {
        return;
    };
    harness.runtime.block_on(async {
        // A database as a server before migration 6 left it: a password
        // account and a provider's, each with a character and an item.
        let mut conn =
            <sqlx::postgres::PgConnection as sqlx::Connection>::connect_with(&schema.options())
                .await
                .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE openm2_migrations (
                version integer PRIMARY KEY,
                name text NOT NULL,
                applied_at timestamptz NOT NULL DEFAULT now()
            )",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        for (version, sql) in BEFORE_PROVIDERS_ONLY {
            sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
            sqlx::query("INSERT INTO openm2_migrations (version, name) VALUES ($1, 'before')")
                .bind(version)
                .execute(&mut conn)
                .await
                .unwrap();
        }
        let insert = |name: &'static str, hash: Option<&'static str>| {
            sqlx::query_scalar::<_, i64>(
                "INSERT INTO accounts (name, password_hash) VALUES ($1, $2) RETURNING id",
            )
            .bind(name)
            .bind(hash)
        };
        let local = insert(
            "alice",
            Some("$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA"),
        )
        .fetch_one(&mut conn)
        .await
        .unwrap();
        let provider = insert("example:nixzoi2rkfeta", None)
            .fetch_one(&mut conn)
            .await
            .unwrap();
        sqlx::query("INSERT INTO identities (issuer, subject, account_id) VALUES ($1, $2, $3)")
            .bind(ISSUER)
            .bind("player-1")
            .bind(provider)
            .execute(&mut conn)
            .await
            .unwrap();
        for (account, name) in [(local, "Alice"), (provider, "Hero")] {
            let character: i32 = sqlx::query_scalar(
                "INSERT INTO characters
                 (account_id, slot, name, class, level, st, ht, dx, iq, x, y, empire)
                 VALUES ($1, 0, $2, 0, 1, 6, 4, 3, 3, 0, 0, 1) RETURNING id",
            )
            .bind(account)
            .bind(name)
            .fetch_one(&mut conn)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO items (character_id, slot, vnum, count) VALUES ($1, 0, 19, 1)",
            )
            .bind(character)
            .execute(&mut conn)
            .await
            .unwrap();
        }

        let store = PgStore::connect_with(schema.options()).await.unwrap();
        assert_eq!(
            store.migrate().await.unwrap(),
            [6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
        );
        let accounts: Vec<String> = sqlx::query_scalar("SELECT name FROM accounts")
            .fetch_all(&mut conn)
            .await
            .unwrap();
        assert_eq!(accounts, ["example:nixzoi2rkfeta"]);
        let characters: Vec<String> = sqlx::query_scalar("SELECT name FROM characters")
            .fetch_all(&mut conn)
            .await
            .unwrap();
        assert_eq!(characters, ["Hero"]);
        let items: i64 = sqlx::query_scalar("SELECT count(*) FROM items")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(items, 1);
        let columns = sqlx::query(
            "SELECT column_name FROM information_schema.columns
             WHERE table_schema = current_schema() AND table_name = 'accounts'",
        )
        .fetch_all(&mut conn)
        .await
        .unwrap();
        let columns: Vec<String> = columns
            .iter()
            .map(|row| row.get::<String, _>("column_name"))
            .collect();
        assert!(!columns.iter().any(|c| c == "password_hash"), "{columns:?}");
        // What came with a later migration, a character from before it has
        // none of: its levels count as average ones.
        let store = Store::Postgres(store);
        let account = AccountId(u64::try_from(provider).unwrap());
        match store.handle(StoreRequest::LoadCharacters { account }).await {
            StoreAnswer::Characters(Ok(loaded)) => {
                assert!(loaded.storeroom.is_empty());
                let hero = &loaded.characters[0];
                assert_eq!((hero.grown, hero.quarters, hero.guard), (None, 0, 0));
            }
            other => panic!("{other:?}"),
        }
        store.close().await;
    });
    schema.drop(&harness);
}

/// Walks to a point once its character appears and logs out when it
/// arrives; with no point, logs out at once. Remembers where it entered, and
/// gives up after 20 s so a broken server fails the test instead of hanging
/// it.
struct Walker {
    to: Option<Point>,
    me: Option<u32>,
    entered: Option<(i32, i32)>,
    arrived: bool,
}

impl Controller for Walker {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EnteredGame(me) => {
                self.me = me.as_ref().map(|me| me.vid);
                self.entered = me.as_ref().map(|me| (me.position.0, me.position.1));
                Vec::new()
            }
            // As the bot does: walk once our own character is in the world.
            Event::EntityAppeared { vid, .. } if Some(*vid) == self.me => match self.to {
                Some(to) => vec![Command::MoveTo { path: vec![to] }],
                None => vec![Command::Logout],
            },
            Event::Arrived(_) => {
                self.arrived = true;
                vec![Command::Logout]
            }
            _ => Vec::new(),
        }
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

fn walk(harness: &Harness, choice: CharacterChoice, to: Option<Point>) -> Walker {
    let net = harness.net();
    thread::spawn(move || {
        let mut config = support::config();
        config.character = choice;
        let mut session = Session::new(config);
        let walker = Walker {
            to,
            me: None,
            entered: None,
            arrived: false,
        };
        let mut walker = As::new("alice", walker);
        m2_net::run(&mut session, &net, &mut walker, None).unwrap();
        assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
        walker.inner
    })
    .join()
    .unwrap()
}

/// Alice walks, the server stops, a new one starts on `store()`, and she
/// is where she was left.
fn where_it_was_left(harness: &mut Harness, store: impl Fn(&Harness) -> Store) {
    harness.start(store(harness));
    let first = walk(
        harness,
        CharacterChoice::Create(
            NewCharacter::new("Alice", CharacterClass::ShamanFemale, Empire::Jinno).unwrap(),
        ),
        Some(Point {
            x: 963_900,
            y: 278_500,
        }),
    );
    assert_eq!(first.entered, Some((963_400, 278_200)));
    assert!(first.arrived, "the walk did not arrive");
    harness.stop();

    // A new server on the same storage.
    let store = store(harness);
    harness.start(store.clone());
    let second = walk(harness, CharacterChoice::Slot(0), None);
    assert_eq!(second.entered, Some((963_900, 278_500)));
    harness.stop();
    harness.runtime.block_on(store.close());
}

#[test]
fn a_character_is_where_it_was_left_after_a_restart() {
    let mut harness = Harness::new();
    let Some(schema) = Schema::create(&harness) else {
        return;
    };
    where_it_was_left(&mut harness, |harness| harness.postgres(&schema));
    schema.drop(&harness);
}

#[test]
fn a_character_is_where_it_was_left_after_a_restart_on_a_save() {
    let mut harness = Harness::new();
    let dir = save_folder("restart");
    where_it_was_left(&mut harness, |_| {
        Store::File(FileStore::open(&dir).unwrap())
    });
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Talks to the first NPC it sees, moves an item once its storeroom opens,
/// and once the server says that it moved, closes it and logs out. Logging
/// out drops the connection, and what the server had not read of it by then
/// may be lost.
struct Keeps {
    /// From and to, and how many.
    moves: ((Window, u16), (Window, u16), u8),
    /// How many lie there afterwards.
    then: u8,
    moved: bool,
    seen: Vec<&'static str>,
}

impl Controller for Keeps {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EntityAppeared {
                vid,
                kind: EntityKind::Npc,
                ..
            } => vec![Command::Talk { vid: *vid }],
            Event::StoreroomOpened { .. } => {
                self.seen.push("opened");
                let (from, to, count) = self.moves;
                vec![Command::MoveItem { from, to, count }]
            }
            Event::StoreroomClosed => {
                self.seen.push("closed");
                vec![Command::Logout]
            }
            _ => Vec::new(),
        }
    }

    fn on_update(&mut self, _now: Millis, session: &Session) {
        let there = session.world().items.get(&self.moves.1);
        self.moved = there.is_some_and(|item| item.count == self.then);
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        match self.seen[..] {
            ["opened"] if self.moved => vec![Command::CloseStoreroom],
            _ => Vec::new(),
        }
    }
}

/// Alice's first character puts drops into the storeroom, the server stops,
/// and on a new one her second takes some of them out.
fn what_was_kept_comes_out(harness: &mut Harness, store: impl Fn(&Harness) -> Store) {
    let content = || {
        let mut sources = m2_content::Sources::new();
        for (path, text) in [
            ("content.toml", "format = 1\nname = \"storeroom\"\n"),
            (
                "maps.toml",
                "format = 1\n[[map]]\nname = \"test_map\"\nbase = [9600, 2700]\nsize = [256, 256]\n",
            ),
            (
                "monsters.toml",
                "format = 1\n[[monster]]\nvnum = 1001\nname = \"Keeper Oda\"\nkind = \"npc\"\n",
            ),
            (
                "items.toml",
                "format = 1\n[[item]]\nvnum = 3004\nname = \"Red Drop\"\nkind = 3\nflags = 4\n\
                 values = [100, 0, 0, 0, 0, 0]\n",
            ),
            (
                "start.toml",
                "format = 1\n[[item]]\nitem = 3004\ncount = 10\n",
            ),
            (
                "storeroom.toml",
                "format = 1\n[storeroom]\npages = 2\n[[keeper]]\nnpc = 1001\n",
            ),
            (
                "spawns/start.toml",
                "format = 1\n[[npc]]\nmap = \"test_map\"\nat = [35, 82]\nmonster = 1001\n",
            ),
        ] {
            sources.insert(path, text).unwrap();
        }
        m2_content::parse(&sources).unwrap()
    };
    let visit = |harness: &Harness, name: &str, moves, then| {
        let net = harness.net();
        let name = NewCharacter::new(name, CharacterClass::ShamanFemale, Empire::Jinno).unwrap();
        thread::spawn(move || {
            let mut config = support::config();
            config.character = CharacterChoice::Create(name);
            let mut session = Session::new(config);
            let keeps = Keeps {
                moves,
                then,
                moved: false,
                seen: Vec::new(),
            };
            let mut keeps = As::new("alice", keeps);
            m2_net::run(&mut session, &net, &mut keeps, None).unwrap();
            assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
            assert_eq!(keeps.inner.seen, ["opened", "closed"]);
        })
        .join()
        .unwrap();
    };
    let of = |slot| (Window::Inventory, slot);
    let stored = |slot| (Window::Storeroom, slot);
    let config = m2_server_core::Config::default;
    harness.start_with(store(harness), content(), config());
    visit(harness, "Alice", (of(0), stored(50), 7), 7);
    harness.stop();

    harness.start_with(store(harness), content(), config());
    visit(harness, "Amy", (stored(50), of(0), 2), 12);
    harness.stop();
    // The server closed its store when it stopped: another reads it.
    let store = store(harness);
    let account = AccountId(1);
    let load = store.handle(StoreRequest::LoadCharacters { account });
    let StoreAnswer::Characters(Ok(loaded)) = harness.runtime.block_on(load) else {
        panic!("no characters");
    };
    let places = |items: &[StoredItem]| -> Vec<(u16, u8)> {
        items.iter().map(|item| (item.slot, item.count)).collect()
    };
    let bags: Vec<_> = loaded.characters.iter().map(|c| places(&c.items)).collect();
    assert_eq!(bags, [[(0, 3)], [(0, 12)]]);
    assert_eq!(places(&loaded.storeroom), [(50, 5)]);
    harness.runtime.block_on(store.close());
}

#[test]
fn what_one_character_keeps_another_takes_out_after_a_restart() {
    let mut harness = Harness::new();
    let Some(schema) = Schema::create(&harness) else {
        return;
    };
    what_was_kept_comes_out(&mut harness, |harness| harness.postgres(&schema));
    schema.drop(&harness);
}

#[test]
fn what_one_character_keeps_another_takes_out_after_a_restart_on_a_save() {
    let mut harness = Harness::new();
    let dir = save_folder("storeroom");
    what_was_kept_comes_out(&mut harness, |_| {
        Store::File(FileStore::open(&dir).unwrap())
    });
    std::fs::remove_dir_all(&dir).unwrap();
}
