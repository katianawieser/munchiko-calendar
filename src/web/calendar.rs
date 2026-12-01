//! The calendar page: a month grid with holidays and prep tasks, and a box
//! above it saying what needs doing today.

use std::collections::HashSet;

use askama::Template;
use axum::extract::{Path, State};
use axum::response::Html;
use chrono::Datelike;

use super::month::{self, Agenda, MonthView, PlannedPost};
use super::nudge::{self, Nudge};
use super::{AppError, AppState, load_posts, render};
use crate::planner::PlanError;
use crate::suggest;

#[derive(Template)]
#[template(path = "calendar.html")]
struct CalendarPage {
    view: MonthView,
    agenda: Agenda,
    /// This page, for the "Done" buttons to come back to.
    back: String,
    /// Posts that couldn't be planned, e.g. "Halloween: accessory #4 is missing".
    problems: Vec<String>,
    /// Coming up soon with nothing planned (see [`nudge`]).
    nudges: Vec<Nudge>,
}

/// `/`: the current month.
pub async fn this_month(State(state): State<AppState>) -> Result<Html<String>, AppError> {
    let today = state.today();
    render_month(&state, today.year(), today.month()).await
}

/// `/calendar/{year}/{month}`
pub async fn month(
    State(state): State<AppState>,
    Path((year, month)): Path<(i32, u32)>,
) -> Result<Html<String>, AppError> {
    render_month(&state, year, month).await
}

async fn render_month(state: &AppState, year: i32, month: u32) -> Result<Html<String>, AppError> {
    let (grid_start, grid_end) = month::grid_range(year, month).ok_or(AppError::NotFound)?;
    let today = state.today();

    let events = state.db.list_events_between(grid_start, grid_end).await?;
    let (posts, _accessories) = load_posts(state).await?;

    let mut planned = Vec::new();
    let mut problems = Vec::new();
    let mut series_shown = HashSet::new();
    for post in &posts {
        // A series shares one timeline: draw it once, under the series' name.
        let series = post.series.as_ref().map(|info| &info.series);
        if let Some(series) = series {
            if post.timeline.is_ok() && !series_shown.insert(series.id) {
                continue;
            }
        }
        match &post.timeline {
            Ok(timeline) => planned.push(PlannedPost {
                id: post.plan.id,
                series: series.map(|s| s.id),
                post_name: series.map_or(&post.name, |s| &s.title),
                timeline,
            }),
            // Ideas have no dates, so there's nothing to put on a calendar.
            Err(PlanError::NotScheduled) => {}
            Err(e) => problems.push(format!("{}: {e}", post.name)),
        }
    }

    let view =
        month::month_view(year, month, today, &events, &planned).ok_or(AppError::NotFound)?;
    let agenda = month::agenda(today, &planned);

    // The nudge is about today, whichever month is shown.
    let window = nudge::window_days(suggest::days_for_new_bow(&state.lead_times, false));
    let soon = state
        .db
        .list_events_between(today, today + chrono::Duration::days(window))
        .await?;
    let plans: Vec<_> = posts.iter().map(|p| p.plan.clone()).collect();
    let skipped: HashSet<_> = state.db.skipped_events().await?.into_iter().collect();
    let nudges = nudge::unplanned(
        &soon,
        &plans,
        &skipped,
        today,
        window,
        suggest::days_for_new_bow(&state.lead_times, true),
    );
    let back = if (year, month) == (today.year(), today.month()) {
        "/".to_string()
    } else {
        format!("/calendar/{year}/{month}")
    };
    render(CalendarPage {
        view,
        agenda,
        back,
        problems,
        nudges,
    })
}
