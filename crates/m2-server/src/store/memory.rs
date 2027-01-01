//! Accounts and characters in memory: lost when the server stops. The
//! rules live in [`MemoryData::apply`], which the save file's store
//! (`file.rs`) uses too.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use m2_server_core::rules::MAX_CHARACTERS;
use m2_server_core::{
    Account, AccountCharacters, AccountId, Character, CreateRefusal, Economy, Placement, Save,
    StoreAnswer, StoreError, StoreRequest, StoredFriend, StoredGuild, StoredItem,
};

use super::identity_account_name;

/// Everything a store in memory holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MemoryData {
    pub(super) accounts: BTreeMap<u64, Account>,
    /// Characters, by number, with their accounts' numbers; never their
    /// friends (those are `friendships`).
    pub(super) characters: BTreeMap<u32, (u64, Character)>,
    /// What lies in accounts' storerooms, by account; none for an account
    /// with nothing there.
    pub(super) storerooms: BTreeMap<u64, Vec<StoredItem>>,
    /// Providers' players' and devices' keys' accounts, by issuer and
    /// subject.
    pub(super) identities: BTreeMap<(String, String), u64>,
    /// Friendships, each once: the lower character number first.
    pub(super) friendships: BTreeSet<(u32, u32)>,
    /// Guilds, by number, without what is added from their members'
    /// characters as they are read ([`MemoryData::guilds`]).
    pub(super) guilds: BTreeMap<u32, StoredGuild>,
    pub(super) next_account: u64,
    pub(super) next_character: u32,
    /// What builders placed (Build mode), by number.
    pub(super) placements: Vec<Placement>,
    /// What builders changed of the shops, the loot and the start.
    pub(super) economy: Economy,
}

impl MemoryData {
    /// Carries out one request.
    pub(crate) fn apply(&mut self, request: StoreRequest) -> StoreAnswer {
        match request {
            StoreRequest::IdentityLogin {
                provider,
                issuer,
                subject,
            } => StoreAnswer::LoginChecked(Ok(self.identity(&provider, issuer, subject))),
            StoreRequest::LoadCharacters { account } => {
                let mut characters: Vec<Character> = self
                    .characters
                    .values()
                    .filter(|(owner, _)| *owner == account.0)
                    .map(|(_, character)| Character {
                        friends: self.friends_of(character.id),
                        ..character.clone()
                    })
                    .collect();
                characters.sort_by_key(|character| character.slot);
                let storeroom = self.storerooms.get(&account.0).cloned();
                StoreAnswer::Characters(Ok(AccountCharacters {
                    characters,
                    storeroom: storeroom.unwrap_or_default(),
                }))
            }
            StoreRequest::CreateCharacter { account, character } => {
                StoreAnswer::CharacterCreated(self.create(account, character))
            }
            StoreRequest::SaveCharacter { save } => {
                let saved = self.has(&save);
                StoreAnswer::Saved(saved.map(|()| self.save(save)))
            }
            StoreRequest::SaveTogether { saves } => {
                let saved = saves.iter().try_for_each(|save| self.has(save));
                StoreAnswer::Saved(saved.map(|()| {
                    for save in saves {
                        self.save(save);
                    }
                }))
            }
            StoreRequest::AddFriendship { characters } => {
                StoreAnswer::FriendshipWritten(self.pair(characters).map(|pair| {
                    self.friendships.insert(pair);
                }))
            }
            StoreRequest::RemoveFriendship { characters: [a, b] } => {
                StoreAnswer::FriendshipWritten(if a == b {
                    Err(StoreError(format!(
                        "character {a} cannot be its own friend"
                    )))
                } else {
                    // No such friendship, or no such character: nothing to end.
                    self.friendships.remove(&(a.min(b), a.max(b)));
                    Ok(())
                })
            }
            StoreRequest::SaveGuilds {
                guilds,
                gone,
                saves,
            } => StoreAnswer::GuildsSaved(self.save_guilds(guilds, &gone, saves)),
            StoreRequest::SavePlacements { mut placements } => {
                placements.sort_by_key(|placement| placement.id);
                placements.dedup_by_key(|placement| placement.id);
                self.placements = placements;
                StoreAnswer::PlacementsSaved(Ok(()))
            }
            StoreRequest::SaveEconomy { economy } => {
                self.economy = economy;
                StoreAnswer::EconomySaved(Ok(()))
            }
        }
    }

    /// Whether there is such a character of that account.
    fn has(&self, save: &Save) -> Result<(), StoreError> {
        match self.characters.get(&save.character.id) {
            Some((owner, _)) if *owner == save.account.0 => Ok(()),
            _ => Err(StoreError(format!(
                "no character {} of account {}",
                save.character.id, save.account.0
            ))),
        }
    }

    /// Stores a character there is as it is now, and its account's storeroom
    /// if that changed: only a newer save; never its name, class, slot,
    /// empire or friends.
    fn save(&mut self, save: Save) {
        let Save {
            account,
            character,
            storeroom,
        } = save;
        let Some((_, stored)) = self.characters.get_mut(&character.id) else {
            return;
        };
        if stored.saves < character.saves {
            *stored = Character {
                id: stored.id,
                slot: stored.slot,
                name: stored.name.clone(),
                class: stored.class,
                empire: stored.empire,
                friends: Vec::new(),
                ..character
            };
            match storeroom {
                Some(items) if items.is_empty() => {
                    self.storerooms.remove(&account.0);
                }
                Some(items) => {
                    self.storerooms.insert(account.0, items);
                }
                None => {}
            }
        }
    }

    /// Stores guilds in place of those with their numbers, takes out those
    /// gone and stores who paid: all or none.
    fn save_guilds(
        &mut self,
        changed: Vec<StoredGuild>,
        gone: &[u32],
        saves: Vec<Save>,
    ) -> Result<(), StoreError> {
        saves.iter().try_for_each(|save| self.has(save))?;
        let mut guilds = self.guilds.clone();
        guilds.retain(|id, _| !gone.contains(id));
        for guild in changed {
            guilds.insert(guild.id, bare(guild));
        }
        check_guilds(&guilds, |character| {
            self.characters.contains_key(&character)
        })
        .map_err(StoreError)?;
        self.guilds = guilds;
        for save in saves {
            self.save(save);
        }
        Ok(())
    }

    /// The world's guilds, by number, their members and writers named.
    pub(crate) fn guilds(&self) -> Vec<StoredGuild> {
        let character = |id: u32| self.characters.get(&id).map(|(_, character)| character);
        let named = |guild: &StoredGuild| {
            let mut guild = guild.clone();
            for member in &mut guild.members {
                if let Some(character) = character(member.character) {
                    member.name.clone_from(&character.name);
                    (member.class, member.level) = (character.class, character.level);
                }
            }
            for post in &mut guild.posts {
                if let Some(character) = character(post.writer) {
                    post.name.clone_from(&character.name);
                }
            }
            guild
        };
        self.guilds.values().map(named).collect()
    }

    /// The world's placements (Build mode), by number.
    pub(crate) fn placements(&self) -> Vec<Placement> {
        self.placements.clone()
    }

    /// The world's own economy (Build mode).
    pub(crate) fn economy(&self) -> Economy {
        self.economy.clone()
    }

    /// Two characters that exist, the lower number first, as a friendship
    /// is kept.
    fn pair(&self, [a, b]: [u32; 2]) -> Result<(u32, u32), StoreError> {
        if a == b {
            return Err(StoreError(format!(
                "character {a} cannot be its own friend"
            )));
        }
        if let Some(missing) = [a, b]
            .into_iter()
            .find(|c| !self.characters.contains_key(c))
        {
            return Err(StoreError(format!("no character {missing}")));
        }
        Ok((a.min(b), a.max(b)))
    }

    /// The friends of character `id`, by name in lowercase.
    fn friends_of(&self, id: u32) -> Vec<StoredFriend> {
        let mut friends: Vec<StoredFriend> = self
            .friendships
            .iter()
            .filter_map(|&(a, b)| {
                if a == id {
                    Some(b)
                } else if b == id {
                    Some(a)
                } else {
                    None
                }
            })
            .filter_map(|friend| self.characters.get(&friend))
            .map(|(owner, character)| StoredFriend {
                id: character.id,
                name: character.name.clone(),
                account: AccountId(*owner),
            })
            .collect();
        friends.sort_by_key(|friend| friend.name.to_ascii_lowercase());
        friends
    }

    /// The account of an identity, made at its first sign-in.
    fn identity(&mut self, provider: &str, issuer: String, subject: String) -> Account {
        let name = identity_account_name(provider, &issuer, &subject);
        let key = (issuer, subject);
        let id = match self.identities.get(&key) {
            Some(id) => *id,
            None => {
                self.next_account += 1;
                let id = self.next_account;
                let account = Account {
                    id: AccountId(id),
                    name,
                    empire: None,
                };
                self.accounts.insert(id, account);
                self.identities.insert(key, id);
                id
            }
        };
        self.accounts.get(&id).cloned().unwrap_or(Account {
            id: AccountId(id),
            name: String::new(),
            empire: None,
        })
    }

    fn create(
        &mut self,
        account: AccountId,
        mut character: Character,
    ) -> Result<Character, CreateRefusal> {
        if self
            .characters
            .values()
            .any(|(_, c)| c.name.eq_ignore_ascii_case(&character.name))
        {
            return Err(CreateRefusal::NameTaken);
        }
        let owned: Vec<u8> = self
            .characters
            .values()
            .filter(|(owner, _)| *owner == account.0)
            .map(|(_, c)| c.slot)
            .collect();
        if owned.len() >= MAX_CHARACTERS || owned.contains(&character.slot) {
            return Err(CreateRefusal::NoRoom);
        }
        let Some(row) = self.accounts.get_mut(&account.0) else {
            return Err(CreateRefusal::Unavailable);
        };
        row.empire.get_or_insert(character.empire);
        self.next_character += 1;
        character.id = self.next_character;
        character.friends.clear();
        self.characters
            .insert(character.id, (account.0, character.clone()));
        Ok(character)
    }
}

/// A guild without what is its characters' own: their names, classes and
/// levels are read from them.
fn bare(mut guild: StoredGuild) -> StoredGuild {
    for member in &mut guild.members {
        member.name.clear();
        (member.class, member.level) = (0, 0);
    }
    for post in &mut guild.posts {
        post.name.clear();
    }
    guild
}

/// What a database's constraints would say of `guilds`: a name that two
/// have, a character in two, or a member or a writer that is none.
pub(super) fn check_guilds(
    guilds: &BTreeMap<u32, StoredGuild>,
    is_character: impl Fn(u32) -> bool,
) -> Result<(), String> {
    let (mut names, mut members) = (BTreeSet::new(), BTreeSet::new());
    for (id, guild) in guilds {
        if !names.insert(guild.name.to_ascii_lowercase()) {
            return Err(format!("two guilds are named {}", guild.name));
        }
        for member in &guild.members {
            if !members.insert(member.character) {
                return Err(format!("character {} is in two guilds", member.character));
            }
        }
        let members = guild.members.iter().map(|member| member.character);
        let writers = guild.posts.iter().map(|post| post.writer);
        if let Some(missing) = members.chain(writers).find(|c| !is_character(*c)) {
            return Err(format!("guild {id} names no character {missing}"));
        }
    }
    Ok(())
}

/// Accounts and characters in memory.
#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
    data: Arc<Mutex<MemoryData>>,
}

impl MemoryStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn data(&self) -> std::sync::MutexGuard<'_, MemoryData> {
        // A panic while holding the lock leaves plain data behind; keep going.
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The world's placements (Build mode), by number.
    pub fn placements(&self) -> Vec<Placement> {
        self.data().placements()
    }

    /// The world's own economy (Build mode).
    pub fn economy(&self) -> Economy {
        self.data().economy()
    }

    /// The world's guilds, by number.
    pub fn guilds(&self) -> Vec<StoredGuild> {
        self.data().guilds()
    }

    /// The characters stored, with their accounts' numbers (for tests).
    pub fn characters(&self) -> Vec<(AccountId, Character)> {
        self.data()
            .characters
            .values()
            .map(|(account, character)| (AccountId(*account), character.clone()))
            .collect()
    }

    /// The friendships stored, the lower character number first (for
    /// tests).
    pub fn friendships(&self) -> Vec<(u32, u32)> {
        self.data().friendships.iter().copied().collect()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) async fn handle(&self, request: StoreRequest) -> StoreAnswer {
        self.data().apply(request)
    }
}
