-- Migration 0018: a bow's shape is just "tails or no tails".
--
-- Every bow is pinched in the middle; the only visible difference is the
-- tails. Katiana calls a bow without tails a bow tie and one with tails a
-- sailor bow, so 0017's three shapes become two:
--   bow_tie, no_tails -> bow_tie
--   long_tails        -> sailor_bow
-- Shape only means something for bows, so other kinds lose theirs (none had
-- one when this was written).
--
-- SQLite can't change a column's CHECK in place, and rebuilding the whole
-- accessories table would mean saving and restoring every child table. So:
-- add a new column with the new CHECK, copy, drop the old one (allowed: its
-- only CHECK is its own), and give the new one the old name.

ALTER TABLE accessories ADD COLUMN bow_shape TEXT
    CHECK (bow_shape IS NULL OR bow_shape IN ('bow_tie', 'sailor_bow'));

UPDATE accessories SET bow_shape = CASE
        WHEN shape IN ('bow_tie', 'no_tails') THEN 'bow_tie'
        WHEN shape = 'long_tails' THEN 'sailor_bow'
    END
    WHERE kind = 'bow';

ALTER TABLE accessories DROP COLUMN shape;
ALTER TABLE accessories RENAME COLUMN bow_shape TO shape;
