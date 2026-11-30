-- Migration 0019: details the tidy page shouldn't suggest again (M16d).
--
-- The tidy page reads sizes, pets, shapes, attachments and first occasions
-- out of accessories' names and descriptions. When Katiana unticks one ("no,
-- that's not its size"), it's remembered here so the page only ever shows
-- what she hasn't decided yet.
--
-- One row per declined value: `field` says which detail, `value` is the
-- word the accessories table would hold ('small', 'momo', 'bow_tie',
-- 'velcro'), or the event's id for 'first_event'. Deleting the accessory
-- deletes its rows. (No foreign key to the event: a deleted event just
-- leaves a row that's never suggested again, which is harmless.)
--
-- Note for any future rebuild of `accessories`: save and restore this table
-- too, as with outfit_pieces and post_outfit_known.

CREATE TABLE declined_details (
    accessory_id INTEGER NOT NULL REFERENCES accessories (id) ON DELETE CASCADE,
    field TEXT NOT NULL
        CHECK (field IN ('size', 'made_for', 'shape', 'first_event', 'attachment')),
    value TEXT NOT NULL,
    PRIMARY KEY (accessory_id, field, value)
) STRICT;
