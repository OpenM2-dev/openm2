//! Guilds in Postgres (`docs/specs/server/storage.md`, "Guilds"): all of
//! them read as the server starts, and those that changed written whole.

use std::collections::BTreeMap;

use m2_server_core::{Save, StoreError, StoredGuild, StoredGuildMember, StoredPost, StoredRank};
use sqlx::Row as _;
use sqlx::postgres::{PgConnection, PgPool};

use super::postgres::{convert, failed, save_character};

/// Every guild, by number.
pub(super) async fn load(pool: &PgPool) -> Result<Vec<StoredGuild>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    // All as of one moment.
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let mut guilds: BTreeMap<u32, StoredGuild> = BTreeMap::new();
    for row in sqlx::query("SELECT id, name, mark FROM guilds")
        .fetch_all(&mut *tx)
        .await?
    {
        let id = convert(row.try_get::<i64, _>("id")?, "guild id")?;
        let guild = StoredGuild {
            id,
            name: row.try_get("name")?,
            ranks: Vec::new(),
            members: Vec::new(),
            posts: Vec::new(),
            mark: row.try_get("mark")?,
        };
        guilds.insert(id, guild);
    }
    for row in sqlx::query("SELECT guild_id, name, rights FROM guild_ranks ORDER BY guild_id, rank")
        .fetch_all(&mut *tx)
        .await?
    {
        let rank = StoredRank {
            name: row.try_get("name")?,
            rights: convert(row.try_get::<i16, _>("rights")?, "a rank's rights")?,
        };
        let id = convert(row.try_get::<i64, _>("guild_id")?, "guild id")?;
        if let Some(guild) = guilds.get_mut(&id) {
            guild.ranks.push(rank);
        }
    }
    for row in sqlx::query(
        "SELECT m.guild_id, m.rank, c.id, c.name, c.class, c.level
         FROM guild_members m JOIN characters c ON c.id = m.character_id
         ORDER BY m.guild_id, c.id",
    )
    .fetch_all(&mut *tx)
    .await?
    {
        let member = StoredGuildMember {
            character: convert(row.try_get::<i32, _>("id")?, "character id")?,
            name: row.try_get("name")?,
            class: convert(row.try_get::<i16, _>("class")?, "class")?,
            level: convert(row.try_get::<i16, _>("level")?, "level")?,
            rank: convert(row.try_get::<i16, _>("rank")?, "rank")?,
        };
        let id = convert(row.try_get::<i64, _>("guild_id")?, "guild id")?;
        if let Some(guild) = guilds.get_mut(&id) {
            guild.members.push(member);
        }
    }
    for row in sqlx::query(
        "SELECT p.guild_id, p.id, p.writer_id, c.name, p.text, p.announcement
         FROM guild_posts p JOIN characters c ON c.id = p.writer_id
         ORDER BY p.guild_id, p.id",
    )
    .fetch_all(&mut *tx)
    .await?
    {
        let post = StoredPost {
            id: convert(row.try_get::<i64, _>("id")?, "a post's id")?,
            writer: convert(row.try_get::<i32, _>("writer_id")?, "character id")?,
            name: row.try_get("name")?,
            text: row.try_get("text")?,
            announcement: row.try_get("announcement")?,
        };
        let id = convert(row.try_get::<i64, _>("guild_id")?, "guild id")?;
        if let Some(guild) = guilds.get_mut(&id) {
            guild.posts.push(post);
        }
    }
    tx.commit().await?;
    Ok(guilds.into_values().collect())
}

/// Writes `guilds` whole in place of those stored, ends those `gone` and
/// stores who paid, in one transaction.
pub(super) async fn save(
    pool: &PgPool,
    guilds: &[StoredGuild],
    gone: &[u32],
    saves: &[Save],
) -> Result<(), StoreError> {
    let mut tx = pool.begin().await.map_err(failed)?;
    let mut saves: Vec<&Save> = saves.iter().collect();
    saves.sort_by_key(|save| save.character.id);
    for save in saves {
        // An error drops the transaction: nothing of it is kept.
        save_character(&mut tx, save).await?;
    }
    write(&mut tx, guilds, gone).await.map_err(failed)?;
    tx.commit().await.map_err(failed)
}

async fn write(
    tx: &mut PgConnection,
    guilds: &[StoredGuild],
    gone: &[u32],
) -> Result<(), sqlx::Error> {
    let gone: Vec<i64> = gone.iter().copied().map(i64::from).collect();
    sqlx::query("DELETE FROM guilds WHERE id = ANY($1)")
        .bind(gone)
        .execute(&mut *tx)
        .await?;
    // Everyone is out of the guilds that changed before anyone is in one
    // again: who went from one into another is never in two.
    let changed: Vec<i64> = guilds.iter().map(|guild| i64::from(guild.id)).collect();
    for statement in [
        "DELETE FROM guild_members WHERE guild_id = ANY($1)",
        "DELETE FROM guild_posts WHERE guild_id = ANY($1)",
        "DELETE FROM guild_ranks WHERE guild_id = ANY($1)",
    ] {
        sqlx::query(statement)
            .bind(&changed)
            .execute(&mut *tx)
            .await?;
    }
    for guild in guilds {
        write_one(&mut *tx, guild).await?;
    }
    Ok(())
}

/// Writes a guild whose ranks, members and posts were taken out.
async fn write_one(tx: &mut PgConnection, guild: &StoredGuild) -> Result<(), sqlx::Error> {
    let id = i64::from(guild.id);
    sqlx::query(
        "INSERT INTO guilds (id, name, mark) VALUES ($1, $2, $3)
         ON CONFLICT (id) DO UPDATE SET name = $2, mark = $3",
    )
    .bind(id)
    .bind(&guild.name)
    .bind(&guild.mark)
    .execute(&mut *tx)
    .await?;
    let ranks: Vec<i16> = (1..).take(guild.ranks.len()).collect();
    let names: Vec<&str> = guild.ranks.iter().map(|rank| rank.name.as_str()).collect();
    let rights: Vec<i16> = guild.ranks.iter().map(|r| i16::from(r.rights)).collect();
    sqlx::query(
        "INSERT INTO guild_ranks (guild_id, rank, name, rights)
         SELECT $1, * FROM UNNEST($2::smallint[], $3::text[], $4::smallint[])",
    )
    .bind(id)
    .bind(ranks)
    .bind(names)
    .bind(rights)
    .execute(&mut *tx)
    .await?;
    let character = |id: u32| convert::<u32, i32>(id, "character id");
    let members = guild.members.iter().map(|m| character(m.character));
    let members: Vec<i32> = members.collect::<Result<_, _>>()?;
    let ranks: Vec<i16> = guild.members.iter().map(|m| i16::from(m.rank)).collect();
    sqlx::query(
        "INSERT INTO guild_members (guild_id, character_id, rank)
         SELECT $1, * FROM UNNEST($2::integer[], $3::smallint[])",
    )
    .bind(id)
    .bind(members)
    .bind(ranks)
    .execute(&mut *tx)
    .await?;
    let posts: Vec<i64> = guild.posts.iter().map(|post| i64::from(post.id)).collect();
    let writers = guild.posts.iter().map(|post| character(post.writer));
    let writers: Vec<i32> = writers.collect::<Result<_, _>>()?;
    let texts: Vec<&str> = guild.posts.iter().map(|post| post.text.as_str()).collect();
    let announcements: Vec<bool> = guild.posts.iter().map(|post| post.announcement).collect();
    sqlx::query(
        "INSERT INTO guild_posts (guild_id, id, writer_id, text, announcement)
         SELECT $1, * FROM UNNEST($2::bigint[], $3::integer[], $4::text[], $5::boolean[])",
    )
    .bind(id)
    .bind(posts)
    .bind(writers)
    .bind(texts)
    .bind(announcements)
    .execute(&mut *tx)
    .await?;
    Ok(())
}
