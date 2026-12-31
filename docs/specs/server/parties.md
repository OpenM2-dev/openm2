# Parties: the server's rules

How `openm2-server` keeps parties (`m2-server-core`, `server/parties.rs`). The messages and their numbers: [`../protocol/openm2/parties.md`](../protocol/openm2/parties.md). The numbers below are `Config`'s defaults.

What a party is, its size, its roles and the levels that open them, how near counts and how gold and loot go round are the rules players of these client files know. How they are asked for, the experience a party gives and what is said about it are openm2's own.

## Who may be together
- At most 8 members (`max_party`; never more, a Party message carries no more), of one empire, each at most 30 levels from the leader when it joins (`party_levels`).
- Only the leader takes someone in. A player in no party that invites another makes one with it, and leads it; it is made when the other accepts, not before.
- The player asked for must be one the asker sees: the request names it by its vid, checked against the asker's view.
- **Requests** count towards 5 in 10 s (`party_ask_burst`, `party_ask_window`), whatever comes of them; past it, notice 10. At most 5 wait for one player (`max_party_asks`), each for 30 s (`party_ask_time`). Asking again while one waits is no other request, and doesn't count: the asker gets notice 1 or 2 once more, and the asked hears nothing.
- Accepting checks everything again: the asker may have joined another party since, the levels or the room may have changed. When it cannot be any more, both hear why, and the request is over.
- As a player joins, every request it made or was asked ends, and the invitations its new leader was asked.

## Leaving
- A party ends when its leader leaves it, and when it would have one member left. Sending a member away works on one out of the game too.
- **Out of the game** a member stays in the party: its role and its place are kept, and it finds them when it enters again with that character. When the last one in the game leaves, the party is gone.
- Nobody takes the leader's place: while it is out of the game the party goes on without what being near it gives, and nobody can be let in.
- Nothing of a party is stored: a server that stops ends them all.

## Near the leader
Every 3 s (`party_every`), and at once when somebody joins, leaves, comes or goes, or a role changes, the server looks who is in the game within 50 m of the leader (`party_reach`). With two or more, the leader counted:
- **Experience:** each of them has 12 % more from the party's kills for every other one near (`party_experience`): 12 % for two, 84 % for eight. A party an hour old (`party_long_time`) has 5 more (`party_long_experience`); its members get a line saying so, once.
- **Roles** give their bonus (below).

A member whose lot changed is told of to all of them, and its points are worked out again.

## Roles
The leader gives a member a role, one each. The level of the leader's **Leadership** (skill 121) opens them and says how much they give: at skill power `k` (`skill_power`, 0.025 a level up to 1 at 40), as `Config::party_roles` has them:

| Leadership from | Role | Gives |
|---|---|---|
| 10 | attacker | 10 + 60 k attack |
| 20 | berserker | 1 + 5 k percent attack speed |
| 20 | tank | 50 + 1,450 k most health |
| 25 | buffer | 5 + 45 k seconds more of its skills |
| 35 | skill master | 25 + 600 k most mana |
| 40 | defender | 5 + 30 k defence |
| 40 | attacker | a second one |

- Fractions are dropped. The bonus holds while the member is near the leader, and goes with the role, the party, or the leader's leaving the game.
- A role that another member has is not free, near or not. A member's own role may be changed for another free one directly.
- A buffer's seconds are added to each skill it uses that raises something for a while, on itself and on others; a skill that stays on has no time to add to.
- **Leadership** is every job's, and costs no skill point: its books teach it ([`content.md`](content.md), "Item", `teaches`), each from one level to another, with the skill books' chance and wait ([`world.md`](world.md), "Training"). The first one read always teaches level 1. Forgetting skills leaves it.

## A kill
- **Experience:** the damage of a party's members is one claim, beside those of players on their own: the claim that did the most gets the first fifth, and the rest is shared by damage ([`world.md`](world.md), "Experience and levels"). The party's part grows by what being near the leader gives, when the monster died within that reach of it, and goes to every member in the game within 50 m of the monster (`kill_reach`), whether it fought or not: by their levels (a level 40 gets twice a level 20's), or evenly when the leader says so. Each member's part then counts by the difference between its own level and the monster's, as a player's alone does.
- **What a kill gives back** in health and mana goes to the killer who did the most, not to the party.
- **Loot:** each drop that would be a member's goes to the party's members within 30 m of the monster in turn (`party_loot_reach`), in the order they joined; the turns go on from one kill to the next. The gold is the killer's.
- **Gold** picked up by a member is shared evenly by those in the game within 50 m of it (`party_reach`); what is left over is the picker's, as is the part of one whose purse is full.
- **Items:** a member may pick up what is another's of its party while it is still owned. It goes into the owner's bag, or into its own when that is full; both get a line, saying who has it. An item that may not be dropped or given (`anti_flags` 128, 8192) waits for its owner.

## Chat
A line of kind 3 goes to every member in the game as `Name: text`, wherever they are. A player in no party gets the info line `You are in no party.`

## Not yet
- The leader's skills that heal the party or call it together: the client files have them switched off.
- Parties in dungeons, and party quests.
