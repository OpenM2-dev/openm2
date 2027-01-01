-- openm2's server: guilds (docs/specs/server/storage.md, "Guilds").
-- The server holds them all while it runs and writes each whole as it
-- changes, those that changed together in one transaction.

CREATE TABLE guilds (
    -- Given by the server.
    id bigint PRIMARY KEY CHECK (id BETWEEN 1 AND 4294967295),
    name text NOT NULL CHECK (length(name) BETWEEN 2 AND 12),
    -- 16 by 12 pixels of red, green, blue and alpha; empty for none.
    mark bytea NOT NULL DEFAULT '' CHECK (octet_length(mark) IN (0, 768)),
    created_at timestamptz NOT NULL DEFAULT now()
);
-- Names are unique without case.
CREATE UNIQUE INDEX guilds_name_key ON guilds (lower(name));

CREATE TABLE guild_ranks (
    guild_id bigint NOT NULL REFERENCES guilds (id) ON DELETE CASCADE,
    -- 1 the leader's, to 15.
    rank smallint NOT NULL CHECK (rank BETWEEN 1 AND 15),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 12),
    -- What it may do, a bit each: 1 invite, 2 remove, 4 announce.
    rights smallint NOT NULL CHECK (rights BETWEEN 0 AND 255),
    PRIMARY KEY (guild_id, rank)
);

-- A character is in one guild at most.
CREATE TABLE guild_members (
    character_id integer PRIMARY KEY REFERENCES characters (id) ON DELETE CASCADE,
    guild_id bigint NOT NULL REFERENCES guilds (id) ON DELETE CASCADE,
    rank smallint NOT NULL CHECK (rank BETWEEN 1 AND 15)
);
CREATE INDEX guild_members_guild_id ON guild_members (guild_id);

CREATE TABLE guild_posts (
    guild_id bigint NOT NULL REFERENCES guilds (id) ON DELETE CASCADE,
    -- Its number on the board, the newest the highest.
    id bigint NOT NULL CHECK (id BETWEEN 0 AND 4294967295),
    writer_id integer NOT NULL REFERENCES characters (id) ON DELETE CASCADE,
    text text NOT NULL CHECK (length(text) BETWEEN 1 AND 50),
    announcement boolean NOT NULL,
    PRIMARY KEY (guild_id, id)
);
