-- openm2's server: what a character's levels gave it, the quarters of its
-- level it has had, and the item that takes its next death's price
-- (docs/specs/server/storage.md).
ALTER TABLE characters
    -- Health and mana, over its class's start. Characters from before these
    -- columns have none: the server counts their levels as average ones.
    ADD COLUMN grown_hp integer CHECK (grown_hp >= 0),
    ADD COLUMN grown_sp integer CHECK (grown_sp >= 0),
    ADD CONSTRAINT characters_grown_check CHECK ((grown_hp IS NULL) = (grown_sp IS NULL)),
    ADD COLUMN quarters smallint NOT NULL DEFAULT 0 CHECK (quarters BETWEEN 0 AND 3),
    ADD COLUMN guard bigint NOT NULL DEFAULT 0 CHECK (guard BETWEEN 0 AND 4294967295);
