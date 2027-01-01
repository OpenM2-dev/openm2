//! Changes to shops, drops and the start while a server runs
//! (`docs/specs/server/session.md`, "Build mode"): the rules of the files
//! they could be written as. Made-up content: a monster, a trader, a
//! teacher, a stick and drops.

use m2_content::{Content, Drop, Errors, GoldDrop, Good, Sources, Start, StartItem, parse};

const MONSTERS: &str = r#"format = 1

[[monster]]
vnum = 1001
name = "Grey Hopper"
kind = "monster"
hp = 5

[[monster]]
vnum = 1002
name = "Trader"
kind = "npc"

[[monster]]
vnum = 1003
name = "Teacher"
kind = "npc"

[[monster]]
vnum = 1004
name = "Storekeeper"
kind = "npc"

[[monster]]
vnum = 1005
name = "Registrar"
kind = "npc"
"#;

const ITEMS: &str = r#"format = 1

[[item]]
vnum = 2001
name = "Stick"
size = 2
buy_price = 30
sell_price = 6
wear_flags = 16

[[item]]
vnum = 2002
name = "Drops"
size = 1
flags = 4
buy_price = 7
sell_price = 1
"#;

fn content() -> Content {
    let mut sources = Sources::new();
    for (file, text) in [
        ("content.toml", "format = 1\nname = \"changes\"\n"),
        ("monsters.toml", MONSTERS),
        ("items.toml", ITEMS),
        (
            "teachers.toml",
            "format = 1\n\n[[teacher]]\nnpc = 1003\njob = \"warrior\"\ngroup = 1\n",
        ),
        ("storeroom.toml", "format = 1\n\n[[keeper]]\nnpc = 1004\n"),
        ("guild.toml", "format = 1\n\n[[registrar]]\nnpc = 1005\n"),
    ] {
        sources.insert(file, text).unwrap();
    }
    parse(&sources).unwrap()
}

fn good(item: u32, count: u8, price: Option<u32>) -> Good {
    Good {
        npc: 0,
        item,
        count,
        price,
    }
}

/// The problems, without the files.
fn why<T: std::fmt::Debug>(result: Result<T, Errors>) -> Vec<String> {
    result
        .unwrap_err()
        .iter()
        .map(|error| error.message.clone())
        .collect()
}

#[test]
fn a_shop_is_laid_out_and_priced_as_shops_toml_is() {
    let content = content();
    let goods = [
        good(2001, 1, None),
        good(2002, 10, None),
        good(2002, 1, Some(9)),
    ];
    let shop = content.check_shop(1002, &goods).unwrap();
    let laid: Vec<_> = shop
        .iter()
        .map(|good| (good.position, good.item, good.count, good.price))
        .collect();
    assert_eq!(
        laid,
        [(0, 2001, 1, 30), (1, 2002, 10, 70), (2, 2002, 1, 9)],
        "the stick covers place 5 too"
    );
    assert!(content.shop(1002).is_empty(), "the content stays as it is");
    assert_eq!(content.check_shop(1002, &[]).unwrap(), []);
    // Twenty sticks fill the 5 by 8 places.
    let sticks = vec![good(2001, 1, None); 21];
    assert_eq!(content.check_shop(1002, &sticks[..20]).unwrap().len(), 20);
    assert_eq!(
        why(content.check_shop(1002, &sticks)),
        ["no room left in npc 1002's shop for item 2001 (2 places high): a shop is 5 by 8"]
    );
}

#[test]
fn what_breaks_a_rule_is_refused_with_why() {
    let content = content();
    let one = [good(2001, 1, None)];
    assert_eq!(
        why(content.check_shop(1001, &one)),
        ["monster 1001 is a monster: only an npc has a shop"]
    );
    assert_eq!(
        why(content.check_shop(1003, &one)),
        ["npc 1003 teaches skills: it has no shop"]
    );
    assert!(content.check_shop(1003, &[]).is_ok());
    assert_eq!(
        why(content.check_shop(1004, &one)),
        ["npc 1004 keeps the storerooms: it has no shop"]
    );
    assert_eq!(
        why(content.check_shop(1005, &one)),
        ["npc 1005 founds guilds: it has no shop"]
    );
    assert_eq!(
        why(content.check_shop(1002, &[good(2009, 1, None), good(2001, 2, None)])),
        [
            "no item 2009 in items.toml",
            "count 2: it must be from 1 to 1 (item 2001 does not stack)"
        ]
    );
    assert_eq!(
        why(content.check_shop(1002, &[good(2001, 1, Some(5))])),
        ["price 5 is below the 6 it sells back for: players could make gold buying and selling it"]
    );

    let drop = |monster, item, chance| Drop {
        monster,
        item,
        count: 1,
        chance,
    };
    assert!(content.check_drop(&drop(1001, 2001, 0.0001)).is_ok());
    for (broken, reason) in [
        (
            drop(1002, 2001, 1.0),
            "monster 1002 is an npc: it never dies",
        ),
        (drop(1001, 2009, 1.0), "no item 2009 in items.toml"),
        (
            drop(1001, 2001, 0.0),
            "chance 0: a percent above 0 and at most 100",
        ),
    ] {
        assert_eq!(why(content.check_drop(&broken)), [reason]);
    }
    let gold = |least, most| GoldDrop {
        monster: 1001,
        amount: [least, most],
        chance: 50.0,
    };
    assert!(content.check_gold(&gold(0, 5)).is_ok());
    assert_eq!(
        why(content.check_gold(&gold(6, 5))),
        ["amount [6, 5]: least above most"]
    );

    let start = |level, item, wear| Start {
        level,
        gold: 10,
        items: vec![StartItem {
            item,
            count: 1,
            races: Vec::new(),
            wear,
        }],
    };
    assert!(content.check_start(&start(5, 2001, true)).is_ok());
    assert_eq!(
        why(content.check_start(&start(0, 2002, true))),
        [
            "level 0: it must be from 1 to 254",
            "item 2002 is not worn anywhere: wear = true needs wear flags"
        ]
    );
    let many = Start {
        items: vec![start(1, 2002, false).items[0].clone(); 91],
        ..start(1, 2002, false)
    };
    assert_eq!(
        why(content.check_start(&many)),
        ["more than 90 starting items"]
    );
}
