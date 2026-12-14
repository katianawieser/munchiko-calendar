#!/usr/bin/env python3
"""Export a read-only static snapshot of a running Munchiko Calendar.

The app is a server: every page is rendered from the database on request.
GitHub Pages can only serve files, so this script visits the running app like
a browser would, saves every page it can reach by plain links, and rewrites
the links so they work as files under a sub-path (Pages serves a project site
at https://USER.github.io/REPO/, not at the root).

What changes in the copy:
- `/posts/3` is saved as `posts/3/index.html` and linked as `/PREFIX/posts/3/`.
- A link with a query (`/accessories?view=grid`) gets its own folder, since a
  static host ignores the query: `accessories/_q_view=grid_1a2b3c/`.
- Photos: only thumbnails are copied (the originals are hundreds of MB), and
  links to a full-size photo point at its thumbnail.
- Every page gets a "read-only snapshot" banner and `snapshot.js`, which
  stops form submits with a short note (there's no server to save to).

Only GET links are followed, so nothing in the app is changed by a crawl.
Run it against a server started on a COPY of the database.

Usage:
    python3 tools/snapshot.py http://127.0.0.1:3077 OUT_DIR \
        --prefix /munchiko-calendar --date "December 14, 2026"
"""

import argparse
import hashlib
import html
import re
import shutil
import sys
import urllib.error
import urllib.parse
import urllib.request
from collections import deque
from pathlib import Path

# Links the crawler never follows: anything that would only work with the
# server behind it (JSON-ish fragments for scripts) or is reached by POST.
SKIP_PREFIXES = (
    "/colors/",
    "/accessories/partner-ideas",
    "/accessories/name-idea",
)

# Calendar months outside this range aren't saved (prev/next would go on
# forever). Links to them are left pointing at the snapshot's 404 page.
MONTH_RANGE = 12

ATTR = re.compile(r'\b(href|src|action)="([^"]*)"')
PHOTO = re.compile(r"^/photos/(\d+)(?:/thumb)?$")
MONTH = re.compile(r"^/calendar/(\d{4})/(\d{1,2})$")


def month_index(year, month):
    return year * 12 + (month - 1)


class Snapshot:
    def __init__(self, base, out, prefix, date, today_month):
        self.base = base.rstrip("/")
        self.out = Path(out)
        self.prefix = prefix.rstrip("/")
        self.date = date
        self.today_month = today_month
        self.queue = deque(["/"])
        self.seen = {"/"}
        self.failed = []

    # ---- where things go ------------------------------------------------

    def wanted(self, path):
        """Should the crawler visit this app path (with its query)?"""
        bare = path.split("?", 1)[0]
        if bare.startswith(SKIP_PREFIXES):
            return False
        match = MONTH.match(bare)
        if match:
            index = month_index(int(match[1]), int(match[2]))
            return abs(index - self.today_month) <= MONTH_RANGE
        return True

    @staticmethod
    def folder_for(path):
        """The folder (relative to the site root) a page is saved in."""
        bare, _, query = path.partition("?")
        folder = bare.strip("/")
        if query:
            safe = re.sub(r"[^A-Za-z0-9=._-]", "_", query)[:60]
            digest = hashlib.sha1(query.encode()).hexdigest()[:6]
            folder = f"{folder}/_q_{safe}_{digest}".lstrip("/")
        return folder

    def rewrite(self, value, follow=True):
        """Turn an app link into a link inside the snapshot.

        `follow` queues the page for saving; form actions aren't followed,
        since they're POST routes (and forms are blocked in the snapshot)."""
        if not value.startswith("/") or value.startswith("//"):
            return value  # external, #anchor, relative or mailto: unchanged
        path, hash_mark, anchor = value.partition("#")
        photo = PHOTO.match(path)
        if photo:
            return f"{self.prefix}/photos/{photo[1]}.jpg"
        if path.startswith("/static/"):
            return self.prefix + path
        if not path:
            return value
        if follow and path not in self.seen and self.wanted(path):
            self.seen.add(path)
            self.queue.append(path)
        folder = self.folder_for(path)
        link = f"{self.prefix}/{folder}/" if folder else f"{self.prefix}/"
        return link + hash_mark + anchor

    # ---- fetching -------------------------------------------------------

    def fetch(self, path):
        with urllib.request.urlopen(self.base + path, timeout=30) as reply:
            return reply.read(), reply.headers.get_content_type()

    def save(self, relative, data):
        target = self.out / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)

    def page(self, path):
        try:
            data, kind = self.fetch(path)
        except urllib.error.HTTPError as error:
            self.failed.append((path, error.code))
            return
        if kind != "text/html":
            return
        text = data.decode("utf-8")
        text = ATTR.sub(
            lambda m: f'{m[1]}="{html.escape(self.rewrite(html.unescape(m[2]), m[1] != "action"))}"',
            text,
        )
        text = self.decorate(text)
        folder = self.folder_for(path)
        self.save(f"{folder}/index.html" if folder else "index.html", text.encode())

    def decorate(self, text):
        """Add the banner and the form-blocking script to a page."""
        banner = (
            '<div class="snapshot-banner" role="note">'
            f"Read-only snapshot of {html.escape(self.date)}. "
            "Forms are shown but can't save; the real app runs locally. "
            '<a href="https://github.com/katianawieser/munchiko-calendar">'
            "Source on GitHub</a></div>"
        )
        script = f'<script src="{self.prefix}/static/snapshot.js" defer></script>'
        style = f'<link rel="stylesheet" href="{self.prefix}/static/snapshot.css">'
        text = text.replace("</head>", f"{style}\n{script}\n</head>", 1)
        return re.sub(r"(<body[^>]*>)", lambda m: m[1] + banner, text, count=1)

    # ---- the whole site -------------------------------------------------

    def run(self):
        if self.out.exists():
            shutil.rmtree(self.out)
        self.out.mkdir(parents=True)
        while self.queue:
            self.page(self.queue.popleft())
        self.copy_static()
        self.copy_photos()
        self.not_found()
        # Tell Pages not to run Jekyll (it would hide folders starting with _).
        self.save(".nojekyll", b"")

    def copy_static(self):
        for name in ("pico.min.css", "style.css", "colors.js", "photos.js",
                     "outfits.js", "page.js"):
            data, _ = self.fetch(f"/static/{name}")
            self.save(f"static/{name}", data)
        here = Path(__file__).parent / "snapshot"
        for name in ("snapshot.js", "snapshot.css"):
            self.save(f"static/{name}", (here / name).read_bytes())

    def copy_photos(self):
        photo_ids = set()
        for page in self.out.rglob("index.html"):
            photo_ids.update(re.findall(
                rf'{re.escape(self.prefix)}/photos/(\d+)\.jpg', page.read_text()))
        for photo_id in sorted(photo_ids, key=int):
            try:
                data, _ = self.fetch(f"/photos/{photo_id}/thumb")
            except urllib.error.HTTPError as error:
                self.failed.append((f"/photos/{photo_id}/thumb", error.code))
                continue
            self.save(f"photos/{photo_id}.jpg", data)
        self.photo_count = len(photo_ids)

    def not_found(self):
        """Pages serves 404.html for any missing path (old months, POST-only)."""
        try:
            self.fetch("/no-such-page-in-the-snapshot")
        except urllib.error.HTTPError as error:
            text = error.read().decode("utf-8")
            text = ATTR.sub(
                lambda m: f'{m[1]}="{html.escape(self.rewrite(html.unescape(m[2]), False))}"',
                text,
            )
            self.save("404.html", self.decorate(text).encode())


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("base", help="running app, e.g. http://127.0.0.1:3077")
    parser.add_argument("out", help="folder to write the site into (replaced)")
    parser.add_argument("--prefix", default="/munchiko-calendar")
    parser.add_argument("--date", required=True, help="shown in the banner")
    parser.add_argument("--month", required=True,
                        help="the app's current month, YYYY-MM (calendar range)")
    args = parser.parse_args()
    year, month = (int(part) for part in args.month.split("-"))

    snapshot = Snapshot(args.base, args.out, args.prefix, args.date,
                        month_index(year, month))
    snapshot.run()
    pages = sum(1 for _ in Path(args.out).rglob("index.html"))
    print(f"{pages} pages, {snapshot.photo_count} photos -> {args.out}")
    for path, code in snapshot.failed:
        print(f"  {code} {path}", file=sys.stderr)
    return 1 if snapshot.failed else 0


if __name__ == "__main__":
    sys.exit(main())
