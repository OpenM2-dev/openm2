-- openm2's server: the bonuses one copy of an item has
-- (docs/specs/server/storage.md): a number and what it adds for each, one
-- after another, at most five. Items saved before have none.
ALTER TABLE items
    ADD COLUMN bonuses integer[] NOT NULL DEFAULT '{}'
        CHECK (cardinality(bonuses) IN (0, 2, 4, 6, 8, 10)
               AND 1 <= ALL (bonuses) AND 65535 >= ALL (bonuses));
ALTER TABLE storeroom_items
    ADD COLUMN bonuses integer[] NOT NULL DEFAULT '{}'
        CHECK (cardinality(bonuses) IN (0, 2, 4, 6, 8, 10)
               AND 1 <= ALL (bonuses) AND 65535 >= ALL (bonuses));
