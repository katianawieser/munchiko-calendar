-- Migration 0021: how far a post's setup has got (M18a).
--
-- Before, the backdrop and photo shoot were only planned, never recorded,
-- so a shoot done early (Thanksgiving) stayed on the to-do list, and a
-- throwback post asked for a backdrop and a shoot it would never have.
-- Now a post (or, for its posts, a series) records:
--   existing_photos    1 = uses photos taken before (a throwback): no
--                      backdrop, no shoot, nothing to get ready to wear
--   backdrop_ready_on  the day the backdrop was marked ready
--   shot_on            the day the photo shoot was marked done
-- The planner leaves out what's done. Plain ADD COLUMNs: no rebuild, so no
-- child table is touched. Existing posts start with nothing recorded.

ALTER TABLE post_plans ADD COLUMN existing_photos INTEGER NOT NULL DEFAULT 0
    CHECK (existing_photos IN (0, 1));
ALTER TABLE post_plans ADD COLUMN backdrop_ready_on TEXT
    CHECK (backdrop_ready_on IS NULL OR backdrop_ready_on = date(backdrop_ready_on));
ALTER TABLE post_plans ADD COLUMN shot_on TEXT
    CHECK (shot_on IS NULL OR shot_on = date(shot_on));

ALTER TABLE series ADD COLUMN existing_photos INTEGER NOT NULL DEFAULT 0
    CHECK (existing_photos IN (0, 1));
ALTER TABLE series ADD COLUMN backdrop_ready_on TEXT
    CHECK (backdrop_ready_on IS NULL OR backdrop_ready_on = date(backdrop_ready_on));
ALTER TABLE series ADD COLUMN shot_on TEXT
    CHECK (shot_on IS NULL OR shot_on = date(shot_on));
