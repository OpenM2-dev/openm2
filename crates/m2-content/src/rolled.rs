//! The bonuses one copy of an item has (`docs/specs/server/content.md`,
//! "Bonuses of one copy"): `bonuses.toml`, the operator's file or openm2's
//! own list, which bonuses there are, what they add and on which gear; and
//! how they are rolled. The server passes the random numbers in.

use std::sync::LazyLock;

use serde::Deserialize;

use crate::model::{Item, wear};
use crate::worn::Bonuses;

/// The most bonuses one copy of an item has.
pub const MAX_ROLLED: usize = 5;
/// The most an item that adds bonuses takes one to: the last is for another
/// item.
pub const MAX_ADDED: usize = 4;
/// How many strengths a bonus has.
pub const STRENGTHS: usize = 5;
/// The most a bonus of one copy adds.
pub const MAX_ROLLED_VALUE: u16 = 30_000;
/// The most a bonus's weight, and a strength's, may be.
pub const MAX_WEIGHT: u16 = 1_000;

/// openm2's own list.
const BUILT_IN: &str = include_str!("../bonuses.toml");

/// A bonus of one copy of an item.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RolledBonus {
    /// Its number ([`crate::bonus`]); 0 for none.
    pub kind: u8,
    /// What it adds.
    pub value: u16,
}

/// The bonuses of one copy of an item, in the order it got them: no two of
/// a kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rolled([RolledBonus; MAX_ROLLED]);

impl Rolled {
    /// The first [`MAX_ROLLED`] of `bonuses` that add something, each kind
    /// once: what a file, a database or a message holds, whatever it says.
    pub fn of(bonuses: impl IntoIterator<Item = RolledBonus>) -> Self {
        let mut rolled = Self::default();
        for bonus in bonuses {
            rolled.push(bonus);
        }
        rolled
    }

    /// Adds `bonus` after the others. `false`, and nothing added, for one
    /// that is none, one of a kind that is there, or one too many.
    pub fn push(&mut self, bonus: RolledBonus) -> bool {
        if bonus.kind == 0 || bonus.value == 0 || self.has(bonus.kind) {
            return false;
        }
        let Some(free) = self.0.iter_mut().find(|there| there.kind == 0) else {
            return false;
        };
        *free = bonus;
        true
    }

    /// Its bonuses, in order.
    pub fn iter(&self) -> impl Iterator<Item = RolledBonus> + '_ {
        self.0.iter().copied().filter(|bonus| bonus.kind != 0)
    }

    /// How many it has.
    pub fn len(&self) -> usize {
        self.iter().count()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether one of them is of `kind`.
    pub fn has(&self, kind: u8) -> bool {
        self.iter().any(|bonus| bonus.kind == kind)
    }
}

impl Bonuses {
    /// Adds the bonuses of a worn copy of an item.
    pub fn wear_rolled(&mut self, rolled: &Rolled) {
        for bonus in rolled.iter() {
            self.add(bonus.kind, bonus.value.into());
        }
    }
}

/// What an item put onto gear does to its bonuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BonusWork {
    /// It adds one, up to [`MAX_ADDED`].
    Add,
    /// It adds the last one, to gear that has [`MAX_ADDED`].
    AddLast,
    /// It changes them all for as many others.
    Change,
}

impl BonusWork {
    /// Its number on the wire (BonusOffer's `work`): 0, 1 or 2.
    pub fn number(self) -> u8 {
        match self {
            BonusWork::Add => 0,
            BonusWork::AddLast => 1,
            BonusWork::Change => 2,
        }
    }
}

/// The gear that may have bonuses of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(missing_docs)]
pub enum GearKind {
    Weapon,
    Body,
    Helmet,
    Shield,
    Shoes,
    Bracelet,
    Necklace,
    Earrings,
}

impl GearKind {
    /// Each, with its name in `bonuses.toml`.
    pub const ALL: [(GearKind, &'static str); 8] = [
        (GearKind::Weapon, "weapon"),
        (GearKind::Body, "body"),
        (GearKind::Helmet, "helmet"),
        (GearKind::Shield, "shield"),
        (GearKind::Shoes, "shoes"),
        (GearKind::Bracelet, "bracelet"),
        (GearKind::Necklace, "necklace"),
        (GearKind::Earrings, "earrings"),
    ];
}

impl Item {
    /// What gear it is that may have bonuses of its own: a weapon, but not
    /// arrows, and everything worn as armour or jewellery. `None` for the
    /// rest, and for what stacks: one of a stack can't differ.
    pub fn gear_kind(&self) -> Option<GearKind> {
        if self.stackable() {
            return None;
        }
        if self.weapon_damage().is_some() {
            return self.arrow_attack().is_none().then_some(GearKind::Weapon);
        }
        if !self.is_armour() {
            return None;
        }
        match self.wear_position()? {
            wear::BODY => Some(GearKind::Body),
            wear::HEAD => Some(GearKind::Helmet),
            wear::SHIELD => Some(GearKind::Shield),
            wear::SHOES => Some(GearKind::Shoes),
            wear::BRACELET => Some(GearKind::Bracelet),
            wear::NECKLACE => Some(GearKind::Necklace),
            wear::EARRINGS => Some(GearKind::Earrings),
            _ => None,
        }
    }
}

/// The highest strength a bonus has on each gear (`on`); 0 where it isn't.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[allow(missing_docs)]
pub struct OnGear {
    pub weapon: u8,
    pub body: u8,
    pub helmet: u8,
    pub shield: u8,
    pub shoes: u8,
    pub bracelet: u8,
    pub necklace: u8,
    pub earrings: u8,
}

impl OnGear {
    /// The highest strength on `gear`.
    pub fn on(&self, gear: GearKind) -> u8 {
        match gear {
            GearKind::Weapon => self.weapon,
            GearKind::Body => self.body,
            GearKind::Helmet => self.helmet,
            GearKind::Shield => self.shield,
            GearKind::Shoes => self.shoes,
            GearKind::Bracelet => self.bracelet,
            GearKind::Necklace => self.necklace,
            GearKind::Earrings => self.earrings,
        }
    }
}

/// A bonus a copy of an item may have (`[[bonus]]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollKind {
    /// Its number ([`crate::bonus`]).
    pub kind: u8,
    /// How often it comes, beside the others' weights.
    pub weight: u16,
    /// What it adds at each strength, weakest first.
    pub values: [u16; STRENGTHS],
    /// The gear that may have it.
    pub on: OnGear,
}

/// How bonuses are rolled (`[rules]`). What a file leaves out is as in
/// openm2's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollRules {
    /// The percent chance an item that adds a bonus works on gear that has
    /// none, one, two and three.
    #[serde(default = "usual_add")]
    pub add: [u8; MAX_ADDED],
    /// The percent chance the item that adds the last one works.
    #[serde(default = "usual_last")]
    pub last: u8,
    /// How often an added bonus is of each strength, weakest first.
    #[serde(default = "usual_added")]
    pub added: [u16; STRENGTHS],
    /// So for the bonuses of gear whose bonuses are changed.
    #[serde(default = "usual_changed")]
    pub changed: [u16; STRENGTHS],
    /// And for those of gear found.
    #[serde(default = "usual_found")]
    pub found: [u16; STRENGTHS],
    /// The percent chance gear found with a bonus has a second.
    #[serde(default = "usual_second")]
    pub second: u8,
    /// The percent chance it has a third.
    #[serde(default = "usual_third")]
    pub third: u8,
}

fn usual_add() -> [u8; MAX_ADDED] {
    [100, 75, 50, 35]
}

fn usual_last() -> u8 {
    30
}

fn usual_added() -> [u16; STRENGTHS] {
    [35, 35, 20, 10, 0]
}

fn usual_changed() -> [u16; STRENGTHS] {
    [5, 15, 35, 30, 15]
}

fn usual_found() -> [u16; STRENGTHS] {
    [10, 25, 35, 20, 10]
}

fn usual_second() -> u8 {
    25
}

fn usual_third() -> u8 {
    8
}

impl Default for RollRules {
    fn default() -> Self {
        Self {
            add: usual_add(),
            last: usual_last(),
            added: usual_added(),
            changed: usual_changed(),
            found: usual_found(),
            second: usual_second(),
            third: usual_third(),
        }
    }
}

/// `bonuses.toml`'s entries, for [`crate::Parts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RollParts {
    /// `[rules]`.
    pub rules: Option<RollRules>,
    /// The bonuses; none for openm2's own.
    pub kinds: Vec<RollKind>,
}

/// Why an item does nothing to gear's bonuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoBonus {
    /// It is no gear that may have any.
    NotGear,
    /// The item works only on weapons and body armour.
    OnlyWeaponsAndArmour,
    /// The item works only on gear up to this level.
    Above(u8),
    /// It has none to change.
    HasNone,
    /// It has as many as the item adds.
    Full,
    /// It has fewer than the last one takes.
    TooFew,
    /// The list has no other for it.
    NoOther,
}

/// The bonuses copies of items may have, checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rolls {
    pub(crate) rules: RollRules,
    pub(crate) kinds: Vec<RollKind>,
}

/// The file openm2's own list is read from.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BuiltIn {
    #[allow(dead_code)]
    format: i64,
    rules: RollRules,
    bonus: Vec<RollKind>,
}

/// openm2's own list, read once. A test reads it, so it is never the empty
/// one.
static OWN: LazyLock<Rolls> = LazyLock::new(|| {
    toml::from_str::<BuiltIn>(BUILT_IN)
        .map(|file| Rolls {
            rules: file.rules,
            kinds: file.bonus,
        })
        .unwrap_or_default()
});

impl Rolls {
    /// openm2's own: what a folder without `bonuses.toml` has.
    pub fn built_in() -> &'static Rolls {
        &OWN
    }

    /// How they are rolled.
    pub fn rules(&self) -> RollRules {
        self.rules
    }

    /// The bonuses there are.
    pub fn kinds(&self) -> &[RollKind] {
        &self.kinds
    }

    /// The bonuses `item` may still get beside `rolled`: none it has, by
    /// itself or as this copy.
    fn open<'a>(
        &'a self,
        item: &'a Item,
        rolled: &'a Rolled,
    ) -> impl Iterator<Item = (&'a RollKind, u8)> {
        let gear = item.gear_kind();
        self.kinds.iter().filter_map(move |kind| {
            let most = gear.map_or(0, |gear| kind.on.on(gear));
            let own = item
                .applies
                .iter()
                .any(|apply| apply.kind == kind.kind && apply.value != 0);
            (most > 0 && !own && !rolled.has(kind.kind)).then_some((kind, most))
        })
    }

    /// Gives `rolled`, the bonuses of a copy of `item`, one more, its
    /// strength by `strengths`. `below(n)` is a random number from 0 to
    /// `n` − 1. Returns whether there was one to give.
    fn roll(
        &self,
        item: &Item,
        rolled: &mut Rolled,
        strengths: [u16; STRENGTHS],
        below: &mut impl FnMut(u32) -> u32,
    ) -> bool {
        let weights: Vec<u16> = self
            .open(item, rolled)
            .map(|(kind, _)| kind.weight)
            .collect();
        let Some(nth) = pick(&weights, below) else {
            return false;
        };
        let strength = pick(&strengths, below).unwrap_or(0);
        let Some((kind, most)) = self.open(item, rolled).nth(nth) else {
            return false;
        };
        let strength = strength.min(usize::from(most).saturating_sub(1));
        let value = kind.values.get(strength).copied().unwrap_or(0);
        let kind = kind.kind;
        rolled.push(RolledBonus { kind, value })
    }

    /// The bonuses of a copy of `item` just found: none but for
    /// `magic_percent` of them, then one, two or three.
    pub fn found(&self, item: &Item, below: &mut impl FnMut(u32) -> u32) -> Rolled {
        let mut rolled = Rolled::default();
        // Nothing is rolled for what can have none.
        if item.magic_percent == 0 || self.open(item, &rolled).next().is_none() {
            return rolled;
        }
        let rules = self.rules;
        if below(100) >= u32::from(item.magic_percent) {
            return rolled;
        }
        self.roll(item, &mut rolled, rules.found, below);
        for chance in [rules.second, rules.third] {
            if below(100) < u32::from(chance) {
                self.roll(item, &mut rolled, rules.found, below);
            }
        }
        rolled
    }

    /// The percent chance that `used` does `work` to the bonuses `rolled` of
    /// a copy of `item`, or why it does nothing.
    pub fn chance(
        &self,
        used: &Item,
        work: BonusWork,
        item: &Item,
        rolled: &Rolled,
    ) -> Result<u8, NoBonus> {
        let gear = item.gear_kind().ok_or(NoBonus::NotGear)?;
        if used.gear_up_to > 0 {
            if !matches!(gear, GearKind::Weapon | GearKind::Body) {
                return Err(NoBonus::OnlyWeaponsAndArmour);
            }
            if item.level_limit() > i32::from(used.gear_up_to) {
                return Err(NoBonus::Above(used.gear_up_to));
            }
        }
        let has = rolled.len();
        let chance = match work {
            BonusWork::Change if has == 0 => return Err(NoBonus::HasNone),
            BonusWork::Change => 100,
            BonusWork::Add => match self.rules.add.get(has) {
                Some(chance) => *chance,
                None => return Err(NoBonus::Full),
            },
            BonusWork::AddLast if has < MAX_ADDED => return Err(NoBonus::TooFew),
            BonusWork::AddLast if has > MAX_ADDED => return Err(NoBonus::Full),
            BonusWork::AddLast => self.rules.last,
        };
        // Those it has go when they are changed.
        let beside = match work {
            BonusWork::Change => Rolled::default(),
            BonusWork::Add | BonusWork::AddLast => *rolled,
        };
        if self.open(item, &beside).next().is_none() {
            return Err(NoBonus::NoOther);
        }
        Ok(chance)
    }

    /// The bonuses of a copy of `item` that has `rolled` once `work` worked
    /// on it.
    pub fn after(
        &self,
        work: BonusWork,
        item: &Item,
        rolled: &Rolled,
        below: &mut impl FnMut(u32) -> u32,
    ) -> Rolled {
        let mut after = *rolled;
        match work {
            BonusWork::Add | BonusWork::AddLast => {
                self.roll(item, &mut after, self.rules.added, below);
            }
            BonusWork::Change => {
                after = Rolled::default();
                for _ in 0..rolled.len() {
                    self.roll(item, &mut after, self.rules.changed, below);
                }
            }
        }
        after
    }
}

/// Which of `weights` a random number falls on; `None` when they are all 0.
fn pick(weights: &[u16], below: &mut impl FnMut(u32) -> u32) -> Option<usize> {
    let all: u32 = weights.iter().copied().map(u32::from).sum();
    if all == 0 {
        return None;
    }
    let mut left = below(all);
    for (n, weight) in weights.iter().copied().map(u32::from).enumerate() {
        if left < weight {
            return Some(n);
        }
        left -= weight;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bonus;
    use crate::model::ItemBonus;

    fn item(kind: u8, subtype: u8, wear_flags: u32) -> Item {
        let mut item: Item = toml::from_str("vnum = 1\nname = \"a\"").expect("an item");
        (item.kind, item.subtype, item.wear_flags) = (kind, subtype, wear_flags);
        item
    }

    fn sword() -> Item {
        item(1, 0, 16)
    }

    /// An item that does `work`, on gear up to `up_to`.
    fn paint(up_to: u8) -> Item {
        let mut paint = item(3, 19, 0);
        paint.gear_up_to = up_to;
        paint
    }

    fn bonus_of(kind: u8, value: u16) -> RolledBonus {
        RolledBonus { kind, value }
    }

    /// A list of `kinds`, each with its weight, on weapons at any strength.
    fn rolls(kinds: &[(u8, u16)]) -> Rolls {
        let on = OnGear {
            weapon: 5,
            body: 2,
            ..OnGear::default()
        };
        Rolls {
            rules: RollRules::default(),
            kinds: kinds
                .iter()
                .map(|(kind, weight)| RollKind {
                    kind: *kind,
                    weight: *weight,
                    values: [1, 2, 3, 4, 5],
                    on,
                })
                .collect(),
        }
    }

    /// Random numbers that go through `numbers` in turn, each checked to be
    /// below what was asked.
    fn given(numbers: &[u32]) -> impl FnMut(u32) -> u32 + '_ {
        let mut left = numbers.iter();
        move |n| {
            let number = *left.next().expect("one more number asked");
            assert!(number < n, "{number} below {n}");
            number
        }
    }

    /// A plain generator, for many rolls.
    fn many(seed: u64) -> impl FnMut(u32) -> u32 {
        let mut state = seed;
        move |n| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from((state >> 33) % u64::from(n)).expect("below n")
        }
    }

    #[test]
    fn a_copy_holds_five_each_of_another_kind() {
        let mut rolled = Rolled::default();
        assert!(rolled.is_empty());
        for kind in 1..=5 {
            assert!(rolled.push(bonus_of(kind, 10)));
            assert!(!rolled.push(bonus_of(kind, 20)), "{kind} twice");
        }
        assert!(!rolled.push(bonus_of(6, 10)), "one too many");
        assert_eq!(rolled.len(), MAX_ROLLED);
        // What is none is left out, whatever a file or a message says.
        let some = [
            bonus_of(0, 5),
            bonus_of(7, 0),
            bonus_of(8, 1),
            bonus_of(8, 2),
        ];
        let some: Vec<_> = Rolled::of(some).iter().collect();
        assert_eq!(some, [bonus_of(8, 1)]);
        let mut sum = Bonuses::default();
        sum.add(bonus::ATTACK_SPEED, 3);
        sum.wear_rolled(&Rolled::of([bonus_of(bonus::ATTACK_SPEED, 4)]));
        assert_eq!(sum.of(bonus::ATTACK_SPEED), 7);
    }

    #[test]
    fn gear_is_told_by_its_kind_and_place() {
        for (kind, subtype, flags, gear) in [
            (1, 0, 16, Some(GearKind::Weapon)),
            (1, 2, 16, Some(GearKind::Weapon)),
            (1, 6, 512, None),
            (2, 0, 1, Some(GearKind::Body)),
            (2, 1, 2, Some(GearKind::Helmet)),
            (2, 2, 256, Some(GearKind::Shield)),
            (2, 3, 8, Some(GearKind::Bracelet)),
            (2, 4, 4, Some(GearKind::Shoes)),
            (2, 5, 32, Some(GearKind::Necklace)),
            (2, 6, 64, Some(GearKind::Earrings)),
            (2, 0, 0, None),
            (0, 0, 128, None),
            (13, 0, 16, None),
        ] {
            assert_eq!(
                item(kind, subtype, flags).gear_kind(),
                gear,
                "{kind} {flags}"
            );
        }
        let mut knives = sword();
        knives.flags = crate::STACKABLE;
        assert_eq!(knives.gear_kind(), None, "one of a stack can't differ");
    }

    #[test]
    fn a_bonus_comes_by_its_weight_and_its_gears_strength() {
        let rolls = rolls(&[(bonus::CRITICAL, 2), (bonus::STRENGTH, 3)]);
        // The second from its weight on, at the second strength (35 to 69).
        let mut rolled = Rolled::default();
        let after = rolls.after(BonusWork::Add, &sword(), &rolled, &mut given(&[2, 35]));
        assert_eq!(after, Rolled::of([bonus_of(bonus::STRENGTH, 2)]));
        // Then only the other is left.
        let after = rolls.after(BonusWork::Add, &sword(), &after, &mut given(&[1, 89]));
        let critical = bonus_of(bonus::CRITICAL, 3);
        assert_eq!(after, Rolled::of([bonus_of(bonus::STRENGTH, 2), critical]));
        // An armour's is no stronger than the list lets it be.
        let armour = item(2, 0, 1);
        rolled.push(critical);
        let after = rolls.after(BonusWork::Change, &armour, &rolled, &mut given(&[0, 99]));
        assert_eq!(after, Rolled::of([bonus_of(bonus::CRITICAL, 2)]));
        // What the item has by itself comes never as its copy's.
        let mut keen = sword();
        keen.applies = vec![ItemBonus {
            kind: bonus::CRITICAL,
            value: 1,
        }];
        let after = rolls.after(
            BonusWork::Add,
            &keen,
            &Rolled::default(),
            &mut given(&[0, 0]),
        );
        assert_eq!(after, Rolled::of([bonus_of(bonus::STRENGTH, 1)]));
    }

    #[test]
    fn what_is_found_has_up_to_three() {
        let rolls = rolls(&[(1, 1), (2, 1), (3, 1), (4, 1)]);
        let mut sword = sword();
        let found = |sword: &Item, numbers: &[u32]| {
            let mut below = given(numbers);
            let found = rolls.found(sword, &mut below);
            found.iter().map(|bonus| bonus.kind).collect::<Vec<_>>()
        };
        // No chance, and nothing is rolled at all.
        assert_eq!(found(&sword, &[]), [0; 0]);
        sword.magic_percent = 15;
        assert_eq!(found(&sword, &[15]), [0; 0]);
        // One; neither the second (25 in 100) nor the third (8).
        assert_eq!(found(&sword, &[14, 0, 0, 25, 8]), [1]);
        assert_eq!(found(&sword, &[14, 0, 0, 24, 0, 0, 8]), [1, 2]);
        assert_eq!(found(&sword, &[14, 0, 0, 24, 0, 0, 7, 0, 0]), [1, 2, 3]);
        // What may have none rolls nothing either.
        let mut arrows = item(1, 6, 512);
        arrows.magic_percent = 100;
        assert_eq!(found(&arrows, &[]), [0; 0]);
    }

    #[test]
    fn an_item_says_why_it_does_nothing() {
        let rolls = rolls(&[(1, 1), (2, 1), (3, 1), (4, 1), (5, 1)]);
        let with = |kinds: std::ops::RangeInclusive<u8>| Rolled::of(kinds.map(|k| bonus_of(k, 1)));
        let none = Rolled::default();
        let chance =
            |work, item: &Item, rolled: &Rolled| rolls.chance(&paint(0), work, item, rolled);
        let sword = sword();
        use BonusWork::{Add, AddLast, Change};
        let adds = [none, with(1..=1), with(1..=2), with(1..=3)];
        assert_eq!(
            adds.map(|rolled| chance(Add, &sword, &rolled)),
            [Ok(100), Ok(75), Ok(50), Ok(35)]
        );
        assert_eq!(chance(Add, &sword, &with(1..=4)), Err(NoBonus::Full));
        assert_eq!(chance(AddLast, &sword, &with(1..=3)), Err(NoBonus::TooFew));
        assert_eq!(chance(AddLast, &sword, &with(1..=4)), Ok(30));
        assert_eq!(chance(AddLast, &sword, &with(1..=5)), Err(NoBonus::Full));
        assert_eq!(chance(Change, &sword, &none), Err(NoBonus::HasNone));
        assert_eq!(chance(Change, &sword, &with(1..=5)), Ok(100));
        assert_eq!(chance(Add, &item(1, 6, 512), &none), Err(NoBonus::NotGear));
        // Shoes are gear, but the list has nothing for them.
        assert_eq!(chance(Add, &item(2, 4, 4), &none), Err(NoBonus::NoOther));
        // One for low gear only.
        let low = |item: &Item| rolls.chance(&paint(40), Add, item, &none);
        let mut high = sword.clone();
        high.limits = vec![ItemBonus { kind: 1, value: 40 }];
        assert_eq!(low(&high), Ok(100));
        high.limits = vec![ItemBonus { kind: 1, value: 41 }];
        assert_eq!(low(&high), Err(NoBonus::Above(40)));
        assert_eq!(low(&item(2, 4, 4)), Err(NoBonus::OnlyWeaponsAndArmour));
    }

    /// openm2's own list: each gear has enough for five, whatever they are,
    /// and each bonus gets stronger.
    #[test]
    fn the_built_in_list_fills_every_gear() {
        let own = Rolls::built_in();
        assert_eq!(own.rules(), RollRules::default(), "what a file leaves out");
        for kind in own.kinds() {
            assert!(kind.values.is_sorted_by(|a, b| a < b), "{}", kind.kind);
        }
        for (gear, name) in GearKind::ALL {
            let kinds = own.kinds().iter().filter(|kind| kind.on.on(gear) > 0);
            assert!(kinds.count() >= 7, "{name}");
        }
        let mut below = many(7);
        let places = [(0, 1), (1, 2), (2, 256), (3, 8), (4, 4), (5, 32), (6, 64)];
        let gear = places.map(|(subtype, flags)| item(2, subtype, flags));
        for item in gear.iter().chain([&sword()]) {
            for _ in 0..500 {
                let mut rolled = Rolled::default();
                for work in [BonusWork::Add; MAX_ADDED]
                    .into_iter()
                    .chain([BonusWork::AddLast])
                {
                    assert!(own.chance(&paint(0), work, item, &rolled).is_ok());
                    let after = own.after(work, item, &rolled, &mut below);
                    assert_eq!(after.len(), rolled.len() + 1);
                    rolled = after;
                }
                let changed = own.after(BonusWork::Change, item, &rolled, &mut below);
                assert_eq!(changed.len(), MAX_ROLLED);
                for bonus in changed.iter().chain(rolled.iter()) {
                    let kind = own.kinds().iter().find(|kind| kind.kind == bonus.kind);
                    let kind = kind.expect("one of the list");
                    let most = kind.on.on(item.gear_kind().expect("gear"));
                    let strength = kind.values.iter().position(|v| *v == bonus.value);
                    assert!(strength.expect("one of its values") < usize::from(most));
                }
            }
        }
    }
}
