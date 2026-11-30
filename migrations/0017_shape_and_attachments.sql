-- Migration 0017: style split into shape + attachments.
--
-- 0016's one "styles" list mixed two questions: the bow's SHAPE (bow tie,
-- no tails, long tails) and how it ATTACHES (velcro, clip, elastic, neck
-- loop, ties on). That let contradictory or redundant ticks through ("bow
-- tie" + "no tails": a bow tie has no tails anyway). Now a bow has at most
-- one shape (its own column) and any number of attachments (the old list,
-- renamed).
--
-- Plain ALTER TABLE statements: no rebuild, so no child table is touched.

-- At most one shape. Empty = not said.
ALTER TABLE accessories ADD COLUMN shape TEXT
    CHECK (shape IS NULL OR shape IN ('bow_tie', 'no_tails', 'long_tails'));

-- Move the shape word out of the list. If more than one was ticked, keep the
-- most specific: a bow tie (which implies no tails), then long tails.
UPDATE accessories SET shape = (
    SELECT value FROM json_each(accessories.styles)
    WHERE value IN ('bow_tie', 'no_tails', 'long_tails')
    ORDER BY CASE value WHEN 'bow_tie' THEN 0 WHEN 'long_tails' THEN 1 ELSE 2 END
    LIMIT 1
);

-- What's left is how it attaches, in the same order as before.
UPDATE accessories SET styles = (
    SELECT json_group_array(value) FROM (
        SELECT value FROM json_each(accessories.styles)
        WHERE value NOT IN ('bow_tie', 'no_tails', 'long_tails')
        ORDER BY key
    )
);

-- RENAME COLUMN also updates the column's CHECK constraint.
ALTER TABLE accessories RENAME COLUMN styles TO attachments;
