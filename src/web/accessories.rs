//! Accessory pages: the bow / scarf / costume inventory, quick status
//! buttons, and the add/edit form. Same Post/Redirect/Get pattern as the
//! fabric pages (see `fabrics.rs`).

use std::collections::HashMap;

use askama::Template;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use chrono::NaiveDate;

use super::blockers::{self, Blockers, Link};
use super::browse::{Browse, Controls, Filter, query_string};
use super::colors;
use super::forms::{
    ATTACHMENTS, Choice, ColorRow, FormData, KINDS, PETS, ROLES, SHAPES, SIZES, STATUSES, choices,
    color_rows, color_rows_from_form, join_list, label_of, local_back, optional_choices,
    parse_choice, read_colors, split_list,
};
use super::outfits;
use super::photos::{self, FormWithPhotos, IdeaGroup, PhotoSection};
use super::tidy;
use super::{AppError, AppState, load_usage, render};
use crate::db::{DbError, NewAccessory, NewFabric};
use crate::models::{
    Accessory, AccessoryDetails, AccessoryId, AccessoryKind, AccessoryStatus, Color, Event,
    EventId, Fabric, FabricId, FabricRole, FabricUse, Pet, PhotoOwner, Source, without_repeats,
};
use crate::naming::{self, NameParts};
use crate::suggest::{self, PartnerQuery};

fn describe_source(source: &Source) -> String {
    match source {
        Source::Handmade => "Handmade".into(),
        Source::Bought { brand: Some(brand) } => format!("Bought ({brand})"),
        Source::Bought { brand: None } => "Bought".into(),
    }
}

/// One of an accessory's fabrics in the list: its photo if it has one (the
/// name is the tooltip), else its name.
#[derive(Debug, Clone, PartialEq)]
struct FabricLink {
    /// "Orange velvet (main)", for the tooltip and the photo's alt text.
    title: String,
    name: String,
    href: String,
    thumb: Option<String>,
}

/// An accessory's fabrics in role order (main first), with thumbnails from
/// `thumbnails` (fabric photo owner → thumbnail address).
fn fabric_links(
    accessory: &Accessory,
    fabrics: &[Fabric],
    thumbnails: &HashMap<PhotoOwner, String>,
) -> Vec<FabricLink> {
    accessory
        .fabrics
        .iter()
        .filter_map(|u| {
            let fabric = fabrics.iter().find(|f| f.id == u.fabric_id)?;
            let role = label_of(&ROLES, u.role)
                .trim_end_matches(" fabric")
                .to_lowercase();
            Some(FabricLink {
                title: format!("{} ({role})", fabric.name),
                name: fabric.name.clone(),
                href: format!("/fabrics/{}", fabric.id.0),
                thumb: thumbnails.get(&PhotoOwner::Fabric(fabric.id)).cloned(),
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// /accessories
// ---------------------------------------------------------------------------

/// The one-click next step for an accessory, if there is one.
struct NextStep {
    action: String,
    status: &'static str,
    label: &'static str,
}

struct AccessoryRow {
    href: String,
    /// The accessory's first photo, if it has one.
    thumb: Option<String>,
    name: String,
    /// Shown as "×2" after the name when more than 1.
    quantity: u32,
    kind: &'static str,
    /// "Large · for Mochi · bow tie, velcro" (see [`describe_details`]).
    details: String,
    status: &'static str,
    status_class: &'static str,
    next_step: Option<NextStep>,
    fabrics: Vec<FabricLink>,
    partner: String,
    source: String,
    colors: Vec<Color>,
    /// Its own tags and its fabrics' keywords.
    tags: String,
}

#[derive(Template)]
#[template(path = "accessories.html")]
struct AccessoriesPage {
    rows: Vec<AccessoryRow>,
    grid: bool,
    /// "small", "medium" or "large" (the grid's CSS class).
    card_size: &'static str,
    controls: Controls,
    /// This page's address including filters, so status buttons come back here.
    back: String,
    /// Accessories the tidy page has details to suggest for (link hidden at 0).
    tidy_count: usize,
}

/// "bow tie (no tails)" → "bow tie": a form label without its explanation.
fn short_label(label: &str) -> &str {
    label.split(" (").next().unwrap_or(label)
}

/// An accessory's size, pet, shape and attachments in a few words for
/// lists: "Large · for Mochi · bow tie, velcro". Empty if none are set.
fn describe_details(details: &AccessoryDetails) -> String {
    let styles: Vec<&str> = details
        .shape
        .map(|s| short_label(label_of(&SHAPES, s)))
        .into_iter()
        .chain(
            details
                .attachments
                .iter()
                .map(|a| label_of(&ATTACHMENTS, *a)),
        )
        .collect();
    let parts = [
        details.size.map(|s| label_of(&SIZES, s).to_string()),
        details.made_for.map(|p| format!("for {p}")),
        (!styles.is_empty()).then(|| styles.join(", ")),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// Build a filter dropdown: an "All" choice plus one per enum value.
fn filter_choices<T: Copy + PartialEq>(
    table: &[(T, &str, &str)],
    all_label: &str,
    current: Option<T>,
) -> Vec<Choice> {
    let mut list = vec![Choice::new("", all_label, current.is_none())];
    for (item, value, label) in table {
        list.push(Choice::new(value, *label, current == Some(*item)));
    }
    list
}

pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let browse = Browse::read(&query, &headers);
    let kind = query.get("kind").and_then(|v| parse_choice(&KINDS, v));
    let status = query.get("status").and_then(|v| parse_choice(&STATUSES, v));

    let accessories = state.db.list_accessories().await?;
    let fabrics = state.db.list_fabrics().await?;
    let thumbnails = photos::thumbnails(&state).await?;

    let mut rows: Vec<AccessoryRow> = accessories
        .iter()
        .filter(|a| kind.is_none_or(|k| a.kind == k))
        .filter(|a| status.is_none_or(|s| a.status == s))
        .map(|a| (a, a.effective_colors(&fabrics), a.all_tags(&fabrics)))
        .filter(|(_, colors, tags)| browse.keeps(colors, tags))
        .map(|(a, colors, tags)| {
            let next_step = match a.status {
                AccessoryStatus::Idea => Some(("in_progress", "Start")),
                AccessoryStatus::InProgress => Some(("ready", "Mark ready")),
                AccessoryStatus::Ready => None,
            }
            .map(|(status, label)| NextStep {
                action: format!("/accessories/{}/status", a.id.0),
                status,
                label,
            });
            AccessoryRow {
                href: format!("/accessories/{}", a.id.0),
                thumb: thumbnails.get(&PhotoOwner::Accessory(a.id)).cloned(),
                name: a.name.clone(),
                quantity: a.quantity,
                kind: label_of(&KINDS, a.kind),
                details: describe_details(&a.details),
                status: label_of(&STATUSES, a.status),
                status_class: match a.status {
                    AccessoryStatus::Idea => "warn",
                    AccessoryStatus::InProgress => "active",
                    AccessoryStatus::Ready => "good",
                },
                next_step,
                fabrics: fabric_links(a, &fabrics, &thumbnails),
                partner: a
                    .pair_id
                    .and_then(|p| accessories.iter().find(|x| x.id == p))
                    .map(|p| p.name.clone())
                    .unwrap_or_default(),
                source: describe_source(&a.source),
                colors,
                tags: join_list(&tags),
            }
        })
        .collect();
    browse.sort(&mut rows, |row| &row.colors);

    // Rebuild this page's address so the status buttons can return to it.
    let mut params = Vec::new();
    if let Some(k) = kind {
        params.push(format!(
            "kind={}",
            KINDS.iter().find(|(x, _, _)| *x == k).unwrap().1
        ));
    }
    if let Some(s) = status {
        params.push(format!(
            "status={}",
            STATUSES.iter().find(|(x, _, _)| *x == s).unwrap().1
        ));
    }
    let filters = vec![
        Filter {
            name: "kind",
            label: "Kind",
            choices: filter_choices(&KINDS, "All kinds", kind),
        },
        Filter {
            name: "status",
            label: "Status",
            choices: filter_choices(&STATUSES, "Any status", status),
        },
    ];
    // Every tag in use, not only on the accessories shown, so choosing one
    // doesn't empty the dropdown.
    let all_tags: Vec<String> = accessories
        .iter()
        .flat_map(|a| a.all_tags(&fabrics))
        .collect();
    let controls = browse.controls("/accessories", filters, &params, &all_tags);
    params.extend(browse.params());
    let back = format!("/accessories{}", query_string(&params));

    let mut response = render(AccessoriesPage {
        rows,
        grid: browse.is_grid(),
        card_size: browse.size_name(),
        controls,
        back,
        tidy_count: tidy::count(&state).await?,
    })?
    .into_response();
    for (name, value) in browse.cookies() {
        response.headers_mut().append(name, value);
    }
    Ok(response)
}

/// The quick "Start" / "Mark ready" buttons.
pub async fn set_status(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Form(pairs): Form<Vec<(String, String)>>,
) -> Result<Response, AppError> {
    let form = FormData::new(pairs);
    let status = parse_choice(&STATUSES, &form.text("status")).ok_or(AppError::BadRequest)?;
    state
        .db
        .set_accessory_status(AccessoryId(id), status)
        .await?;

    // Back to the list, the calendar or a post: wherever the button was.
    let back = local_back(&form.text("back"), "/accessories");
    Ok(Redirect::to(&back).into_response())
}

// ---------------------------------------------------------------------------
// The add / edit form
// ---------------------------------------------------------------------------

/// One `<select>` per fabric role.
/// One fabric box (main / middle / accent): type a fabric's name, with the
/// stash's names suggested as you type (`<datalist id="fabric-names">`).
struct FabricBox {
    field: &'static str,
    label: &'static str,
    /// The fabric's name, as saved or as typed.
    value: String,
    /// "Need to buy it", for a name that isn't a fabric yet: `buy_main_fabric`.
    buy_field: String,
    buy: bool,
}

/// What's typed in a fabric box.
#[derive(Debug, Clone, PartialEq)]
enum FabricPick {
    None,
    Existing(FabricId),
    /// Not a fabric yet: it's created on save.
    New(String),
}

/// A fabric box's text: empty is no fabric; a fabric's name (ignoring
/// capitals and spaces around it) is that fabric; anything else is a new one.
fn pick_fabric(text: &str, fabrics: &[Fabric]) -> FabricPick {
    let text = text.trim();
    if text.is_empty() {
        return FabricPick::None;
    }
    match fabrics
        .iter()
        .find(|f| f.name.trim().eq_ignore_ascii_case(text))
    {
        Some(f) => FabricPick::Existing(f.id),
        None => FabricPick::New(text.to_string()),
    }
}

/// The matching partner box: an accessory's name (ignoring capitals), or
/// empty for none. `Err` explains a name that isn't one of them.
fn pick_partner(text: &str, accessories: &[Accessory]) -> Result<Option<AccessoryId>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    accessories
        .iter()
        .find(|a| a.name.trim().eq_ignore_ascii_case(text))
        .map(|a| Some(a.id))
        .ok_or_else(|| format!("There's no accessory called “{text}” to pair with."))
}

/// The pets `accessory` could get a matching version for: none once it's in
/// a set; the other pet if it says who it's for; otherwise either.
fn other_pets(accessory: &Accessory) -> Vec<Pet> {
    if accessory.pair_id.is_some() {
        return Vec::new();
    }
    PETS.iter()
        .map(|(pet, _, _)| *pet)
        .filter(|pet| accessory.details.made_for != Some(*pet))
        .collect()
}

/// The starting values for `pet`'s version of `original`: what a matching
/// pair shares (kind, status, fabrics, colors, shape, attachments, first occasion, made
/// or bought, tags) is copied; what differs per pet (size, name,
/// description) starts empty, so the suggested name appears once a size
/// is picked. It's partnered with `original` unless that's already in a set
/// (pairing would take it out of that set). Photos aren't part of it.
fn other_version(original: &Accessory, pet: Pet) -> Accessory {
    let mut copy = original.clone();
    copy.name = String::new();
    copy.description = String::new();
    copy.quantity = 1;
    copy.details.size = None;
    copy.details.made_for = Some(pet);
    copy.pair_id = original.pair_id.is_none().then_some(original.id);
    copy
}

/// "+ Make Momo's version" links for the edit page of `accessory`.
fn other_version_links(accessory: &Accessory) -> Vec<Link> {
    other_pets(accessory)
        .into_iter()
        .map(|pet| Link {
            label: format!("+ Make {pet}'s version"),
            href: format!(
                "/accessories/new?partner_of={}&pet={}",
                accessory.id.0,
                pet.to_string().to_lowercase()
            ),
        })
        .collect()
}

/// A fabric typed into an accessory's form that isn't in the stash yet.
#[derive(Debug, Clone, PartialEq)]
struct NewFabricName {
    role: FabricRole,
    name: String,
    /// False if "Need to buy it" was ticked.
    in_stock: bool,
}

/// The fabric to create for `new`, with the accessory's own colors.
fn new_fabric(new: &NewFabricName, accessory: &NewAccessory) -> NewFabric {
    NewFabric {
        name: new.name.clone(),
        description: String::new(),
        colors: accessory.colors.clone(),
        keywords: Vec::new(),
        in_stock: new.in_stock,
    }
}

fn buy_field(field: &str) -> String {
    format!("buy_{field}")
}

#[derive(Template)]
#[template(path = "accessory_form.html")]
struct AccessoryFormPage {
    heading: String,
    action: String,
    delete_action: Option<String>,
    kind_choices: Vec<Choice>,
    status_choices: Vec<Choice>,
    /// Size and "made for" selects, each with an empty choice first.
    size_choices: Vec<Choice>,
    made_for_choices: Vec<Choice>,
    /// The "first made for" event, as saved or as chosen. Its `<select>`
    /// (`event_choices`) is filled in by `form_response`, which loads events.
    first_event: Option<EventId>,
    event_choices: Vec<Choice>,
    /// Shape radios (one at most), "not said" first.
    shape_choices: Vec<Choice>,
    /// One "Attaches with" checkbox each; `selected` = ticked.
    attachment_boxes: Vec<Choice>,
    name: String,
    /// "Chicago Bears Bow Large", offered under the name (see [`name_idea`]).
    name_idea: Option<NameIdea>,
    description: String,
    /// Comma-separated, like the fabric form's keywords.
    tags: String,
    colors: Vec<ColorRow>,
    colors_from_fabrics: bool,
    /// The chosen fabrics' colors, shown under the switch.
    fabric_colors: Vec<Color>,
    /// Every fabric's colors, for colors.js to show the right ones live as
    /// fabrics are chosen.
    fabric_chips: Vec<FabricChips>,
    bought: bool,
    brand: String,
    make_days: String,
    /// "How many", as typed (so a bad value can be shown again).
    quantity: String,
    fabric_boxes: Vec<FabricBox>,
    /// Every fabric, for the fabric boxes' suggestions.
    fabric_names: Vec<NameOption>,
    /// The partner's name, as saved or as typed.
    partner: String,
    /// Every other accessory, for the partner box's suggestions.
    partner_names: Vec<NameOption>,
    /// Likely partners (shared fabric, paired fabric, name), while there's none.
    partner_ideas: Vec<PartnerIdeaView>,
    /// The accessory's id when editing, for the page script's idea requests.
    editing_id: String,
    /// Outfits it's a piece of (edit page only).
    outfits: Vec<Link>,
    /// "+ Make Momo's version" (edit page, while it has no partner).
    other_versions: Vec<Link>,
    /// Just saved: the edit page says so (`?saved=1`).
    saved: bool,
    /// The accessory this new one's form was copied from, if any.
    copied_from: Option<String>,
    blocked: Blockers,
    photos: PhotoSection,
    /// Main colors of its photos, offered beside the color rows.
    color_ideas: Vec<IdeaGroup>,
    /// The palette, for the color name boxes and "Pick from your palette".
    palette: Vec<colors::PaletteOption>,
    errors: Vec<String>,
}

/// One fabric's colors, rendered as chips the page's script can copy.
/// `name` is lowercase, matching what's typed in a fabric box.
struct FabricChips {
    name: String,
    colors: Vec<Color>,
}

/// A likely partner, as shown under the partner box.
struct PartnerIdeaView {
    name: String,
    /// "same fabric: Velvet · also a bow"
    reasons: String,
    /// "already in a set with Bat bow", if it is.
    taken: String,
}

/// Partner ideas for `query`, ready to show.
fn partner_idea_views(
    query: &PartnerQuery<'_>,
    accessories: &[Accessory],
    fabrics: &[Fabric],
) -> Vec<PartnerIdeaView> {
    let name_of = |id: AccessoryId| {
        accessories
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.name.clone())
            .unwrap_or_default()
    };
    suggest::partner_ideas(query, accessories, fabrics)
        .into_iter()
        .map(|idea| PartnerIdeaView {
            name: name_of(idea.accessory),
            reasons: idea.reasons.join(" · "),
            taken: idea
                .paired_with
                .map(|p| format!("already in a set with {}", name_of(p)))
                .unwrap_or_default(),
        })
        .collect()
}

/// Partner ideas for what's typed in an accessory form (the fabric boxes'
/// names that are fabrics already, the name and the kind).
fn ideas_for_form(
    form: &FormData,
    editing: Option<AccessoryId>,
    accessories: &[Accessory],
    fabrics: &[Fabric],
) -> Vec<PartnerIdeaView> {
    let fabric_ids: Vec<FabricId> = ROLES
        .iter()
        .filter_map(
            |(_, field, _)| match pick_fabric(&form.text(field), fabrics) {
                FabricPick::Existing(id) => Some(id),
                _ => None,
            },
        )
        .collect();
    let name = form.text("name");
    let query = PartnerQuery {
        name: &name,
        kind: parse_choice(&KINDS, &form.text("kind")).unwrap_or(AccessoryKind::Bow),
        fabrics: &fabric_ids,
        editing,
    };
    partner_idea_views(&query, accessories, fabrics)
}

/// The partner ideas alone, for the page script.
#[derive(Template)]
#[template(path = "partner_ideas.html")]
struct PartnerIdeasPart {
    partner_ideas: Vec<PartnerIdeaView>,
}

/// `GET /accessories/partner-ideas?name=…&kind=…&main_fabric=…&editing=ID`:
/// partner ideas for what's typed in the form, as a piece of HTML.
pub async fn partner_ideas(
    State(state): State<AppState>,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, AppError> {
    let form = FormData::new(query);
    let editing = form.text("editing").parse().ok().map(AccessoryId);
    let accessories = state.db.list_accessories().await?;
    let fabrics = state.db.list_fabrics().await?;
    let ideas = ideas_for_form(&form, editing, &accessories, &fabrics);
    Ok(render(PartnerIdeasPart {
        partner_ideas: ideas,
    })?
    .into_response())
}

/// A suggested name, as shown under the name box.
struct NameIdea {
    name: String,
    /// Another accessory already has this name: shown, but not offered.
    taken: bool,
}

/// What's in the form that a name is built from, as text (the page's own
/// fields or a request's query), so the first page and every later refresh
/// go through the same rules.
struct NameInput<'a> {
    main_fabric: &'a str,
    kind: &'a str,
    size: &'a str,
    shape: &'a str,
    /// The name box as it is: no idea is offered if it already says it.
    current: &'a str,
    editing: Option<AccessoryId>,
}

/// The name to suggest for what's in the form (main fabric + kind + size,
/// see [`naming::suggest_name`]), unless the name box already has it.
fn name_idea(
    input: &NameInput<'_>,
    accessories: &[Accessory],
    fabrics: &[Fabric],
) -> Option<NameIdea> {
    // A fabric from the stash is written as the stash writes it.
    let fabric = match pick_fabric(input.main_fabric, fabrics) {
        FabricPick::None => return None,
        FabricPick::Existing(id) => fabrics.iter().find(|f| f.id == id)?.name.clone(),
        FabricPick::New(name) => name,
    };
    let name = naming::suggest_name(&NameParts {
        main_fabric: Some(&fabric),
        kind: parse_choice(&KINDS, input.kind).unwrap_or(AccessoryKind::Bow),
        size: parse_choice(&SIZES, input.size),
        shape: parse_choice(&SHAPES, input.shape),
    })?;
    if name.eq_ignore_ascii_case(input.current.trim()) {
        return None;
    }
    let taken = accessories
        .iter()
        .any(|a| Some(a.id) != input.editing && a.name.trim().eq_ignore_ascii_case(&name));
    Some(NameIdea { name, taken })
}

/// The name idea alone, for the page script.
#[derive(Template)]
#[template(path = "name_idea.html")]
struct NameIdeaPart {
    name_idea: Option<NameIdea>,
}

/// `GET /accessories/name-idea?main_fabric=…&kind=…&size=…&shape=…&name=…&editing=ID`:
/// the suggested name for what's in the form, as a piece of HTML (empty if
/// there's none).
pub async fn name_idea_part(
    State(state): State<AppState>,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, AppError> {
    let form = FormData::new(query);
    let (main_fabric, kind, size, shape, current) = (
        form.text("main_fabric"),
        form.text("kind"),
        form.text("size"),
        form.text("shape"),
        form.text("name"),
    );
    let input = NameInput {
        main_fabric: &main_fabric,
        kind: &kind,
        size: &size,
        shape: &shape,
        current: &current,
        editing: form.text("editing").parse().ok().map(AccessoryId),
    };
    let accessories = state.db.list_accessories().await?;
    let fabrics = state.db.list_fabrics().await?;
    Ok(render(NameIdeaPart {
        name_idea: name_idea(&input, &accessories, &fabrics),
    })?
    .into_response())
}

/// A suggestion in a name box's list, with a note the page script shows
/// once it's chosen ("on the shopping list", "bow").
struct NameOption {
    name: String,
    note: String,
}

impl AccessoryFormPage {
    /// After a mistake: partner ideas for what was typed (if no partner was).
    fn with_ideas_from(
        mut self,
        form: &FormData,
        editing: Option<AccessoryId>,
        accessories: &[Accessory],
        fabrics: &[Fabric],
    ) -> Self {
        if form.text("partner").trim().is_empty() {
            self.partner_ideas = ideas_for_form(form, editing, accessories, fabrics);
        }
        self.with_name_idea(editing, accessories, fabrics)
    }

    /// Work out `name_idea` from the form's own fields.
    fn with_name_idea(
        mut self,
        editing: Option<AccessoryId>,
        accessories: &[Accessory],
        fabrics: &[Fabric],
    ) -> Self {
        let selected = |list: &[Choice]| {
            list.iter()
                .find(|c| c.selected)
                .map(|c| c.value.clone())
                .unwrap_or_default()
        };
        let (kind, size, shape) = (
            selected(&self.kind_choices),
            selected(&self.size_choices),
            selected(&self.shape_choices),
        );
        let main = self
            .fabric_boxes
            .iter()
            .find(|b| b.field == "main_fabric")
            .map(|b| b.value.clone())
            .unwrap_or_default();
        let input = NameInput {
            main_fabric: &main,
            kind: &kind,
            size: &size,
            shape: &shape,
            current: &self.name,
            editing,
        };
        self.name_idea = name_idea(&input, accessories, fabrics);
        self
    }

    /// The form for a new accessory (`editing` None) or an existing one.
    fn new(editing: Option<&Accessory>, accessories: &[Accessory], fabrics: &[Fabric]) -> Self {
        Self::build(editing, editing, accessories, fabrics)
    }

    /// A new accessory's form, filled in with [`other_version`] of
    /// `original`: "Momo's version of Chicago Bears Bow Large".
    fn other_version(
        original: &Accessory,
        pet: Pet,
        accessories: &[Accessory],
        fabrics: &[Fabric],
    ) -> Self {
        let start = other_version(original, pet);
        let mut page = Self::build(Some(&start), None, accessories, fabrics);
        page.heading = format!("{pet}'s version of {}", original.name);
        page.copied_from = Some(original.name.clone());
        page
    }

    /// The form's fields come from `start` (none = a blank form); `editing`
    /// is the accessory being changed, if any (heading, action, delete,
    /// partner ideas). They differ only for [`Self::other_version`].
    fn build(
        start: Option<&Accessory>,
        editing: Option<&Accessory>,
        accessories: &[Accessory],
        fabrics: &[Fabric],
    ) -> Self {
        let editing_id = editing.map(|a| a.id);
        let name_of = |id: FabricId| {
            fabrics
                .iter()
                .find(|f| f.id == id)
                .map(|f| f.name.clone())
                .unwrap_or_default()
        };
        let fabric_boxes = ROLES
            .iter()
            .map(|(role, field, label)| FabricBox {
                field,
                label,
                // The form has one fabric per role; show the first one saved.
                value: start
                    .and_then(|a| a.fabrics.iter().find(|u| u.role == *role))
                    .map(|u| name_of(u.fabric_id))
                    .unwrap_or_default(),
                buy_field: buy_field(field),
                buy: false,
            })
            .collect();
        let fabric_names = fabrics
            .iter()
            .map(|f| NameOption {
                name: f.name.clone(),
                note: if f.in_stock {
                    "in your stash".into()
                } else {
                    "on the shopping list".into()
                },
            })
            .collect();

        let partner = start
            .and_then(|a| a.pair_id)
            .and_then(|id| accessories.iter().find(|a| a.id == id))
            .map(|a| a.name.clone())
            .unwrap_or_default();
        // Ideas only while there's no partner yet.
        let partner_ideas = match editing {
            Some(a) if a.pair_id.is_none() => {
                let fabric_ids: Vec<FabricId> = a.fabrics.iter().map(|u| u.fabric_id).collect();
                let query = PartnerQuery {
                    name: &a.name,
                    kind: a.kind,
                    fabrics: &fabric_ids,
                    editing: Some(a.id),
                };
                partner_idea_views(&query, accessories, fabrics)
            }
            _ => Vec::new(),
        };
        let partner_names = accessories
            .iter()
            .filter(|a| Some(a.id) != editing_id)
            .map(|a| NameOption {
                name: a.name.clone(),
                note: label_of(&KINDS, a.kind).to_lowercase(),
            })
            .collect();

        let (kind, status) = start.map_or((AccessoryKind::Bow, AccessoryStatus::Idea), |a| {
            (a.kind, a.status)
        });
        let (bought, brand) = match start.map(|a| &a.source) {
            Some(Source::Bought { brand }) => (true, brand.clone().unwrap_or_default()),
            _ => (false, String::new()),
        };

        let details = start.map(|a| a.details.clone()).unwrap_or_default();

        Self {
            heading: editing.map_or("New accessory".into(), |a| format!("Edit {}", a.name)),
            action: editing.map_or("/accessories".into(), |a| {
                format!("/accessories/{}", a.id.0)
            }),
            delete_action: editing.map(|a| format!("/accessories/{}/delete", a.id.0)),
            kind_choices: choices(&KINDS, kind),
            status_choices: choices(&STATUSES, status),
            size_choices: optional_choices(&SIZES, details.size, "—"),
            made_for_choices: optional_choices(&PETS, details.made_for, "either"),
            first_event: details.first_event,
            event_choices: Vec::new(),
            shape_choices: optional_choices(&SHAPES, details.shape, "not said"),
            attachment_boxes: attachment_boxes(&details),
            name: start.map(|a| a.name.clone()).unwrap_or_default(),
            name_idea: None,
            description: start.map(|a| a.description.clone()).unwrap_or_default(),
            tags: start.map(|a| join_list(&a.tags)).unwrap_or_default(),
            colors: color_rows(start.map_or(&[], |a| &a.colors)),
            // New accessories start with the box ticked: less typing.
            colors_from_fabrics: start.is_none_or(|a| a.colors_from_fabrics),
            bought,
            brand,
            make_days: start
                .and_then(|a| a.make_days)
                .map(|d| d.to_string())
                .unwrap_or_default(),
            quantity: start.map_or(1, |a| a.quantity).to_string(),
            fabric_colors: Vec::new(),
            fabric_chips: fabrics
                .iter()
                .filter(|f| !f.colors.is_empty())
                .map(|f| FabricChips {
                    name: f.name.trim().to_lowercase(),
                    colors: f.colors.clone(),
                })
                .collect(),
            fabric_boxes,
            fabric_names,
            partner,
            partner_names,
            partner_ideas,
            editing_id: editing_id.map(|id| id.0.to_string()).unwrap_or_default(),
            outfits: Vec::new(),
            other_versions: Vec::new(),
            saved: false,
            copied_from: None,
            blocked: Blockers::default(),
            photos: PhotoSection::unsaved(),
            color_ideas: Vec::new(),
            palette: Vec::new(),
            errors: Vec::new(),
        }
        .with_fabric_colors()
        .with_name_idea(editing_id, accessories, fabrics)
    }

    /// Whether the kind chosen is a bow, the only kind with a shape. (The
    /// page script shows and hides the shape row as the kind changes.)
    fn is_bow(&self) -> bool {
        self.kind_choices
            .iter()
            .any(|c| c.selected && c.value == "bow")
    }

    /// Whether "More details" starts open: when one of the fields in it is
    /// filled in (so nothing saved is hidden), or after a mistake (the
    /// message may be about one of them).
    fn more_open(&self) -> bool {
        !self.errors.is_empty()
            || self.first_event.is_some()
            || !self.description.trim().is_empty()
            || !self.tags.trim().is_empty()
            || !self.make_days.trim().is_empty()
            || !matches!(self.quantity.trim(), "" | "1")
    }

    /// Fill in `fabric_colors` from the fabrics named in the boxes, main
    /// fabric first, the same way `Accessory::effective_colors` combines them.
    fn with_fabric_colors(mut self) -> Self {
        let chosen = self.fabric_boxes.iter().filter_map(|b| {
            let name = b.value.trim().to_lowercase();
            self.fabric_chips.iter().find(|f| f.name == name)
        });
        self.fabric_colors = without_repeats(chosen.flat_map(|f| &f.colors));
        self
    }

    /// Put the submitted values back after a mistake.
    fn refill(mut self, form: &FormData, errors: Vec<String>) -> Self {
        let select = |list: &mut Vec<Choice>, value: String| {
            for choice in list.iter_mut() {
                choice.selected = choice.value == value;
            }
        };
        select(&mut self.kind_choices, form.text("kind"));
        select(&mut self.status_choices, form.text("status"));
        select(&mut self.size_choices, form.text("size"));
        select(&mut self.made_for_choices, form.text("made_for"));
        self.first_event = form.text("first_event").parse().ok().map(EventId);
        select(&mut self.shape_choices, form.text("shape"));
        let ticked: Vec<&str> = form.all("attaches").collect();
        for b in &mut self.attachment_boxes {
            b.selected = ticked.contains(&b.value.as_str());
        }
        self.partner = form.text("partner");
        self.partner_ideas = Vec::new(); // see `with_ideas_from`
        for b in &mut self.fabric_boxes {
            b.value = form.text(b.field);
            b.buy = form.checked(&b.buy_field);
        }
        self.name = form.text("name");
        self.description = form.text("description");
        self.tags = form.text("tags");
        self.colors = color_rows_from_form(form);
        self.colors_from_fabrics = form.checked("colors_from_fabrics");
        self = self.with_fabric_colors();
        self.bought = form.text("source") == "bought";
        self.brand = form.text("brand");
        self.make_days = form.text("make_days");
        self.quantity = form.text("quantity");
        self.errors = errors;
        self
    }
}

struct AccessoryInput {
    accessory: NewAccessory,
    partner: Option<AccessoryId>,
    /// Fabric names typed that aren't fabrics yet, to create on save.
    new_fabrics: Vec<NewFabricName>,
}

/// `stash` and `accessories` are every fabric and accessory, for the name
/// boxes.
fn read_form(
    form: &FormData,
    editing: Option<AccessoryId>,
    stash: &[Fabric],
    accessories: &[Accessory],
    events: &[Event],
) -> Result<AccessoryInput, Vec<String>> {
    let mut errors = Vec::new();
    let mut details = read_details(form, events).unwrap_or_else(|problems| {
        errors.extend(problems);
        AccessoryDetails::default()
    });

    let name = form.text("name");
    if name.is_empty() {
        errors.push("Give it a name.".to_string());
    }
    let kind = parse_choice(&KINDS, &form.text("kind"));
    if kind.is_none() {
        errors.push("Choose what kind of accessory it is.".to_string());
    }
    // Only bows have a shape; one picked before switching the kind to a
    // scarf (say) is dropped rather than saved.
    if kind != Some(AccessoryKind::Bow) {
        details.shape = None;
    }
    let status = parse_choice(&STATUSES, &form.text("status"));
    if status.is_none() {
        errors.push("Choose a status.".to_string());
    }

    let source = if form.text("source") == "bought" {
        let brand = form.text("brand");
        Source::Bought {
            brand: (!brand.is_empty()).then_some(brand),
        }
    } else {
        Source::Handmade
    };

    let make_days = match form.text("make_days").as_str() {
        "" => None,
        text => match text.parse::<u32>() {
            Ok(days) if days > 0 => Some(days),
            _ => {
                errors.push("Days to make must be a whole number of 1 or more.".to_string());
                None
            }
        },
    };

    // Empty means 1: one of it, as before quantities existed.
    let quantity = match form.text("quantity").as_str() {
        "" => 1,
        text => match text.parse::<u32>() {
            Ok(n) if n > 0 => n,
            _ => {
                errors.push("How many must be a whole number of 1 or more.".to_string());
                1
            }
        },
    };

    let colors = read_colors(form).unwrap_or_else(|color_errors| {
        errors.extend(color_errors);
        Vec::new()
    });

    let mut fabrics = Vec::new();
    let mut new_fabrics = Vec::new();
    for (role, field, _) in ROLES {
        match pick_fabric(&form.text(field), stash) {
            FabricPick::None => {}
            FabricPick::Existing(fabric_id) => fabrics.push(FabricUse { fabric_id, role }),
            FabricPick::New(name) => new_fabrics.push(NewFabricName {
                role,
                name,
                in_stock: !form.checked(&buy_field(field)),
            }),
        }
    }

    let others: Vec<Accessory> = accessories
        .iter()
        .filter(|a| Some(a.id) != editing)
        .cloned()
        .collect();
    let partner = match pick_partner(&form.text("partner"), &others) {
        Ok(p) => p,
        Err(problem) => {
            // Its own name is the one mistake worth naming specifically.
            let own = editing.is_some()
                && accessories.iter().any(|a| {
                    Some(a.id) == editing
                        && a.name.eq_ignore_ascii_case(form.text("partner").trim())
                });
            errors.push(if own {
                "An accessory can't be its own partner.".to_string()
            } else {
                problem
            });
            None
        }
    };
    if partner.is_some() && partner == editing {
        errors.push("An accessory can't be its own partner.".to_string());
    }

    match (kind, status) {
        (Some(kind), Some(status)) if errors.is_empty() => Ok(AccessoryInput {
            accessory: NewAccessory {
                kind,
                name,
                description: form.text("description"),
                colors,
                colors_from_fabrics: form.checked("colors_from_fabrics"),
                tags: split_list(&form.text("tags")),
                fabrics,
                source,
                status,
                make_days,
                quantity,
                details,
            },
            partner,
            new_fabrics,
        }),
        _ => Err(errors),
    }
}

/// The "Attaches with" checkboxes, ticked as in `details`.
fn attachment_boxes(details: &AccessoryDetails) -> Vec<Choice> {
    ATTACHMENTS
        .iter()
        .map(|(a, value, label)| Choice::new(value, *label, details.attachments.contains(a)))
        .collect()
}

/// Size, "made for", "first made for", shape and attachments from the form. Every field
/// is optional; only a value that isn't one of the choices is a mistake
/// (a changed page, or an event deleted while the form was open).
fn read_details(form: &FormData, events: &[Event]) -> Result<AccessoryDetails, Vec<String>> {
    let mut errors = Vec::new();
    let size = optional_field(
        form,
        "size",
        parse_choice(&SIZES, &form.text("size")),
        "Choose a size from the list.",
        &mut errors,
    );
    let made_for = optional_field(
        form,
        "made_for",
        parse_choice(&PETS, &form.text("made_for")),
        "Choose who it was made for from the list.",
        &mut errors,
    );
    let event = form.text("first_event").parse().ok().map(EventId);
    let first_event = optional_field(
        form,
        "first_event",
        event.filter(|id| events.iter().any(|e| e.id == *id)),
        "The event it was first made for isn't there any more; choose it again.",
        &mut errors,
    );
    let shape = optional_field(
        form,
        "shape",
        parse_choice(&SHAPES, &form.text("shape")),
        "Choose a shape from the list.",
        &mut errors,
    );
    let mut attachments = Vec::new();
    for value in form.all("attaches") {
        match parse_choice(&ATTACHMENTS, value) {
            Some(a) => attachments.push(a),
            None => errors.push(format!("“{value}” isn't one of the ways to attach it.")),
        }
    }
    let details = AccessoryDetails {
        size,
        made_for,
        first_event,
        shape,
        attachments: Vec::new(),
    }
    .with_attachments(attachments);
    if errors.is_empty() {
        Ok(details)
    } else {
        Err(errors)
    }
}

/// An optional select's value: an empty field is "not said" (`None`);
/// anything else must have been `found`, or `problem` is added to `errors`.
fn optional_field<T>(
    form: &FormData,
    field: &str,
    found: Option<T>,
    problem: &str,
    errors: &mut Vec<String>,
) -> Option<T> {
    if form.text(field).is_empty() {
        return None;
    }
    if found.is_none() {
        errors.push(problem.to_string());
    }
    found
}

/// Events an accessory can have been first made for: none, then past events
/// (most recent first, since that's usually the one), then upcoming ones
/// (soonest first) for things being made right now.
fn first_event_choices(
    events: &[Event],
    today: NaiveDate,
    selected: Option<EventId>,
) -> Vec<Choice> {
    let mut list = vec![Choice::new("", "—", selected.is_none())];
    let choice = |e: &Event| {
        let label = format!("{} · {}", e.name, e.start.format("%b %-d, %Y"));
        Choice::new(e.id.0, label, Some(e.id) == selected)
    };
    list.extend(events.iter().rev().filter(|e| e.start <= today).map(choice));
    list.extend(events.iter().filter(|e| e.start > today).map(choice));
    list
}

/// Turn typed names that aren't fabrics yet into fabrics for the accessory: an existing
/// fabric with the same name (ignoring capitals) is used as it is, rather
/// than making a duplicate; otherwise a new one is created, in the stash
/// unless "Need to buy it" was ticked, starting with the accessory's own
/// colors (a bow is usually made from fabric of its colors; they can be fixed
/// on the fabric's page). The same new name in two roles makes one fabric.
/// Afterwards the fabrics are put back in role order (main first), which is
/// the order their colors are listed in.
async fn fabrics_for_new_names(
    state: &AppState,
    input: &mut AccessoryInput,
) -> Result<(), AppError> {
    if input.new_fabrics.is_empty() {
        return Ok(());
    }
    let mut known: Vec<(String, FabricId)> = state
        .db
        .list_fabrics()
        .await?
        .into_iter()
        .map(|f| (f.name.to_lowercase(), f.id))
        .collect();
    for new in &input.new_fabrics {
        let key = new.name.to_lowercase();
        let fabric_id = match known.iter().find(|(n, _)| *n == key) {
            Some((_, id)) => *id,
            None => {
                let id = state
                    .db
                    .create_fabric(&new_fabric(new, &input.accessory))
                    .await?;
                known.push((key, id));
                id
            }
        };
        input.accessory.fabrics.push(FabricUse {
            fabric_id,
            role: new.role,
        });
    }
    let order = |role: FabricRole| ROLES.iter().position(|(r, _, _)| *r == role);
    input.accessory.fabrics.sort_by_key(|u| order(u.role));
    Ok(())
}

/// Make the saved partner match the form: pair, re-pair or unpair.
async fn apply_partner(
    state: &AppState,
    id: AccessoryId,
    current: Option<AccessoryId>,
    wanted: Option<AccessoryId>,
) -> Result<(), AppError> {
    match wanted {
        Some(p) if wanted != current => state.db.pair_accessories(id, p).await?,
        None if current.is_some() => state.db.unpair_accessory(id).await?,
        _ => {}
    }
    Ok(())
}

/// The edit form for `accessory`, including what would block deleting it.
async fn edit_page(state: &AppState, accessory: &Accessory) -> Result<AccessoryFormPage, AppError> {
    let usage = load_usage(state).await?;
    let fabrics = state.db.list_fabrics().await?;
    let mut page = AccessoryFormPage::new(Some(accessory), &usage.accessories, &fabrics);
    page.blocked = blockers::for_accessory(accessory.id, &usage);
    page.outfits = outfits::outfits_with(accessory.id, &state.db.list_outfits().await?);
    page.other_versions = other_version_links(accessory);
    let owner = PhotoOwner::Accessory(accessory.id);
    let photos = state.db.list_photos(owner).await?;
    page.photos = PhotoSection::gallery(owner, &accessory.name, &photos);
    // Compare with all its colors, including the ones from its fabrics.
    let colors = accessory.effective_colors(&fabrics);
    page.color_ideas = photos::color_ideas(state, &photos, &colors).await;
    Ok(page)
}

/// Show the form with `status`. Every form page goes through here, so this
/// is where the palette (for the color rows) is added.
async fn form_response(
    state: &AppState,
    status: StatusCode,
    mut page: AccessoryFormPage,
) -> Result<Response, AppError> {
    page.palette = colors::palette_options(&state.db.list_palette().await?);
    let events = state.db.list_events().await?;
    page.event_choices = first_event_choices(&events, state.today(), page.first_event);
    Ok((status, render(page)?).into_response())
}

/// `/accessories/new`, or `?partner_of=ID&pet=momo` for the other pet's
/// version of accessory ID (see [`other_version`]).
pub async fn new_form(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, AppError> {
    let accessories = state.db.list_accessories().await?;
    let fabrics = state.db.list_fabrics().await?;
    let page = match query.get("partner_of") {
        None => AccessoryFormPage::new(None, &accessories, &fabrics),
        Some(id) => {
            let id = id
                .parse()
                .map(AccessoryId)
                .map_err(|_| AppError::NotFound)?;
            let original = accessories
                .iter()
                .find(|a| a.id == id)
                .ok_or(AppError::NotFound)?;
            let pet = query
                .get("pet")
                .and_then(|p| parse_choice(&PETS, p))
                .ok_or(AppError::BadRequest)?;
            AccessoryFormPage::other_version(original, pet, &accessories, &fabrics)
        }
    };
    form_response(&state, StatusCode::OK, page).await
}

/// Where to go after saving a new accessory: its own page when it says
/// which pet it's for and has no partner yet (to offer "+ Make the other
/// pet's version" next), otherwise the list.
fn after_create(id: AccessoryId, input: &AccessoryInput) -> String {
    if input.partner.is_none() && input.accessory.details.made_for.is_some() {
        format!("/accessories/{}?saved=1", id.0)
    } else {
        "/accessories".to_string()
    }
}

pub async fn create(
    State(state): State<AppState>,
    FormWithPhotos { form, photos }: FormWithPhotos,
) -> Result<Response, AppError> {
    let stash = state.db.list_fabrics().await?;
    let accessories = state.db.list_accessories().await?;
    let events = state.db.list_events().await?;
    let chosen = !photos.is_empty();
    let checked = photos::with_photos(
        read_form(&form, None, &stash, &accessories, &events),
        photos::prepare_all(&state, photos).await,
        chosen,
    );
    let (input, files) = match checked {
        Ok(ok) => ok,
        Err(errors) => {
            let page = AccessoryFormPage::new(None, &accessories, &stash)
                .refill(&form, errors)
                .with_ideas_from(&form, None, &accessories, &stash);
            return form_response(&state, StatusCode::UNPROCESSABLE_ENTITY, page).await;
        }
    };
    let mut input = input;
    fabrics_for_new_names(&state, &mut input).await?;
    let id = state.db.create_accessory(&input.accessory).await?;
    apply_partner(&state, id, None, input.partner).await?;
    photos::save_all(&state, PhotoOwner::Accessory(id), files).await?;
    Ok(Redirect::to(&after_create(id, &input)).into_response())
}

pub async fn edit_form(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, AppError> {
    let accessory = state.db.get_accessory(AccessoryId(id)).await?;
    let mut page = edit_page(&state, &accessory).await?;
    page.saved = query.contains_key("saved");
    form_response(&state, StatusCode::OK, page).await
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    FormWithPhotos { form, photos }: FormWithPhotos,
) -> Result<Response, AppError> {
    let accessory = state.db.get_accessory(AccessoryId(id)).await?;
    let stash = state.db.list_fabrics().await?;
    let accessories = state.db.list_accessories().await?;
    let events = state.db.list_events().await?;
    let chosen = !photos.is_empty();
    let checked = photos::with_photos(
        read_form(&form, Some(accessory.id), &stash, &accessories, &events),
        photos::prepare_all(&state, photos).await,
        chosen,
    );
    let (input, files) = match checked {
        Ok(ok) => ok,
        Err(errors) => {
            let page = edit_page(&state, &accessory)
                .await?
                .refill(&form, errors)
                .with_ideas_from(&form, Some(accessory.id), &accessories, &stash);
            return form_response(&state, StatusCode::UNPROCESSABLE_ENTITY, page).await;
        }
    };
    let mut input = input;
    fabrics_for_new_names(&state, &mut input).await?;
    state
        .db
        .update_accessory(accessory.id, &input.accessory)
        .await?;
    apply_partner(&state, accessory.id, accessory.pair_id, input.partner).await?;
    photos::save_all(&state, PhotoOwner::Accessory(accessory.id), files).await?;
    Ok(Redirect::to("/accessories").into_response())
}

pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, AppError> {
    // Note the photos first: deleting the accessory deletes their records.
    let photo_files = state
        .db
        .list_photos(PhotoOwner::Accessory(AccessoryId(id)))
        .await?;
    match state.db.delete_accessory(AccessoryId(id)).await {
        Ok(()) => {
            photos::remove_files(&state, &photo_files).await;
            Ok(Redirect::to("/accessories").into_response())
        }
        Err(DbError::InUse { .. }) => {
            let accessory = state.db.get_accessory(AccessoryId(id)).await?;
            let mut page = edit_page(&state, &accessory).await?;
            page.errors = vec![format!(
                "{} is still in use, so it can't be deleted yet.",
                accessory.name
            )];
            form_response(&state, StatusCode::CONFLICT, page).await
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Attachment, Shape, Size};

    fn form(pairs: &[(&str, &str)]) -> FormData {
        FormData::new(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        )
    }

    fn lunar_new_year() -> Event {
        Event {
            id: EventId(7),
            name: "Lunar New Year".into(),
            description: String::new(),
            kind: crate::models::EventKind::Holiday,
            start: NaiveDate::from_ymd_opt(2026, 2, 17).unwrap(),
            end: None,
            keywords: vec![],
            from_holidays_file: true,
        }
    }

    #[test]
    fn details_are_optional_and_read_from_the_form() {
        let events = [lunar_new_year()];
        let empty = form(&[("size", ""), ("made_for", ""), ("first_event", "")]);
        assert_eq!(
            read_details(&empty, &events),
            Ok(AccessoryDetails::default())
        );

        let filled = form(&[
            ("size", "large"),
            ("made_for", "mochi"),
            ("first_event", "7"),
            ("shape", "bow_tie"),
            ("attaches", "neck_loop"),
            ("attaches", "velcro"),
        ]);
        let details = read_details(&filled, &events).unwrap();
        assert_eq!(details.size, Some(crate::models::Size::Large));
        assert_eq!(details.made_for, Some(crate::models::Pet::Mochi));
        assert_eq!(details.first_event, Some(EventId(7)));
        assert_eq!(details.shape, Some(Shape::BowTie));
        assert_eq!(
            details.attachments,
            [Attachment::Velcro, Attachment::NeckLoop],
            "each once, in list order"
        );
    }

    #[test]
    fn unknown_detail_values_are_explained() {
        let bad = form(&[
            ("size", "huge"),
            ("first_event", "99"),
            ("shape", "round"),
            ("attaches", "sparkly"),
        ]);
        let errors = read_details(&bad, &[lunar_new_year()]).unwrap_err();
        assert_eq!(errors.len(), 4, "{errors:?}");
        assert!(errors[1].contains("isn't there any more"));
        assert!(errors[2].contains("shape"));
        assert!(errors[3].contains("“sparkly”"));
    }

    #[test]
    fn details_are_described_in_a_few_words() {
        use crate::models::Pet;
        assert_eq!(describe_details(&AccessoryDetails::default()), "");
        let details = AccessoryDetails {
            size: Some(Size::Small),
            made_for: Some(Pet::Momo),
            first_event: Some(EventId(7)),
            shape: Some(Shape::BowTie),
            attachments: vec![Attachment::Velcro, Attachment::Elastic],
        };
        assert_eq!(
            describe_details(&details),
            "Small · for Momo · bow tie, velcro, elastic"
        );
        let only_style = AccessoryDetails {
            attachments: vec![Attachment::Clip],
            ..AccessoryDetails::default()
        };
        assert_eq!(describe_details(&only_style), "clip");
    }

    #[test]
    fn past_events_come_first_most_recent_first() {
        let event = |id, m, day, name: &str| Event {
            id: EventId(id),
            name: name.into(),
            start: NaiveDate::from_ymd_opt(2026, m, day).unwrap(),
            ..lunar_new_year()
        };
        // In date order, as the database lists them.
        let events = [
            event(1, 2, 17, "Lunar New Year"),
            event(2, 4, 22, "Earth Day"),
            event(3, 12, 25, "Christmas"),
        ];
        let today = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let list = first_event_choices(&events, today, Some(EventId(1)));
        let labels: Vec<&str> = list.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "—",
                "Earth Day · Apr 22, 2026",
                "Lunar New Year · Feb 17, 2026",
                "Christmas · Dec 25, 2026"
            ]
        );
        assert!(list[2].selected);
    }

    fn fabric(id: i64, name: &str) -> Fabric {
        Fabric {
            id: FabricId(id),
            name: name.into(),
            description: String::new(),
            colors: vec![],
            keywords: vec![],
            pairings: vec![],
            in_stock: true,
        }
    }

    #[test]
    fn a_fabric_box_is_none_a_fabric_or_a_new_one() {
        let stash = [fabric(1, "Orange velvet"), fabric(2, "Black satin")];
        assert_eq!(pick_fabric("", &stash), FabricPick::None);
        assert_eq!(pick_fabric("   ", &stash), FabricPick::None);
        assert_eq!(
            pick_fabric("orange VELVET ", &stash),
            FabricPick::Existing(FabricId(1))
        );
        assert_eq!(
            pick_fabric(" Polka dots ", &stash),
            FabricPick::New("Polka dots".into()),
            "trimmed, capitals kept"
        );
    }

    #[test]
    fn fabrics_show_their_photo_or_their_name_main_first() {
        let stash = [fabric(1, "Orange velvet"), fabric(2, "Black satin")];
        let bow = Accessory {
            fabrics: vec![
                FabricUse {
                    fabric_id: FabricId(2),
                    role: FabricRole::Middle,
                },
                FabricUse {
                    fabric_id: FabricId(1),
                    role: FabricRole::Main,
                },
            ],
            ..ghost_scarf()
        };
        let thumbs = HashMap::from([(
            PhotoOwner::Fabric(FabricId(2)),
            "/photos/9/thumb".to_string(),
        )]);
        let links = fabric_links(&bow, &stash, &thumbs);
        assert_eq!(links[0].title, "Black satin (middle)", "in the saved order");
        assert_eq!(links[0].thumb.as_deref(), Some("/photos/9/thumb"));
        assert_eq!(links[1].thumb, None, "no photo: shown by name");
        assert_eq!(links[1].href, "/fabrics/1");
    }

    fn ghost_scarf() -> Accessory {
        Accessory {
            id: AccessoryId(3),
            kind: AccessoryKind::Scarf,
            name: "Ghost scarf".into(),
            description: String::new(),
            colors: vec![],
            colors_from_fabrics: false,
            tags: vec![],
            fabrics: vec![],
            source: Source::Handmade,
            status: AccessoryStatus::Ready,
            pair_id: None,
            make_days: None,
            quantity: 1,
            details: Default::default(),
        }
    }

    #[test]
    fn the_name_idea_follows_the_form() {
        let fabrics = [fabric(1, "Chicago Bears")];
        let others = [Accessory {
            name: "Chicago Bears Bow Small".into(),
            ..ghost_scarf()
        }];
        let input = |main, size, current| NameInput {
            main_fabric: main,
            kind: "bow",
            size,
            shape: "",
            current,
            editing: None,
        };
        let idea = |i: NameInput<'_>| name_idea(&i, &others, &fabrics).map(|n| (n.name, n.taken));

        // A stash fabric is written as the stash writes it.
        assert_eq!(
            idea(input("chicago bears", "large", "")),
            Some(("Chicago Bears Bow Large".into(), false))
        );
        // A new fabric's name is used as typed.
        assert_eq!(
            idea(input("Moose Plaid", "", "")),
            Some(("Moose Plaid Bow".into(), false))
        );
        // Nothing to say without a main fabric, or once the name says it.
        assert_eq!(idea(input("", "large", "")), None);
        assert_eq!(
            idea(input("Chicago Bears", "large", "chicago bears bow large ")),
            None
        );
        // Another accessory's name is shown as taken...
        assert_eq!(
            idea(input("Chicago Bears", "small", "")),
            Some(("Chicago Bears Bow Small".into(), true))
        );
        // ...but not when it's this accessory's own name.
        let mut own = input("Chicago Bears", "small", "Small Chicago Bears");
        own.editing = Some(AccessoryId(3));
        assert_eq!(idea(own), Some(("Chicago Bears Bow Small".into(), false)));
    }

    #[test]
    fn a_partner_must_be_an_accessory() {
        let bow = Accessory {
            id: AccessoryId(3),
            kind: AccessoryKind::Scarf,
            name: "Ghost scarf".into(),
            description: String::new(),
            colors: vec![],
            colors_from_fabrics: false,
            tags: vec![],
            fabrics: vec![],
            source: Source::Handmade,
            status: AccessoryStatus::Ready,
            pair_id: None,
            make_days: None,
            quantity: 1,
            details: Default::default(),
        };
        assert_eq!(pick_partner("", std::slice::from_ref(&bow)), Ok(None));
        assert_eq!(
            pick_partner("ghost SCARF", std::slice::from_ref(&bow)),
            Ok(Some(AccessoryId(3)))
        );
        assert!(pick_partner("Ghost scraf", &[bow]).is_err());
    }

    #[test]
    fn other_pets_are_the_ones_without_a_version_yet() {
        let mut scarf = ghost_scarf();
        assert_eq!(
            other_pets(&scarf),
            [Pet::Mochi, Pet::Momo],
            "not said: either"
        );
        scarf.details.made_for = Some(Pet::Mochi);
        assert_eq!(other_pets(&scarf), [Pet::Momo]);
        scarf.pair_id = Some(AccessoryId(9));
        assert!(other_pets(&scarf).is_empty(), "already in a set");
    }

    #[test]
    fn the_other_version_copies_what_a_pair_shares() {
        let mut original = ghost_scarf();
        original.name = "Ghost scarf Large".into();
        original.description = "Mochi's, slightly frayed".into();
        original.tags = vec!["spooky".into()];
        original.quantity = 2;
        original.fabrics = vec![FabricUse {
            fabric_id: FabricId(1),
            role: FabricRole::Main,
        }];
        original.details = AccessoryDetails {
            size: Some(Size::Large),
            made_for: Some(Pet::Mochi),
            first_event: Some(EventId(5)),
            shape: Some(Shape::SailorBow),
            attachments: vec![Attachment::Clip],
        };
        let copy = other_version(&original, Pet::Momo);
        // Shared.
        assert_eq!(copy.kind, original.kind);
        assert_eq!(copy.status, original.status);
        assert_eq!(copy.fabrics, original.fabrics);
        assert_eq!(copy.tags, original.tags);
        assert_eq!(copy.details.first_event, Some(EventId(5)));
        assert_eq!(copy.details.shape, Some(Shape::SailorBow));
        assert_eq!(copy.details.attachments, [Attachment::Clip]);
        // Per pet.
        assert_eq!(copy.details.made_for, Some(Pet::Momo));
        assert_eq!(copy.details.size, None);
        assert_eq!(copy.name, "");
        assert_eq!(copy.description, "");
        assert_eq!(copy.quantity, 1);
        assert_eq!(copy.pair_id, Some(original.id));

        // Already in a set: still a copy, but it doesn't break up that set.
        original.pair_id = Some(AccessoryId(8));
        assert_eq!(other_version(&original, Pet::Momo).pair_id, None);
    }

    #[test]
    fn more_details_open_when_something_in_them_is_filled_in() {
        let blank = AccessoryFormPage::new(None, &[], &[]);
        assert!(!blank.more_open(), "a new accessory starts folded");
        let mut scarf = ghost_scarf();
        assert!(!AccessoryFormPage::new(Some(&scarf), &[], &[]).more_open());
        scarf.description = "Glows in the dark".into();
        assert!(AccessoryFormPage::new(Some(&scarf), &[], &[]).more_open());
        scarf.description.clear();
        scarf.quantity = 2;
        assert!(AccessoryFormPage::new(Some(&scarf), &[], &[]).more_open());
    }

    #[test]
    fn only_bows_keep_a_shape() {
        let fields = |kind| {
            form(&[
                ("kind", kind),
                ("status", "ready"),
                ("name", "Fox"),
                ("shape", "sailor_bow"),
            ])
        };
        let shape = |kind| {
            read_form(&fields(kind), None, &[], &[], &[])
                .ok()
                .unwrap()
                .accessory
                .details
                .shape
        };
        assert_eq!(shape("bow"), Some(Shape::SailorBow));
        assert_eq!(shape("scarf"), None, "picked, then the kind changed");
    }
}
