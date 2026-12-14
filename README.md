# Munchiko Calendar 🐶🐱🎀

A content planner for **Mochi & Momo's** social media account, written in Rust.

The account posts photos of a dog and a cat in (mostly handmade) bows and
costumes, set against a backdrop for a holiday or notable day: Christmas,
Earth Day, the Ides of March, Shark Week. This tool doesn't make content; it
makes sure the content is *ready on time*. Given a target post date, it works
backward to tell you when to buy fabric, make each bow, build the backdrop and
take the photos, and it suggests what to wear from what's already in the stash.

**Live demo (read-only snapshot):** https://katianawieser.github.io/munchiko-calendar/
These are the real app's pages with the account's real stash, saved as static
files on December 14, 2026; forms are shown but don't save
([how it's made](#read-only-demo-snapshot)).

**Highlights**

- **Backward planning:** each post becomes a dated prep timeline (buy fabric →
  make bow → build backdrop → photo shoot → publish), with the critical path
  and slack, on a month calendar with a "to do today" box. **Done** buttons
  mark a bow made, fabric bought, the backdrop ready or the shoot done (also
  early), and the task disappears.
- **Flexible posts:** ideas without a date, and **series**: several posts from
  one setup and photo shoot, each published on its own day, or throwbacks
  that reuse photos from before (no backdrop or shoot to plan).
- **Suggestions with reasons:** "for Christmas, consider Holiday Ornament
  Red & Green: green, red · ready to wear", plus likely **matching partners**
  for a bow (checked against the real sets: the right partner came first for
  22 of 24).
- **A shared color palette:** fabrics and bows use one list of named colors,
  so renaming or reshading one changes it everywhere; near-duplicates are
  pointed out and merged with a preview and an automatic backup. Names come
  from the public-domain xkcd color survey.
- **Photos and real colors:** upload photos (HEIC and AVIF converted on a Mac)
  and take the main colors straight from them, matched to the palette.
- **Outfits and inventory:** pieces worn together (Glinda's crown, dress and
  wand), how many of each you own, and long lists that put what's chosen and
  what's likely first, with a search box for the rest.
- **Quick accessory entry:** size, which pet it's for, bow shape and how it
  attaches are picked, not typed; a suggested name from the main fabric, kind
  and size; **"+ Make Momo's version"** copies a bow for the other pet; and a
  review page reads those details out of older descriptions, showing the words
  each came from.
- **~45 holidays from an editable file**, with date rules for "4th Thursday of
  November", Easter-relative days and multi-day events.

**Built with** Rust · Axum · SQLite (sqlx, migrations) · Askama server-rendered
templates · Pico CSS · a few small optional scripts (the logic stays in Rust) ·
the `image` crate.
301 tests. Design decisions and trade-offs: **[docs/DESIGN.md](docs/DESIGN.md)**.

## Quick start

Needs Rust 1.85 or newer.

```bash
cargo run    # http://127.0.0.1:3000 (the first build takes a few minutes)
cargo test   # all tests run on in-memory SQLite and temporary folders
```

A brand-new database starts with an example Halloween post, so there's
something to look at.

## Screenshots

Real data from the account's stash (its fabrics, bows, photos and palette),
with posts planned for the screenshots. Two small changes were made on a copy
of the data for the pictures: one bow (Embroidered Candy Canes - Small) marked
as not arrived yet, so a Done button shows, and the Elphaba outfit chosen for
Momo in the Halloween Shoot. The "Fill in details" page is shown on a copy with
the newer detail fields emptied, as it looked before it was first used.

**Calendar:** holidays and every prep task, worked backward from the post
dates; the box at the top says what's due today, with a Done button for the
bow that's still on its way.

![Month calendar with holidays, prep tasks and the to-do box](docs/screenshots/calendar.png)

**A series:** three Throwback Thursday posts from one shared setup and photo
shoot; the timeline plans the shoot once, before the first post.

![Holiday Throwback Thursdays series with its shared timeline](docs/screenshots/series.png)

**A post with an outfit:** Momo wears the Elphaba costume (cape and witch hat),
chosen as one outfit.

![Halloween post with an outfit for Momo](docs/screenshots/post-outfit.png)

**Suggestions:** accessories that fit the event, best first, each with its
photo and the reasons why.

![Ideas for Christmas](docs/screenshots/ideas.png)

**Accessories:** a photo grid (small / medium / large), filters by kind,
status, tag and warm/cool tone, sort by color. Each card says the size, pet,
shape and how it attaches in a few words.

![Accessory grid with photos, details, colors and tags](docs/screenshots/accessories-grid.png)

**An accessory's details:** kind, status, who it's for and size up top, then
the bow's shape (tails or not) and how it attaches, all picked rather than
typed. A bow without a partner offers to make the other pet's version.

![Top of an accessory's page with its details and "+ Make Mochi's version"](docs/screenshots/accessory-details.png)

**The other pet's version:** a new form that copies what a matching pair
shares (fabrics, colors, shape, attachments) and is already paired; pick a
size and the suggested name follows ("Red Stars Bow Large"). The form runs
in the order it's filled in: details, fabrics and colors, then the name.

![Mochi's version of a bow, copied and paired, with a suggested name](docs/screenshots/other-version.png)

**An accessory's fabrics and colors:** fabrics chosen by typing their name;
colors from the palette (each shows its own shade); colors found in the
photos, reusing palette colors ("yours") or offered as new ones.

![Accessory form with fabric boxes, palette colors and photo colors](docs/screenshots/accessory-form.png)

**Matching partner ideas:** likely other halves of a Mochi & Momo set, with
the reason (a paired fabric, shared name words).

![Partner ideas under the matching set box](docs/screenshots/partner-ideas.png)

**Filling in details from old descriptions:** sizes, pets, shapes,
attachments and first occasions read out of each accessory's name and
description, with the words they came from highlighted. All start ticked;
Save fills in the ticked ones and remembers the rest as "not this".

![Fill in details page with highlighted words and ticked suggestions](docs/screenshots/tidy.png)

**Colors from photos:** the fabric's photo, its palette colors, and the main
colors found in the photo: mostly "yours", with "or new" where a palette color
is close but not the same.

![Fabric photo, color rows and the colors found in the photo](docs/screenshots/colors-from-photos.png)

**The palette:** every color once, in rainbow order, with what uses it; edit a
color (it changes everywhere) or merge it into another.

![Palette page with a color's edit panel open](docs/screenshots/palette.png)

## How the planning works

```
 buy fabric ──► make bow ──┐
                           ├──► ready day ──► photo shoot ──(editing buffer)──► publish
 order bought item ────────┤
 build backdrop ───────────┘
```

- Everything must be finished the day **before** the shoot.
- Bows, bought items and the backdrop happen **in parallel**; whichever must
  start earliest is the **critical path**.
- **Slack** = days between today and that earliest start. Negative slack means
  the post is already behind schedule.
- Lead times (editing buffer, backdrop build, shipping, fabric shopping) are
  configurable, and each bow can override how long it takes to make.

Example: Halloween (post Oct 31, default lead times):

| When | Task |
|---|---|
| Oct 20 | Order Ghost scarf (bought) |
| Oct 21 – 23 | Buy fabric: Orange velvet (out of stock) |
| Oct 24 – 27 | Make Pumpkin bow for Mochi |
| Oct 26 – 27 | Make Bat bow for Momo · Build the backdrop |
| Oct 28 | Photo shoot |
| Oct 31 | Publish |

## Using the app

| Page | What you can do |
|---|---|
| **Calendar** | Month view of holidays, outings and every post's prep tasks; "to do today" box with **Done** buttons ("✓ Made it", "✓ Bought it"); overdue work outlined in red; **Coming up, nothing planned**: events close enough that a new bow would soon be too late, with the date to start one by, "Plan a post" and "Skip" |
| **Posts** | Plan a post for an event (with the same ideas shown above the choices), choose who wears what (single pieces or whole **outfits**), see its prep timeline and slack with **Done** buttons, add reference photos; save **ideas** with no date yet |
| **Events** | Upcoming / past holidays and outings; "Plan a post" from any event; **ideas** for what to wear (or which fabric to make something from, and the date to start by); add and edit your own outings (holidays are edited in `data/holidays.toml`) |
| **Accessories** | Bows, scarves, costumes, hats, props: table or photo grid (small / medium / large cards), tags (plus their fabrics' tags), filter by kind, status, tag and warm/cool tone, sort by color, one-click status, how many you have (×2), size, who it's for, bow shape and how it attaches (picked, not typed), a suggested name, "+ Make Momo's version" for the other half of a set, a **Fill in details** page for older items, fabrics by role and the matching partner chosen by typing part of a name (a new name makes a new fabric, in the stash or on the shopping list), matching sets (with suggested partners: same fabric, paired fabrics, or shared name words), photos |
| **Outfits** | Pieces worn together (Glinda's crown, dress and wand), with notes and photos; ready once every piece is |
| **Fabrics** | Stash and shopping list as a table or photo grid, tags, tag and warm/cool filters, sort by color, pairings, what each fabric is used by, photos |
| **Palette** | Every color the stash uses, once, in rainbow order, with what uses it; add, rename and reshade (it changes everywhere), merge one color into another (with a preview and an automatic database backup first), delete unused ones |

**Post ideas** are posts with no date yet, like an outing you want to post
about "sometime". You can plan who wears what and the backdrop. The Posts
page lists them, ready ones first, with what's still to do and the soonest
each could go up. **Schedule it** gives an idea a date, and it gets a full
prep timeline. A post can have its own title, and the event is optional.

**Series** are several posts from one setup and one photo shoot, published
on different days: Momo's Earth Day, Mochi's Earth Day, then both together.
The backdrop, every look and the shoot are planned once, in time for the
*first* post, and each post gets its own publish day. Start one from any
post with **+ Another post from this shoot**, or with **+ New series** on the
Posts page. A series can be all ideas too; its posts' photos come from the
one shoot, so once it's planned, the rest just need dates.

**Outfits** group pieces that are worn together. A piece can be in several
outfits (one wand for Glinda and a fairy). Ticking an outfit for a pet in a
post ticks all its pieces, and any can be unticked for that post. Posts keep
their own copy, so editing an outfit never changes a planned post, but when a
piece is *added* to an outfit, the post offers it once: **Add it** or **Not
for this post**.

**Accessory details:** size, who it was made for, the occasion it was first
made for, a bow's shape (bow tie = no tails, sailor bow = tails) and how it
attaches (velcro, clip, elastic, neck loop, ties on) each have their own field,
so the description is left for everything else. Rarely used fields (first
occasion, description, tags, days to make, how many) fold away under **More
details**, which opens by itself when one of them is filled in. The form
suggests a name from the main fabric, kind and size; it's a click to use and
never overwrites a typed name. Saving one pet's accessory leads straight to
**+ Make Momo's version** (or Mochi's), a copy of everything a pair shares.
For accessories entered before these fields existed, **Fill in details**
(on the Accessories page) reads them out of names and descriptions for you to
review; it only fills empty fields, and what you untick isn't suggested again.

**How many:** an accessory can be ×2, so both pets can wear it in the same
post. A post that needs more than you have shows a warning (saving still
works).

**Colors** have a name ("baby pink") and, optionally, the exact shade from a
color picker, shown as a dot next to the name. Suggestions only look at the
names; the shade is for people. The browser's picker has an eyedropper, and
the photos sit right above the color rows, so a shade can be sampled from them.

**Photos** (up to 15 MB each) can be added to fabrics, accessories and post
plans. On fabric and accessory forms they're part of the form: chosen photos
show straight away (so the eyedropper can sample them) and are saved with
everything else by Save, on new items too. On a post's page, choosing photos
uploads them at once. JPEG, PNG, WebP and GIF are stored as they are; BMP and TIFF are
converted to PNG, and iPhone HEIC and AVIF photos to JPEG (on a Mac, using the built-in
`sips` tool; elsewhere the page explains how to save a JPEG). Every photo
gets a small JPEG thumbnail, turned the right way up; the first one is the
thumbnail in the lists.

On a fabric or accessory, each color row is a **palette color chosen by
name**: the palette is suggested as you type, and a palette color shows its
own shade ("✓ palette color"; change it on the Palette page). A name that
isn't in the palette yet is a **new palette color**: pick its shade in the row
(the eyedropper works on the photos above) and it joins the palette when you
save. Picking a shade for a row with no name fills in a **suggested name**:
the palette color it practically is, or else the nearest built-in name the
palette doesn't use yet, with alternatives as buttons; a name you typed is
never changed. **"Pick from your palette"** (a fold-out under the colors)
adds any palette color with one click.

**The palette** (linked from the Fabrics and Accessories pages) is the one
list of colors everything uses. A color picker rarely lands on the same value
twice, so free picking turned one "black" into fifteen slightly different
blacks; now fabrics and accessories point at palette colors, so renaming or
reshading a color on the Palette page changes it everywhere, and two colors
that should be one are **merged** (with a preview of every item that changes,
and a copy of the database saved in `backups/` first). A color nothing uses can
be deleted; one in use can't. Moving to the palette kept every color: a name
used with several clearly different shades became "pink", "pink (2)", … to
tidy up there. Colors that are **hard to tell apart** (ΔE under 5) are pointed
out with both merge directions, or **Keep apart** when they really differ
(white vs white sparkle differ in finish, not shade). Each color also shows
its **closest everyday name** as a second opinion: **use** it in one click
(same shade, same items; if another color already has that name, it offers
the merge instead), or **keep your name** (one color at a time, or all at
once).

**Color names** come from `data/color_names.txt`: the
[xkcd color survey](https://xkcd.com/color/rgb.txt) (about 870 names people
actually use, public domain under CC0), with vulgar and unhelpful names and
duplicate spellings ("blue/green", "terracota") left out (they're listed at
the top of the file). Suggested names, photo colors
and the Palette page's hints all use it; edit it freely (rebuild to apply).

**"From your photos"** offers the main colors of an item's photos (including
photos just chosen in the form, before saving). Each reuses a palette color
when it matches ("yours"); when one is close but not the same, both are
offered ("red · or new: burgundy"); otherwise it's a new color, named with
the nearest built-in name no palette color has yet. One click adds it; click into one of your
own colors first and the chip gives that color its shade instead, keeping
your name.

## How suggestions work

For an event, every accessory is scored against the event's name and
keywords (filler like "day" or "national" ignored). Plurals match their
singular, so "Fall Leaves" finds a leaf-print bow and a "reds" color matches
"red":

| Match | Points |
|---|---|
| A word in the accessory's name, its tags or its fabrics' tags | 3 |
| One of its colors (or its fabrics' colors, if it uses them) | 2 |
| Bonus, once something matched: half of a Mochi & Momo set | +1 |
| Bonus, once something matched: ready to wear | +1 |

The top five are shown with their reasons ("pumpkin, orange (color) ·
matching set with Bat bow"). If nothing you own fits, fabrics are scored
the same way and shown with the last day to start making a new bow, worked
out by the planner itself.

## Data model

| Model | Key fields |
|---|---|
| **Palette color** | name (unique), optional `#rrggbb` shade; used by fabrics and accessories |
| **Fabric** | name, description, colors (palette colors, in order), keywords, pairings, in stock |
| **Accessory** (bow / scarf / costume / hat / prop) | name, description, tags, colors, fabrics (main/middle/accent), handmade or bought (brand), status (idea → in progress → ready), how many, matching pair, size, made for, first made for (an event), shape (bows: bow tie / sailor bow), attaches with |
| **Outfit** | name, notes, pieces (accessories; a piece can be in several outfits); status worked out from its pieces |
| **Event** | name, description, type, start/end date, keywords |
| **Post plan** | title, event (optional), post date (none = an idea), series (optional), who wears what, outfits chosen per pet (and which pieces they had then), backdrop idea, progress (backdrop ready on, shot on, or photos from before) |
| **Series** | title, shared backdrop, notes; its posts share one setup and shoot |
| **Photo** | belongs to one fabric, accessory, outfit or post plan; image type |

Bows are separate items that can be linked as a matching Mochi & Momo set.

## Holidays and notable days

`data/holidays.toml` lists about 45 holidays, fun days, seasons and Mochi &
Momo's birthdays and adoption days. Each entry has one date rule:

| Rule | Example |
|---|---|
| `date = "10-31"` | Halloween |
| `nth_weekday = { n = 4, weekday = "thu", month = 11 }` | Thanksgiving (`n = -1` = last) |
| `easter_offset = -47` | Mardi Gras (Easter is calculated) |
| `by_year = { 2027 = "02-06" }` | Lunar New Year, Shark Week: looked up each year |

Optional `days = 7` makes it multi-day, and `offset_days = 1` shifts it
(Black Friday = Thanksgiving + 1). The app re-reads the file on every start
and syncs this year's and next year's dates into the calendar: new holidays
are added, changed ones updated in place, removed ones deleted (unless a post
is already planned for them). Outings you enter yourself are never touched.

## Storage

Data lives in SQLite (`munchiko.db` by default). The schema is created and
upgraded by numbered migrations in `migrations/`, which run automatically
when the app starts.

| Table | Holds |
|---|---|
| `fabrics` | fabric stash and shopping list |
| `fabric_pairings` | "goes well with" links, stored in both directions |
| `accessories` | bows, scarves, costumes, hats, props; `pair_id` links a matching set (both ways) |
| `accessory_fabrics` | which fabrics each accessory uses, as main / middle / accent |
| `events` | holidays, notable days, seasons, outings (optional end date); holiday rows remember which file entry and year they came from |
| `post_plans` | a planned post or idea (needs a title or an event; no date = an idea); optionally part of a series |
| `series` | posts from one shared setup and photo shoot (with its own progress dates); deleting one keeps its posts |
| `looks` | which pet wears which accessory in a post |
| `photos` | which item each photo belongs to (exactly one), and its image type; the image files are in the `photos/` folder, named by id |
| `declined_details` | details the Fill in details page shouldn't suggest again |
| `skipped_events` | events the calendar's "nothing planned" nudge should leave out |

The database enforces the rules itself: enum values and dates are checked,
tags and attachments must be JSON arrays, a palette color's shade must be
`#rrggbb` (or none), a photo must belong
to exactly one thing, and you can't delete a fabric a bow still uses, or an
event or accessory that a planned post still uses.

## Running it

On startup the app runs any new database migrations, syncs holidays from
`data/holidays.toml`, and if the database is brand new adds the Halloween
example post (once you've entered anything yourself it never comes back).

Settings (all optional environment variables):

| Variable | Default | |
|---|---|---|
| `DATABASE_URL` | `sqlite:munchiko.db` | the database file |
| `PHOTOS_DIR` | `photos` | uploaded photos; back it up together with the database |
| `ADDRESS` | `127.0.0.1:3000` | only this computer can reach it, and there's no login |

## Roadmap

- [x] **M1**: Domain models and the backward-planning engine, with tests
- [x] **M2**: SQLite storage with migrations
- [x] **M3**: Editable list of holidays & notable days (fixed dates, "4th Thursday of November", Easter, multi-day events like Shark Week)
- [x] **M4**: Web app (Axum) with a calendar view and forms for inventory and events
  - [x] **M4a**: server, month calendar, "to do today" box, post list and timeline pages
  - [x] **M4b**: fabric and accessory pages and forms
  - [x] **M4c**: event and post plan forms, edits and deletes
- [x] **M5**: Suggestions: "for Earth Day, consider the leaf-print bow" based on keywords and colors
- [x] **M6**: Visual colors and photos
  - [x] **M6a**: color swatches with a color picker / eyedropper
  - [x] **M6b**: photo uploads for fabrics, accessories and post plans
  - [x] **M6c**: thumbnails, and more formats (HEIC, BMP, TIFF) converted on upload
  - [x] **M6d**: suggest a fabric's colors from its photo
- [x] **M7**: Polish
  - [x] **M7a**: plural and singular words match in suggestions
  - [x] **M7b**: portfolio screenshots, design notes, v1.0
- [x] **M8**: Flexible posts
  - [x] **M8a**: post ideas without a date, scheduled later; posts without an event
  - [x] **M8b**: series: several posts from one setup and photo shoot, published on different days
- [x] **M9**: Smoother data entry (from real-use notes)
  - [x] **M9a**: photos inside the fabric/accessory form, previewed before saving, saved by Save
  - [x] **M9b**: suggested names for picked shades, "shade set" feedback, reuse your own shades
  - [x] **M9c**: create a fabric from an accessory's page
- [x] **M10**: Organizing the stash
  - [x] **M10a**: grid view with photos; filter by warm / cool / neutral tone; sort by color
  - [x] **M10b**: accessory tags (like "batik"), used by filters and suggestions
- [x] **M11**: More kinds of accessory
  - [x] **M11a**: hats and props
  - [x] **M11b**: how many of each you own; both pets can wear the same design
  - [x] **M11c**: outfits: pieces that go together (Glinda's crown, dress and wand); pieces added to an outfit later are offered to posts
- [x] **M12**: Quicker everyday use (from the second round of real-use notes)
  - [x] **M12a**: "Done" buttons on the calendar's to-do box and on post timelines ("✓ Made it", "✓ It arrived", "✓ Bought it")
  - [x] **M12b**: a fabric made from a bow's page asks "in the stash or need to buy it", and starts with the bow's colors
  - [x] **M12c**: AVIF photos; small / medium / large grid cards; "↑ Top" button
- [x] **M13**: Colors that behave
  - [x] **M13a**: the suggested name for a picked shade is always offered (one click to use it), typed names are never overwritten, and color chips fill an empty row instead of replacing a shade you set
  - [x] **M13b**: a photo's colors offered as soon as it's chosen, before saving
  - [x] **M13c**: fewer near-duplicate shades: looser grouping in "Your shades", plus a page to merge look-alike shades everywhere they're used
  - [x] **M13d**: split or rename shades within a color, with name suggestions from your own names
  - [x] **M13e**: colors from photos reuse your existing shades when they match (and ask when they're close)
- [x] **M14**: Finding things in long lists
  - [x] **M14a**: type-to-search when choosing fabrics and a matching partner
  - [x] **M14b**: fabric photos instead of long fabric names in the accessory list
  - [x] **M14c**: suggest a matching partner from fabric pairings
- [x] **M15**: The palette: one list of named colors that everything uses
  - [x] **M15a**: palette colors (items point at them; edits change everywhere), moved over losing nothing; Palette page with merge, replacing the Shades page
  - [x] **M15b**: color rows on the forms pick from the palette (new names join it on save); photo color ideas, name suggestions and "Pick from your palette" use it
  - [x] **M15c**: color names from the xkcd survey (vulgar ones left out); "hard to tell apart" pairs with keep apart; closest everyday name per color
- [x] **M16**: Easier accessory entry
  - [x] **M16a**: size, made for, first made for, and the bow's shape and how it attaches, as their own fields
  - [x] **M16b**: a suggested name from the main fabric, kind and size
  - [x] **M16c**: a shorter form in the order it's filled in; "+ Make Momo's version" for the other half of a set
  - [x] **M16d**: Fill in details: read those fields out of older descriptions, for review
- [x] **M17**: Small additions
  - [x] **M17a**: photos beside each suggestion in the ideas box
  - [x] **M17b**: a calendar nudge for upcoming events with no post planned yet (skip one to stop it)

- [ ] **M18**: Series and progress (from the third round of real-use notes)
  - [x] **M18a**: mark the backdrop ready and the photo shoot done (also early, with undo); posts and series that use photos from before (throwbacks) get no backdrop or shoot
  - [ ] **M18b**: series kinds (shared shoot, separate shoots, old photos); split a shared post into Mochi and Momo solo posts; dates relative to the event
  - [ ] **M18c**: a calendar to pick a post's date- [x] **Polish for the demo**: phone layout, a narrower accessories table, fabric "Looks good with" as chosen + likely matches + search, a post's pieces as wearing + ideas + folded by kind; a read-only snapshot on GitHub Pages (`tools/snapshot.py`)

Ideas for later: outfits in suggestions.

## Read-only demo snapshot

The live demo is the real app's HTML, saved as files, because GitHub Pages
can only serve files. `tools/snapshot.py` (Python, standard library only)
visits the app running on a **copy** of the database and saves every page it
can reach by a plain link; it never submits a form, so a crawl can't change
anything. Along the way it:

- rewrites links to work under `/munchiko-calendar/`, and gives each link
  with a query (`?view=grid`) its own folder, since a static host ignores queries;
- copies photo thumbnails only (the originals are hundreds of MB);
- adds a "read-only snapshot" banner and a small script that stops form
  submits with a note instead of a broken page.

Filters, name and partner suggestions, and colors from a new photo need the
server, so they don't work in the snapshot. Before publishing, every piece of
free text and every photo was reviewed, and one post was left out.

```bash
# start the app on a copy, then:
python3 tools/snapshot.py http://127.0.0.1:3077 site --date "December 14, 2026" --month 2026-12
# commit the contents of site/ to the gh-pages branch and push
```

## Project layout

```
data/
  holidays.toml    the editable holidays list
  color_names.txt  color names (xkcd survey, CC0) for suggestions
tools/
  snapshot.py    exports the static, read-only demo (see above)
docs/
  DESIGN.md      design decisions and trade-offs
  screenshots/
migrations/   numbered SQL scripts that build the schema
src/
  lib.rs      crate root
  models.rs   fabric, accessories, outfits, events, post plans, photos, colors
  planner.rs  the scheduling engine + its tests
  suggest.rs  scores accessories and fabrics for an event, with reasons + tests
  naming.rs   suggested accessory names (main fabric + kind + size) + tests
  tidy.rs     reads size, pet, shape, attachments, first occasion from descriptions + tests
  palette.rs  finds a photo's main colors and names them (CIE Lab) + tests
  shades.rs   the shades in use: look-alike groups, matching photo colors + tests
  holidays.rs reads holidays.toml and calculates dates (Easter, nth weekday...) + tests
  photos/     uploaded photos + tests
    mod.rs      recognises files by their first bytes, saves them on disk
    process.rs  thumbnails and BMP/TIFF → PNG (the `image` crate, pure Rust)
    convert.rs  HEIC and AVIF → JPEG with macOS's `sips` tool
  db.rs       SQLite repository: saves and loads the models + its tests
  demo.rs     the example Halloween post
  web/        the Axum web app
    mod.rs      router, shared state, error pages
    month.rs    month-grid layout and "to do today" (pure logic + tests)
    nudge.rs    "Coming up, nothing planned" (pure logic + tests)
    forms.rs    reading form submissions + choices for selects
    ideas.rs    picks which suggestions to show ("Ideas for Halloween") + tests
    blockers.rs explains what's blocking a delete + tests
    browse.rs   table/grid, card size, tone and tag filters, sort by color + tests
    colors.rs   suggested names for picked shades, "Your shades"
    done.rs     "Done" buttons for prep tasks + tests
    photos.rs   photo upload, serving and deleting; color ideas from photos
    series.rs   series pages (shared setup, posts, shared timeline)
    outfits.rs  outfit pages + tests
    palette.rs  Palette page: add, rename, reshade, merge (preview + backup), delete
    tidy.rs     Fill in details page: review, accept or decline + tests
    calendar.rs, posts.rs, events.rs, fabrics.rs, accessories.rs   page handlers
    tests.rs    request-level tests against an in-memory app
  main.rs     starts the server
templates/    Askama HTML templates
static/       Pico CSS (v2.1.1, MIT), the app's stylesheet, and small scripts that
              every page works without: colors.js (swatch pickers, color chips),
              photos.js (photo previews), outfits.js (ticks an outfit's pieces),
              page.js (the "↑ Top" button)
build.rs      rebuilds when a migration changes
```
