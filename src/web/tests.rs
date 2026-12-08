//! Web tests: build the whole app on an in-memory database and send it
//! requests directly (no real server or network), then check the HTML.
//! "Today" is pinned to Oct 5, 2026 so the output never depends on the date.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use chrono::NaiveDate;
use tempfile::TempDir;
use tower::ServiceExt;

use super::{AppState, router};
use crate::db::{NewEvent, Repository};
use crate::models::{Attachment, EventKind, PostPlanId, Shape, Size};
use std::sync::LazyLock;

use image::ImageFormat;

use crate::photos::convert::PhotoConverter;
use crate::photos::process::{self, tests::sample};
use crate::photos::{ImageType, PhotoStore};
use crate::{demo, holidays};

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).unwrap()
}

/// The app with the built-in holidays and the Halloween example, as it looks
/// on `today`. Its photo folder doesn't exist; tests that upload use
/// [`setup_with_photos`].
async fn setup(today: NaiveDate) -> (Router, Repository, PostPlanId) {
    let (app, db, post) = setup_in(today, PhotoStore::new("/nonexistent/photos")).await;
    (app, db, post)
}

/// Like [`setup`], with a real (temporary) photo folder. Keep the returned
/// `TempDir` alive for the test: the folder is deleted when it's dropped.
async fn setup_with_photos(today: NaiveDate) -> (Router, Repository, PostPlanId, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (app, db, post) = setup_in(today, PhotoStore::new(dir.path())).await;
    (app, db, post, dir)
}

async fn setup_in(today: NaiveDate, photos: PhotoStore) -> (Router, Repository, PostPlanId) {
    let db = Repository::in_memory().await.unwrap();
    let rules = holidays::parse(holidays::BUILT_IN).unwrap();
    db.sync_holidays(&rules, 2026..=2027).await.unwrap();
    let post = demo::seed_halloween(&db, 2026).await.unwrap();

    let mut state = AppState::new(db.clone(), photos);
    state.today_override = Some(today);
    (router(state), db, post)
}

async fn get(app: &Router, uri: &str) -> (StatusCode, String) {
    let request = Request::get(uri).body(Body::empty()).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn home_page_shows_this_month_with_holidays_and_tasks() {
    let (app, _, post) = setup(d(2026, 10, 5)).await;
    let (status, html) = get(&app, "/").await;

    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("October 2026"));
    assert!(html.contains("Mochi"), "Mochi's birthday is on Oct 15");
    assert!(html.contains("🎉 Halloween"));
    assert!(html.contains("Make Pumpkin bow"));
    assert!(html.contains(&format!("href=\"/posts/{}\"", post.0)));
    // Nothing is due on Oct 5; the first task (ordering the scarf) is Oct 20.
    assert!(html.contains("Nothing due today"));
    assert!(html.contains("starts in 15d (Oct 20)"));
}

#[tokio::test]
async fn calendar_pages_move_between_months() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let (status, html) = get(&app, "/calendar/2026/11").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("November 2026"));
    assert!(html.contains("Thanksgiving"));
    assert!(html.contains("href=\"/calendar/2026/10\""));
    assert!(html.contains("href=\"/calendar/2026/12\""));
}

#[tokio::test]
async fn overdue_work_is_flagged_on_the_calendar() {
    // Oct 29: the bows were due Oct 27, so they're 2 days late.
    let (app, _, _) = setup(d(2026, 10, 29)).await;
    let (_, html) = get(&app, "/").await;
    assert!(html.contains("To do today"));
    assert!(html.contains("2d late"));
    assert!(html.contains("entry task-make overdue"));
}

#[tokio::test]
async fn post_page_shows_the_timeline() {
    let (app, _, post) = setup(d(2026, 10, 5)).await;
    let (status, html) = get(&app, &format!("/posts/{}", post.0)).await;

    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Halloween post"));
    assert!(html.contains("On track: 15 days before prep starts"));
    assert!(html.contains("Pumpkin bow, Ghost scarf"), "Mochi's look");
    assert!(html.contains("Buy fabric: Orange velvet"));
    assert!(html.contains("hay bales and mini pumpkins"));
}

#[tokio::test]
async fn posts_list_moves_finished_posts_to_the_past() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let (_, html) = get(&app, "/posts").await;
    assert!(html.contains("On track"));
    assert!(!html.contains("Past posts"));

    let (app, _, _) = setup(d(2026, 11, 5)).await;
    let (_, html) = get(&app, "/posts").await;
    assert!(html.contains("Past posts"));
    assert!(html.contains("Published"));
}

#[tokio::test]
async fn unknown_things_are_404s() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    for uri in ["/posts/999", "/calendar/2026/13", "/no/such/page"] {
        let (status, html) = get(&app, uri).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        assert!(
            html.contains("Not found"),
            "{uri} should show the error page"
        );
    }
    // Not a number at all: Axum rejects it before our code runs.
    let (status, _) = get(&app, "/posts/abc").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn names_are_escaped_not_run_as_html() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    db.create_event(&NewEvent {
        name: "<script>alert('hi')</script>".into(),
        description: String::new(),
        kind: EventKind::Outing,
        start: d(2026, 10, 10),
        end: None,
        keywords: vec![],
    })
    .await
    .unwrap();

    let (_, html) = get(&app, "/").await;
    assert!(!html.contains("<script>alert"));
    // Askama writes < and > as the numeric codes &#60; and &#62;.
    assert!(html.contains("&#60;script&#62;"));
}

#[tokio::test]
async fn static_files_are_served_with_their_types() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    for (uri, content_type) in [
        ("/static/pico.min.css", "text/css; charset=utf-8"),
        ("/static/style.css", "text/css; charset=utf-8"),
        ("/static/colors.js", "text/javascript; charset=utf-8"),
        ("/static/outfits.js", "text/javascript; charset=utf-8"),
        ("/static/page.js", "text/javascript; charset=utf-8"),
        ("/static/photos.js", "text/javascript; charset=utf-8"),
    ] {
        let response = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], content_type);
    }
}

// ---------------------------------------------------------------------------
// Forms (M4b). The Halloween example has fabrics 1 = Orange velvet and
// 2 = Black satin, and accessories 1 = Pumpkin bow, 2 = Bat bow (a matching
// set) and 3 = Ghost scarf, all used by the Halloween post.
// ---------------------------------------------------------------------------

/// What came back from a form submission.
struct Reply {
    status: StatusCode,
    /// Where a redirect points, if it was one.
    location: Option<String>,
    html: String,
}

async fn post_with(app: &Router, uri: &str, body: &str, headers: &[(&str, &str)]) -> Reply {
    let mut request =
        Request::post(uri).header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Reply {
        status,
        location,
        html: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

/// A form posted from one of our own pages.
async fn post(app: &Router, uri: &str, body: &str) -> Reply {
    post_with(app, uri, body, &[("sec-fetch-site", "same-origin")]).await
}

use crate::models::{
    AccessoryId, AccessoryStatus, Color, FabricId, FabricRole, PhotoOwner, Source,
};

#[tokio::test]
async fn adding_a_fabric_redirects_to_the_list() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/fabrics",
        "name=Gold+lame&description=&color_hex=%23D4AF37&color_name=Gold\
         &color_hex=&color_name=Yellow&color_hex=&color_name=\
         &keywords=New+Year&in_stock=on&pairs=2",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.location.as_deref(), Some("/fabrics"));

    let gold = db.get_fabric(FabricId(3)).await.unwrap();
    // The picked shade is stored lowercase; the blank last row is skipped.
    assert_eq!(
        gold.colors,
        vec![Color::with_hex("gold", "#d4af37"), "yellow".into()]
    );
    assert_eq!(gold.pairings, vec![FabricId(2)]);
    assert!(
        db.get_fabric(FabricId(2))
            .await
            .unwrap()
            .pairings
            .contains(&gold.id),
        "two-way"
    );

    let (_, html) = get(&app, "/fabrics").await;
    assert!(html.contains("Gold lame"));
    assert!(html.contains("Shopping list"));
    assert!(
        html.contains("class=\"swatch\" style=\"background: #d4af37\""),
        "the list shows the swatch"
    );
}

#[tokio::test]
async fn a_swatch_without_a_name_is_explained() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/fabrics",
        "name=Mystery&color_hex=%23F4C2C2&color_name=",
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("Every swatch needs a name"));
}

#[tokio::test]
async fn a_fabric_form_mistake_keeps_what_was_typed() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/fabrics",
        "name=+&color_hex=%23008080&color_name=teal&pairs=1",
    )
    .await;

    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("Give the fabric a name."));
    assert!(
        reply.html.contains("value=\"teal\""),
        "typed colors are kept"
    );
    assert!(
        reply.html.contains("name=\"color_hex\" value=\"#008080\""),
        "picked swatches are kept"
    );
    assert!(
        reply.html.contains("value=\"1\" checked"),
        "ticked pairing is kept"
    );
    assert_eq!(db.list_fabrics().await.unwrap().len(), 2, "nothing saved");
}

#[tokio::test]
async fn editing_a_fabric_saves_details_and_pairings() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let (status, html) = get(&app, "/fabrics/1").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Edit Orange velvet"));
    // In use, so the delete button is replaced by what's in the way.
    assert!(html.contains("used by <a href=\"/accessories/1\">Pumpkin bow</a>"));
    assert!(!html.contains("Delete fabric"));

    // Untick the pairing with black satin and rename.
    let reply = post(
        &app,
        "/fabrics/1",
        "name=Pumpkin+velvet&colors=orange&keywords=",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let velvet = db.get_fabric(FabricId(1)).await.unwrap();
    assert_eq!(velvet.name, "Pumpkin velvet");
    assert!(velvet.pairings.is_empty());
    assert!(!velvet.in_stock, "unticked checkbox means not in stock");
    assert!(
        db.get_fabric(FabricId(2))
            .await
            .unwrap()
            .pairings
            .is_empty()
    );
}

#[tokio::test]
async fn stock_button_moves_fabric_between_lists() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    assert!(!db.get_fabric(FabricId(1)).await.unwrap().in_stock);
    let reply = post(&app, "/fabrics/1/stock", "").await;
    assert_eq!(reply.location.as_deref(), Some("/fabrics"));
    assert!(db.get_fabric(FabricId(1)).await.unwrap().in_stock);
}

#[tokio::test]
async fn deleting_a_fabric_in_use_explains_why_not() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let reply = post(&app, "/fabrics/2/delete", "").await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert!(reply.html.contains("Black satin is still in use"));
    // The whole chain: fabric ← both bows ← the Halloween post, which is
    // the place to start (listed once even though it blocks both bows).
    assert!(
        reply
            .html
            .contains("used by <a href=\"/accessories/2\">Bat bow</a>")
    );
    assert!(
        reply
            .html
            .contains("used by <a href=\"/accessories/1\">Pumpkin bow</a>")
    );
    assert!(
        reply
            .html
            .contains("which is in <a href=\"/posts/1\">Halloween post (Oct 31)</a>")
    );
    let start_here = reply.html.split("Start here:").nth(1).unwrap();
    assert_eq!(start_here.matches("href=\"/posts/1\"").count(), 1);

    let spare = db
        .create_fabric(&crate::db::NewFabric {
            name: "Spare tulle".into(),
            description: String::new(),
            colors: vec![],
            keywords: vec![],
            in_stock: true,
        })
        .await
        .unwrap();
    let reply = post(&app, &format!("/fabrics/{}/delete", spare.0), "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(db.get_fabric(spare).await.is_err());
}

#[tokio::test]
async fn adding_an_accessory_with_fabrics_and_a_partner() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/accessories",
        "kind=bow&status=idea&name=Candy+corn+bow&description=&color_hex=&color_name=orange\
         &color_hex=&color_name=white&main_fabric=Orange+velvet&middle_fabric=&accent_fabric=Black+satin&source=bought&brand=Etsy\
         &make_days=&partner=Ghost+scarf",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    let candy = db.get_accessory(AccessoryId(4)).await.unwrap();
    let roles: Vec<(i64, FabricRole)> = candy
        .fabrics
        .iter()
        .map(|u| (u.fabric_id.0, u.role))
        .collect();
    assert_eq!(roles, vec![(1, FabricRole::Main), (2, FabricRole::Accent)]);
    assert_eq!(
        candy.source,
        Source::Bought {
            brand: Some("Etsy".into())
        }
    );
    assert_eq!(candy.pair_id, Some(AccessoryId(3)));
    assert_eq!(
        db.get_accessory(AccessoryId(3)).await.unwrap().pair_id,
        Some(candy.id)
    );
}

#[tokio::test]
async fn editing_an_accessory_can_unpair_it() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let (_, html) = get(&app, "/accessories/1").await;
    assert!(html.contains("Edit Pumpkin bow"));
    assert!(
        html.contains("name=\"partner\" value=\"Bat bow\" list=\"accessory-names\""),
        "current partner"
    );

    let reply = post(
        &app,
        "/accessories/1",
        "kind=bow&status=in_progress&name=Pumpkin+bow&color_hex=&color_name=orange&main_fabric=Orange+velvet\
         &middle_fabric=Black+satin&accent_fabric=&source=handmade&brand=&make_days=5&partner=",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let pumpkin = db.get_accessory(AccessoryId(1)).await.unwrap();
    assert_eq!(pumpkin.status, AccessoryStatus::InProgress);
    assert_eq!(pumpkin.make_days, Some(5));
    assert_eq!(pumpkin.pair_id, None);
    assert_eq!(
        db.get_accessory(AccessoryId(2)).await.unwrap().pair_id,
        None
    );
}

#[tokio::test]
async fn accessory_form_mistakes_are_explained() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/accessories/1",
        "kind=bow&status=idea&name=Pumpkin+bow&source=handmade&make_days=0&partner=Pumpkin+bow",
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        reply
            .html
            .contains("Days to make must be a whole number of 1 or more.")
    );
    assert!(reply.html.contains("can&#39;t be its own partner"));
}

#[tokio::test]
async fn status_button_moves_along_and_returns_to_the_filtered_list() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/accessories/3/status",
        "status=in_progress&back=%2Faccessories%3Fkind%3Dscarf",
    )
    .await;
    assert_eq!(reply.location.as_deref(), Some("/accessories?kind=scarf"));
    assert_eq!(
        db.get_accessory(AccessoryId(3)).await.unwrap().status,
        AccessoryStatus::InProgress
    );

    // A "back" address pointing anywhere else is ignored.
    let reply = post(
        &app,
        "/accessories/3/status",
        "status=ready&back=https%3A%2F%2Fevil.example",
    )
    .await;
    assert_eq!(reply.location.as_deref(), Some("/accessories"));

    let reply = post(&app, "/accessories/3/status", "status=finished").await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn accessory_list_filters_by_kind() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let (_, html) = get(&app, "/accessories?kind=scarf").await;
    assert!(html.contains("Ghost scarf"));
    assert!(!html.contains("Pumpkin bow"));
    assert!(html.contains("<option value=\"scarf\" selected>"));

    // Colors are dots in the table; the name is each chip's tooltip.
    let (_, html) = get(&app, "/accessories").await;
    assert!(html.contains("<td><span class=\"color-dots\"><span class=\"chip\" title=\""));
    // Fabrics without photos show as names, linked, main first; the role
    // is in the tooltip.
    let (_, html) = get(&app, "/accessories").await;
    assert!(html.contains(
        "<a href=\"/fabrics/1\" title=\"Orange velvet (main)\"><span class=\"chip fabric-name-chip\">Orange velvet</span></a>\
         <a href=\"/fabrics/2\" title=\"Black satin (middle)\">"
    ), "{html}");
}

#[tokio::test]
async fn accessory_in_a_planned_post_cannot_be_deleted() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let reply = post(&app, "/accessories/2/delete", "").await;
    assert_eq!(reply.status, StatusCode::CONFLICT);
    assert!(reply.html.contains("Bat bow is still in use"));
    assert!(
        reply
            .html
            .contains("in <a href=\"/posts/1\">Halloween post (Oct 31)</a>")
    );
}

#[tokio::test]
async fn unused_things_still_get_a_delete_button() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let trip = db
        .create_event(&NewEvent {
            name: "Vet visit".into(),
            description: String::new(),
            kind: EventKind::Outing,
            start: d(2026, 11, 2),
            end: None,
            keywords: vec![],
        })
        .await
        .unwrap();
    let (_, html) = get(&app, &format!("/events/{}/edit", trip.0)).await;
    assert!(html.contains("Delete event"));
    assert!(!html.contains("Can&#39;t delete"));
}

#[tokio::test]
async fn accessory_colors_can_come_from_its_fabrics() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // New accessories start with the switch on.
    let (_, html) = get(&app, "/accessories/new").await;
    assert!(html.contains("name=\"colors_from_fabrics\" role=\"switch\" checked"));

    // Orange velvet main + black satin accent, plus a white trim typed in.
    let reply = post(
        &app,
        "/accessories",
        "kind=bow&status=idea&name=Candy+corn+bow&colors_from_fabrics=on&color_hex=&color_name=White\
         &main_fabric=Orange+velvet&middle_fabric=&accent_fabric=Black+satin&source=handmade&partner=",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let candy = db.get_accessory(AccessoryId(4)).await.unwrap();
    assert!(candy.colors_from_fabrics);
    assert_eq!(
        candy.colors,
        vec!["white".into()],
        "only the extra color is stored"
    );

    let (_, html) = get(&app, "/accessories").await;
    let row = html
        .split("Candy corn bow")
        .nth(1)
        .unwrap()
        .split("</tr>")
        .next()
        .unwrap();
    assert!(row.contains(">orange<") && row.contains(">black<") && row.contains(">white<"));
}

#[tokio::test]
async fn forms_from_other_websites_are_refused() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;

    let reply = post_with(
        &app,
        "/fabrics/1/stock",
        "",
        &[("sec-fetch-site", "cross-site")],
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    // Another port on localhost is "same-site" but still not our page.
    let reply = post_with(
        &app,
        "/fabrics/1/stock",
        "",
        &[("sec-fetch-site", "same-site")],
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    // Older browsers without Sec-Fetch-Site: Origin must match Host.
    let reply = post_with(
        &app,
        "/fabrics/1/stock",
        "",
        &[
            ("origin", "https://evil.example"),
            ("host", "127.0.0.1:3000"),
        ],
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(
        !db.get_fabric(FabricId(1)).await.unwrap().in_stock,
        "nothing changed"
    );

    let reply = post_with(
        &app,
        "/fabrics/1/stock",
        "",
        &[
            ("origin", "http://127.0.0.1:3000"),
            ("host", "127.0.0.1:3000"),
        ],
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
}

// ---------------------------------------------------------------------------
// Events and post plans (M4c)
// ---------------------------------------------------------------------------

use crate::models::{EventId, Pet};

async fn halloween(db: &Repository) -> EventId {
    db.find_holiday("Halloween", 2026)
        .await
        .unwrap()
        .unwrap()
        .id
}

#[tokio::test]
async fn events_list_shows_upcoming_with_their_posts() {
    let (app, _, post) = setup(d(2026, 10, 5)).await;
    let (_, html) = get(&app, "/events").await;
    assert!(html.contains("Upcoming events"));
    assert!(html.contains("Halloween"));
    assert!(
        html.contains(&format!("href=\"/posts/{}\"", post.0)),
        "link to the planned post"
    );
    // Mochi's adoption day: Jan 11, 2026 is past, Jan 11, 2027 is upcoming.
    assert!(html.contains("Mon Jan 11, 2027"));
    assert!(!html.contains("Sun Jan 11, 2026"));

    let (_, html) = get(&app, "/events?show=past&kind=notable_day").await;
    assert!(html.contains("Sun Jan 11, 2026"));
    assert!(!html.contains("Halloween"));
}

#[tokio::test]
async fn holidays_are_read_only() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let id = halloween(&db).await.0;

    let (_, html) = get(&app, &format!("/events/{id}")).await;
    assert!(html.contains("data/holidays.toml"));
    assert!(!html.contains("Edit event"));

    let (status, _) = get(&app, &format!("/events/{id}/edit")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let reply = post(
        &app,
        &format!("/events/{id}"),
        "name=Spooky&kind=holiday&start=2026-10-30",
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(db.get_event(EventId(id)).await.unwrap().name, "Halloween");
}

#[tokio::test]
async fn your_own_events_can_be_added_edited_and_deleted() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/events",
        "name=Pumpkin+patch+trip&kind=outing&start=2026-10-17&end=2026-10-18&description=&keywords=Autumn",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let href = reply.location.unwrap();
    let id: i64 = href.trim_start_matches("/events/").parse().unwrap();

    let trip = db.get_event(EventId(id)).await.unwrap();
    assert_eq!(
        (trip.start, trip.end),
        (d(2026, 10, 17), Some(d(2026, 10, 18)))
    );
    assert_eq!(trip.keywords, vec!["autumn"]);
    let (_, html) = get(&app, "/").await;
    assert!(html.contains("🚗 Pumpkin patch trip"), "on the calendar");
    assert!(
        html.contains(&format!("href=\"/events/{id}\"")),
        "calendar links to it"
    );

    // Same start and end date is stored as a one-day event.
    let reply = post(
        &app,
        &href,
        "name=Pumpkin+patch&kind=outing&start=2026-10-17&end=2026-10-17",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(db.get_event(EventId(id)).await.unwrap().end, None);

    let reply = post(&app, &format!("{href}/delete"), "").await;
    assert_eq!(reply.location.as_deref(), Some("/events"));
    assert!(db.get_event(EventId(id)).await.is_err());
}

#[tokio::test]
async fn event_form_mistakes_are_explained() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/events",
        "name=Trip&kind=outing&start=2026-10-17&end=2026-10-10",
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        reply
            .html
            .contains("The end date can&#39;t be before the start date.")
    );
    assert!(
        reply.html.contains("value=\"2026-10-17\""),
        "typed date kept"
    );

    let reply = post(&app, "/events", "name=&kind=outing&start=").await;
    assert!(reply.html.contains("Give the event a name."));
    assert!(reply.html.contains("Choose the date it starts."));
}

#[tokio::test]
async fn planning_a_post_from_an_event() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let birthday = db
        .find_holiday("Mochi's Birthday", 2026)
        .await
        .unwrap()
        .unwrap();

    let (_, html) = get(&app, &format!("/posts/new?event={}", birthday.id.0)).await;
    assert!(html.contains("Plan a post for Mochi&#39;s Birthday"));
    assert!(html.contains(&format!("<option value=\"{}\" selected>", birthday.id.0)));
    assert!(
        html.contains("value=\"2026-10-15\""),
        "date defaults to the event"
    );

    // Mochi wears the pumpkin bow; Momo the bat bow. Date left empty.
    let body = format!(
        "event={}&post_date=&mochi=1&momo=2&backdrop=balloons&notes=",
        birthday.id.0
    );
    let reply = post(&app, "/posts", &body).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let href = reply.location.unwrap();
    let id: i64 = href.trim_start_matches("/posts/").parse().unwrap();

    let plan = db.get_post_plan(PostPlanId(id)).await.unwrap();
    assert_eq!(plan.post_date, Some(d(2026, 10, 15)));
    assert_eq!(
        plan.looks
            .iter()
            .map(|l| (l.pet, l.accessory_id.0))
            .collect::<Vec<_>>(),
        vec![(Pet::Mochi, 1), (Pet::Momo, 2)]
    );

    // The redirect lands on the timeline. The bows are needed by Oct 11,
    // so it's already tight.
    let (_, html) = get(&app, &href).await;
    assert!(html.contains("Mochi&#39;s Birthday"));
    assert!(html.contains("Make Pumpkin bow"));
}

#[tokio::test]
async fn post_form_needs_a_title_or_an_event() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let before = db.list_post_plans().await.unwrap().len();
    let reply = post(&app, "/posts", "title=&event=&when=date&post_date=&mochi=1").await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        reply
            .html
            .contains("Give the post a title, or choose an event.")
    );
    assert!(
        reply
            .html
            .contains("Choose a post date, or save it as an idea"),
        "no event means no event day to fall back on"
    );
    assert!(
        reply.html.contains("value=\"1\" checked"),
        "ticked look kept"
    );
    assert_eq!(db.list_post_plans().await.unwrap().len(), before);
}

#[tokio::test]
async fn editing_and_deleting_a_post() {
    let (app, db, post_id) = setup(d(2026, 10, 5)).await;
    let event = halloween(&db).await;

    let (_, html) = get(&app, &format!("/posts/{}/edit", post_id.0)).await;
    assert!(html.contains("Edit post"));
    assert!(
        html.contains("name=\"momo\" value=\"2\" checked"),
        "Momo's bat bow ticked"
    );

    // Drop the ghost scarf and post a day early.
    let body = format!(
        "event={}&post_date=2026-10-30&mochi=1&momo=2&backdrop=hay+bales&notes=",
        event.0
    );
    let reply = post(&app, &format!("/posts/{}", post_id.0), &body).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let plan = db.get_post_plan(post_id).await.unwrap();
    assert_eq!(plan.post_date, Some(d(2026, 10, 30)));
    assert_eq!(plan.looks.len(), 2);

    // The scarf is free now, so it can be deleted.
    let reply = post(&app, "/accessories/3/delete", "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    let reply = post(&app, &format!("/posts/{}/delete", post_id.0), "").await;
    assert_eq!(reply.location.as_deref(), Some("/posts"));
    assert!(db.get_post_plan(post_id).await.is_err());
}

// ---------------------------------------------------------------------------
// Suggestions (M5b)
// ---------------------------------------------------------------------------

/// The part of the page inside the ideas box.
fn ideas_box(html: &str) -> &str {
    let start = html.find("Ideas for").expect("page has an ideas box");
    let rest = &html[start..];
    &rest[..rest.find("</article>").unwrap()]
}

#[tokio::test]
async fn event_page_suggests_accessories_with_reasons() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let (_, html) = get(&app, &format!("/events/{}", halloween(&db).await.0)).await;
    let ideas = ideas_box(&html);

    // Best first: pumpkin bow (11 points), bat bow (9), ghost scarf (3).
    let pumpkin = ideas.find("Pumpkin bow").unwrap();
    let bat = ideas.find("Bat bow</a>").unwrap();
    let ghost = ideas.find("Ghost scarf").unwrap();
    assert!(pumpkin < bat && bat < ghost, "ranked by score");
    assert!(
        ideas.contains(
            "halloween, pumpkin, black (color), orange (color) · matching set with Bat bow"
        )
    );
    assert!(ideas.contains("href=\"/accessories/1\""));
}

#[tokio::test]
async fn post_form_shows_ideas_without_ticking_anything() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let event = halloween(&db).await.0;
    let (_, html) = get(&app, &format!("/posts/new?event={event}")).await;
    assert!(ideas_box(&html).contains("Pumpkin bow"));
    // The only things pre-selected are "On a date" and "A new photo shoot",
    // not a look.
    assert_eq!(
        html.matches("checked").count(),
        2,
        "suggestions are only suggestions"
    );
    assert!(html.contains("value=\"shoot\" checked"));
    assert!(html.contains("value=\"date\" checked"));

    // A plain new post with no event chosen has no ideas box yet.
    let (_, html) = get(&app, "/posts/new").await;
    assert!(!html.contains("Ideas for"));
}

#[tokio::test]
async fn editing_a_post_shows_ideas_for_its_event() {
    let (app, _, post_id) = setup(d(2026, 10, 5)).await;
    let (_, html) = get(&app, &format!("/posts/{}/edit", post_id.0)).await;
    assert!(html.contains("Ideas for Halloween"));
}

#[tokio::test]
async fn when_nothing_fits_fabrics_are_suggested_with_a_start_date() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    db.create_fabric(&crate::db::NewFabric {
        name: "Leaf print cotton".into(),
        description: String::new(),
        colors: vec!["green".into()],
        keywords: vec!["leaf".into()],
        in_stock: true,
    })
    .await
    .unwrap();
    let earth_day = db.find_holiday("Earth Day", 2027).await.unwrap().unwrap();

    let (_, html) = get(&app, &format!("/events/{}", earth_day.id.0)).await;
    let ideas = ideas_box(&html);
    assert!(ideas.contains("Nothing you own fits yet"));
    assert!(ideas.contains("Leaf print cotton"));
    assert!(ideas.contains("leaf, green (color)"));
    // Post Apr 22 → shoot Apr 19 → ready Apr 18 → a 4-day bow starts Apr 15.
    assert!(ideas.contains("Start by <strong>Thu Apr 15</strong>"));
}

// ---------------------------------------------------------------------------
// Photos (M6b, M6c)
// ---------------------------------------------------------------------------

/// A real (tiny) JPEG: uploads are decoded in full, so made-up bytes won't do.
static JPEG: LazyLock<Vec<u8>> = LazyLock::new(|| sample(32, 24, ImageFormat::Jpeg));

/// Send `files` the way a browser sends a file form ("multipart/form-data"):
/// each part is separated by a boundary line and says its field name.
async fn upload(app: &Router, uri: &str, files: &[&[u8]], headers: &[(&str, &str)]) -> Reply {
    const BOUNDARY: &str = "----munchiko-test-boundary";
    let mut body = Vec::new();
    for file in files {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"photo\"; \
                 filename=\"photo.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(file);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());

    let mut request = Request::post(uri).header(
        header::CONTENT_TYPE,
        format!("multipart/form-data; boundary={BOUNDARY}"),
    );
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Reply {
        status,
        location,
        html: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

const SAME_SITE: &[(&str, &str)] = &[("sec-fetch-site", "same-origin")];

#[tokio::test]
async fn an_uploaded_photo_is_saved_shown_and_served() {
    let (app, db, _, dir) = setup_with_photos(d(2026, 10, 5)).await;
    let reply = upload(&app, "/fabrics/1/photos", &[&JPEG], SAME_SITE).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(reply.location.as_deref(), Some("/fabrics/1"));

    // A record in the database, a file named after its id on disk.
    let photos = db
        .list_photos(PhotoOwner::Fabric(FabricId(1)))
        .await
        .unwrap();
    assert_eq!(photos.len(), 1);
    let id = photos[0].id.0;
    assert_eq!(
        std::fs::read(dir.path().join(format!("{id}.jpg"))).unwrap(),
        *JPEG
    );

    // Shown on the edit page and as the list's thumbnail.
    let (_, html) = get(&app, "/fabrics/1").await;
    // The gallery shows the thumbnail and links to the full photo.
    assert!(html.contains(&format!(
        "<a href=\"/photos/{id}\" target=\"_blank\"><img src=\"/photos/{id}/thumb\""
    )));
    let (_, html) = get(&app, "/fabrics").await;
    assert!(html.contains(&format!("<img class=\"thumb\" src=\"/photos/{id}/thumb\"")));

    // Served with its real type, and the browser told not to guess.
    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/photos/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/jpeg");
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(bytes.to_vec(), *JPEG);
}

#[tokio::test]
async fn several_photos_can_be_uploaded_at_once() {
    let (app, db, post, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    let png = sample(10, 10, ImageFormat::Png);
    let reply = upload(
        &app,
        &format!("/posts/{}/photos", post.0),
        &[&JPEG, &png],
        SAME_SITE,
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(
        db.list_photos(PhotoOwner::PostPlan(post))
            .await
            .unwrap()
            .len(),
        2
    );
    let (_, html) = get(&app, &format!("/posts/{}", post.0)).await;
    assert_eq!(html.matches("<img src=\"/photos/").count(), 2);
    assert!(html.contains("/thumb\""), "the gallery shows thumbnails");
}

#[tokio::test]
async fn files_that_arent_photos_are_refused_and_nothing_is_saved() {
    let (app, db, _, dir) = setup_with_photos(d(2026, 10, 5)).await;

    // One good file and one bad one: all or nothing.
    let reply = upload(
        &app,
        "/accessories/1/photos",
        &[&JPEG, b"just text"],
        SAME_SITE,
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("isn&#39;t a photo the app can use"));
    assert!(reply.html.contains("href=\"/accessories/1\""), "links back");

    // Starts like a JPEG, but isn't one.
    let fake = b"\xFF\xD8\xFF\xE0 pretend this is a photo";
    let reply = upload(&app, "/accessories/1/photos", &[fake], SAME_SITE).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("couldn&#39;t be read"));

    // These tests have no HEIC converter (like a computer without sips).
    let heic = b"\0\0\0\x18ftypheic\0\0\0\0";
    let reply = upload(&app, "/accessories/1/photos", &[heic], SAME_SITE).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("can&#39;t convert HEIC"));

    let reply = upload(&app, "/accessories/1/photos", &[b""], SAME_SITE).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("Choose a photo"));

    assert!(db.list_all_photos().await.unwrap().is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn photos_over_the_size_limit_are_refused() {
    let (app, db, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    let mut huge = JPEG.to_vec();
    huge.resize(crate::photos::MAX_PHOTO_BYTES + 1, 0);
    let reply = upload(&app, "/fabrics/1/photos", &[&huge], SAME_SITE).await;
    assert_eq!(reply.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert!(reply.html.contains("up to 15 MB"));
    assert!(db.list_all_photos().await.unwrap().is_empty());
}

#[tokio::test]
async fn uploads_need_an_owner_and_our_own_page() {
    let (app, _, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    let reply = upload(&app, "/fabrics/99/photos", &[&JPEG], SAME_SITE).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = upload(
        &app,
        "/fabrics/1/photos",
        &[&JPEG],
        &[("sec-fetch-site", "cross-site")],
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn deleting_a_photo_or_its_owner_removes_the_file() {
    let (app, db, plan, dir) = setup_with_photos(d(2026, 10, 5)).await;
    upload(&app, "/fabrics/1/photos", &[&JPEG], SAME_SITE).await;
    upload(
        &app,
        &format!("/posts/{}/photos", plan.0),
        &[&JPEG],
        SAME_SITE,
    )
    .await;
    let photos = db.list_all_photos().await.unwrap();
    let (fabric_photo, post_photo) = (photos[0].id.0, photos[1].id.0);

    let reply = post(&app, &format!("/photos/{fabric_photo}/delete"), "").await;
    assert_eq!(reply.location.as_deref(), Some("/fabrics/1"));
    assert!(!dir.path().join(format!("{fabric_photo}.jpg")).exists());
    let (status, _) = get(&app, &format!("/photos/{fabric_photo}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Deleting the post takes its photos (records and files) with it.
    assert!(dir.path().join(format!("{post_photo}.jpg")).exists());
    post(&app, &format!("/posts/{}/delete", plan.0), "").await;
    assert!(!dir.path().join(format!("{post_photo}.jpg")).exists());
    assert!(db.list_all_photos().await.unwrap().is_empty());
}

#[tokio::test]
async fn new_forms_take_photos_in_the_same_form() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    for page in ["/fabrics/new", "/accessories/new"] {
        let (_, html) = get(&app, page).await;
        // One form, sent as multipart so it can carry files, with the photo box in it.
        assert!(
            html.contains("enctype=\"multipart/form-data\">\n  <label>Add photos"),
            "{page}"
        );
        assert!(html.contains("name=\"photo\" class=\"photo-input\""));
        assert!(
            !html.contains("Add photos</button>"),
            "no separate upload button"
        );
    }
    // A post page keeps its own upload form, which uploads as soon as photos
    // are chosen.
    let (_, html) = get(&app, "/posts/1").await;
    assert!(html.contains("class=\"upload auto-upload\""));
}

#[tokio::test]
async fn bmp_and_tiff_are_stored_as_png() {
    let (app, db, _, dir) = setup_with_photos(d(2026, 10, 5)).await;
    let bmp = sample(20, 10, ImageFormat::Bmp);
    let tiff = sample(20, 10, ImageFormat::Tiff);
    let reply = upload(&app, "/fabrics/1/photos", &[&bmp, &tiff], SAME_SITE).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    for photo in db.list_all_photos().await.unwrap() {
        assert_eq!(photo.image_type, ImageType::Png);
        let stored = std::fs::read(dir.path().join(format!("{}.png", photo.id.0))).unwrap();
        assert!(stored.starts_with(b"\x89PNG"));
    }
}

#[tokio::test]
async fn thumbnails_are_made_on_upload_and_served_as_jpeg() {
    let (app, db, _, dir) = setup_with_photos(d(2026, 10, 5)).await;
    let big = sample(1200, 900, ImageFormat::Png);
    upload(&app, "/fabrics/1/photos", &[&big], SAME_SITE).await;
    let id = db.list_all_photos().await.unwrap()[0].id.0;
    assert!(dir.path().join(format!("{id}.thumb.jpg")).exists());

    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/photos/{id}/thumb"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/jpeg");
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let thumb = process::decode(&bytes).unwrap();
    assert_eq!((thumb.width(), thumb.height()), (400, 300));
}

#[tokio::test]
async fn photos_from_before_thumbnails_get_one_when_first_shown() {
    let (app, db, _, dir) = setup_with_photos(d(2026, 10, 5)).await;
    upload(&app, "/fabrics/1/photos", &[&JPEG], SAME_SITE).await;
    let id = db.list_all_photos().await.unwrap()[0].id.0;
    // Pretend it was uploaded by the M6b version: no thumbnail file.
    let thumb = dir.path().join(format!("{id}.thumb.jpg"));
    std::fs::remove_file(&thumb).unwrap();

    let (status, _) = get_bytes(&app, &format!("/photos/{id}/thumb")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(thumb.exists(), "made once, then kept");
}

#[tokio::test]
async fn heic_is_converted_to_jpeg_where_sips_exists() {
    let converter = PhotoConverter::system();
    let PhotoConverter::Sips(sips) = &converter else {
        return; // not a Mac: covered by the "can't convert HEIC" test
    };
    let heic = crate::photos::convert::tests::sample_heic(sips).await;

    let dir = tempfile::tempdir().unwrap();
    let db = Repository::in_memory().await.unwrap();
    demo::seed_halloween(&db, 2026).await.ok();
    let velvet = db
        .create_fabric(&crate::db::NewFabric {
            name: "Velvet".into(),
            description: String::new(),
            colors: vec![],
            keywords: vec![],
            in_stock: true,
        })
        .await
        .unwrap();
    let mut state = AppState::new(db.clone(), PhotoStore::new(dir.path()));
    state.converter = converter.clone();
    let app = router(state);

    let reply = upload(
        &app,
        &format!("/fabrics/{}/photos", velvet.0),
        &[&heic],
        SAME_SITE,
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.html);
    let photo = &db.list_all_photos().await.unwrap()[0];
    assert_eq!(photo.image_type, ImageType::Jpeg);
    let stored = std::fs::read(dir.path().join(format!("{}.jpg", photo.id.0))).unwrap();
    assert!(stored.starts_with(&[0xFF, 0xD8, 0xFF]));
}

async fn get_bytes(app: &Router, uri: &str) -> (StatusCode, Vec<u8>) {
    let request = Request::get(uri).body(Body::empty()).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, bytes.to_vec())
}

// ---------------------------------------------------------------------------
// Color ideas from photos (M6d)
// ---------------------------------------------------------------------------

/// A PNG of one color.
fn solid(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(60, 40, image::Rgb(rgb));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

#[tokio::test]
async fn photo_colors_are_offered_until_they_have_a_swatch() {
    let (app, db, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    // No photos, no ideas.
    let (_, html) = get(&app, "/fabrics/1").await;
    assert!(!html.contains("From your photos"));

    // Orange velvet (fabric 1) has "orange" with no swatch yet.
    upload(
        &app,
        "/fabrics/1/photos",
        &[&solid([245, 130, 30])],
        SAME_SITE,
    )
    .await;
    let (_, html) = get(&app, "/fabrics/1").await;
    assert!(html.contains("From your photos"));
    // The shade is read from the JPEG thumbnail, which shifts colors by a
    // level or two (invisible, but not byte-for-byte #f5821e).
    let prefix = "data-name=\"orange\" data-hex=\"";
    let at = html.find(prefix).expect("orange offered") + prefix.len();
    let hex = &html[at..at + 7];
    let channel = |i: usize| i64::from_str_radix(&hex[i..i + 2], 16).unwrap();
    let off = [(1, 0xf5), (3, 0x82), (5, 0x1e)]
        .iter()
        .map(|&(i, want)| (channel(i) - want).abs())
        .max()
        .unwrap();
    assert!(off <= 4, "{hex} is within 4 levels of #f5821e");

    // Once "orange" has a swatch there's nothing left to offer.
    let mut velvet = db.get_fabric(FabricId(1)).await.unwrap();
    velvet.colors = vec![Color::with_hex("orange", "#f5821e")];
    db.update_fabric(
        velvet.id,
        &crate::db::NewFabric {
            name: velvet.name,
            description: velvet.description,
            colors: velvet.colors,
            keywords: velvet.keywords,
            in_stock: velvet.in_stock,
        },
    )
    .await
    .unwrap();
    let (_, html) = get(&app, "/fabrics/1").await;
    assert!(!html.contains("From your photos"));
}

#[tokio::test]
async fn accessory_photos_offer_colors_its_fabrics_dont_already_cover() {
    let (app, _, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    // The Ghost scarf (accessory 3): a white scarf with a black print.
    let mut pixels = image::RgbImage::from_pixel(50, 50, image::Rgb([250, 250, 250]));
    for x in 0..50 {
        for y in 0..20 {
            pixels.put_pixel(x, y, image::Rgb([20, 20, 20]));
        }
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgb8(pixels)
        .write_to(&mut std::io::Cursor::new(&mut png), ImageFormat::Png)
        .unwrap();
    upload(&app, "/accessories/3/photos", &[&png], SAME_SITE).await;

    let (_, html) = get(&app, "/accessories/3").await;
    let white = html.find("data-name=\"white\"").expect("white offered");
    let black = html.find("data-name=\"black\"").expect("black offered");
    assert!(white < black, "the bigger color first");
}

// ---------------------------------------------------------------------------
// Post ideas: no date yet (M8a)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_idea_is_saved_without_a_date_and_scheduled_later() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // Momo in the Bat bow (accessory 2: not made yet, 2 days to make).
    let reply = post(
        &app,
        "/posts",
        "title=Pok%C3%A9mon+fossil+exhibit&event=&when=idea&post_date=&momo=2\
         &backdrop=museum+props&notes=",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let href = reply.location.unwrap();
    let id = PostPlanId(href.trim_start_matches("/posts/").parse().unwrap());
    assert!(db.get_post_plan(id).await.unwrap().is_idea());

    // Its page: what's left to do and the soonest it could go up.
    // 2 days making + ready the day before the shoot + 3 days' editing = 5 days.
    let (_, html) = get(&app, &href).await;
    assert!(html.contains("<h2>Pokémon fossil exhibit</h2>"));
    assert!(html.contains("An idea: no date yet"));
    assert!(html.contains("Still to do: Make Bat bow"));
    assert!(html.contains("could post on <strong>Sat Oct 10, 2026</strong>"));
    assert!(html.contains("name=\"post_date\" value=\"2026-10-10\""));
    assert!(!html.contains("Prep timeline"));

    // Listed under Ideas, and kept off the calendar (it has no dates).
    let (_, html) = get(&app, "/posts").await;
    let ideas = &html[html.find("<h3>Ideas</h3>").unwrap()..];
    assert!(ideas.contains("Pokémon fossil exhibit"));
    assert!(ideas.contains("Oct 10"));
    let (_, html) = get(&app, "/").await;
    assert!(!html.contains("fossil"));
    assert!(!html.contains("Can&#39;t plan"), "an idea isn't a problem");

    // Schedule it: now it's a normal post with a timeline on the calendar.
    let reply = post(&app, &format!("{href}/schedule"), "post_date=2026-10-20").await;
    assert_eq!(reply.location.as_deref(), Some(href.as_str()));
    let (_, html) = get(&app, &href).await;
    assert!(html.contains("Publishes Tue Oct 20, 2026"));
    assert!(html.contains("Prep timeline"));
    assert!(html.contains("Photo shoot with Momo"), "only Momo is in it");
    let (_, html) = get(&app, "/").await;
    assert!(html.contains("Post: Pokémon fossil exhibit"));
}

#[tokio::test]
async fn an_idea_can_belong_to_an_event_and_be_edited_back_into_an_idea() {
    let (app, db, post_id) = setup(d(2026, 10, 5)).await;
    let event = halloween(&db).await.0;

    // An extra Halloween idea, no title: it's called after the event.
    let reply = post(
        &app,
        "/posts",
        &format!("title=&event={event}&when=idea&post_date=&mochi=2&backdrop=&notes="),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let (_, html) = get(&app, &format!("/events/{event}")).await;
    assert!(html.contains("Idea (no date yet)"));

    // The existing Halloween post, edited to "no date yet".
    let reply = post(
        &app,
        &format!("/posts/{}", post_id.0),
        &format!("title=&event={event}&when=idea&post_date=2026-10-31&mochi=1&backdrop=&notes="),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(db.get_post_plan(post_id).await.unwrap().post_date, None);

    // The edit form remembers it's an idea.
    let (_, html) = get(&app, &format!("/posts/{}/edit", post_id.0)).await;
    assert!(html.contains("value=\"idea\" checked"));
    assert!(html.contains("Edit post idea"));
}

#[tokio::test]
async fn new_idea_button_starts_the_form_as_an_idea() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let (_, html) = get(&app, "/posts").await;
    assert!(html.contains("href=\"/posts/new?idea=1\""));
    let (_, html) = get(&app, "/posts/new?idea=1").await;
    assert!(html.contains("New post idea"));
    assert!(html.contains("value=\"idea\" checked"));
    // Past events are offered too, for ideas from an outing that's over.
    assert!(html.contains("Past: "));
}

#[tokio::test]
async fn accessory_page_shows_the_colors_it_gets_from_its_fabrics() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    // The Pumpkin bow: orange velvet (main) and black satin (middle).
    let (_, html) = get(&app, "/accessories/1").await;
    let start = html
        .find("class=\"fabric-colors\"")
        .expect("shown under the switch");
    let shown = &html[start..html[start..].find("</p>").unwrap() + start];
    let orange = shown.find(">orange</span>").expect("orange shown");
    let black = shown.find(">black</span>").expect("black shown");
    assert!(orange < black, "main fabric's colors first");
    // Every fabric's chips are in the page, for the script to swap in.
    assert!(html.contains("<template class=\"fabric-chip-set\" data-fabric=\"orange velvet\">"));
    assert!(html.contains("<template class=\"fabric-chip-set\" data-fabric=\"black satin\">"));

    // The Ghost scarf doesn't use fabric colors: the line starts hidden.
    let (_, html) = get(&app, "/accessories/3").await;
    assert!(html.contains("<p class=\"fabric-colors\" hidden>"));
}

// ---------------------------------------------------------------------------
// Series: several posts from one setup and shoot (M8b)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn another_post_from_the_same_shoot_shares_one_setup() {
    let (app, db, halloween_post) = setup(d(2026, 10, 5)).await;
    let event = halloween(&db).await.0;

    // "+ Another post from this shoot" on the Halloween post (Oct 31).
    let reply = post(&app, &format!("/posts/{}/series", halloween_post.0), "").await;
    let series = db.list_series().await.unwrap()[0].clone();
    assert_eq!(series.title, "Halloween");
    assert_eq!(series.backdrop, "hay bales and mini pumpkins");
    let form_href = format!("/posts/new?series={}", series.id.0);
    assert_eq!(reply.location.as_deref(), Some(form_href.as_str()));

    // The form starts in the series, with its event.
    let (_, html) = get(&app, &form_href).await;
    assert!(html.contains("Another post for the Halloween series"));
    assert!(html.contains(&format!("value=\"{}\" selected>Halloween", series.id.0)));
    assert!(html.contains(&format!("value=\"{event}\" selected")));

    // Momo's own post the day before, in the Bat bow.
    let reply = post(
        &app,
        "/posts",
        &format!(
            "title=Momo%27s+Halloween&event={event}&series={}&when=date\
             &post_date=2026-10-30&momo=2&backdrop=&notes=",
            series.id.0
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    // The series page: both posts, one shared timeline. The shoot is now
    // 3 days before the FIRST post (Oct 30), not the Halloween one.
    let (_, html) = get(&app, &format!("/series/{}", series.id.0)).await;
    assert!(html.contains("Momo&#39;s Halloween"));
    assert_eq!(html.matches("Photo shoot with").count(), 1);
    // (Askama writes "&" as "&#38;".)
    assert!(html.contains("<td>Tue Oct 27</td>\n      <td>Photo shoot with Mochi &#38; Momo"));
    assert!(html.contains("Publish: Momo&#39;s Halloween"));
    assert!(html.contains("Publish: Halloween"));
    assert!(html.contains("hay bales and mini pumpkins"));

    // A member's page links to the series and shows the shared backdrop.
    let (_, html) = get(&app, &format!("/posts/{}", halloween_post.0)).await;
    assert!(html.contains("Part of the <a href=\"/series/"));
    assert!(html.contains("hay bales and mini pumpkins"));

    // The calendar draws the shared work once, and each post on its day.
    // (Each entry has its label twice: as text and as a tooltip. Counting
    // tooltips counts entries.)
    let (_, html) = get(&app, "/calendar/2026/10").await;
    assert_eq!(html.matches("title=\"Shoot: Halloween\"").count(), 1);
    assert!(html.contains("title=\"Post: Momo&#39;s Halloween\""));
    assert!(html.contains("title=\"Post: Halloween\""));
    // The backdrop takes two days, so it spans two day cells, but it's one
    // task: on a single post it was the same.
    assert_eq!(html.matches("title=\"Build the backdrop").count(), 2);
}

#[tokio::test]
async fn a_series_can_start_on_its_own_page_and_be_deleted_keeping_its_posts() {
    let (app, db, halloween_post) = setup(d(2026, 10, 5)).await;

    let reply = post(&app, "/series", "title=Spooky+week&backdrop=cobwebs&notes=").await;
    let href = reply.location.unwrap();
    let id: i64 = href.trim_start_matches("/series/").parse().unwrap();
    let (_, html) = get(&app, &href).await;
    assert!(html.contains("Spooky week series"));
    assert!(html.contains("Add a post to plan the shoot."));

    // A nameless series is refused, with the reason.
    let reply = post(&app, "/series", "title=&backdrop=&notes=").await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("Give the series a name."));

    // Move the Halloween post into it via the post form, then delete the series.
    let event = halloween(&db).await.0;
    post(
        &app,
        &format!("/posts/{}", halloween_post.0),
        &format!(
            "title=&event={event}&series={id}&when=date&post_date=2026-10-31\
             &mochi=1&backdrop=&notes="
        ),
    )
    .await;
    let reply = post(&app, &format!("/series/{id}/delete"), "").await;
    assert_eq!(reply.location.as_deref(), Some("/posts"));
    let kept = db.get_post_plan(halloween_post).await.unwrap();
    assert_eq!(kept.series_id, None);
    assert_eq!(kept.backdrop, "cobwebs", "the shared backdrop is kept");
}

#[tokio::test]
async fn a_series_of_ideas_is_planned_together_and_undated_posts_wait_for_a_date() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/series",
        "title=Fossil+exhibit&backdrop=dig+site&notes=",
    )
    .await;
    let series_href = reply.location.unwrap();
    let id: i64 = series_href.trim_start_matches("/series/").parse().unwrap();
    // Two ideas: Momo in the Bat bow (2 days to make), Mochi in the Ghost scarf.
    for (title, look) in [("Momo", "momo=2"), ("Mochi", "mochi=3")] {
        post(
            &app,
            "/posts",
            &format!(
                "title={title}&event=&series={id}&when=idea&post_date=&{look}&backdrop=&notes="
            ),
        )
        .await;
    }

    // No dates: the series page reports readiness for both posts together.
    let (_, html) = get(&app, &series_href).await;
    assert!(html.contains("No post has a date yet."));
    assert!(html.contains("Some looks still need prep."));

    // Schedule Momo's post: the shoot is planned, and Mochi's idea now only
    // needs a date (its photos come from the same shoot).
    let momo = db
        .list_post_plans()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.title == "Momo")
        .unwrap();
    post(
        &app,
        &format!("/posts/{}/schedule", momo.id.0),
        "post_date=2026-11-10",
    )
    .await;
    let (_, html) = get(&app, "/posts").await;
    assert!(html.contains("Photographed at the series&#39; shoot; it just needs a date"));
    assert!(html.contains("Fossil exhibit series"));
}

// ---------------------------------------------------------------------------
// Photos inside the fabric and accessory forms (M9a)
// ---------------------------------------------------------------------------

/// Submit a form with text fields and files, as a browser does for a form
/// with a file box.
async fn submit_multipart(
    app: &Router,
    uri: &str,
    fields: &[(&str, &str)],
    files: &[&[u8]],
) -> Reply {
    const BOUNDARY: &str = "----munchiko-form-boundary";
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    for file in files {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"photo\"; \
                 filename=\"fabric.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(file);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
    let request = Request::post(uri)
        .header(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(body))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let location = response
        .headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    Reply {
        status,
        location,
        html: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

const NEW_FABRIC: &[(&str, &str)] = &[
    ("name", "Sunflower batik"),
    ("description", ""),
    ("color_name", "yellow"),
    ("color_hex", ""),
    ("keywords", "batik, sunflower"),
    ("in_stock", "on"),
];

#[tokio::test]
async fn a_new_fabric_and_its_photo_are_saved_together() {
    let (app, db, _, dir) = setup_with_photos(d(2026, 10, 5)).await;
    let reply = submit_multipart(&app, "/fabrics", NEW_FABRIC, &[&JPEG]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    let fabric = db
        .list_fabrics()
        .await
        .unwrap()
        .into_iter()
        .find(|f| f.name == "Sunflower batik")
        .unwrap();
    assert_eq!(fabric.keywords, vec!["batik", "sunflower"]);
    let photos = db.list_photos(PhotoOwner::Fabric(fabric.id)).await.unwrap();
    assert_eq!(photos.len(), 1);
    assert!(
        dir.path()
            .join(format!("{}.thumb.jpg", photos[0].id.0))
            .exists()
    );
}

#[tokio::test]
async fn a_form_mistake_saves_nothing_and_asks_for_the_photos_again() {
    let (app, db, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    let before = db.list_fabrics().await.unwrap().len();
    let mut fields = NEW_FABRIC.to_vec();
    fields[0] = ("name", "");
    let reply = submit_multipart(&app, "/fabrics", &fields, &[&JPEG]).await;

    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("Give the fabric a name."));
    assert!(reply.html.contains("choose your photos again"));
    assert!(
        reply.html.contains("value=\"batik, sunflower\""),
        "typed fields are kept"
    );
    assert_eq!(db.list_fabrics().await.unwrap().len(), before);
    assert!(db.list_all_photos().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_bad_photo_saves_nothing_and_says_why() {
    let (app, db, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    let before = db.list_fabrics().await.unwrap().len();
    let reply = submit_multipart(&app, "/fabrics", NEW_FABRIC, &[b"not a photo"]).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("isn&#39;t a photo the app can use"));
    assert!(reply.html.contains("value=\"Sunflower batik\""));
    assert_eq!(db.list_fabrics().await.unwrap().len(), before);
}

#[tokio::test]
async fn saving_an_edit_adds_the_chosen_photos() {
    let (app, db, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    // The Ghost scarf (accessory 3), saved with two photos at once.
    let fields = [
        ("kind", "scarf"),
        ("status", "idea"),
        ("name", "Ghost scarf"),
        ("description", ""),
        ("color_name", "white"),
        ("color_hex", ""),
        ("source", "bought"),
        ("brand", ""),
        ("make_days", ""),
        ("main_fabric", ""),
        ("middle_fabric", ""),
        ("accent_fabric", ""),
        ("partner", ""),
    ];
    let png = sample(10, 10, ImageFormat::Png);
    let reply = submit_multipart(&app, "/accessories/3", &fields, &[&JPEG, &png]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let photos = db
        .list_photos(PhotoOwner::Accessory(AccessoryId(3)))
        .await
        .unwrap();
    assert_eq!(photos.len(), 2);

    // The edit page shows them in its gallery, above the form.
    let (_, html) = get(&app, "/accessories/3").await;
    let gallery = html.find("class=\"photo-grid\"").unwrap();
    let form = html.find("enctype=\"multipart/form-data\"").unwrap();
    assert!(gallery < form);
}

// ---------------------------------------------------------------------------
// Naming and reusing shades (M9b)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_picked_shade_gets_a_suggested_name() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let (status, name) = get(&app, "/colors/name?hex=%23F4C2C2").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(name, "pale rose");
    let (status, _) = get(&app, "/colors/name?hex=pink").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Alternatives, one per line, the best first.
    let (_, names) = get(&app, "/colors/name?hex=%23F4C2C2&count=3").await;
    let names: Vec<&str> = names.lines().collect();
    assert_eq!(names.len(), 3);
    assert_eq!(names[0], "pale rose");
    let (status, _) = get(&app, "/colors/name?hex=%23F4C2C2&count=99").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn forms_offer_the_whole_palette() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // Give the black satin (fabric 2) an exact shade: the palette's "black"
    // had none, so it takes this one.
    let satin = db.get_fabric(FabricId(2)).await.unwrap();
    db.update_fabric(
        satin.id,
        &crate::db::NewFabric {
            name: satin.name,
            description: satin.description,
            colors: vec![Color::with_hex("black", "#1b1b1b")],
            keywords: satin.keywords,
            in_stock: satin.in_stock,
        },
    )
    .await
    .unwrap();
    let count = db.list_palette().await.unwrap().len();

    for page in ["/fabrics/new", "/accessories/1", "/fabrics/1"] {
        let (_, html) = get(&app, page).await;
        // The name boxes suggest the palette, with shades for the page script.
        assert!(
            html.contains("<option value=\"black\" data-hex=\"#1b1b1b\">"),
            "{page}"
        );
        assert!(html.contains("list=\"palette-names\""));
        let chips = &html[html.find("class=\"your-shades\"").expect(page)..];
        let chips = &chips[..chips.find("</details>").unwrap()];
        assert!(
            chips.contains(&format!("Pick from your palette ({count})")),
            "{page}"
        );
        assert!(chips.contains("data-name=\"black\" data-hex=\"#1b1b1b\""));
        // A name-only palette color is offered too, without a dot.
        assert!(
            chips.contains(
                "data-name=\"orange\" data-hex=\"\" title=\"Add orange\">orange</button>"
            ),
            "{chips}"
        );
    }
}

// ---------------------------------------------------------------------------
// New fabrics typed into the accessory form (M9c, by name since M14a)
// ---------------------------------------------------------------------------

/// An accessory form with the given fabric fields.
fn bow_form(name: &str, fabric_fields: &str) -> String {
    format!(
        "kind=bow&status=ready&name={name}&description=&colors_from_fabrics=on\
         &color_name=&color_hex=&source=handmade&brand=&make_days=&partner=&{fabric_fields}"
    )
}

#[tokio::test]
async fn a_new_fabric_can_be_made_from_the_accessory_form() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let before = db.list_fabrics().await.unwrap().len();
    let reply = post(
        &app,
        "/accessories",
        &bow_form(
            "Gingham+bow",
            "main_fabric=Red+gingham&middle_fabric=Black+satin\
             &accent_fabric=",
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    let fabrics = db.list_fabrics().await.unwrap();
    assert_eq!(fabrics.len(), before + 1);
    let gingham = fabrics.iter().find(|f| f.name == "Red gingham").unwrap();
    assert!(
        gingham.in_stock,
        "\"Need to buy it\" wasn't ticked: in the stash"
    );

    let bow = db
        .list_accessories()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.name == "Gingham bow")
        .unwrap();
    let uses: Vec<(FabricId, FabricRole)> =
        bow.fabrics.iter().map(|u| (u.fabric_id, u.role)).collect();
    assert_eq!(
        uses,
        vec![
            (gingham.id, FabricRole::Main),
            (FabricId(2), FabricRole::Middle)
        ],
        "main first, even though the new one was made last"
    );
}

#[tokio::test]
async fn a_new_fabric_to_buy_goes_on_the_shopping_list_with_the_bows_colors() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let body = "kind=bow&status=idea&name=Candy+bow&description=&color_name=red&color_hex=%23CC0000\
                &color_name=white&color_hex=&source=handmade&brand=&make_days=&partner=\
                &main_fabric=Candy+stripe&buy_main_fabric=on\
                &middle_fabric=&accent_fabric=";
    let reply = post(&app, "/accessories", body).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let fabrics = db.list_fabrics().await.unwrap();
    let candy = fabrics.iter().find(|f| f.name == "Candy stripe").unwrap();
    assert!(!candy.in_stock);
    assert_eq!(
        candy.colors,
        [Color::with_hex("red", "#cc0000"), Color::from("white")]
    );

    // A mistake elsewhere keeps the tick.
    let reply = post(
        &app,
        "/accessories",
        &body.replace("name=Candy+bow", "name="),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("name=\"buy_main_fabric\" checked"));
}

#[tokio::test]
async fn a_new_fabric_name_that_already_exists_reuses_that_fabric() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let before = db.list_fabrics().await.unwrap().len();
    // "orange velvet" is fabric 1; the same new name twice makes one fabric.
    let reply = post(
        &app,
        "/accessories",
        &bow_form(
            "Twin+bow",
            "main_fabric=orange+velvet&middle_fabric=Polka+dots&accent_fabric=polka+dots",
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let fabrics = db.list_fabrics().await.unwrap();
    assert_eq!(fabrics.len(), before + 1, "only Polka dots is new");
    let bow = db
        .list_accessories()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.name == "Twin bow")
        .unwrap();
    assert_eq!(bow.fabrics[0].fabric_id, FabricId(1));
    assert_eq!(bow.fabrics[1].fabric_id, bow.fabrics[2].fabric_id);
}

#[tokio::test]
async fn fabrics_and_partners_are_chosen_by_name() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // The boxes suggest every fabric and every other accessory.
    let (_, html) = get(&app, "/accessories/new").await;
    assert!(html.contains("name=\"main_fabric\" value=\"\" list=\"fabric-names\""));
    assert!(html.contains("<option value=\"Orange velvet\" data-note=\"on the shopping list\">"));
    assert!(html.contains("<option value=\"Ghost scarf\" data-note=\"scarf\">"));

    // A partner name that isn't an accessory: explained, kept, nothing saved.
    let before = db.list_accessories().await.unwrap().len();
    let reply = post(
        &app,
        "/accessories",
        "kind=bow&status=ready&name=Lonely+bow&description=&color_name=&color_hex=&source=handmade&brand=&make_days=&main_fabric=&partner=Ghost+scraf",
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        reply
            .html
            .contains("There&#39;s no accessory called “Ghost scraf” to pair with."),
        "{}",
        reply.html
    );
    assert!(
        reply
            .html
            .contains("name=\"partner\" value=\"Ghost scraf\"")
    );
    assert_eq!(db.list_accessories().await.unwrap().len(), before);

    // Names match ignoring capitals and spaces around them.
    let reply = post(
        &app,
        "/accessories",
        "kind=bow&status=ready&name=Paired+bow&description=&color_name=&color_hex=&source=handmade&brand=&make_days=&main_fabric=+BLACK+SATIN+&partner=ghost+scarf",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let bow = db
        .list_accessories()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.name == "Paired bow")
        .unwrap();
    assert_eq!(bow.fabrics[0].fabric_id, FabricId(2));
    assert_eq!(bow.pair_id, Some(AccessoryId(3)));
    assert_eq!(db.list_fabrics().await.unwrap().len(), 2, "no new fabric");
}

#[tokio::test]
async fn editing_an_old_bow_can_add_its_missing_fabric() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // The Ghost scarf (3) has no fabrics recorded.
    let reply = post(
        &app,
        "/accessories/3",
        "kind=scarf&status=idea&name=Ghost+scarf&description=&color_name=white&color_hex=\
         &source=bought&brand=&make_days=&partner=&main_fabric=Glow+ghosts\
         &middle_fabric=&accent_fabric=",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let scarf = db.get_accessory(AccessoryId(3)).await.unwrap();
    let fabric = db.get_fabric(scarf.fabrics[0].fabric_id).await.unwrap();
    assert_eq!(fabric.name, "Glow ghosts");
}

// ---------------------------------------------------------------------------
// Browsing: tone filter, color sort, grid view
// ---------------------------------------------------------------------------

/// Like [`get`], with request headers, returning the response headers too.
async fn get_with(
    app: &Router,
    uri: &str,
    headers: &[(&str, &str)],
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut request = Request::get(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, headers, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn add_leaf_fabric(db: &Repository) {
    db.create_fabric(&crate::db::NewFabric {
        name: "Leaf print cotton".into(),
        description: String::new(),
        colors: vec![Color::with_hex("green", "#32a046")],
        keywords: vec![],
        in_stock: true,
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn fabrics_can_be_filtered_by_tone() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    add_leaf_fabric(&db).await;

    // Each listed fabric's name is a link; "Black satin" can still appear as
    // plain text, as the fabric Orange velvet pairs with.
    let (_, warm) = get(&app, "/fabrics?tone=warm").await;
    assert!(warm.contains(">Orange velvet</a>"));
    assert!(!warm.contains(">Black satin</a>") && !warm.contains(">Leaf print cotton</a>"));
    assert!(warm.contains(r#"<option value="warm" selected>"#));

    let (_, neutral) = get(&app, "/fabrics?tone=neutral").await;
    assert!(neutral.contains(">Black satin</a>"));
    assert!(!neutral.contains(">Orange velvet</a>"));
}

#[tokio::test]
async fn fabrics_can_be_sorted_by_color() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    add_leaf_fabric(&db).await;
    let position = |html: &str, name: &str| html.find(name).unwrap();

    // Both in the stash. By name, Black comes first; by color, black is a
    // neutral and goes after the green.
    let (_, by_name) = get(&app, "/fabrics").await;
    assert!(position(&by_name, "Black satin") < position(&by_name, "Leaf print cotton"));
    let (_, by_color) = get(&app, "/fabrics?sort=color").await;
    assert!(position(&by_color, "Leaf print cotton") < position(&by_color, "Black satin"));
}

#[tokio::test]
async fn the_grid_view_is_remembered() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;

    let (_, _, table) = get_with(&app, "/accessories", &[]).await;
    assert!(table.contains("<table class=\"accessory-table\">") && !table.contains("card-grid"));

    let (_, headers, grid) = get_with(&app, "/accessories?view=grid", &[]).await;
    assert!(grid.contains("card-grid") && grid.contains("Pumpkin bow"));
    let cookie = headers[axum::http::header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with("list_view=grid;"), "{cookie}");

    // The next visit, with the cookie and no choice in the address: still a grid,
    // on the fabrics page too.
    let (_, _, fabrics) = get_with(&app, "/fabrics", &[("cookie", "list_view=grid")]).await;
    assert!(fabrics.contains("card-grid") && !fabrics.contains("<table>"));
}

#[tokio::test]
async fn accessory_filters_combine_and_status_buttons_keep_them() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;

    // The pumpkin bow is orange velvet with a black middle: warm. The bat bow
    // is all black satin: neutral (its name still shows, as the pumpkin's set).
    let (_, html) = get(&app, "/accessories?kind=bow&tone=warm&sort=color").await;
    assert!(html.contains(">Pumpkin bow</a>") && !html.contains(">Bat bow</a>"));
    assert!(
        html.contains(r#"name="back" value="/accessories?kind=bow&#38;tone=warm&#38;sort=color""#)
    );
    // The Table | Grid links keep the filters too.
    assert!(
        html.contains(r#"href="/accessories?kind=bow&#38;tone=warm&#38;sort=color&#38;view=grid""#)
    );
}

// ---------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------

#[tokio::test]
async fn accessory_tags_are_saved_and_shown_in_the_form() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/accessories",
        &format!(
            "{}&tags=Batik%2C+japanese%2C+",
            bow_form("Sakura+bow", "main_fabric=&middle_fabric=&accent_fabric=")
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let bow = db
        .list_accessories()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.name == "Sakura bow")
        .unwrap();
    // Lowercased like fabric tags; the empty one after the last comma is dropped.
    assert_eq!(bow.tags, ["batik", "japanese"]);

    let (_, form) = get(&app, &format!("/accessories/{}", bow.id.0)).await;
    assert!(form.contains(r#"name="tags" value="batik, japanese""#));
}

#[tokio::test]
async fn accessories_can_be_filtered_by_their_tags_or_their_fabrics_tags() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let reply = post(
        &app,
        "/accessories",
        &format!(
            "{}&tags=batik",
            bow_form("Sakura+bow", "main_fabric=&middle_fabric=&accent_fabric=")
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    // Its own tag, matched ignoring capitals and plurals.
    let (_, html) = get(&app, "/accessories?tag=Batiks").await;
    assert!(html.contains(">Sakura bow</a>") && !html.contains(">Pumpkin bow</a>"));
    assert!(html.contains(r#"<option value="batik" selected>"#));

    // "pumpkin" is a tag of the orange velvet, so the pumpkin bow has it too;
    // the bat bow (black satin only) doesn't.
    let (_, html) = get(&app, "/accessories?tag=pumpkin").await;
    assert!(html.contains(">Pumpkin bow</a>") && !html.contains(">Bat bow</a>"));
    assert!(!html.contains(">Sakura bow</a>"));

    // Fabrics filter by their own tags.
    let (_, html) = get(&app, "/fabrics?tag=formal").await;
    assert!(html.contains(">Black satin</a>") && !html.contains(">Orange velvet</a>"));
}

#[tokio::test]
async fn hats_and_props_can_be_added_and_filtered() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    for (kind, name) in [("hat", "Glinda+crown"), ("prop", "Bubble+wand")] {
        let form = bow_form(name, "main_fabric=&middle_fabric=&accent_fabric=")
            .replace("kind=bow", &format!("kind={kind}"));
        assert_eq!(
            post(&app, "/accessories", &form).await.status,
            StatusCode::SEE_OTHER
        );
    }
    let (_, html) = get(&app, "/accessories?kind=hat&view=table").await;
    assert!(html.contains(">Glinda crown</a>") && !html.contains(">Bubble wand</a>"));
    assert!(html.contains("<td class=\"kind-cell\">Hat<br>"));
    let (_, html) = get(&app, "/accessories/new").await;
    assert!(html.contains(r#"<option value="prop""#));
}

// ---------------------------------------------------------------------------
// Quantity (M11b)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn both_pets_in_one_bow_warns_until_there_are_two() {
    let (app, db, post_id) = setup(d(2026, 10, 5)).await;
    let event = halloween(&db).await;
    let post_page = format!("/posts/{}", post_id.0);

    // Momo wears the Pumpkin bow too. Saving is allowed; it's a warning.
    let body = format!(
        "event={}&when=date&post_date=&mochi=1&momo=1&momo=2&backdrop=&notes=",
        event.0
    );
    let reply = post(&app, &post_page, &body).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    let warning = "Mochi and Momo both wear Pumpkin bow, but there&#39;s only 1.";
    let (_, html) = get(&app, &post_page).await;
    assert!(html.contains(warning), "{html}");
    assert!(html.contains("href=\"/accessories/1\">update how many</a>"));
    let (_, html) = get(&app, "/posts").await;
    assert!(html.contains(warning), "shown in the posts list too");

    // The edit form starts at 1; a bad number is explained and kept.
    let (_, html) = get(&app, "/accessories/1").await;
    assert!(html.contains("name=\"quantity\" type=\"number\" min=\"1\" value=\"1\""));
    let accessory = |quantity: &str| {
        format!(
            "kind=bow&status=ready&name=Pumpkin+bow&color_hex=&color_name=orange&main_fabric=Orange+velvet\
             &middle_fabric=Black+satin&accent_fabric=&source=handmade&brand=&make_days=&partner=\
             &quantity={quantity}"
        )
    };
    let reply = post(&app, "/accessories/1", &accessory("0")).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        reply
            .html
            .contains("How many must be a whole number of 1 or more.")
    );
    assert!(reply.html.contains("value=\"0\""));

    // With two, the warning goes and the lists say ×2.
    let reply = post(&app, "/accessories/1", &accessory("2")).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(db.get_accessory(AccessoryId(1)).await.unwrap().quantity, 2);
    let (_, html) = get(&app, &post_page).await;
    assert!(!html.contains("both wear"));
    let (_, html) = get(&app, "/accessories").await;
    assert!(html.contains("×2</span>"));
    let (_, html) = get(&app, &format!("{post_page}/edit")).await;
    assert!(html.contains("Pumpkin bow (bow, ready, ×2)"));

    // Back to one, but the post is already published: no warning then.
    post(&app, "/accessories/1", &accessory("1")).await;
    let body = format!(
        "event={}&when=date&post_date=2026-10-01&mochi=1&momo=1&backdrop=&notes=",
        event.0
    );
    post(&app, &post_page, &body).await;
    let (_, html) = get(&app, &post_page).await;
    assert!(html.contains("Published"));
    assert!(!html.contains("both wear"));
}

#[tokio::test]
async fn accessory_details_are_picked_saved_and_shown() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let event = halloween(&db).await;

    // The new form offers them, all empty.
    let (_, html) = get(&app, "/accessories/new").await;
    assert!(html.contains("<select name=\"size\">"));
    assert!(
        html.contains("<option value=\"mochi\" >Mochi</option>"),
        "{html}"
    );
    assert!(html.contains("name=\"shape\" value=\"bow_tie\" > bow tie (no tails)</label>"));
    assert!(html.contains("name=\"shape\" value=\"\" checked> not said</label>"));
    assert!(html.contains("name=\"attaches\" value=\"elastic\" > elastic</label>"));
    assert!(html.contains("Halloween · Oct 31, 2026"));

    let body = format!(
        "kind=bow&status=ready&name=Bat+bow+Small&color_hex=&color_name=&main_fabric=\
         &middle_fabric=&accent_fabric=&source=handmade&brand=&make_days=&partner=&quantity=\
         &size=small&made_for=momo&first_event={}&shape=sailor_bow&attaches=elastic&attaches=velcro",
        event.0
    );
    let reply = post(&app, "/accessories", &body).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.html);
    let saved = db
        .list_accessories()
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.name == "Bat bow Small")
        .unwrap();
    assert_eq!(saved.details.first_event, Some(event));

    // The edit form shows them chosen; the list says them in a few words.
    let (_, html) = get(&app, &format!("/accessories/{}", saved.id.0)).await;
    assert!(html.contains("<option value=\"small\" selected>Small</option>"));
    assert!(html.contains("<option value=\"momo\" selected>Momo</option>"));
    assert!(html.contains(&format!("<option value=\"{}\" selected>", event.0)));
    assert!(html.contains("value=\"velcro\" checked> velcro"));
    assert!(html.contains("name=\"shape\" value=\"sailor_bow\" checked> sailor bow (tails)"));
    let (_, html) = get(&app, "/accessories").await;
    assert!(
        html.contains("Small · for Momo · sailor bow, velcro, elastic"),
        "{html}"
    );

    // A value that isn't a choice is explained, and the rest is kept.
    let reply = post(
        &app,
        "/accessories",
        &body.replace("size=small", "size=huge"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("Choose a size from the list."));
    assert!(
        reply
            .html
            .contains("<option value=\"momo\" selected>Momo</option>")
    );
}

#[tokio::test]
async fn a_name_is_suggested_from_fabric_kind_and_size() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;

    // The demo's Pumpkin bow is made of Orange velvet; its page suggests the
    // pattern's name (it isn't called that yet).
    let (_, html) = get(&app, "/accessories/1").await;
    assert!(
        html.contains("data-name=\"Orange velvet Bow\">Orange velvet Bow</button>"),
        "{html}"
    );

    // The page script asks again as the form changes.
    let (status, html) = get(
        &app,
        "/accessories/name-idea?main_fabric=orange+velvet&kind=bow&size=small\
         &shape=bow_tie&name=&editing=",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Orange velvet Bow Tie Small"), "{html}");

    // Nothing once the name says it, or without a main fabric.
    let (_, html) = get(
        &app,
        "/accessories/name-idea?main_fabric=Orange+velvet&kind=bow&size=&name=orange+velvet+bow",
    )
    .await;
    assert_eq!(html.trim(), "");
    let (_, html) = get(&app, "/accessories/name-idea?main_fabric=&kind=bow").await;
    assert_eq!(html.trim(), "");
}

// ---------------------------------------------------------------------------
// Outfits (M11c1)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn outfits_can_be_made_edited_and_deleted() {
    use crate::models::OutfitId;
    let (app, db, post_id, dir) = setup_with_photos(d(2026, 10, 5)).await;

    let (status, html) = get(&app, "/outfits").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("No outfits yet"));
    let (_, html) = get(&app, "/outfits/new").await;
    assert!(html.contains("<summary>Bow <span class=\"muted\">(2)</span></summary>"));
    assert!(
        html.contains("name=\"pieces\" value=\"3\""),
        "the Ghost scarf"
    );

    // A name is needed; the ticked pieces are kept.
    let reply = submit_multipart(&app, "/outfits", &[("name", ""), ("pieces", "3")], &[]).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("Give the outfit a name."));
    assert!(reply.html.contains("name=\"pieces\" value=\"3\" checked"));

    // Saved with a photo of the whole look.
    let fields = [
        ("name", "Spooky"),
        ("description", "for the porch"),
        ("pieces", "1"),
        ("pieces", "3"),
    ];
    let reply = submit_multipart(&app, "/outfits", &fields, &[&JPEG]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let outfit = db.list_outfits().await.unwrap().pop().unwrap();
    assert_eq!(outfit.pieces, [AccessoryId(1), AccessoryId(3)]);
    assert_eq!(reply.location, Some(format!("/outfits/{}", outfit.id.0)));
    let photos = db.list_photos(PhotoOwner::Outfit(outfit.id)).await.unwrap();
    assert_eq!(photos.len(), 1);

    // The list explains how far along it is; the pieces link to it.
    db.set_accessory_status(AccessoryId(1), AccessoryStatus::Ready)
        .await
        .unwrap();
    let (_, html) = get(&app, "/outfits").await;
    assert!(html.contains("1 of 2 ready"));
    assert!(html.contains("href=\"/accessories/3\">Ghost scarf</a>"));
    assert!(html.contains(&format!("/photos/{}/thumb", photos[0].id.0)));
    let (_, html) = get(&app, "/accessories/3").await;
    assert!(html.contains(&format!(
        "Part of <a href=\"/outfits/{}\">Spooky outfit</a>",
        outfit.id.0
    )));

    // Editing: the edit page has the photo, the ticks and a delete button.
    let page = format!("/outfits/{}", outfit.id.0);
    let (_, html) = get(&app, &page).await;
    assert!(html.contains("Edit Spooky"));
    assert!(html.contains("name=\"pieces\" value=\"1\" checked"));
    assert!(html.contains("Delete outfit"));
    let reply = submit_multipart(&app, &page, &[("name", "Spooky"), ("pieces", "1")], &[]).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(
        db.get_outfit(outfit.id).await.unwrap().pieces,
        [AccessoryId(1)]
    );
    let (_, html) = get(&app, "/outfits").await;
    assert!(html.contains(">Ready</span>"));

    // Deleting takes the photo with it but leaves the pieces and the post.
    let file = dir.path().join(format!("{}.jpg", photos[0].id.0));
    assert!(file.exists());
    let reply = post(&app, &format!("{page}/delete"), "").await;
    assert_eq!(reply.location.as_deref(), Some("/outfits"));
    assert!(db.get_outfit(outfit.id).await.is_err());
    assert!(!file.exists());
    assert!(db.get_accessory(AccessoryId(1)).await.is_ok());
    assert!(db.get_post_plan(post_id).await.is_ok());
    let (status, _) = get(&app, &format!("/outfits/{}", OutfitId(999).0)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// Outfits in posts (M11c2)
// ---------------------------------------------------------------------------

/// The demo post with a "Spooky" outfit (Bat bow + Ghost scarf) in the stash.
async fn with_spooky_outfit(db: &Repository) -> crate::models::OutfitId {
    db.create_outfit(&crate::db::NewOutfit {
        name: "Spooky".into(),
        description: String::new(),
        pieces: vec![AccessoryId(2), AccessoryId(3)],
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn choosing_an_outfit_without_javascript_adds_its_pieces() {
    use crate::models::Pet;
    let (app, db, post_id) = setup(d(2026, 10, 5)).await;
    let spooky = with_spooky_outfit(&db).await;
    let event = halloween(&db).await;
    let page = format!("/posts/{}", post_id.0);

    let (_, html) = get(&app, &format!("{page}/edit")).await;
    assert!(html.contains(&format!(
        "name=\"momo_outfit\" value=\"{}\" data-field=\"momo\" data-pieces=\"2,3\"",
        spooky.0
    )));
    assert!(html.contains("Spooky (Bat bow, Ghost scarf)"));

    // Momo had only the Bat bow; ticking the outfit adds the Ghost scarf.
    let body = format!(
        "event={}&when=date&post_date=&mochi=1&momo=2&momo_outfit={}&outfits_live=&backdrop=&notes=",
        event.0, spooky.0
    );
    let reply = post(&app, &page, &body).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let plan = db.get_post_plan(post_id).await.unwrap();
    let momo: Vec<i64> = plan
        .looks
        .iter()
        .filter(|l| l.pet == Pet::Momo)
        .map(|l| l.accessory_id.0)
        .collect();
    assert_eq!(momo, [2, 3]);
    assert_eq!(plan.outfits.len(), 1);
    assert_eq!(plan.outfits[0].known, [AccessoryId(2), AccessoryId(3)]);

    // The post page groups them; the edit form shows the outfit ticked.
    let (_, html) = get(&app, &page).await;
    assert!(
        html.contains("<dt>Momo</dt><dd>Spooky outfit (Bat bow, Ghost scarf)</dd>"),
        "{html}"
    );
    let (_, html) = get(&app, &format!("{page}/edit")).await;
    assert!(html.contains(&format!(
        "value=\"{}\" data-field=\"momo\" data-pieces=\"2,3\" checked",
        spooky.0
    )));
}

#[tokio::test]
async fn a_piece_left_out_stays_out_and_new_pieces_are_offered_once() {
    let (app, db, post_id) = setup(d(2026, 10, 5)).await;
    let spooky = with_spooky_outfit(&db).await;
    let event = halloween(&db).await;
    let page = format!("/posts/{}", post_id.0);

    // In the browser, the outfit's pieces were ticked and the scarf unticked.
    let body = format!(
        "event={}&when=date&post_date=&mochi=1&momo=2&momo_outfit={}&outfits_live=1&backdrop=&notes=",
        event.0, spooky.0
    );
    post(&app, &page, &body).await;
    let plan = db.get_post_plan(post_id).await.unwrap();
    assert_eq!(plan.looks.len(), 2, "Mochi's bow and Momo's bat bow only");
    let (_, html) = get(&app, &page).await;
    assert!(html.contains("Spooky outfit (Bat bow)"));
    assert!(!html.contains("new piece"), "left out on purpose");

    // A Pumpkin bow is added to the outfit: offered for Momo.
    db.update_outfit(
        spooky,
        &crate::db::NewOutfit {
            name: "Spooky".into(),
            description: String::new(),
            pieces: vec![AccessoryId(2), AccessoryId(3), AccessoryId(1)],
        },
    )
    .await
    .unwrap();
    let (_, html) = get(&app, &page).await;
    assert!(
        html.contains("Spooky outfit has a new piece: Pumpkin bow. Add it to Momo&#39;s look?"),
        "{html}"
    );

    // Saving the form again doesn't add it or forget the offer.
    post(&app, &page, &body).await;
    assert_eq!(db.get_post_plan(post_id).await.unwrap().looks.len(), 2);
    let (_, html) = get(&app, &page).await;
    assert!(html.contains("has a new piece: Pumpkin bow"));

    // "Add it": Momo wears it too (and there's only one, so a shortage).
    let answer = format!("pet=momo&outfit={}&piece=1&answer=add", spooky.0);
    let reply = post(&app, &format!("{page}/outfit-piece"), &answer).await;
    assert_eq!(reply.location.as_deref(), Some(page.as_str()));
    let (_, html) = get(&app, &page).await;
    assert!(!html.contains("new piece"));
    assert!(html.contains("Spooky outfit (Bat bow, Pumpkin bow)"));
    assert!(html.contains("both wear Pumpkin bow"));

    // Answering again (a stale page) changes nothing.
    post(&app, &format!("{page}/outfit-piece"), &answer).await;
    assert_eq!(db.get_post_plan(post_id).await.unwrap().looks.len(), 3);

    // "Not for this post": remembered, not added.
    db.update_outfit(
        spooky,
        &crate::db::NewOutfit {
            name: "Spooky".into(),
            description: String::new(),
            pieces: vec![
                AccessoryId(2),
                AccessoryId(3),
                AccessoryId(1),
                AccessoryId(4),
            ],
        },
    )
    .await
    .unwrap_err(); // accessory 4 doesn't exist in the demo: nothing saved
    let reply = post(
        &app,
        &format!("{page}/outfit-piece"),
        &format!("pet=momo&outfit={}&piece=3&answer=skip", spooky.0),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::SEE_OTHER,
        "the scarf isn't on offer: ignored"
    );
    assert_eq!(db.get_post_plan(post_id).await.unwrap().looks.len(), 3);

    // Deleting the outfit forgets the choice and keeps the looks.
    db.delete_outfit(spooky).await.unwrap();
    let plan = db.get_post_plan(post_id).await.unwrap();
    assert!(plan.outfits.is_empty());
    assert_eq!(plan.looks.len(), 3);
}

#[tokio::test]
async fn turning_down_a_new_piece_and_published_posts() {
    let (app, db, post_id) = setup(d(2026, 10, 5)).await;
    let spooky = with_spooky_outfit(&db).await;
    let event = halloween(&db).await;
    let page = format!("/posts/{}", post_id.0);
    let body = format!(
        "event={}&when=date&post_date=&mochi=1&momo_outfit={}&backdrop=&notes=",
        event.0, spooky.0
    );
    post(&app, &page, &body).await;
    let grow = |pieces: Vec<i64>| crate::db::NewOutfit {
        name: "Spooky".into(),
        description: String::new(),
        pieces: pieces.into_iter().map(AccessoryId).collect(),
    };
    db.update_outfit(spooky, &grow(vec![2, 3, 1]))
        .await
        .unwrap();

    let skip = format!("pet=momo&outfit={}&piece=1&answer=skip", spooky.0);
    post(&app, &format!("{page}/outfit-piece"), &skip).await;
    let plan = db.get_post_plan(post_id).await.unwrap();
    assert_eq!(plan.looks.len(), 3, "Mochi's bow + the outfit's two");
    assert!(plan.outfits[0].known.contains(&AccessoryId(1)));
    let (_, html) = get(&app, &page).await;
    assert!(!html.contains("new piece"));

    // Forget the answer so the Pumpkin bow is on offer again...
    let mut plan = db.get_post_plan(post_id).await.unwrap();
    plan.outfits[0].known.retain(|&p| p != AccessoryId(1));
    db.update_post_plan(post_id, &crate::db::NewPostPlan::from(plan.clone()))
        .await
        .unwrap();
    let (_, html) = get(&app, &page).await;
    assert!(html.contains("has a new piece: Pumpkin bow"));
    // ...but once the post is published, it isn't offered.
    plan.post_date = Some(d(2026, 10, 1));
    db.update_post_plan(post_id, &crate::db::NewPostPlan::from(plan))
        .await
        .unwrap();
    let (_, html) = get(&app, &page).await;
    assert!(html.contains("Published"));
    assert!(!html.contains("new piece"));
}

// ---------------------------------------------------------------------------
// Done buttons (M12a)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn tasks_can_be_marked_done_from_the_calendar_and_the_post() {
    // Oct 21: ordering the Ghost scarf (bought) is due; nothing else yet.
    let (app, db, post_id) = setup(d(2026, 10, 21)).await;
    let (_, html) = get(&app, "/").await;
    assert!(html.contains("To do today"), "{html}");
    assert!(html.contains("action=\"/accessories/3/status\""));
    assert!(html.contains("✓ It arrived"));
    assert!(html.contains("<input type=\"hidden\" name=\"back\" value=\"/\">"));

    // The button marks the scarf ready and comes back to the calendar.
    let reply = post(&app, "/accessories/3/status", "status=ready&back=/").await;
    assert_eq!(reply.location.as_deref(), Some("/"));
    assert_eq!(
        db.get_accessory(AccessoryId(3)).await.unwrap().status,
        AccessoryStatus::Ready
    );
    let (_, html) = get(&app, "/").await;
    assert!(
        !html.contains("action=\"/accessories/3/status\""),
        "the task is gone"
    );

    // The post page: buying fabric, making bows, the backdrop and the shoot
    // get buttons.
    let page = format!("/posts/{}", post_id.0);
    let (_, html) = get(&app, &page).await;
    assert!(html.contains("action=\"/fabrics/1/stock\""));
    assert!(html.contains("✓ Bought it"));
    assert!(html.contains("✓ Made it"));
    // Timeline: buy fabric, make two bows, backdrop, shoot (the scarf is
    // done; publishing isn't tracked). The Backdrop box offers the last two
    // again, to mark them early.
    assert_eq!(html.matches("done-form").count(), 7);
    assert!(html.contains("action=\"/posts/1/setup/shoot\""));
    assert!(html.contains(&format!("name=\"back\" value=\"{page}\"")));

    // "Bought it" sets, never toggles: twice still leaves it in the stash.
    let bought = format!("in_stock=1&back={page}");
    let reply = post(&app, "/fabrics/1/stock", &bought).await;
    assert_eq!(reply.location.as_deref(), Some(page.as_str()));
    post(&app, "/fabrics/1/stock", &bought).await;
    assert!(db.get_fabric(FabricId(1)).await.unwrap().in_stock);

    // The lists' own buttons still flip, and a foreign address is ignored.
    let reply = post(&app, "/fabrics/1/stock", "back=https://evil.example").await;
    assert_eq!(reply.location.as_deref(), Some("/fabrics"));
    assert!(!db.get_fabric(FabricId(1)).await.unwrap().in_stock);
    let reply = post(
        &app,
        "/accessories/1/status",
        "status=ready&back=//evil.example",
    )
    .await;
    assert_eq!(reply.location.as_deref(), Some("/accessories"));
}

// ---------------------------------------------------------------------------
// Small helpers (M12c)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn grid_card_size_is_chosen_and_remembered() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;

    // The table has no size links; the grid has S / M / L, medium by default.
    let (_, html) = get(&app, "/accessories").await;
    assert!(!html.contains("aria-label=\"Card size\""));
    let (_, html) = get(&app, "/accessories?view=grid&tone=warm").await;
    assert!(html.contains("<div class=\"card-grid size-medium\">"));
    assert!(
        html.contains("href=\"/accessories?tone=warm&#38;view=grid&#38;size=large\""),
        "{html}"
    );

    // Choosing a size sets its own cookie; the view cookie is set too.
    let request = Request::get("/accessories?view=grid&size=large")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let cookies: Vec<&str> = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    assert_eq!(cookies.len(), 2, "{cookies:?}");
    assert!(cookies.iter().any(|c| c.starts_with("card_size=large;")));

    // The cookie carries the size to the fabrics grid.
    let request = Request::get("/fabrics?view=grid")
        .header(header::COOKIE, "card_size=large")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let html = String::from_utf8(
        to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("card-grid size-large"));
    assert!(
        html.contains("class=\"back-to-top hidden\""),
        "shown by page.js once scrolled"
    );
}

// ---------------------------------------------------------------------------
// Colors from photos chosen but not saved yet (M13b)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn chosen_photos_offer_their_colors_before_saving() {
    let (app, db, _, dir) = setup_with_photos(d(2026, 10, 5)).await;
    // The sample photo is one solid orange-brown.
    let name = crate::palette::nearest_name([200, 100, 50]);

    // Every color form has the (empty) box the chips go into.
    for page in ["/fabrics/new", "/accessories/new", "/fabrics/1"] {
        let (_, html) = get(&app, page).await;
        assert!(
            html.contains("class=\"color-ideas chosen-photo-ideas\" hidden"),
            "{page}"
        );
    }

    let reply = submit_multipart(&app, "/colors/from-photos", &[], &[&JPEG]).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.html.contains("From the photos you chose"));
    assert!(
        reply.html.contains(&format!("data-name=\"{name}\"")),
        "{}",
        reply.html
    );
    assert!(!reply.html.contains("<html"), "just the chips, not a page");

    // A color the form already has a shade for isn't offered again...
    let fields = [("color_name", name), ("color_hex", "#c86432")];
    let reply = submit_multipart(&app, "/colors/from-photos", &fields, &[&JPEG]).await;
    assert!(reply.html.contains("No new colors found"), "{}", reply.html);
    // ...but one with only a name is (the chip gives it the shade).
    let fields = [("color_name", name), ("color_hex", "")];
    let reply = submit_multipart(&app, "/colors/from-photos", &fields, &[&JPEG]).await;
    assert!(reply.html.contains(&format!("data-name=\"{name}\"")));

    // A file that isn't a photo is skipped, not an error.
    let reply = submit_multipart(&app, "/colors/from-photos", &[], &[b"not a photo"]).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert!(reply.html.contains("No new colors found"));

    // Nothing was saved: no photo records, no files.
    assert!(db.list_all_photos().await.unwrap().is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

// ---------------------------------------------------------------------------
// The palette (M15a)
// ---------------------------------------------------------------------------

/// The app on a real database file (backups need one) with a backups folder,
/// and four fabrics: blacks, a charcoal and a red (the palette has three
/// colors: "black" keeps the first shade it was saved with).
async fn setup_shades() -> (Router, Repository, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("live.db").display());
    let db = Repository::connect(&url).await.unwrap();
    let fabric = |name: &str, colors: Vec<Color>| crate::db::NewFabric {
        name: name.into(),
        description: String::new(),
        colors,
        keywords: vec![],
        in_stock: true,
    };
    for new in [
        fabric("Velvet", vec![Color::with_hex("black", "#101010")]),
        fabric("Satin", vec![Color::with_hex("black", "#101010")]),
        fabric(
            "Tweed",
            vec![
                Color::with_hex("charcoal", "#121212"),
                Color::with_hex("red", "#cc0000"),
            ],
        ),
        fabric("Felt", vec![Color::with_hex("black", "#141414")]),
    ] {
        db.create_fabric(&new).await.unwrap();
    }
    let mut state = AppState::new(db.clone(), PhotoStore::new(dir.path().join("photos")));
    state.backups = Some(dir.path().join("backups"));
    state.today_override = Some(d(2026, 11, 20));
    (router(state), db, dir)
}

/// The palette color called `name`.
async fn palette_id(db: &Repository, name: &str) -> i64 {
    db.list_palette()
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.name == name)
        .unwrap()
        .id
        .0
}

#[tokio::test]
async fn the_palette_lists_each_color_once_with_what_uses_it() {
    let (app, db, _dir) = setup_shades().await;
    // Felt's black was saved with another shade, but "black" is one color.
    assert_eq!(
        db.get_fabric(FabricId(4)).await.unwrap().colors,
        [Color::with_hex("black", "#101010")]
    );
    let (status, html) = get(&app, "/palette").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<p>3 colors.</p>"), "{html}");
    assert!(
        html.contains("<summary>3 items</summary>"),
        "black: Velvet, Satin, Felt"
    );
    assert!(html.contains("<a href=\"/fabrics/3\">Tweed</a>"));
    assert!(html.contains("<option value=\"charcoal\">"));
    // Red before black and charcoal: rainbow order, greys last.
    let table = &html[html.find("class=\"palette-table\"").unwrap()..];
    assert!(table.find(">red</span>").unwrap() < table.find(">black</span>").unwrap());
}

#[tokio::test]
async fn palette_colors_are_added_edited_and_deleted() {
    let (app, db, _dir) = setup_shades().await;
    let reply = post(&app, "/palette", "name=Teal&hex=%23008080").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(
        db.list_palette()
            .await
            .unwrap()
            .iter()
            .any(|c| c.name == "teal" && c.hex.as_deref() == Some("#008080"))
    );
    let reply = post(&app, "/palette", "name=Glitter&hex=%23ffffff&no_shade=on").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert!(
        db.list_palette()
            .await
            .unwrap()
            .iter()
            .any(|c| c.name == "glitter" && c.hex.is_none())
    );

    // Mistakes are explained.
    let reply = post(&app, "/palette", "name=BLACK&hex=%23000000").await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        reply
            .html
            .contains("There&#39;s already a color called “black”."),
        "{}",
        reply.html
    );
    let reply = post(&app, "/palette", "name=&hex=%23000000").await;
    assert!(reply.html.contains("Give the color a name."));

    // Reshading changes every item using it.
    let charcoal = palette_id(&db, "charcoal").await;
    let reply = post(
        &app,
        &format!("/palette/{charcoal}"),
        "name=charcoal&hex=%23333333",
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    assert_eq!(
        db.get_fabric(FabricId(3)).await.unwrap().colors[0]
            .hex
            .as_deref(),
        Some("#333333")
    );
    let reply = post(
        &app,
        &format!("/palette/{charcoal}"),
        "name=black&hex=%23333333",
    )
    .await;
    assert!(reply.html.contains("merge them instead"));

    // In use: not deleted. Unused: deleted.
    let reply = post(&app, &format!("/palette/{charcoal}/delete"), "").await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("still used"));
    let teal = palette_id(&db, "teal").await;
    let reply = post(&app, &format!("/palette/{teal}/delete"), "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn merging_palette_colors_previews_backs_up_and_applies() {
    let (app, db, dir) = setup_shades().await;
    let charcoal = palette_id(&db, "charcoal").await;

    let (_, html) = get(&app, &format!("/palette/{charcoal}/merge?into=nobody")).await;
    assert!(html.contains("There&#39;s no color called “nobody”."));
    let (_, html) = get(&app, &format!("/palette/{charcoal}/merge?into=charcoal")).await;
    assert!(html.contains("That&#39;s the same color."));

    // The preview changes nothing yet.
    let (_, html) = get(&app, &format!("/palette/{charcoal}/merge?into=Black")).await;
    assert!(
        html.contains("This changes <strong>1 item</strong>"),
        "{html}"
    );
    assert!(html.contains(">Tweed</a>"));
    assert_eq!(db.list_palette().await.unwrap().len(), 3);

    let reply = post(&app, &format!("/palette/{charcoal}/merge"), "into=Black").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let location = reply.location.unwrap();
    assert!(
        location
            .starts_with("/palette?done=Merged+charcoal+into+black&backup=munchiko-before-merge-"),
        "{location}"
    );
    assert_eq!(
        std::fs::read_dir(dir.path().join("backups"))
            .unwrap()
            .count(),
        1
    );
    assert_eq!(
        db.get_fabric(FabricId(3)).await.unwrap().colors,
        [
            Color::with_hex("black", "#101010"),
            Color::with_hex("red", "#cc0000")
        ]
    );
    assert_eq!(db.list_palette().await.unwrap().len(), 2);
    let (_, html) = get(&app, &location).await;
    assert!(html.contains("Merged charcoal into black. A copy of the database from before was saved as backups/munchiko-before-merge-"));
}

#[tokio::test]
async fn merging_needs_a_backups_folder() {
    // The in-memory test app has none: refused, nothing changes.
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    for name in ["Felt", "Velvet"] {
        db.create_fabric(&crate::db::NewFabric {
            name: name.into(),
            description: String::new(),
            colors: vec![Color::with_hex(name.to_lowercase(), "#141414")],
            keywords: vec![],
            in_stock: true,
        })
        .await
        .unwrap();
    }
    let felt = palette_id(&db, "felt").await;
    let reply = post(&app, &format!("/palette/{felt}/merge"), "into=velvet").await;
    assert_eq!(reply.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        db.list_palette()
            .await
            .unwrap()
            .iter()
            .filter(|c| c.name == "felt")
            .count(),
        1
    );
}

// ---------------------------------------------------------------------------
// Photo colors reuse your shades (M13e)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn photo_colors_reuse_a_shade_you_already_have() {
    let (app, db, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    // The sample photo is solid rgb(200, 100, 50); the stash has that shade,
    // under a name of its own.
    db.create_fabric(&crate::db::NewFabric {
        name: "Rust velvet".into(),
        description: String::new(),
        colors: vec![Color::with_hex("rust", "#c86432")],
        keywords: vec![],
        in_stock: true,
    })
    .await
    .unwrap();
    let reply = submit_multipart(&app, "/colors/from-photos", &[], &[&JPEG]).await;
    assert!(
        reply
            .html
            .contains("data-name=\"rust\" data-hex=\"#c86432\""),
        "{}",
        reply.html
    );
    assert!(reply.html.contains("<small class=\"muted\">yours</small>"));
    // Not offered again as a new shade under the built-in name.
    let builtin = crate::palette::nearest_name([200, 100, 50]);
    assert!(!reply.html.contains(&format!("data-name=\"{builtin}\"")) || builtin == "rust");
}

// ---------------------------------------------------------------------------
// Partner ideas (M14c)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn partner_ideas_come_from_fabrics_and_names() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // In the demo, the Pumpkin bow (Orange velvet + Black satin) and the Bat
    // bow are a set. A new bow of orange velvet, with no partner yet:
    let id = db
        .create_accessory(&crate::db::NewAccessory {
            kind: crate::models::AccessoryKind::Bow,
            name: "Pumpkin bow for Momo".into(),
            description: String::new(),
            colors: vec![],
            colors_from_fabrics: true,
            tags: vec![],
            fabrics: vec![crate::models::FabricUse {
                fabric_id: FabricId(1),
                role: FabricRole::Main,
            }],
            source: Source::Handmade,
            status: AccessoryStatus::Idea,
            make_days: None,
            quantity: 1,
            details: Default::default(),
        })
        .await
        .unwrap();

    let (_, html) = get(&app, &format!("/accessories/{}", id.0)).await;
    assert!(html.contains("Maybe the other half of this set"), "{html}");
    assert!(html.contains("data-name=\"Pumpkin bow\""));
    assert!(html.contains("same fabric: Orange velvet · name: pumpkin · also a bow"));
    assert!(html.contains("already in a set with Bat bow"));

    // An accessory that has a partner gets no ideas.
    let (_, html) = get(&app, "/accessories/1").await;
    assert!(!html.contains("Maybe the other half of this set"));

    // What's typed in the form: just the ideas, as a piece of HTML.
    let (status, part) = get(
        &app,
        "/accessories/partner-ideas?name=Ghost+costume&kind=costume&main_fabric=&middle_fabric=&accent_fabric=",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(part.contains("data-name=\"Ghost scarf\""), "{part}");
    assert!(part.contains("name: ghost"));
    assert!(!part.contains("<html"));
    // Nothing in common: nothing offered.
    let (_, part) = get(&app, "/accessories/partner-ideas?name=Zebra&kind=hat").await;
    assert!(!part.contains("partner-idea"));
}

#[tokio::test]
async fn hard_to_tell_apart_colors_are_pointed_out_until_kept_apart() {
    let (app, db, _dir) = setup_shades().await;
    let black = palette_id(&db, "black").await;
    let charcoal = palette_id(&db, "charcoal").await;
    let (_, html) = get(&app, "/palette").await;
    assert!(html.contains("Hard to tell apart (1)"), "{html}");
    assert!(html.contains(&format!("/palette/{charcoal}/merge?into=black")));
    // Each color's closest name from the survey, when it's not its own.
    assert!(html.contains("closest everyday name:"));

    let reply = post(
        &app,
        "/palette/keep-apart",
        &format!("a={charcoal}&b={black}"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let (_, html) = get(&app, "/palette").await;
    assert!(!html.contains("Hard to tell apart"));
    // Twice is fine; nonsense is refused.
    post(
        &app,
        "/palette/keep-apart",
        &format!("a={black}&b={charcoal}"),
    )
    .await;
    assert_eq!(db.kept_apart().await.unwrap().len(), 1);
    let reply = post(&app, "/palette/keep-apart", "a=x&b=1").await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);

    // Merging one away takes the pair with it.
    post(&app, &format!("/palette/{charcoal}/merge"), "into=black").await;
    assert!(db.kept_apart().await.unwrap().is_empty());
}

#[tokio::test]
async fn closest_name_hints_can_be_dismissed() {
    let (app, db, _dir) = setup_shades().await;
    let charcoal = palette_id(&db, "charcoal").await;
    let hints = |html: &str| html.matches("closest everyday name:").count();
    let (_, html) = get(&app, "/palette").await;
    let before = hints(&html);
    assert!(before >= 1, "charcoal's shade has another everyday name");
    assert!(html.contains(&format!("Keep all current names ({before})")));
    assert!(html.contains(&format!("action=\"/palette/{charcoal}/keep-name\"")));

    // Keep one name: its hint goes, the others stay.
    let reply = post(&app, &format!("/palette/{charcoal}/keep-name"), "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let (_, html) = get(&app, "/palette").await;
    assert_eq!(hints(&html), before - 1);
    assert!(!html.contains(&format!("action=\"/palette/{charcoal}/keep-name\"")));

    // Keep them all: no hints, no button.
    post(&app, "/palette/keep-names", "").await;
    let (_, html) = get(&app, "/palette").await;
    assert_eq!(hints(&html), 0);
    assert!(!html.contains("Keep all current names"));

    // A color added later gets its hint until its name is kept too.
    post(&app, "/palette", "name=my+lime&hex=%2399dd00").await;
    let (_, html) = get(&app, "/palette").await;
    assert_eq!(hints(&html), 1);
}

#[tokio::test]
async fn a_color_can_take_its_suggested_name_in_one_click() {
    let (app, db, _dir) = setup_shades().await;
    // A new color whose suggestion is free: renamed, same shade.
    post(&app, "/palette", "name=my+lime&hex=%2399dd00").await;
    let lime = palette_id(&db, "my lime").await;
    let suggestion = crate::palette::nearest_name([0x99, 0xdd, 0x00]);
    let (_, html) = get(&app, "/palette").await;
    assert!(html.contains(&format!("use “{suggestion}”")), "{html}");
    let reply = post(&app, &format!("/palette/{lime}/use-suggestion"), "").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let renamed = db
        .list_palette()
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id.0 == lime)
        .unwrap();
    assert_eq!(renamed.name, suggestion);
    assert_eq!(renamed.hex.as_deref(), Some("#99dd00"));

    // Charcoal's suggestion is a name another color already has: the link
    // says "merge into" and leads to the merge preview, renaming nothing.
    let charcoal = palette_id(&db, "charcoal").await;
    let taken = crate::palette::nearest_name([0x12, 0x12, 0x12]);
    post(
        &app,
        "/palette",
        &format!("name={}&hex=%23000000", taken.replace(' ', "+")),
    )
    .await;
    let (_, html) = get(&app, "/palette").await;
    assert!(html.contains(&format!("merge into “{taken}”")), "{html}");
    let reply = post(&app, &format!("/palette/{charcoal}/use-suggestion"), "").await;
    assert_eq!(
        reply.location.as_deref(),
        Some(format!("/palette/{charcoal}/merge?into={}", taken.replace(' ', "+")).as_str())
    );
    assert!(
        db.list_palette()
            .await
            .unwrap()
            .iter()
            .any(|c| c.name == "charcoal")
    );
}

#[tokio::test]
async fn merging_keeps_only_the_newest_ten_backups() {
    let (app, db, dir) = setup_shades().await;
    let folder = dir.path().join("backups");
    std::fs::create_dir_all(&folder).unwrap();
    for i in 0..12 {
        std::fs::write(
            folder.join(format!(
                "munchiko-before-merge-2026-01-{:02}-000000000.db",
                i + 1
            )),
            "old",
        )
        .unwrap();
    }
    std::fs::write(
        folder.join("munchiko-before-palette-2026-11-23.db"),
        "keep me",
    )
    .unwrap();

    let charcoal = palette_id(&db, "charcoal").await;
    let reply = post(&app, &format!("/palette/{charcoal}/merge"), "into=black").await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);

    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let merges: Vec<&String> = names
        .iter()
        .filter(|n| n.starts_with("munchiko-before-merge-"))
        .collect();
    assert_eq!(merges.len(), 10, "{names:?}");
    assert!(
        !names.contains(&"munchiko-before-merge-2026-01-01-000000000.db".to_string()),
        "oldest gone"
    );
    // The backup just made (named in the redirect) is one of the ten.
    let location = reply.location.unwrap();
    let made = location.split("backup=").nth(1).unwrap();
    assert!(names.iter().any(|n| n == made), "{made} kept");
    assert!(
        names.contains(&"munchiko-before-palette-2026-11-23.db".to_string()),
        "not the app's: kept"
    );
}

#[tokio::test]
async fn an_accessory_without_a_partner_offers_the_other_pets_version() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // Ghost scarf (3) has no partner and doesn't say who it's for: either pet.
    let (_, html) = get(&app, "/accessories/3").await;
    assert!(html.contains("href=\"/accessories/new?partner_of=3&#38;pet=mochi\""));
    assert!(html.contains("+ Make Momo&#39;s version"), "{html}");
    // Pumpkin bow (1) is already in a set with Bat bow.
    let (_, html) = get(&app, "/accessories/1").await;
    assert!(!html.contains("class=\"other-versions\""));

    // The copy's form: shared parts kept, Momo's, partnered with the scarf.
    let (status, html) = get(&app, "/accessories/new?partner_of=3&pet=momo").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Momo&#39;s version of Ghost scarf"));
    assert!(html.contains("<option value=\"scarf\" selected>"));
    assert!(html.contains("<option value=\"momo\" selected>"));
    assert!(html.contains("name=\"partner\" value=\"Ghost scarf\""));
    assert!(
        html.contains("name=\"name\" value=\"\""),
        "the name starts empty"
    );
    assert!(
        html.contains("action=\"/accessories\""),
        "it's a new accessory"
    );

    assert_eq!(
        get(&app, "/accessories/new?partner_of=99&pet=momo").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, "/accessories/new?partner_of=3&pet=rex").await.0,
        StatusCode::BAD_REQUEST
    );
    // Nothing was saved by opening the form.
    assert_eq!(db.list_accessories().await.unwrap().len(), 3);
}

#[tokio::test]
async fn saving_one_pets_accessory_leads_to_making_the_other() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // Made for Mochi, no partner: back to its page to offer Momo's version.
    let body = bow_form(
        "Star+bow+Large",
        "main_fabric=&middle_fabric=&accent_fabric=",
    ) + "&made_for=mochi&size=large";
    let reply = post(&app, "/accessories", &body).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.html);
    let location = reply.location.unwrap();
    assert_eq!(location, "/accessories/4?saved=1");
    let (_, html) = get(&app, &location).await;
    assert!(html.contains("✓ Saved."));
    assert!(html.contains("+ Make Momo&#39;s version"));
    assert!(
        !html.contains("+ Make Mochi&#39;s version"),
        "it's Mochi's already"
    );

    // Momo's version, as the copied form sends it: paired both ways, and
    // back to the list (nothing left to offer).
    let body = bow_form(
        "Star+bow+Small",
        "main_fabric=&middle_fabric=&accent_fabric=",
    )
    .replace("partner=", "partner=star+bow+large")
        + "&made_for=momo&size=small";
    let reply = post(&app, "/accessories", &body).await;
    assert_eq!(reply.location.as_deref(), Some("/accessories"));
    let all = db.list_accessories().await.unwrap();
    let large = all.iter().find(|a| a.name == "Star bow Large").unwrap();
    let small = all.iter().find(|a| a.name == "Star bow Small").unwrap();
    assert_eq!(large.pair_id, Some(small.id));
    assert_eq!(small.pair_id, Some(large.id));

    // Not saying who it's for keeps the old behavior: back to the list.
    let body = bow_form("Moon+bow", "main_fabric=&middle_fabric=&accent_fabric=");
    let reply = post(&app, "/accessories", &body).await;
    assert_eq!(reply.location.as_deref(), Some("/accessories"));
}

#[tokio::test]
async fn more_details_fold_open_only_when_used() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    let (_, html) = get(&app, "/accessories/new").await;
    assert!(
        html.contains("<details class=\"more-details\" >"),
        "closed when empty"
    );
    // A mistake opens it (the message may be about a field inside).
    let body = bow_form("Moon+bow", "main_fabric=&middle_fabric=&accent_fabric=") + "&quantity=0";
    let reply = post(&app, "/accessories", &body).await;
    assert_eq!(reply.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply.html.contains("<details class=\"more-details\" open>"));
}

#[tokio::test]
async fn the_shape_row_is_shown_for_bows_only() {
    let (app, _, _) = setup(d(2026, 10, 5)).await;
    // Pumpkin bow (1) is a bow; Ghost scarf (3) isn't.
    let (_, bow) = get(&app, "/accessories/1").await;
    assert!(bow.contains("class=\"style-boxes bow-shape\" >"));
    let (_, scarf) = get(&app, "/accessories/3").await;
    assert!(scarf.contains("class=\"style-boxes bow-shape\" hidden>"));
}

#[tokio::test]
async fn the_tidy_page_fills_in_ticked_details_and_remembers_the_rest() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    // Nothing in the example data says a size, pet, shape…: no link, empty page.
    let (_, list) = get(&app, "/accessories").await;
    assert!(!list.contains("/accessories/tidy"));
    let (_, html) = get(&app, "/accessories/tidy").await;
    assert!(html.contains("Nothing left to suggest"));

    let body = bow_form(
        "Moose+Bow+Tie",
        "main_fabric=&middle_fabric=&accent_fabric=",
    )
    .replace(
        "description=",
        "description=Small+velcro+bow+tie%2C+made+for+Mochi",
    );
    assert_eq!(
        post(&app, "/accessories", &body).await.status,
        StatusCode::SEE_OTHER
    );

    let (_, list) = get(&app, "/accessories").await;
    assert!(list.contains("✨ Fill in details (1)"), "{list}");
    let (_, html) = get(&app, "/accessories/tidy").await;
    // The words read are marked (overlapping ones joined).
    assert!(
        html.contains("<mark>Small velcro bow tie</mark>, made <mark>for Mochi</mark>"),
        "{html}"
    );
    for key in [
        "4:size:small",
        "4:made_for:mochi",
        "4:shape:bow_tie",
        "4:attachment:velcro",
    ] {
        assert!(
            html.contains(&format!("name=\"accept\" value=\"{key}\" checked>")),
            "{key}"
        );
    }

    // Untick "made for Mochi"; a made-up key is ignored.
    let reply = post(
        &app,
        "/accessories/tidy",
        "shown=4%3Asize%3Asmall&accept=4%3Asize%3Asmall\
         &shown=4%3Amade_for%3Amochi\
         &shown=4%3Ashape%3Abow_tie&accept=4%3Ashape%3Abow_tie\
         &shown=4%3Aattachment%3Avelcro&accept=4%3Aattachment%3Avelcro\
         &shown=1%3Asize%3Alarge&accept=1%3Asize%3Alarge",
    )
    .await;
    assert_eq!(
        reply.location.as_deref(),
        Some("/accessories/tidy?filled=3&declined=1")
    );
    let moose = db.get_accessory(AccessoryId(4)).await.unwrap().details;
    assert_eq!(moose.size, Some(Size::Small));
    assert_eq!(moose.shape, Some(Shape::BowTie));
    assert_eq!(moose.attachments, [Attachment::Velcro]);
    assert_eq!(moose.made_for, None, "declined");
    assert_eq!(
        db.get_accessory(AccessoryId(1)).await.unwrap().details.size,
        None
    );

    // Everything decided: the page says so, and the link is gone.
    let (_, html) = get(&app, "/accessories/tidy?filled=3&declined=1").await;
    assert!(html.contains("Filled in 3 details. 1 won&#39;t be suggested again."));
    assert!(html.contains("Nothing left to suggest"));
    let (_, list) = get(&app, "/accessories").await;
    assert!(!list.contains("/accessories/tidy"));
}

#[tokio::test]
async fn ideas_show_each_items_photo() {
    let (app, db, _, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    // Pumpkin bow (1) gets a photo; Bat bow (2) has none.
    let reply = upload(&app, "/accessories/1/photos", &[&JPEG], SAME_SITE).await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER);
    let photo = db
        .list_photos(PhotoOwner::Accessory(AccessoryId(1)))
        .await
        .unwrap()[0]
        .id;

    for page in [
        format!("/events/{}", halloween(&db).await.0),
        format!("/posts/new?event={}", halloween(&db).await.0),
    ] {
        let (_, html) = get(&app, &page).await;
        let ideas = ideas_box(&html);
        assert!(
            ideas.contains(&format!(
                "<a href=\"/accessories/1\" class=\"idea-thumb\" tabindex=\"-1\" aria-hidden=\"true\"><img src=\"/photos/{}/thumb\"",
                photo.0
            )),
            "{page}: {ideas}"
        );
        assert!(
            ideas.contains("<a href=\"/accessories/2\" class=\"idea-thumb\" tabindex=\"-1\" aria-hidden=\"true\"></a>"),
            "{page}: an empty square without a photo"
        );
    }
}

#[tokio::test]
async fn the_calendar_points_out_upcoming_events_with_nothing_planned() {
    let (app, db, _) = setup(d(2026, 10, 5)).await;
    let birthday = db
        .list_events()
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.name == "Mochi's Birthday" && e.start == d(2026, 10, 15))
        .unwrap()
        .id;

    let (_, html) = get(&app, "/").await;
    let start = html
        .find("Coming up, nothing planned")
        .expect("a nudge box");
    let nudge = &html[start..start + html[start..].find("</article>").unwrap()];
    assert!(
        nudge.contains("Mochi&#39;s Birthday</a> (Thu Oct 15, in 10 days)"),
        "{nudge}"
    );
    assert!(nudge.contains("A new bow: start by Thu Oct 8."));
    assert!(nudge.contains(&format!("href=\"/posts/new?event={}\"", birthday.0)));
    assert!(
        !nudge.contains("Halloween"),
        "has a post (and is 26 days away)"
    );

    // Skip it: back to the calendar, and it's gone from the box.
    let reply = post(
        &app,
        &format!("/events/{}/skip", birthday.0),
        "skip=1&back=%2F",
    )
    .await;
    assert_eq!(reply.location.as_deref(), Some("/"));
    let (_, html) = get(&app, "/").await;
    assert!(!html.contains("Mochi&#39;s Birthday</a> (Thu Oct 15"));

    // Its page says so and can undo it.
    let (_, page) = get(&app, &format!("/events/{}", birthday.0)).await;
    assert!(page.contains("Skipped: the calendar won't point it out."));
    let reply = post(&app, &format!("/events/{}/skip", birthday.0), "skip=0").await;
    assert_eq!(reply.location, Some(format!("/events/{}", birthday.0)));
    let (_, html) = get(&app, "/").await;
    assert!(html.contains("Mochi&#39;s Birthday</a> (Thu Oct 15"));

    assert_eq!(
        post(&app, &format!("/events/{}/skip", birthday.0), "skip=maybe")
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn a_shoot_done_early_or_old_photos_leave_only_publishing() {
    let (app, db, post_id) = setup(d(2026, 10, 5)).await;
    let page = format!("/posts/{}", post_id.0);

    // Mark the shoot done today (Oct 5), long before it was planned.
    let reply = post(
        &app,
        &format!("{page}/setup/shoot"),
        &format!("done=1&back={}", page.replace('/', "%2F")),
    )
    .await;
    assert_eq!(reply.location.as_deref(), Some(page.as_str()));
    assert_eq!(
        db.get_post_plan(post_id).await.unwrap().setup.shot_on,
        Some(d(2026, 10, 5))
    );
    let (_, html) = get(&app, &page).await;
    assert!(html.contains("✓ Photo shoot done Mon Oct 5"));
    assert_eq!(html.matches("done-form").count(), 0, "nothing left to mark");
    assert!(
        !html.contains("Make Pumpkin bow"),
        "the bows were worn already"
    );
    // The calendar has only the publish day left for it.
    let (_, html) = get(&app, "/calendar/2026/10").await;
    assert!(!html.contains("Photo shoot with"));
    assert!(!html.contains("Build the backdrop"));

    // Undo brings the prep back.
    post(&app, &format!("{page}/setup/shoot"), "done=0").await;
    let (_, html) = get(&app, &page).await;
    assert!(html.contains("Make Pumpkin bow"));
    assert!(html.contains("✓ Shot it"));
    // Forms can't go inside a <p> (the browser would move them out of it).
    assert!(html.contains("<div class=\"setup-buttons\">"));

    // A post with photos from before (throwback) has no backdrop or shoot.
    let event = halloween(&db).await.0;
    let reply = post(
        &app,
        "/posts",
        &format!("title=Throwback&event={event}&when=date&post_date=2026-10-29&photos=existing&backdrop=&notes="),
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.html);
    let throwback = reply.location.unwrap();
    let (_, html) = get(&app, &throwback).await;
    assert!(html.contains("📷 Uses photos from before"));
    assert!(!html.contains("Build the backdrop"));
    assert!(!html.contains("Photo shoot with"));

    // Unknown step or value.
    assert_eq!(
        post(&app, &format!("{page}/setup/lights"), "done=1")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(&app, &format!("{page}/setup/shoot"), "done=yes")
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn the_post_form_puts_worn_pieces_and_ideas_first() {
    let (app, db, post_id, _dir) = setup_with_photos(d(2026, 10, 5)).await;
    upload(&app, "/accessories/2/photos", &[&JPEG], SAME_SITE).await;
    let photo = db
        .list_photos(PhotoOwner::Accessory(AccessoryId(2)))
        .await
        .unwrap()[0]
        .id;

    // The Halloween post: Mochi wears Pumpkin bow + Ghost scarf, Momo Bat bow.
    let (_, html) = get(&app, &format!("/posts/{}/edit", post_id.0)).await;
    let momo = &html[html.find("<strong>Momo wears</strong>").unwrap()..];
    let momo = &momo[..momo.find("</fieldset>").unwrap()];
    let wearing = momo.find("Wearing").expect("a Wearing section");
    let ideas = momo
        .find("Ideas for this event")
        .expect("the event's ideas");
    assert!(wearing < ideas);
    // Bat bow is worn (with its photo), so it's under Wearing, not an idea.
    let bat = momo.find("value=\"2\" checked").unwrap();
    assert!(wearing < bat && bat < ideas, "{momo}");
    assert!(momo.contains(&format!("src=\"/photos/{}/thumb\"", photo.0)));
    // Pumpkin bow and Ghost scarf are Halloween ideas for Momo.
    assert!(momo[ideas..].contains("Pumpkin bow"));
    assert!(momo[ideas..].contains("Ghost scarf"));
    assert!(momo.contains("class=\"item-search\""));

    // Without an event, nothing is an idea: everything folds by kind.
    let (_, html) = get(&app, "/posts/new").await;
    assert!(!html.contains("Ideas for this event"));
    assert!(html.contains("<summary>Bows (2)</summary>"));
    assert!(html.contains("<summary>Scarves (1)</summary>"));
}
