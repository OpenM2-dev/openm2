//! Build mode (`docs/specs/server/session.md`, "Build mode"): the game
//! masters of a world that allows it ([`Config::building`]) place groups of
//! monsters, groups of packs and NPCs in it while it runs, then move, turn
//! and change them, or take them out. Every change is kept in storage at
//! once, the whole list ([`StoreRequest::SavePlacements`]), and told to the
//! players who may build.
//!
//! [`Config::building`]: crate::Config::building

use std::sync::Arc;

use m2_content::{Area, GroupSpawn, MonsterKind, Spawned};
use m2_protocol::profile::openm2::{
    CanBuild, Place, Placeable, Placeables, Placed, Placement as WirePlacement, ServerMessage,
    Unplace, Unplaced, Wearable, Wearables,
};

use super::grid::{GroupId, within};
use super::{Effect, Event, Server, Stage, Waiter};
use crate::store::{PlaceKind, Placement, RequestId, StoreRequest};
use crate::time::{ConnId, Millis};

/// Placeables' kinds: what the palette's tabs hold.
const MONSTERS: u8 = 0;
const PACKS: u8 = 1;
const NPCS: u8 = 2;
const STONES: u8 = 3;

/// The most entries one Placeables carries.
const PLACEABLES_AT_ONCE: usize = 400;
/// The most entries one Wearables carries.
const WEARABLES_AT_ONCE: usize = 400;

/// What a placement put in the world.
#[derive(Debug, Clone)]
pub(super) enum InWorld {
    /// Nothing: the content lacks its number, or its point lies on no map.
    Nothing,
    /// These groups: one for a monster's, one for each pack.
    Groups(Vec<GroupId>),
    /// This NPC.
    Npc(u32),
}

/// A placement and what it put in the world.
#[derive(Debug, Clone)]
pub(super) struct Built {
    placement: Placement,
    in_world: InWorld,
}

/// Degrees (below 360) in the steps of 5 degrees the world turns in,
/// rounded as spawn files' rotations are.
fn steps(degrees: u16) -> u8 {
    u8::try_from((u32::from(degrees % 360) + 2) / 5 % 72).unwrap_or(0)
}

/// A placement as the wire carries it.
fn wire(placement: &Placement) -> WirePlacement {
    let (kind, number) = placement.kind.wire();
    WirePlacement {
        id: placement.id,
        kind,
        number,
        x: placement.at.0,
        y: placement.at.1,
        rotation: placement.rotation,
        count: placement.count,
        radius: placement.radius,
        respawn: placement.respawn,
    }
}

impl Server {
    /// The same server, with `placements` in its world, as storage kept
    /// them (Build mode). A placement whose number the content lacks, or
    /// whose point lies on no map, stays in the list and puts nothing in
    /// the world; one without a number, or with a number taken already, is
    /// left out. Nobody is online yet: no messages.
    #[must_use]
    pub fn with_placements(mut self, placements: Vec<Placement>) -> Self {
        for placement in placements {
            if placement.id == 0 || self.placements.contains_key(&placement.id) {
                continue;
            }
            self.next_placement = self.next_placement.max(placement.id);
            let in_world = self.spawn_placement(&placement, Millis(0));
            self.placements.insert(
                placement.id,
                Built {
                    placement,
                    in_world,
                },
            );
        }
        self
    }

    /// The world's placements, by number.
    pub fn placements(&self) -> Vec<Placement> {
        self.placements
            .values()
            .map(|built| built.placement)
            .collect()
    }

    /// Whether the player on `conn` may build this world: it lets its game
    /// masters build, and the account is one.
    pub(super) fn may_build(&self, conn: ConnId) -> bool {
        self.config.building && self.is_game_master(conn)
    }

    /// A builder entered the game: CanBuild, what it may place (Placeables,
    /// by kind, by number), what the items that are worn need (Wearables,
    /// by number), then each placement.
    pub(super) fn build_entered(&mut self, conn: ConnId) {
        if !self.may_build(conn) {
            return;
        }
        self.send(
            conn,
            ServerMessage::CanBuild(CanBuild {
                most: self.config.max_placements,
            }),
        );
        for (kind, entries) in self.placeables() {
            for chunk in entries.chunks(PLACEABLES_AT_ONCE) {
                self.send(
                    conn,
                    ServerMessage::Placeables(Placeables {
                        kind,
                        entries: chunk.to_vec(),
                    }),
                );
            }
        }
        for chunk in self.wearables().chunks(WEARABLES_AT_ONCE) {
            let entries = chunk.to_vec();
            self.send(conn, ServerMessage::Wearables(Wearables { entries }));
        }
        let placed: Vec<WirePlacement> = self
            .placements
            .values()
            .map(|built| wire(&built.placement))
            .collect();
        for placement in placed {
            self.send(conn, ServerMessage::Placed(Placed { placement }));
        }
    }

    /// What a builder may place, by Placeables' kind: the content's
    /// monsters, packs, NPCs and stones, each kind by number; the kinds
    /// without any left out.
    fn placeables(&self) -> Vec<(u8, Vec<Placeable>)> {
        let of = |kind: MonsterKind| -> Vec<Placeable> {
            self.content
                .monsters()
                .filter(|monster| monster.kind == kind)
                .map(|monster| Placeable {
                    number: monster.vnum,
                    look: monster.vnum,
                    count: 1,
                })
                .collect()
        };
        let packs = self
            .content
            .packs()
            .map(|pack| Placeable {
                number: pack.number,
                look: pack.leader,
                count: u8::try_from(pack.size()).unwrap_or(u8::MAX),
            })
            .collect();
        [
            (MONSTERS, of(MonsterKind::Monster)),
            (PACKS, packs),
            (NPCS, of(MonsterKind::Npc)),
            (STONES, of(MonsterKind::Stone)),
        ]
        .into_iter()
        .filter(|(_, entries)| !entries.is_empty())
        .collect()
    }

    /// What each of the content's items that are worn needs of its wearer,
    /// by number: what `why_not` (`items.rs`) refuses by.
    fn wearables(&self) -> Vec<Wearable> {
        self.content
            .items()
            .filter(|item| item.wear_position().is_some())
            .map(|item| Wearable {
                vnum: item.vnum,
                races: item.races(),
                level: u8::try_from(item.level_limit().max(0)).unwrap_or(u8::MAX),
            })
            .collect()
    }

    /// Place: something new in the world, or a change to something placed.
    pub(super) fn place(&mut self, now: Millis, conn: ConnId, message: Place) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "placing out of turn");
            return;
        }
        if !self.may_build(conn) {
            self.close(now, conn, "placing in a world it may not build");
            return;
        }
        let asked = message.placement;
        let Some(kind) = PlaceKind::from_wire(asked.kind, asked.number) else {
            self.close(now, conn, "placing a kind that is none");
            return;
        };
        let placement = match self.checked(now, conn, kind, &asked) {
            Ok(placement) => placement,
            Err(why) => {
                self.info(conn, &why);
                return;
            }
        };
        if let Some(old) = self.placements.remove(&placement.id) {
            self.despawn(&old.in_world);
        }
        self.next_placement = self.next_placement.max(placement.id);
        let in_world = self.spawn_placement(&placement, now);
        self.placements.insert(
            placement.id,
            Built {
                placement,
                in_world,
            },
        );
        self.save_placements();
        self.tell_builders(&ServerMessage::Placed(Placed {
            placement: wire(&placement),
        }));
        let (kind, number) = match placement.kind {
            PlaceKind::Monster(number) => ("monster", number),
            PlaceKind::Pack(number) => ("pack", number),
            PlaceKind::Npc(number) => ("NPC", number),
        };
        self.built(
            conn,
            format!(
                "placed {}: {kind} {number}, {} at ({}, {}), radius {}, respawn {} s",
                placement.id,
                placement.count,
                placement.at.0,
                placement.at.1,
                placement.radius,
                placement.respawn,
            ),
        );
    }

    /// Unplace: something placed leaves the world.
    pub(super) fn unplace(&mut self, now: Millis, conn: ConnId, message: Unplace) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "unplacing out of turn");
            return;
        }
        if !self.may_build(conn) {
            self.close(now, conn, "unplacing in a world it may not build");
            return;
        }
        let Some(old) = self.placements.remove(&message.id) else {
            self.info(conn, &format!("Nothing placed has number {}.", message.id));
            return;
        };
        self.despawn(&old.in_world);
        self.save_placements();
        self.tell_builders(&ServerMessage::Unplaced(Unplaced { id: message.id }));
        self.built(conn, format!("took placement {} out", message.id));
    }

    /// The placement a Place asks for, checked, with its number: a new
    /// one's next, a change's its own. Its fields are made to fit its kind:
    /// an NPC is one, with no area or respawn, facing a way. The error is
    /// the line the builder is told.
    fn checked(
        &self,
        now: Millis,
        conn: ConnId,
        kind: PlaceKind,
        asked: &WirePlacement,
    ) -> Result<Placement, String> {
        let id = if asked.id == 0 {
            let most = self.config.max_placements;
            if self.placements.len() >= usize::from(most) {
                return Err(format!("This world holds {most} placements at most."));
            }
            self.next_placement
                .checked_add(1)
                .ok_or_else(|| "This world can take no more placements.".to_owned())?
        } else if self.placements.contains_key(&asked.id) {
            asked.id
        } else {
            return Err(format!("Nothing placed has number {}.", asked.id));
        };
        let content = &self.content;
        match kind {
            PlaceKind::Monster(number) => {
                if !content.monster(number).is_some_and(|monster| {
                    matches!(monster.kind, MonsterKind::Monster | MonsterKind::Stone)
                }) {
                    return Err(format!("No monster {number}."));
                }
            }
            PlaceKind::Pack(number) => {
                if content.pack(number).is_none() {
                    return Err(format!("No pack {number}."));
                }
            }
            PlaceKind::Npc(number) => {
                if !content
                    .monster(number)
                    .is_some_and(|monster| monster.kind == MonsterKind::Npc)
                {
                    return Err(format!("No NPC {number}."));
                }
            }
        }
        let at = (asked.x, asked.y);
        self.reaches(now, conn, at)?;
        let rotation = asked.rotation.map(|degrees| degrees % 360);
        if let PlaceKind::Npc(_) = kind {
            return Ok(Placement {
                id,
                kind,
                at,
                rotation: Some(rotation.unwrap_or(0)),
                count: 1,
                radius: 0,
                respawn: 0,
            });
        }
        let most = self.config.max_place_count;
        if asked.count == 0 || asked.count > most {
            return Err(format!("Place 1 to {most} at a time."));
        }
        let widest = self.config.max_place_radius;
        if asked.radius > widest {
            return Err(format!(
                "An area's radius is {} m at most.",
                u32::from(widest) / 100
            ));
        }
        let longest = self.config.max_place_respawn;
        if asked.respawn > longest {
            return Err(format!(
                "A group comes back {longest} seconds after at most."
            ));
        }
        Ok(Placement {
            id,
            kind,
            at,
            rotation,
            count: asked.count,
            radius: asked.radius,
            respawn: asked.respawn,
        })
    }

    /// Whether the player on `conn` may put something at `at`: on a map,
    /// in its view, on open ground. The error is the line it is told.
    pub(super) fn reaches(&self, now: Millis, conn: ConnId, at: (i32, i32)) -> Result<(), String> {
        if self.content.map_at(at).is_none() {
            return Err("That point is on no map.".to_owned());
        }
        let Some(player) = self.player(conn) else {
            return Err("You are not in the world.".to_owned());
        };
        if !within(player.position(now), at, self.config.view_radius) {
            return Err("That point is too far away.".to_owned());
        }
        if !self.open_at(at) {
            return Err("That point is blocked.".to_owned());
        }
        Ok(())
    }

    /// Puts what `placement` places in the world, shown to the players
    /// near (none while the server starts).
    fn spawn_placement(&mut self, placement: &Placement, now: Millis) -> InWorld {
        let content = Arc::clone(&self.content);
        if content.map_at(placement.at).is_none() {
            return InWorld::Nothing;
        }
        let rotation = placement.rotation.map(steps);
        let spawned = match placement.kind {
            PlaceKind::Monster(number) => {
                if !content.monster(number).is_some_and(|monster| {
                    matches!(monster.kind, MonsterKind::Monster | MonsterKind::Stone)
                }) {
                    return InWorld::Nothing;
                }
                Spawned::Monster(number)
            }
            PlaceKind::Pack(number) => {
                if content.pack(number).is_none() {
                    return InWorld::Nothing;
                }
                Spawned::Pack(number)
            }
            PlaceKind::Npc(number) => {
                let Some(monster) = content
                    .monster(number)
                    .filter(|monster| monster.kind == MonsterKind::Npc)
                else {
                    return InWorld::Nothing;
                };
                let vid = self.add_mob(monster, None, placement.at, rotation.unwrap_or(0), false);
                self.show_mob(vid, now);
                return InWorld::Npc(vid);
            }
        };
        let groups = self.spawn_group(&GroupSpawn {
            spawned,
            centre: placement.at,
            area: Area::Circle(i32::from(placement.radius)),
            count: u16::from(placement.count),
            respawn_ms: u64::from(placement.respawn).saturating_mul(1_000),
            rotation,
        });
        for id in &groups {
            self.show_group(*id, now);
        }
        InWorld::Groups(groups)
    }

    /// Takes what a placement put in the world out of it.
    fn despawn(&mut self, in_world: &InWorld) {
        match in_world {
            InWorld::Nothing => {}
            InWorld::Groups(groups) => {
                for id in groups {
                    self.remove_group(*id);
                }
            }
            InWorld::Npc(vid) => self.remove_mob(*vid),
        }
    }

    /// Asks storage to keep the placements as they are now.
    fn save_placements(&mut self) {
        let placements = self.placements();
        self.next_request += 1;
        let request = RequestId(self.next_request);
        self.requests.insert(request, Waiter::Placements);
        self.out.push(Effect::Store {
            request,
            what: StoreRequest::SavePlacements { placements },
        });
    }

    /// `message` to every player in the game who may build.
    pub(super) fn tell_builders(&mut self, message: &ServerMessage) {
        let builders: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, state)| state.stage == Stage::Game)
            .map(|(conn, _)| *conn)
            .filter(|conn| self.may_build(*conn))
            .collect();
        for conn in builders {
            self.send(conn, message.clone());
        }
    }

    /// The event of a builder's change.
    pub(super) fn built(&mut self, conn: ConnId, change: String) {
        let Some(account) = self
            .conns
            .get(&conn)
            .and_then(|state| state.account.as_ref())
            .map(|account| account.id)
        else {
            return;
        };
        self.event(Event::Built {
            conn,
            account,
            change,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degrees_round_to_the_nearest_step() {
        assert_eq!(steps(0), 0);
        assert_eq!(steps(2), 0);
        assert_eq!(steps(3), 1);
        assert_eq!(steps(90), 18);
        assert_eq!(steps(357), 71);
        assert_eq!(steps(358), 0);
        assert_eq!(steps(450), 18);
    }
}
