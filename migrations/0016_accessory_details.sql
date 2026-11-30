-- Migration 0016: accessory details (M16a).
--
-- Descriptions kept repeating the same facts: "Large", "made for Momo",
-- "originally made for Lunar New Year", "bow tie, no tails, velcro". Each now
-- has its own column, picked from a short list rather than typed, so the
-- description is left for everything else.
--
-- All four are optional and start empty, so existing accessories are
-- unchanged. Plain ALTER TABLE ... ADD COLUMN: no table rebuild, so none of
-- the child tables (fabrics, looks, outfits, photos, colors) are touched.

-- Small / medium / large. Empty = not said.
ALTER TABLE accessories ADD COLUMN size TEXT
    CHECK (size IS NULL OR size IN ('small', 'medium', 'large'));

-- The pet it was made with in mind. Either pet can still wear it in a post.
ALTER TABLE accessories ADD COLUMN made_for TEXT
    CHECK (made_for IS NULL OR made_for IN ('mochi', 'momo'));

-- The event it was first made for. Deleting that event only forgets the link.
ALTER TABLE accessories ADD COLUMN first_event_id INTEGER
    REFERENCES events (id) ON DELETE SET NULL;

-- Style ticks, as a JSON array of words from a fixed list in the app
-- ("bow_tie", "no_tails", ...). The app checks the words; the table checks
-- it's an array.
ALTER TABLE accessories ADD COLUMN styles TEXT NOT NULL DEFAULT '[]'
    CHECK (json_valid(styles) AND json_type(styles) = 'array');
