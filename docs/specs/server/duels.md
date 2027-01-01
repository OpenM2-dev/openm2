# Duels: the server's rules

How `openm2-server` lets two players fight each other (`m2-server-core`, `server/duels.rs`; what their hits do, `server/rivals.rs`). The messages and their numbers: [`../protocol/openm2/duels.md`](../protocol/openm2/duels.md). The numbers below are `Config`'s defaults.

One button that asks, agrees and takes revenge, the ten minutes, that nobody of one party fights, the places where nobody does, that a duel's death costs nothing, and the damage are the rules players of these client files know. Duels between players of different empires, how many one may ask for, and what ends a duel besides time are openm2's own.

A duel is the only way one player hurts another: openm2 has no fights nobody agreed to.

## Who may duel
- Two players in the game, of any empire, both alive, neither with a shop of its own open, not in one party. The one asked must be one the asker sees; how far apart they are doesn't matter.
- **AskToDuel** does what there is to do: with no duel between the two it asks for one; it agrees to the one the other asked for; and it takes revenge for the one the other won, which needs no answer. Who asked already, or won, has nothing to ask for.
- **Requests** count towards 5 in 10 s (`duel_ask_burst`, `duel_ask_window`), and at most 5 wait for one player (`max_duel_asks`). Agreeing and revenge count towards neither.
- A refusal is a line: `There is nobody to duel with.`, `You cannot duel with a member of your party.`, `NAME cannot duel now.`, `NAME has too many duels to answer.`, `You ask for too many duels: wait a moment.`
- One may fight several at once, each in a duel of their own.

## The fight
- While two fight, each may hit the other as it would a monster: the same checks of reach, rate, arrows, mana, cooldowns and how many a skill hits ([`world.md`](world.md), "Fighting"). Skills that hit around their target or their user hit every player their user duels with, and nobody else. A skill that stays on goes for a player only while that is its user's target.
- **Not where it is safe:** while either stands in a map's safe place ([`content.md`](content.md), "Walk masks"), nothing of either reaches the other, and fire one set on the other burns on without taking anything. Who hits hears why, at most every 3 s: `You cannot fight here.`, or `They stand where nobody fights.` The duel goes on.
- Nor while the other keeps a shop, or lies dead of something else.

## A hit
Its attack, hit rating, roll and defence are a monster's hit's ([`world.md`](world.md), "Damage"), with the other's level, dexterity and whole defence. Then, by what both wear and what their skills raise:
1. **Attack:** more by what is against half-humans (bonus 17), then by what is against the other's class (59 to 62), then less by what the other resists of ours (78 to 81). What is against monsters or other races does nothing.
2. **Defence** comes off, as from any hit; then what the other resists of the weapon (29 to 34). A skill instead loses what is resisted of its kind: the weapon's for a melee one, arrows for one that shoots, magic for a spell (its skills' resistance too). Resistances to fire, lightning and wind are against monsters only.
3. **Swings and shots:** a swing may be blocked (27) and a shot dodged (28, and the skills that raise dodging), at most 90 %: both players get Damage 0, flag 8 or 4, and nothing else happens. The skills that lower the damage of bites (`resist_normal`) lower theirs too.
4. **Critical and piercing** (15, 16) as on a monster, less the other's resistance to each (90, 91). A skill has them at lower odds: half of a chance under 10 %, else 5 % and a quarter of what is above 10. A skill that is lucky either way ends the other's mana shield.
5. More by the bonus for hits or for skills (72, 71 and 51), less by the other's against them (74, 73, at most 99 %), and the mana shield takes its part.

- **What it gives:** health back by the skills that do; one hit in 10 a part of its damage as health (23), and one in 10 a part as mana (24), of at most the mana the other has, which loses it. A swing or a shot may burn 50 mana (25).
- **What it does besides:** the states a skill or the gear brings ([`world.md`](world.md), "Skill effects"), on a player as on a monster: poison (less the chance what is worn resists of it, 41), slowness, a stun, and fire, which burns on while the two fight and see each other, and goes out with the fight: none of it is left for the revenge. A state on someone already doesn't begin again. Poison never takes the last of a player's health; fire may.
- **The blow:** one that throws puts the other on the ground, up to as far away as it would a monster, for its race's `falls` times, and at least as long as it slides, by the rules of a monster's heavy attack ([`world.md`](world.md), "Hits that push and throw down"). One that only pushes moves no player (openm2: it would cut every step and swing of who is hit).
- **Reflection** (39 and the skills that raise it): its part of a swing's damage, before luck, comes back to who swung, who may die of it.
- **Who hears:** both get each Damage; the players looking at the one hit its TargetHealth.

## Winning
Who dies of the other's hit, fire or reflection has lost: both get Duel, and the log says who won. Dying of anything else ends no duel.
- **It costs nothing:** getting up again never takes experience, wherever: `A death in a duel costs no experience.` Who leaves the game first instead pays as for any death when it gets up.
- **Revenge** is the loser's alone to begin, once it is up again.

## The end
A duel is over when nothing happened in it for **10 minutes** (`Config::duel_idle`): a request nobody answers, a fight without a hit, a revenge not taken. It also ends when either leaves the game, and when both come into one party. Nothing of it is stored.

`tests/duels.rs` plays random duels of three players and finds both sides told the same after each step, and nobody hurt but by one it fights.
