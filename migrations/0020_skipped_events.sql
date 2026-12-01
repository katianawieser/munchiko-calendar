-- Migration 0020: events skipped in the calendar's nudge (M17b).
--
-- The calendar points out upcoming events with nothing planned. "Skip" means
-- "not posting for this one", and stops the nudge for it. Events are stored
-- per year (holiday rows have a holiday_year), so skipping this year's
-- Christmas doesn't skip next year's. Deleting the event deletes the skip.

CREATE TABLE skipped_events (
    event_id INTEGER PRIMARY KEY REFERENCES events (id) ON DELETE CASCADE
) STRICT;
