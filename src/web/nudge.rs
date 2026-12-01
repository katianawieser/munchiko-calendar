//! The calendar's "Coming up, nothing planned" box (M17b): events close
//! enough that a new handmade bow would soon be too late, with no post
//! planned for them yet.
//!
//! How close is worked out by the planner, not a fixed number of days: a new
//! bow from fabric still to buy needs `days_for_new_bow(lead, false)` days
//! (10 with the default lead times), and the box shows events that are within
//! that plus [`DECIDE_DAYS`], so there's a week to decide before the last
//! start date. Each event says when a new bow from fabric in the stash would
//! have to be started, or that it's too late for one (plan with what you
//! have). Events can be skipped for the year; a skip is remembered.
//!
//! Pure: takes events, plans and skips, returns what to show. Unit tested.

use std::collections::HashSet;

use chrono::{Duration, NaiveDate};

use crate::models::{Event, EventId, PostPlan};

/// Days, on top of what a new bow needs, to decide whether to post at all.
pub const DECIDE_DAYS: i64 = 7;

/// One event in the box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nudge {
    pub id: EventId,
    pub name: String,
    /// The event's page.
    pub href: String,
    /// "Plan a post" for it.
    pub plan_href: String,
    /// "Fri Dec 25"
    pub when: String,
    /// "in 12 days", "tomorrow", "today"
    pub away: String,
    /// When a new bow from fabric in the stash would have to be started
    /// ("Sun Dec 13"); `None` once that's passed.
    pub start_by: Option<String>,
}

/// How many days ahead the box looks: a new bow from fabric to buy, plus a
/// week to decide. `new_bow_days` comes from `suggest::days_for_new_bow`.
pub fn window_days(new_bow_days_to_buy: i64) -> i64 {
    new_bow_days_to_buy + DECIDE_DAYS
}

/// Events starting from `today` up to `window` days ahead that have no post
/// (scheduled or idea) and weren't skipped, soonest first.
/// `new_bow_days_in_stock` gives each one's start-by date for a new bow.
pub fn unplanned(
    events: &[Event],
    plans: &[PostPlan],
    skipped: &HashSet<EventId>,
    today: NaiveDate,
    window: i64,
    new_bow_days_in_stock: i64,
) -> Vec<Nudge> {
    let planned: HashSet<EventId> = plans.iter().filter_map(|p| p.event_id).collect();
    let last = today + Duration::days(window);
    let mut found: Vec<&Event> = events
        .iter()
        .filter(|e| e.start >= today && e.start <= last)
        .filter(|e| !planned.contains(&e.id) && !skipped.contains(&e.id))
        .collect();
    found.sort_by(|a, b| (a.start, &a.name).cmp(&(b.start, &b.name)));
    found
        .into_iter()
        .map(|e| {
            let start_by = e.start - Duration::days(new_bow_days_in_stock);
            Nudge {
                id: e.id,
                name: e.name.clone(),
                href: format!("/events/{}", e.id.0),
                plan_href: format!("/posts/new?event={}", e.id.0),
                when: e.start.format("%a %b %-d").to_string(),
                away: away((e.start - today).num_days()),
                start_by: (start_by >= today).then(|| start_by.format("%a %b %-d").to_string()),
            }
        })
        .collect()
}

fn away(days: i64) -> String {
    match days {
        0 => "today".into(),
        1 => "tomorrow".into(),
        n => format!("in {n} days"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{EventKind, PostPlanId};

    fn d(m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, day).unwrap()
    }

    fn event(id: i64, name: &str, start: NaiveDate) -> Event {
        Event {
            id: EventId(id),
            name: name.into(),
            description: String::new(),
            kind: EventKind::Holiday,
            start,
            end: None,
            keywords: vec![],
            from_holidays_file: true,
        }
    }

    fn plan_for(event: i64, date: Option<NaiveDate>) -> PostPlan {
        PostPlan {
            id: PostPlanId(event * 10),
            title: String::new(),
            event_id: Some(EventId(event)),
            post_date: date,
            series_id: None,
            looks: vec![],
            outfits: vec![],
            backdrop: String::new(),
            notes: String::new(),
            setup: Default::default(),
        }
    }

    #[test]
    fn the_window_is_a_new_bow_plus_a_week() {
        assert_eq!(window_days(10), 17);
    }

    #[test]
    fn only_unplanned_unskipped_events_inside_the_window() {
        let today = d(12, 1);
        let events = [
            event(1, "Christmas", d(12, 25)),        // 24 days: too far
            event(2, "Hanukkah", d(12, 4)),          // has a post
            event(3, "Ugly Sweater Day", d(12, 18)), // 17 days: last day in
            event(4, "Cookie Day", d(12, 4)),        // skipped
            event(5, "Gingerbread Day", d(12, 12)),  // an idea counts as planned
            event(6, "World AIDS Day", d(12, 1)),    // today
            event(7, "Thanksgiving", d(11, 26)),     // already past
        ];
        let plans = [plan_for(2, Some(d(12, 4))), plan_for(5, None)];
        let skipped = HashSet::from([EventId(4)]);
        let found = unplanned(&events, &plans, &skipped, today, 17, 7);
        let names: Vec<&str> = found.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(
            names,
            ["World AIDS Day", "Ugly Sweater Day"],
            "soonest first"
        );
    }

    #[test]
    fn each_says_when_a_new_bow_would_have_to_start() {
        let today = d(12, 1);
        let events = [
            event(3, "Ugly Sweater Day", d(12, 18)),
            event(6, "Pie Day", d(12, 5)),
        ];
        let found = unplanned(&events, &[], &HashSet::new(), today, 17, 7);
        assert_eq!(
            found[0],
            Nudge {
                id: EventId(6),
                name: "Pie Day".into(),
                href: "/events/6".into(),
                plan_href: "/posts/new?event=6".into(),
                when: "Sat Dec 5".into(),
                away: "in 4 days".into(),
                start_by: None, // Nov 28 has passed: too late for a new bow
            }
        );
        assert_eq!(found[1].start_by.as_deref(), Some("Fri Dec 11"));
        assert_eq!(away(0), "today");
        assert_eq!(away(1), "tomorrow");
    }
}
