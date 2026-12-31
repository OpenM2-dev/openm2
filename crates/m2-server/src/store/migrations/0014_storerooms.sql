-- openm2's server: what lies in accounts' storerooms
-- (docs/specs/server/storerooms.md), shared by an account's characters. One
-- row a place, as the characters' items.
CREATE TABLE storeroom_items (
    account_id bigint NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
    slot integer NOT NULL CHECK (slot BETWEEN 0 AND 65535),
    vnum bigint NOT NULL CHECK (vnum BETWEEN 1 AND 4294967295),
    count smallint NOT NULL CHECK (count BETWEEN 1 AND 255),
    socket0 bigint NOT NULL DEFAULT 0 CHECK (socket0 BETWEEN 0 AND 4294967295),
    socket1 bigint NOT NULL DEFAULT 0 CHECK (socket1 BETWEEN 0 AND 4294967295),
    socket2 bigint NOT NULL DEFAULT 0 CHECK (socket2 BETWEEN 0 AND 4294967295),
    PRIMARY KEY (account_id, slot)
);
