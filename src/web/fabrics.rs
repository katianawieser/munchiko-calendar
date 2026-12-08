//! Fabric pages: the stash and shopping list, plus the add/edit form.
//!
//! Every form follows the same pattern ("Post/Redirect/Get"): the form POSTs,
//! and on success the server answers with a redirect to a normal page. That
//! way refreshing the page afterwards doesn't submit the form a second time.
//! On a mistake the form is shown again with the user's input and a message.

use std::collections::HashMap;

use askama::Template;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};

use super::blockers::{self, Blockers};
use super::browse::{Browse, Controls};
use super::colors;
use super::forms::{
    ColorRow, FormData, color_rows, color_rows_from_form, join_list, local_back, read_colors,
    split_list,
};
use super::photos::{self, FormWithPhotos, IdeaGroup, PhotoSection};
use super::{AppError, AppState, load_usage, render};
use crate::db::{DbError, NewFabric};
use crate::models::{Accessory, Color, Fabric, FabricId, PhotoOwner};
use crate::suggest;

// ---------------------------------------------------------------------------
// /fabrics
// ---------------------------------------------------------------------------

struct FabricRow {
    href: String,
    /// The fabric's first photo, if it has one.
    thumb: Option<String>,
    stock_action: String,
    name: String,
    colors: Vec<Color>,
    keywords: String,
    pairs_with: String,
    used_by: String,
}

/// "In the stash" or "Shopping list".
struct Section {
    heading: &'static str,
    /// The button that moves a fabric to the other section.
    move_label: &'static str,
    rows: Vec<FabricRow>,
}

#[derive(Template)]
#[template(path = "fabrics.html")]
struct FabricsPage {
    sections: Vec<Section>,
    grid: bool,
    /// "small", "medium" or "large" (the grid's CSS class).
    card_size: &'static str,
    controls: Controls,
    /// Shown when a filter is on, since some fabrics may be hidden.
    filtered: bool,
}

/// Names of the accessories that use `fabric`, for "used by" and for
/// explaining why it can't be deleted.
fn used_by(fabric: FabricId, accessories: &[Accessory]) -> Vec<String> {
    accessories
        .iter()
        .filter(|a| a.fabrics.iter().any(|u| u.fabric_id == fabric))
        .map(|a| a.name.clone())
        .collect()
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let browse = Browse::read(&query, &headers);
    let fabrics = state.db.list_fabrics().await?;
    let accessories = state.db.list_accessories().await?;
    let thumbnails = photos::thumbnails(&state).await?;
    let name_of = |id: &FabricId| {
        fabrics
            .iter()
            .find(|f| f.id == *id)
            .map(|f| f.name.clone())
            .unwrap_or_default()
    };

    let (mut in_stock, mut shopping) = (Vec::new(), Vec::new());
    for fabric in fabrics
        .iter()
        .filter(|f| browse.keeps(&f.colors, &f.keywords))
    {
        let row = FabricRow {
            href: format!("/fabrics/{}", fabric.id.0),
            thumb: thumbnails.get(&PhotoOwner::Fabric(fabric.id)).cloned(),
            stock_action: format!("/fabrics/{}/stock", fabric.id.0),
            name: fabric.name.clone(),
            colors: fabric.colors.clone(),
            keywords: join_list(&fabric.keywords),
            pairs_with: fabric
                .pairings
                .iter()
                .map(name_of)
                .collect::<Vec<_>>()
                .join(", "),
            used_by: used_by(fabric.id, &accessories).join(", "),
        };
        if fabric.in_stock {
            in_stock.push(row);
        } else {
            shopping.push(row);
        }
    }
    browse.sort(&mut in_stock, |row| &row.colors);
    browse.sort(&mut shopping, |row| &row.colors);
    let sections = vec![
        Section {
            heading: "In the stash",
            move_label: "Used up",
            rows: in_stock,
        },
        Section {
            heading: "Shopping list",
            move_label: "Bought it",
            rows: shopping,
        },
    ];
    let mut response = render(FabricsPage {
        sections,
        grid: browse.is_grid(),
        card_size: browse.size_name(),
        controls: browse.controls(
            "/fabrics",
            vec![],
            &[],
            fabrics.iter().flat_map(|f| &f.keywords),
        ),
        filtered: browse.tone.is_some(),
    })?
    .into_response();
    for (name, value) in browse.cookies() {
        response.headers_mut().append(name, value);
    }
    Ok(response)
}

/// Move a fabric between the stash and the shopping list. The list's
/// buttons flip it; a task's "Bought it" sends `in_stock=1` to set it, so
/// clicking twice can't flip it back. `back` says where to return to.
pub async fn toggle_stock(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Result<Redirect, AppError> {
    let form = FormData::new(pairs);
    let fabric = state.db.get_fabric(FabricId(id)).await?;
    let in_stock = match form.text("in_stock").as_str() {
        "1" => true,
        "0" => false,
        _ => !fabric.in_stock,
    };
    state.db.set_fabric_in_stock(fabric.id, in_stock).await?;
    Ok(Redirect::to(&local_back(&form.text("back"), "/fabrics")))
}

// ---------------------------------------------------------------------------
// The add / edit form
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "fabric_form.html")]
struct FabricFormPage {
    heading: String,
    /// Where the form posts to.
    action: String,
    /// Set when editing, for the delete button.
    delete_action: Option<String>,
    name: String,
    description: String,
    colors: Vec<ColorRow>,
    keywords: String,
    in_stock: bool,
    /// "Looks good with": chosen, likely matches, and the rest (see
    /// [`pair_tiles`]). Filled in by `form_response`, which loads photos.
    pairs: PairTiles,
    /// The fabric whose likely matches to show (`None` for a new fabric).
    pairing_for: Option<FabricId>,
    /// Ticked "looks good with" fabrics, as saved or as submitted.
    pair_ticked: Vec<FabricId>,
    /// What's in the way of deleting it, shown instead of the delete button.
    blocked: Blockers,
    photos: PhotoSection,
    /// Main colors of its photos, offered beside the color rows.
    color_ideas: Vec<IdeaGroup>,
    /// The palette, for the color name boxes and "Pick from your palette".
    palette: Vec<colors::PaletteOption>,
    errors: Vec<String>,
}

impl FabricFormPage {
    /// The form for `editing` (or a new fabric), with every other fabric
    /// offered as a pairing.
    fn new(editing: Option<&Fabric>) -> Self {
        let pairs = PairTiles::default();
        let pairing_for = editing.map(|f| f.id);
        let pair_ticked = editing.map(|f| f.pairings.clone()).unwrap_or_default();
        match editing {
            Some(f) => Self {
                heading: format!("Edit {}", f.name),
                action: format!("/fabrics/{}", f.id.0),
                delete_action: Some(format!("/fabrics/{}/delete", f.id.0)),
                name: f.name.clone(),
                description: f.description.clone(),
                colors: color_rows(&f.colors),
                keywords: join_list(&f.keywords),
                in_stock: f.in_stock,
                pairs,
                pairing_for,
                pair_ticked,
                blocked: Blockers::default(),
                photos: PhotoSection::unsaved(),
                color_ideas: Vec::new(),
                palette: Vec::new(),
                errors: Vec::new(),
            },
            None => Self {
                heading: "New fabric".into(),
                action: "/fabrics".into(),
                delete_action: None,
                name: String::new(),
                description: String::new(),
                colors: color_rows(&[]),
                keywords: String::new(),
                in_stock: true,
                pairs,
                pairing_for,
                pair_ticked,
                blocked: Blockers::default(),
                photos: PhotoSection::unsaved(),
                color_ideas: Vec::new(),
                palette: Vec::new(),
                errors: Vec::new(),
            },
        }
    }

    /// Put the submitted values back into the form, so a mistake doesn't
    /// wipe out what was typed.
    fn refill(mut self, form: &FormData, errors: Vec<String>) -> Self {
        self.name = form.text("name");
        self.description = form.text("description");
        self.colors = color_rows_from_form(form);
        self.keywords = form.text("keywords");
        self.in_stock = form.checked("in_stock");
        self.pair_ticked = form
            .all("pairs")
            .filter_map(|v| v.parse().ok().map(FabricId))
            .collect();
        self.errors = errors;
        self
    }
}

/// One fabric in "Looks good with": a checkbox with its photo (or color
/// dots) and why it's there.
#[derive(Debug, Clone, PartialEq)]
struct PairTile {
    value: String,
    name: String,
    thumb: Option<String>,
    colors: Vec<Color>,
    /// "tags: batik · colors: red" for a likely match, else empty.
    note: String,
    ticked: bool,
    /// Lowercase name and tags, for the page's search box.
    search: String,
}

/// "Looks good with", split so a fabric shows exactly once: what's chosen,
/// up to [`PAIRING_IDEAS`] likely matches, then everything else (folded, with
/// a search box). All of them are the same `pairs` checkboxes.
#[derive(Debug, Clone, Default, PartialEq)]
struct PairTiles {
    chosen: Vec<PairTile>,
    ideas: Vec<PairTile>,
    rest: Vec<PairTile>,
}

impl PairTiles {
    fn is_empty(&self) -> bool {
        self.chosen.is_empty() && self.ideas.is_empty() && self.rest.is_empty()
    }
}

/// How many likely matches to show (the real partner was in the top 8 for
/// 85% of real pairings; see `suggest::pairing_ideas`).
const PAIRING_IDEAS: usize = 8;

/// The tiles for the fabric `of` (`None` while it's new: no likely matches
/// yet). `this` is the fabric being edited, never offered as its own pair.
fn pair_tiles(
    of: Option<&Fabric>,
    this: Option<FabricId>,
    fabrics: &[Fabric],
    ticked: &[FabricId],
    thumbnails: &HashMap<PhotoOwner, String>,
) -> PairTiles {
    let ideas = of.map_or_else(Vec::new, |f| {
        suggest::pairing_ideas(f, fabrics, ticked, PAIRING_IDEAS)
    });
    let tile = |f: &Fabric, note: String| PairTile {
        value: f.id.0.to_string(),
        name: f.name.clone(),
        thumb: thumbnails.get(&PhotoOwner::Fabric(f.id)).cloned(),
        colors: f.colors.clone(),
        note,
        ticked: ticked.contains(&f.id),
        search: std::iter::once(f.name.as_str())
            .chain(f.keywords.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
    };
    let others = || fabrics.iter().filter(|f| Some(f.id) != this);
    let mut tiles = PairTiles {
        chosen: others()
            .filter(|f| ticked.contains(&f.id))
            .map(|f| tile(f, String::new()))
            .collect(),
        ideas: ideas
            .iter()
            .filter_map(|idea| {
                let f = fabrics.iter().find(|f| f.id == idea.fabric)?;
                Some(tile(f, idea.reasons.join(" · ")))
            })
            .collect(),
        rest: Vec::new(),
    };
    tiles.rest = others()
        .filter(|f| !ticked.contains(&f.id) && !ideas.iter().any(|i| i.fabric == f.id))
        .map(|f| tile(f, String::new()))
        .collect();
    tiles
}

/// What a valid form submission contains.
struct FabricInput {
    fabric: NewFabric,
    pairings: Vec<FabricId>,
}

fn read_form(form: &FormData) -> Result<FabricInput, Vec<String>> {
    let mut errors = Vec::new();
    let name = form.text("name");
    if name.is_empty() {
        errors.push("Give the fabric a name.".to_string());
    }
    let colors = read_colors(form).unwrap_or_else(|color_errors| {
        errors.extend(color_errors);
        Vec::new()
    });
    let mut pairings = Vec::new();
    for value in form.all("pairs") {
        match value.parse() {
            Ok(id) => pairings.push(FabricId(id)),
            Err(_) => errors.push(format!("{value:?} isn't a fabric.")),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(FabricInput {
        fabric: NewFabric {
            name,
            description: form.text("description"),
            colors,
            keywords: split_list(&form.text("keywords")),
            in_stock: form.checked("in_stock"),
        },
        pairings,
    })
}

/// The edit form for `fabric`, including what would block deleting it.
async fn edit_page(state: &AppState, fabric: &Fabric) -> Result<FabricFormPage, AppError> {
    let mut page = FabricFormPage::new(Some(fabric));
    page.blocked = blockers::for_fabric(fabric.id, &load_usage(state).await?);
    let photos = state.db.list_photos(PhotoOwner::Fabric(fabric.id)).await?;
    page.photos = PhotoSection::gallery(PhotoOwner::Fabric(fabric.id), &fabric.name, &photos);
    page.color_ideas = photos::color_ideas(state, &photos, &fabric.colors).await;
    Ok(page)
}

/// Show the form again with a status code saying what went wrong.
/// Show the form with `status`. Every form page goes through here, so this
/// is where the palette (for the color rows) is added.
async fn form_response(
    state: &AppState,
    status: StatusCode,
    mut page: FabricFormPage,
) -> Result<Response, AppError> {
    page.palette = colors::palette_options(&state.db.list_palette().await?);
    let fabrics = state.db.list_fabrics().await?;
    let of = page
        .pairing_for
        .and_then(|id| fabrics.iter().find(|f| f.id == id));
    page.pairs = pair_tiles(
        of,
        page.pairing_for,
        &fabrics,
        &page.pair_ticked,
        &photos::thumbnails(state).await?,
    );
    Ok((status, render(page)?).into_response())
}

pub async fn new_form(State(state): State<AppState>) -> Result<Response, AppError> {
    form_response(&state, StatusCode::OK, FabricFormPage::new(None)).await
}

pub async fn create(
    State(state): State<AppState>,
    FormWithPhotos { form, photos }: FormWithPhotos,
) -> Result<Response, AppError> {
    let chosen = !photos.is_empty();
    let checked = photos::with_photos(
        read_form(&form),
        photos::prepare_all(&state, photos).await,
        chosen,
    );
    let (input, files) = match checked {
        Ok(ok) => ok,
        Err(errors) => {
            let page = FabricFormPage::new(None).refill(&form, errors);
            // 422: the request arrived fine, but its content needs fixing.
            return form_response(&state, StatusCode::UNPROCESSABLE_ENTITY, page).await;
        }
    };
    let id = state.db.create_fabric(&input.fabric).await?;
    state.db.set_fabric_pairings(id, &input.pairings).await?;
    photos::save_all(&state, PhotoOwner::Fabric(id), files).await?;
    Ok(Redirect::to("/fabrics").into_response())
}

pub async fn edit_form(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    let fabric = state.db.get_fabric(FabricId(id)).await?;
    form_response(&state, StatusCode::OK, edit_page(&state, &fabric).await?).await
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    FormWithPhotos { form, photos }: FormWithPhotos,
) -> Result<Response, AppError> {
    let fabric = state.db.get_fabric(FabricId(id)).await?;
    let chosen = !photos.is_empty();
    let checked = photos::with_photos(
        read_form(&form),
        photos::prepare_all(&state, photos).await,
        chosen,
    );
    let (input, files) = match checked {
        Ok(ok) => ok,
        Err(errors) => {
            let page = edit_page(&state, &fabric).await?.refill(&form, errors);
            return form_response(&state, StatusCode::UNPROCESSABLE_ENTITY, page).await;
        }
    };
    state.db.update_fabric(fabric.id, &input.fabric).await?;
    state
        .db
        .set_fabric_pairings(fabric.id, &input.pairings)
        .await?;
    photos::save_all(&state, PhotoOwner::Fabric(fabric.id), files).await?;
    Ok(Redirect::to("/fabrics").into_response())
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    // Note the photos first: deleting the fabric deletes their records.
    let photo_files = state
        .db
        .list_photos(PhotoOwner::Fabric(FabricId(id)))
        .await?;
    match state.db.delete_fabric(FabricId(id)).await {
        Ok(()) => {
            photos::remove_files(&state, &photo_files).await;
            Ok(Redirect::to("/fabrics").into_response())
        }
        Err(DbError::InUse { .. }) => {
            // Show the edit page with the chain of what's in the way.
            let fabric = state.db.get_fabric(FabricId(id)).await?;
            let mut page = edit_page(&state, &fabric).await?;
            page.errors = vec![format!(
                "{} is still in use, so it can't be deleted yet.",
                fabric.name
            )];
            // 409 Conflict: the request clashes with the current data.
            form_response(&state, StatusCode::CONFLICT, page).await
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fabric(id: i64, name: &str, tags: &[&str]) -> Fabric {
        Fabric {
            id: FabricId(id),
            name: name.into(),
            description: String::new(),
            colors: vec![],
            keywords: tags.iter().map(|t| t.to_string()).collect(),
            pairings: vec![],
            in_stock: true,
        }
    }

    fn names(tiles: &[PairTile]) -> Vec<&str> {
        tiles.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn each_fabric_shows_once_chosen_then_ideas_then_the_rest() {
        let field = fabric(1, "Pokemon Field", &["pokemon"]);
        let stash = vec![
            field.clone(),
            fabric(2, "Pokemon Grid", &["pokemon"]),
            fabric(3, "Pokemon Pink", &["pokemon"]),
            fabric(4, "Batik Leaves", &["batik"]),
        ];
        let thumbs = HashMap::from([(
            PhotoOwner::Fabric(FabricId(2)),
            "/photos/7/thumb".to_string(),
        )]);
        let tiles = pair_tiles(
            Some(&field),
            Some(field.id),
            &stash,
            &[FabricId(3)],
            &thumbs,
        );
        assert_eq!(names(&tiles.chosen), ["Pokemon Pink"]);
        assert!(tiles.chosen[0].ticked);
        // Grid shares a tag and a name word; Pink would too, but it's chosen.
        assert_eq!(names(&tiles.ideas), ["Pokemon Grid"]);
        assert_eq!(tiles.ideas[0].note, "tags: pokemon · name: pokemon");
        assert_eq!(tiles.ideas[0].thumb.as_deref(), Some("/photos/7/thumb"));
        // Never itself; nothing twice.
        assert_eq!(names(&tiles.rest), ["Batik Leaves"]);
        assert_eq!(tiles.rest[0].search, "batik leaves batik");
    }

    #[test]
    fn a_new_fabric_has_no_likely_matches_yet() {
        let stash = vec![
            fabric(1, "Red Stars", &["stars"]),
            fabric(2, "Blue Stars", &["stars"]),
        ];
        let tiles = pair_tiles(None, None, &stash, &[FabricId(2)], &HashMap::new());
        assert_eq!(names(&tiles.chosen), ["Blue Stars"]);
        assert!(tiles.ideas.is_empty());
        assert_eq!(names(&tiles.rest), ["Red Stars"]);
    }
}
