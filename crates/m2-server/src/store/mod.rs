//! Storage: the server core's requests carried out
//! (`docs/specs/server/storage.md`).
//!
//! [`Store::handle`] answers one [`StoreRequest`]. Three kinds of storage
//! answer the same requests by the same rules: [`MemoryStore`] (tests and
//! quick runs), [`FileStore`] (a save's folder, one file) and [`PgStore`]
//! (Postgres). Players sign in with a provider or a device's key: each gets
//! an account of their own at their first sign-in, found again by the
//! issuer and subject ([`identity_account_name`] names it). No password is
//! kept.
//!
//! In a browser's page only the rules and the save's file build
//! (`memory.rs`, `world.rs`): a world there keeps its file in the page's
//! storage (`crate::page`).

#[cfg(not(target_arch = "wasm32"))]
mod file;
#[cfg(not(target_arch = "wasm32"))]
mod guilds;
mod memory;
#[cfg(not(target_arch = "wasm32"))]
mod postgres;
pub(crate) mod world;

#[cfg(not(target_arch = "wasm32"))]
use m2_server_core::{StoreAnswer, StoreError, StoreRequest, StoredGuild};
use sha2::{Digest as _, Sha256};

#[cfg(not(target_arch = "wasm32"))]
pub use file::{FileStore, SaveError};
pub(crate) use memory::MemoryData;
pub use memory::MemoryStore;
#[cfg(not(target_arch = "wasm32"))]
pub use postgres::{OpenError, PgStore, WorldLock};
pub use world::{LOCK_FILE, TEMP_FILE, WORLD_FILE};

/// Where accounts and characters are kept.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
pub enum Store {
    /// In memory: lost when the server stops. For tests and quick runs.
    Memory(MemoryStore),
    /// In a save's folder: one file, written at every change.
    File(FileStore),
    /// In Postgres.
    Postgres(PgStore),
}

#[cfg(not(target_arch = "wasm32"))]
impl Store {
    /// A store kept in memory.
    pub fn memory() -> Self {
        Store::Memory(MemoryStore::new())
    }

    /// Closes the store's connections, once the last saves are done.
    pub async fn close(&self) {
        if let Store::Postgres(postgres) = self {
            postgres.close().await;
        }
    }

    /// The world's placements (Build mode), by number, for the server's
    /// start: a save's and memory's; a database keeps none.
    pub async fn placements(&self) -> Vec<m2_server_core::Placement> {
        match self {
            Store::Memory(memory) => memory.placements(),
            Store::File(file) => file.placements().await,
            Store::Postgres(_) => Vec::new(),
        }
    }

    /// The world's own economy (Build mode), likewise.
    pub async fn economy(&self) -> m2_server_core::Economy {
        match self {
            Store::Memory(memory) => memory.economy(),
            Store::File(file) => file.economy().await,
            Store::Postgres(_) => m2_server_core::Economy::default(),
        }
    }

    /// The world's guilds, by number, for the server's start.
    pub async fn guilds(&self) -> Result<Vec<StoredGuild>, StoreError> {
        match self {
            Store::Memory(memory) => Ok(memory.guilds()),
            Store::File(file) => Ok(file.guilds().await),
            Store::Postgres(postgres) => postgres.guilds().await,
        }
    }

    /// Carries out one request.
    pub async fn handle(&self, request: StoreRequest) -> StoreAnswer {
        match self {
            Store::Memory(memory) => memory.handle(request).await,
            Store::File(file) => file.handle(request).await,
            Store::Postgres(postgres) => postgres.handle(request).await,
        }
    }
}

/// The name of the account made for a provider's player at their first
/// sign-in: the provider's id, a colon, and the first 13 characters of the base32 (RFC 4648, lowercase)
/// of the SHA-256 of the issuer, a zero byte and the subject; 30 characters
/// at most.
pub fn identity_account_name(provider: &str, issuer: &str, subject: &str) -> String {
    const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut input = Vec::with_capacity(issuer.len() + subject.len() + 1);
    input.extend_from_slice(issuer.as_bytes());
    input.push(0);
    input.extend_from_slice(subject.as_bytes());
    let digest = Sha256::digest(&input);
    // The first 65 bits, five at a time.
    let bits = digest
        .iter()
        .take(9)
        .fold(0u128, |bits, byte| (bits << 8) | u128::from(*byte));
    let suffix: String = (0..13)
        .map(|i| {
            let index = (bits >> (72 - 5 * (i + 1))) & 31;
            char::from(BASE32[index as usize])
        })
        .collect();
    format!("{provider}:{suffix}")
}

/// The name of the account of a device's key: as for a provider's player,
/// with the provider `key` and the issuer `openm2:key`
/// (`m2_protocol::key_sign_in`), the key written `ed25519:` and 64 hex
/// digits as the subject.
pub fn key_account_name(key: &m2_protocol::key_sign_in::PublicKey) -> String {
    use m2_protocol::key_sign_in::{ISSUER, PROVIDER};
    identity_account_name(PROVIDER, ISSUER, &key.to_string())
}

/// The most accounts [`game_masters`] takes.
pub const MAX_GAME_MASTERS: usize = 64;

/// The game masters' accounts from a list of account names separated by
/// commas (`OPENM2_GAME_MASTERS`), in lowercase: each a name
/// [`identity_account_name`] can give (a provider's id, a colon and 13 of
/// `a`–`z` and `2`–`7`), compared without case; spaces around them and
/// empty places are ignored, and an empty list is nobody. The error names
/// the first name that is not one, or says there are too many.
pub fn game_masters(list: &str) -> Result<std::collections::BTreeSet<String>, String> {
    let mut masters = std::collections::BTreeSet::new();
    for name in list
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        let name = name.to_ascii_lowercase();
        let valid = name.split_once(':').is_some_and(|(provider, suffix)| {
            m2_server_core::rules::valid_provider_id(provider)
                && suffix.len() == 13
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
        });
        if !valid {
            return Err(format!(
                "{name:?} is not an account name (a provider's id, a colon and 13 letters and digits, as /account shows it)"
            ));
        }
        masters.insert(name);
    }
    if masters.len() > MAX_GAME_MASTERS {
        return Err(format!(
            "{} accounts, at most {MAX_GAME_MASTERS}",
            masters.len()
        ));
    }
    Ok(masters)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_named_as_before() {
        // Worked out apart from the server (Node's SHA-256): worlds and
        // game masters' lists written before keep their accounts' names.
        assert_eq!(
            identity_account_name("clerk", "https://clerk.example", "user_1"),
            "clerk:q5jl3n7zeeimf"
        );
        let key = m2_protocol::key_sign_in::PublicKey::from_bytes([7; 32]);
        assert_eq!(key_account_name(&key), "key:23srpliczywp4");
    }

    #[test]
    fn the_game_masters_list_takes_account_names_only() {
        let name = identity_account_name("clerk", "https://clerk.example", "user_1");
        let list = format!(" {}, ,CLERK:ABCDEFGHIJ234 ", name.to_ascii_uppercase());
        let masters = game_masters(&list).unwrap();
        assert_eq!(masters.len(), 2);
        assert!(masters.contains(&name));
        assert!(masters.contains("clerk:abcdefghij234"));
        assert!(game_masters("").unwrap().is_empty());
        assert!(game_masters(" , ").unwrap().is_empty());
        for wrong in [
            "clerk",
            "clerk:abc",
            "clerk:abcdefghij2345",
            "clerk:abcdefghij018",
            ":abcdefghij234",
            "Big_Provider:abcdefghij234",
            "seventeen-letters:abcdefghij234",
        ] {
            let error = game_masters(wrong).unwrap_err();
            assert!(error.contains("not an account name"), "{wrong}: {error}");
        }
        let many: Vec<String> = (0..=MAX_GAME_MASTERS)
            .map(|i| identity_account_name("clerk", "https://clerk.example", &i.to_string()))
            .collect();
        assert!(
            game_masters(&many.join(","))
                .unwrap_err()
                .contains("at most")
        );
        assert_eq!(
            game_masters(&many[1..].join(",")).unwrap().len(),
            MAX_GAME_MASTERS
        );
    }
}
