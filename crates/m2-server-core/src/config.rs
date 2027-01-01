//! The server's rules that an operator may change, with openm2's defaults
//! (`docs/specs/server/session.md` says where each default comes from).

use std::collections::BTreeSet;

/// Where new characters of an empire start, in world units (centimetres).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    /// East.
    pub x: i32,
    /// South.
    pub y: i32,
}

/// A job's values: a new character's stats, the health and mana it starts
/// from and what a level adds to them, and what its attack comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassBase {
    /// Strength.
    pub st: u8,
    /// Vitality.
    pub ht: u8,
    /// Dexterity.
    pub dx: u8,
    /// Intelligence.
    pub iq: u8,
    /// Health before vitality and levels are added.
    pub start_hp: u32,
    /// Mana before intelligence and levels are added.
    pub start_sp: u32,
    /// The least and the most health a level adds.
    pub hp_per_level: [u32; 2],
    /// The least and the most mana a level adds.
    pub sp_per_level: [u32; 2],
    /// How many thirds of its strength, dexterity and intelligence its
    /// attack grade has.
    pub attack: [u32; 3],
}

/// A state an attack skill may put on who it hits: how likely,
/// how long, how much.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateRule {
    /// The percent chance a hit gives it, at a skill power of 1 (a perfect
    /// master's); a weaker skill's chance is its power times this.
    pub chance: u32,
    /// Milliseconds it lasts; a hit that gives it again starts it again.
    pub lasts: u64,
    /// How much: percent of the victim's maximum health a second for
    /// poison and fire, percent less movement speed for slowness; nothing
    /// for a stun.
    pub amount: u32,
}

/// A role a party's leader may give, and what it gives
/// (`docs/specs/server/parties.md`, "Roles").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartyRoleRule {
    /// The role: PartyMember's `role`, 2 to 7.
    pub role: u8,
    /// The leader's level of Leadership that opens it. The same role twice
    /// is for two members.
    pub from: u8,
    /// What it gives without any skill power of Leadership.
    pub least: u16,
    /// What it gives more at a perfect master's.
    pub more: u16,
}

/// An OpenID Connect provider players may sign in with, as the edge found
/// it at start (`docs/specs/server/session.md`, "Signing in with a
/// provider").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderOffer {
    /// Its id on this server ([`crate::rules::valid_provider_id`]).
    pub id: String,
    /// Its name, for the client's button.
    pub name: String,
    /// Its authorization endpoint.
    pub authorize: String,
    /// The server's client id at the provider.
    pub client_id: String,
}

/// The rules of [`crate::Server`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Where each empire's new characters start: Shinsoo (1), Chunjo (2),
    /// Jinno (3).
    pub starts: [Start; 3],
    /// Each job's values: warrior, ninja, sura, shaman (the class number
    /// modulo 4).
    pub classes: [ClassBase; 4],
    /// How far players see each other, in world units.
    pub view_radius: i32,
    /// How much farther than the view radius something must go before a
    /// player stops seeing it, so a player standing or fighting at the
    /// edge does not see it come and go with every step.
    pub view_margin: i32,
    /// How far a character runs in a second at movement speed 100, in world
    /// units; walks sent to others take the time this gives.
    pub run_speed: u32,
    /// Every player's movement speed.
    pub move_speed: u8,
    /// Every player's attack speed.
    pub attack_speed: u8,
    /// Milliseconds between pings on a game connection.
    pub ping_every: u64,
    /// Milliseconds a connection has to say Hello.
    pub hello_timeout: u64,
    /// Milliseconds a connection may stay silent.
    pub idle_timeout: u64,
    /// Milliseconds a ticket stays valid.
    pub key_lifetime: u64,
    /// The providers players may sign in with; none by default.
    pub providers: Vec<ProviderOffer>,
    /// Whether players may sign in with their device's own key
    /// (`docs/specs/server/session.md`, "Signing in with a device key"); off
    /// by default.
    pub key_sign_in: bool,
    /// Milliseconds an auth connection that asked for the providers has to
    /// sign in; meanwhile it is pinged, as its player is in a browser.
    pub sign_in_time: u64,
    /// Failed logins allowed per account name and per address in
    /// [`Config::failure_window`]; past that, logins are refused unchecked.
    pub max_failures: usize,
    /// The window of [`Config::max_failures`], in milliseconds.
    pub failure_window: u64,
    /// Connections at once, from everywhere.
    pub max_connections: usize,
    /// Connections at once from one address.
    pub max_per_address: usize,
    /// Milliseconds between saves of the characters in game.
    pub save_every: u64,
    /// How long after a save of players that traded failed they are saved
    /// again, in milliseconds (`docs/specs/server/storage.md`, "Saved
    /// together").
    pub save_again: u64,
    /// Milliseconds between a monster's strolls, least and most.
    pub wander_every: [u64; 2],
    /// How far a monster strolls, least and most, in world units.
    pub wander_step: [i32; 2],
    /// How far a player's hit reaches, in world units, between where the
    /// player and its target are when the hit arrives; farther hits are
    /// ignored.
    pub attack_reach: i32,
    /// The least time between two hits of one player on one monster, in
    /// milliseconds; quicker hits are ignored.
    pub hit_gap: u64,
    /// Milliseconds between a monster's bites at attack speed 100.
    pub bite_every: u64,
    /// Milliseconds between the steps of a monster's fight: chasing,
    /// biting, giving up.
    pub chase_every: u64,
    /// How far an aggressive monster sees players when the content gives
    /// it no sight, in world units.
    pub aggressive_sight: i32,
    /// A monster gives up a target this far from it, in world units.
    pub give_up_distance: i32,
    /// A monster not hit for this many milliseconds gives up a target out
    /// of its reach, or when it is [`Config::leash`] from where it was last
    /// hit.
    pub give_up_after: u64,
    /// See [`Config::give_up_after`], in world units.
    pub leash: i32,
    /// Milliseconds a dead monster lies before it is removed.
    pub corpse_time: u64,
    /// Milliseconds a dead monster lies before one of its pack brings it
    /// back.
    pub rise_after: u64,
    /// Milliseconds between two regenerations of players' health and mana.
    pub regen_every: u64,
    /// Milliseconds a player must have stood still, without attacking, to
    /// rest: more health and mana come back.
    pub rest_after: u64,
    /// How near a monster's death those who hurt it must be to get part of
    /// its experience and loot, in world units.
    pub kill_reach: i32,
    /// The lowest level whose death may cost experience.
    pub death_loss_from: u8,
    /// One death in this many costs experience, when the player gets up
    /// where it fell; 0 or 1 for each of them.
    pub death_loss_one_in: u32,
    /// The most experience a death costs; 0 for none.
    pub max_death_loss: u32,
    /// Health and mana after a restart, at most the maximum.
    pub restart_points: u32,
    /// The highest level players reach when the content has no
    /// `levels.toml`.
    pub max_level: u8,
    /// How far a player picks up an item from, in world units, between
    /// where the player is and the item lies when the request arrives.
    pub pick_up_reach: i32,
    /// Milliseconds a monster's drop belongs to its killer alone.
    pub owner_time: u64,
    /// Milliseconds an item lies on the ground before it vanishes.
    pub ground_time: u64,
    /// Items on the ground at most, in the whole world; past it nothing is
    /// dropped.
    pub max_ground_items: usize,
    /// Drops one player may make in [`Config::drop_window`]; more are
    /// ignored (each drop saves the player).
    pub drop_burst: usize,
    /// See [`Config::drop_burst`], in milliseconds.
    pub drop_window: u64,
    /// The most gold a character holds.
    pub max_gold: u32,
    /// How far a player talks to an NPC from, in world units.
    pub talk_reach: i32,
    /// How far a player may be from the NPC whose shop it has open, in
    /// world units; farther, the shop is forgotten.
    pub shop_reach: i32,
    /// The lowest level that may choose a skill group.
    pub skill_group_level: u8,
    /// A skill's power per level, in thousandths (25: 1 at level 40).
    pub skill_power: u32,
    /// Milliseconds an attack skill's hits count after its use.
    pub skill_window: u64,
    /// Hits one use of a skill lands on one monster at most.
    pub skill_hits: u8,
    /// The highest a status point raises strength, vitality, dexterity or
    /// intelligence to.
    pub max_stat: u8,
    /// Whispers one player may send in [`Config::whisper_window`], to
    /// anyone and whether or not they arrive; more are refused
    /// (`session.md`, "Whispers").
    pub whisper_burst: usize,
    /// See [`Config::whisper_burst`], in milliseconds.
    pub whisper_window: u64,
    /// The most friends a character has; at most 64, what Friends carries
    /// (`session.md`, "Friends").
    pub max_friends: usize,
    /// Friend requests one player may make in
    /// [`Config::friend_ask_window`]; more are refused.
    pub friend_ask_burst: usize,
    /// See [`Config::friend_ask_burst`], in milliseconds.
    pub friend_ask_window: u64,
    /// How long a friend request waits for its answer, in milliseconds.
    pub friend_ask_time: u64,
    /// The most friend requests waiting for one player's answer at once.
    pub max_friend_asks: usize,
    /// The most members a party has; at most 8, what Party carries
    /// (`docs/specs/server/parties.md`).
    pub max_party: usize,
    /// How many levels apart a party's leader and who joins it may be.
    pub party_levels: u8,
    /// How near its leader a party's members count as together, and how
    /// near each other they share gold, in world units.
    pub party_reach: i32,
    /// How near a monster's death a party's members take turns with its
    /// loot, in world units.
    pub party_loot_reach: i32,
    /// Milliseconds between two looks at who is near a party's leader.
    pub party_every: u64,
    /// Invitations and requests to join one player may make in
    /// [`Config::party_ask_window`]; more are refused.
    pub party_ask_burst: usize,
    /// See [`Config::party_ask_burst`], in milliseconds.
    pub party_ask_window: u64,
    /// How long an invitation or a request to join waits for its answer, in
    /// milliseconds.
    pub party_ask_time: u64,
    /// The most of them waiting for one player's answer at once.
    pub max_party_asks: usize,
    /// How far apart two players may trade, in world units
    /// (`docs/specs/server/trades.md`); farther, their trade is over.
    pub trade_reach: i32,
    /// Requests to trade one player may make in
    /// [`Config::trade_ask_window`]; more are refused.
    pub trade_ask_burst: usize,
    /// See [`Config::trade_ask_burst`], in milliseconds.
    pub trade_ask_window: u64,
    /// How long a request to trade waits for its answer, in milliseconds.
    pub trade_ask_time: u64,
    /// The most of them waiting for one player's answer at once.
    pub max_trade_asks: usize,
    /// How long a duel waits for something to happen, in milliseconds
    /// (`docs/specs/server/duels.md`): a request for its answer, a fight for
    /// its next hit, its loser for the revenge.
    pub duel_idle: u64,
    /// Duels one player may ask for in [`Config::duel_ask_window`]; more are
    /// refused.
    pub duel_ask_burst: usize,
    /// See [`Config::duel_ask_burst`], in milliseconds.
    pub duel_ask_window: u64,
    /// The most requests for a duel waiting for one player's answer at once.
    pub max_duel_asks: usize,
    /// How long after an emote alone a player's next is not shown yet, in
    /// milliseconds.
    pub emote_wait: u64,
    /// How far apart two players may do an emote together, in world units
    /// (`docs/specs/server/emotes.md`).
    pub emote_reach: i32,
    /// Requests for one that one player may make in
    /// [`Config::emote_ask_window`]; more are refused.
    pub emote_ask_burst: usize,
    /// See [`Config::emote_ask_burst`], in milliseconds.
    pub emote_ask_window: u64,
    /// How long such a request waits for its answer, in milliseconds.
    pub emote_ask_time: u64,
    /// The most of them waiting for one player's answer at once.
    pub max_emote_asks: usize,
    /// Invitations to a guild one player may make in
    /// [`Config::guild_ask_window`]; more are refused.
    pub guild_ask_burst: usize,
    /// See [`Config::guild_ask_burst`], in milliseconds.
    pub guild_ask_window: u64,
    /// How long an invitation to a guild waits for its answer, in
    /// milliseconds.
    pub guild_ask_time: u64,
    /// The most of them waiting for one player's answer at once.
    pub max_guild_asks: usize,
    /// Messages one player may send its guild's server in
    /// [`Config::guild_order_window`], chat apart: invitations, removals,
    /// ranks, the board and the mark; more are refused.
    pub guild_order_burst: usize,
    /// See [`Config::guild_order_burst`], in milliseconds.
    pub guild_order_window: u64,
    /// The percent of experience more a party's kills give for each member
    /// near its leader but one.
    pub party_experience: u8,
    /// Milliseconds after which a party is together long enough for more
    /// experience still.
    pub party_long_time: u64,
    /// How much more, in percent.
    pub party_long_experience: u8,
    /// The roles a leader may give, in the order its leadership opens them.
    pub party_roles: [PartyRoleRule; 7],
    /// How far from its rider a called mount may stand to be got on, in
    /// world units (`world.md`, "Mounts").
    pub mount_reach: i32,
    /// How far a following mount may fall behind before it appears beside
    /// its rider again, in world units.
    pub mount_leash: i32,
    /// How near its rider a following mount stops, in world units.
    pub mount_follow_gap: i32,
    /// Milliseconds between the steps of a following mount.
    pub mount_follow_every: u64,
    /// Milliseconds a rider waits between getting on and getting off.
    pub ride_gap: u64,
    /// The percent of its most stamina a tired-out mount needs to be ridden
    /// again.
    pub mount_rested: u8,
    /// `attack_poison`'s state: 1 % of the maximum health a second.
    pub poison: StateRule,
    /// `attack_fire_cont`'s state: 2 % a second.
    pub burning: StateRule,
    /// `attack_slow`'s state: 30 % slower.
    pub slowness: StateRule,
    /// `attack_stun`'s state: no moves, no bites.
    pub stun: StateRule,
    /// Milliseconds between the health poison and fire take.
    pub state_tick: u64,
    /// How far a skill with `crush` whose motion doesn't push pushes a
    /// monster, in world units; one with `crush_long` twice as far.
    pub crush_reach: i32,
    /// Milliseconds a push takes.
    pub push_time: u32,
    /// From how near a player's hits begin to push a monster, in world
    /// units.
    pub push_from: i32,
    /// Milliseconds after its last hit until another player's hits may push
    /// the monster it pushed.
    pub push_held: u64,
    /// Milliseconds between a bow's shots at attack speed 100: a little
    /// less than the second the client's motion takes.
    pub shot_every: u64,
    /// The mana a shot costs a player whose skills aren't an archer's.
    pub shot_cost: u32,
    /// Milliseconds between the mana a skill that stays on costs.
    pub toggle_every: u64,
    /// Milliseconds between the hits of an attack skill that stays on
    /// (Flame Spirit).
    pub spirit_every: u64,
    /// The percent of a bite a mana shield takes from mana.
    pub manashield_share: u32,
    /// The accounts whose players may use the game masters' commands, by
    /// name in lowercase (`docs/specs/server/session.md`, "Game masters");
    /// nobody by default.
    pub game_masters: BTreeSet<String>,
    /// Whether the game masters may build the world (Build mode,
    /// `docs/specs/server/session.md`): place monsters, packs and NPCs,
    /// kept in storage. Off by default; a save's server turns it on.
    pub building: bool,
    /// The most placements a world holds.
    pub max_placements: u16,
    /// The most monsters or packs one placement puts in the world.
    pub max_place_count: u8,
    /// The widest area a placement may have: its radius, in world units.
    pub max_place_radius: u16,
    /// The longest a placed group takes to come back, in seconds.
    pub max_place_respawn: u32,
    /// The most NPCs whose shop, and the most monsters whose loot, a
    /// builder changes in a world.
    pub max_economy: u16,
}

impl Config {
    /// The values of `class` (its job: the class number modulo 4).
    pub fn class(&self, class: u8) -> ClassBase {
        let [warrior, ninja, sura, shaman] = self.classes;
        match class % 4 {
            0 => warrior,
            1 => ninja,
            2 => sura,
            _ => shaman,
        }
    }

    /// Where new characters of `empire` start; Shinsoo's start for a number
    /// that is no empire.
    pub fn start(&self, empire: u8) -> Start {
        let [shinsoo, chunjo, jinno] = self.starts;
        match empire {
            2 => chunjo,
            3 => jinno,
            _ => shinsoo,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            starts: [
                Start {
                    x: 475_000,
                    y: 966_100,
                },
                Start {
                    x: 60_000,
                    y: 156_000,
                },
                Start {
                    x: 963_400,
                    y: 278_200,
                },
            ],
            classes: [
                ClassBase {
                    st: 6,
                    ht: 4,
                    dx: 3,
                    iq: 3,
                    start_hp: 600,
                    start_sp: 200,
                    hp_per_level: [36, 44],
                    sp_per_level: [18, 22],
                    attack: [6, 0, 0],
                },
                ClassBase {
                    st: 4,
                    ht: 3,
                    dx: 6,
                    iq: 3,
                    start_hp: 650,
                    start_sp: 200,
                    hp_per_level: [36, 44],
                    sp_per_level: [18, 22],
                    attack: [4, 2, 0],
                },
                ClassBase {
                    st: 5,
                    ht: 3,
                    dx: 3,
                    iq: 5,
                    start_hp: 650,
                    start_sp: 200,
                    hp_per_level: [36, 44],
                    sp_per_level: [18, 22],
                    attack: [6, 0, 0],
                },
                ClassBase {
                    st: 3,
                    ht: 4,
                    dx: 3,
                    iq: 6,
                    start_hp: 700,
                    start_sp: 200,
                    hp_per_level: [36, 44],
                    sp_per_level: [18, 22],
                    attack: [4, 0, 2],
                },
            ],
            view_radius: 10_000,
            view_margin: 2_000,
            run_speed: 450,
            move_speed: 150,
            attack_speed: 100,
            ping_every: 5_000,
            hello_timeout: 10_000,
            idle_timeout: 60_000,
            key_lifetime: 30_000,
            providers: Vec::new(),
            key_sign_in: false,
            sign_in_time: 600_000,
            max_failures: 5,
            failure_window: 60_000,
            max_connections: 1_000,
            max_per_address: 16,
            save_every: 300_000,
            save_again: 5_000,
            wander_every: [10_000, 20_000],
            wander_step: [300, 700],
            attack_reach: 500,
            hit_gap: 150,
            bite_every: 2_000,
            chase_every: 300,
            aggressive_sight: 1_000,
            give_up_distance: 4_000,
            give_up_after: 15_000,
            leash: 5_000,
            corpse_time: 5_000,
            rise_after: 3_000,
            regen_every: 3_000,
            rest_after: 3_000,
            kill_reach: 5_000,
            death_loss_from: 10,
            death_loss_one_in: 3,
            max_death_loss: 800_000,
            restart_points: 50,
            max_level: 99,
            pick_up_reach: 500,
            owner_time: 30_000,
            ground_time: 300_000,
            max_ground_items: 20_000,
            drop_burst: 10,
            drop_window: 10_000,
            max_gold: 2_000_000_000,
            talk_reach: 500,
            shop_reach: 1_200,
            skill_group_level: 5,
            skill_power: m2_content::SKILL_POWER,
            skill_window: 3_000,
            skill_hits: 5,
            max_stat: 90,
            whisper_burst: 10,
            whisper_window: 10_000,
            max_friends: 50,
            friend_ask_burst: 5,
            friend_ask_window: 60_000,
            friend_ask_time: 60_000,
            max_friend_asks: 5,
            max_party: 8,
            party_levels: 30,
            party_reach: 5_000,
            party_loot_reach: 3_000,
            party_every: 3_000,
            guild_ask_burst: 5,
            guild_ask_window: 10_000,
            guild_ask_time: 30_000,
            max_guild_asks: 5,
            guild_order_burst: 30,
            guild_order_window: 10_000,
            party_ask_burst: 5,
            party_ask_window: 10_000,
            party_ask_time: 30_000,
            max_party_asks: 5,
            trade_reach: 1_000,
            trade_ask_burst: 5,
            trade_ask_window: 10_000,
            trade_ask_time: 30_000,
            max_trade_asks: 5,
            duel_idle: 600_000,
            duel_ask_burst: 5,
            duel_ask_window: 10_000,
            max_duel_asks: 5,
            emote_wait: 1_000,
            emote_reach: 500,
            emote_ask_burst: 5,
            emote_ask_window: 10_000,
            emote_ask_time: 30_000,
            max_emote_asks: 5,
            party_experience: 12,
            party_long_time: 3_600_000,
            party_long_experience: 5,
            // Attacker, berserker, tank, buffer, skill master, defender,
            // and a second attacker.
            party_roles: [
                (2, 10, 10, 60),
                (6, 20, 1, 5),
                (3, 20, 50, 1_450),
                (4, 25, 5, 45),
                (5, 35, 25, 600),
                (7, 40, 5, 30),
                (2, 40, 10, 60),
            ]
            .map(|(role, from, least, more)| PartyRoleRule {
                role,
                from,
                least,
                more,
            }),
            mount_reach: 500,
            mount_leash: 3_000,
            mount_follow_gap: 300,
            mount_follow_every: 300,
            ride_gap: 1_000,
            mount_rested: 20,
            poison: StateRule {
                chance: 60,
                lasts: 10_000,
                amount: 1,
            },
            burning: StateRule {
                chance: 60,
                lasts: 6_000,
                amount: 2,
            },
            slowness: StateRule {
                chance: 60,
                lasts: 6_000,
                amount: 30,
            },
            stun: StateRule {
                chance: 40,
                lasts: 2_000,
                amount: 0,
            },
            state_tick: 1_000,
            crush_reach: 200,
            push_time: 1_000,
            push_from: 250,
            push_held: 3_000,
            shot_every: 850,
            shot_cost: 5,
            toggle_every: 5_000,
            spirit_every: 2_000,
            manashield_share: 50,
            game_masters: BTreeSet::new(),
            building: false,
            max_placements: 1_000,
            max_place_count: 50,
            max_place_radius: 10_000,
            max_place_respawn: 86_400,
            max_economy: 1_000,
        }
    }
}
