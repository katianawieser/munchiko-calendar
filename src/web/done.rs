//! "Done" buttons for prep tasks, on the calendar's to-do box and on post
//! and series timelines. A task isn't stored anywhere: it's worked out from
//! the accessory or fabric it's about. So "done" means changing that item
//! (the bow is Ready, the fabric is in the stash), and the planner then
//! simply stops producing the task.
//!
//! The buttons post to the item's own routes (`/accessories/{id}/status`,
//! `/fabrics/{id}/stock`) with a `back` address to return to. The backdrop
//! and the shoot are recorded on the post (or the series sharing them):
//! `/posts/{id}/setup/shoot`, `/series/{id}/setup/backdrop`.

use crate::models::{Setup, SetupOwner};
use crate::planner::{PlanTask, TaskKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoneButton {
    pub action: String,
    /// The one form field the route needs, e.g. `status` = `ready`.
    pub field: &'static str,
    pub value: &'static str,
    pub label: &'static str,
}

/// The button for `task`, if finishing it is something the app records.
/// Publishing isn't tracked (a post whose day has passed counts as done).
pub fn for_task(task: &PlanTask) -> Option<DoneButton> {
    let ready = |label| {
        task.accessory_id.map(|id| DoneButton {
            action: format!("/accessories/{}/status", id.0),
            field: "status",
            value: "ready",
            label,
        })
    };
    match task.kind {
        TaskKind::MakeAccessory => ready("✓ Made it"),
        TaskKind::OrderAccessory => ready("✓ It arrived"),
        TaskKind::BuyFabric => task.fabric_id.map(|id| DoneButton {
            action: format!("/fabrics/{}/stock", id.0),
            // Set, not toggle: clicking twice (or from an old tab) can't
            // put it back on the shopping list.
            field: "in_stock",
            value: "1",
            label: "✓ Bought it",
        }),
        TaskKind::BuildBackdrop => task.setup.map(|owner| DoneButton {
            action: setup_action(owner, "backdrop"),
            field: "done",
            value: "1",
            label: "✓ Backdrop ready",
        }),
        TaskKind::PhotoShoot => task.setup.map(|owner| DoneButton {
            action: setup_action(owner, "shoot"),
            field: "done",
            value: "1",
            label: "✓ Shot it",
        }),
        TaskKind::Publish => None,
    }
}

/// Where a post's (or series') backdrop or shoot is marked done or undone.
pub fn setup_action(owner: SetupOwner, step: &str) -> String {
    match owner {
        SetupOwner::Post(id) => format!("/posts/{}/setup/{step}", id.0),
        SetupOwner::Series(id) => format!("/series/{}/setup/{step}", id.0),
    }
}

/// What a post or series page says about its setup: what's done (each with
/// an Undo) and buttons to mark the rest done now, even ahead of the plan.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SetupView {
    pub lines: Vec<SetupLine>,
    pub buttons: Vec<DoneButton>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupLine {
    /// "✓ Photo shoot done Fri Nov 20"
    pub text: String,
    /// Where Undo posts (`done=0`), if it can be undone here.
    pub undo: Option<String>,
}

pub fn setup_view(setup: &Setup, owner: SetupOwner) -> SetupView {
    let date = |d: chrono::NaiveDate| d.format("%a %b %-d").to_string();
    let mut view = SetupView::default();
    if setup.existing_photos {
        view.lines.push(SetupLine {
            text: "📷 Uses photos from before: no backdrop or shoot needed.".into(),
            undo: None, // changed in the form
        });
        return view;
    }
    if let Some(day) = setup.shot_on {
        view.lines.push(SetupLine {
            text: format!("✓ Photo shoot done {}", date(day)),
            undo: Some(setup_action(owner, "shoot")),
        });
        return view;
    }
    match setup.backdrop_ready_on {
        Some(day) => view.lines.push(SetupLine {
            text: format!("✓ Backdrop ready since {}", date(day)),
            undo: Some(setup_action(owner, "backdrop")),
        }),
        None => view.buttons.push(DoneButton {
            action: setup_action(owner, "backdrop"),
            field: "done",
            value: "1",
            label: "✓ Backdrop ready",
        }),
    }
    view.buttons.push(DoneButton {
        action: setup_action(owner, "shoot"),
        field: "done",
        value: "1",
        label: "✓ Shot it",
    });
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AccessoryId, FabricId};
    use chrono::NaiveDate;

    fn task(kind: TaskKind) -> PlanTask {
        let day = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
        PlanTask {
            kind,
            title: "x".into(),
            start: day,
            due: day,
            accessory_id: Some(AccessoryId(4)),
            fabric_id: Some(FabricId(7)),
            setup: Default::default(),
        }
    }

    #[test]
    fn only_tracked_tasks_get_a_button() {
        let make = for_task(&task(TaskKind::MakeAccessory)).unwrap();
        assert_eq!(make.action, "/accessories/4/status");
        assert_eq!((make.field, make.value), ("status", "ready"));
        assert_eq!(
            for_task(&task(TaskKind::OrderAccessory)).unwrap().label,
            "✓ It arrived"
        );
        let buy = for_task(&task(TaskKind::BuyFabric)).unwrap();
        assert_eq!(buy.action, "/fabrics/7/stock");
        assert_eq!((buy.field, buy.value), ("in_stock", "1"));
        // Publishing isn't recorded.
        assert_eq!(for_task(&task(TaskKind::Publish)), None);
    }

    #[test]
    fn the_backdrop_and_shoot_are_recorded_on_their_post_or_series() {
        use crate::models::{PostPlanId, SeriesId};
        let mut shoot = task(TaskKind::PhotoShoot);
        shoot.setup = Some(SetupOwner::Post(PostPlanId(3)));
        let button = for_task(&shoot).unwrap();
        assert_eq!(button.action, "/posts/3/setup/shoot");
        assert_eq!(
            (button.field, button.value, button.label),
            ("done", "1", "✓ Shot it")
        );

        let mut backdrop = task(TaskKind::BuildBackdrop);
        backdrop.setup = Some(SetupOwner::Series(SeriesId(2)));
        let button = for_task(&backdrop).unwrap();
        assert_eq!(button.action, "/series/2/setup/backdrop");
        assert_eq!(button.label, "✓ Backdrop ready");

        // Without an owner there's nowhere to record it.
        assert_eq!(for_task(&task(TaskKind::PhotoShoot)), None);
    }

    #[test]
    fn the_setup_says_what_is_done_and_offers_the_rest() {
        use crate::models::PostPlanId;
        let owner = SetupOwner::Post(PostPlanId(3));
        let day = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let labels = |v: &SetupView| v.buttons.iter().map(|b| b.label).collect::<Vec<_>>();

        let fresh = setup_view(&Setup::default(), owner);
        assert!(fresh.lines.is_empty());
        assert_eq!(labels(&fresh), ["✓ Backdrop ready", "✓ Shot it"]);

        let backdrop = setup_view(
            &Setup {
                backdrop_ready_on: Some(day),
                ..Setup::default()
            },
            owner,
        );
        assert_eq!(backdrop.lines[0].text, "✓ Backdrop ready since Fri Nov 20");
        assert_eq!(
            backdrop.lines[0].undo.as_deref(),
            Some("/posts/3/setup/backdrop")
        );
        assert_eq!(labels(&backdrop), ["✓ Shot it"]);

        // Once shot, the backdrop doesn't matter any more.
        let shot = setup_view(
            &Setup {
                backdrop_ready_on: Some(day),
                shot_on: Some(day),
                ..Setup::default()
            },
            owner,
        );
        assert_eq!(shot.lines.len(), 1);
        assert_eq!(shot.lines[0].text, "✓ Photo shoot done Fri Nov 20");
        assert!(shot.buttons.is_empty());

        let throwback = setup_view(
            &Setup {
                existing_photos: true,
                ..Setup::default()
            },
            owner,
        );
        assert_eq!(throwback.lines[0].undo, None);
        assert!(throwback.buttons.is_empty());
    }
}
