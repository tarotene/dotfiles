#!/usr/bin/env python3
"""Insert the PR preview banner into a built static site (ADR-1955, docs/agents/deploy-worker.md).

Only the deploy-worker action's preview step runs this, on the built assets right
before they are uploaded as a preview. The production step has no call to it, so
the banner cannot reach production.

Usage:
  pr-preview-banner.py --dir DIR --repo OWNER/NAME --pr N [--production-url URL] [--asset-dir NAME]
  pr-preview-banner.py --selftest

The banner links the pull request, its diff, the same path on production (when
the repository's About website field holds a URL) and the repository. It is
written as two same-origin files under DIR/__pr-preview/ (--asset-dir names another
directory, for a Worker whose route table serves only some paths) plus one element in each
page, so a page under `style-src 'self'` / `script-src 'self'` needs no change.
Running it twice leaves the pages as after the first run.
"""

from __future__ import annotations

import argparse
import html
import os
import re
import sys
import tempfile
from pathlib import Path

MARK = "data-pr-preview-banner"
ASSET_DIR = "__pr-preview"


def head_tags(asset_dir: str = ASSET_DIR) -> str:
    return (
        f'<link rel="stylesheet" href="/{asset_dir}/banner.css" {MARK}>'
        f'<script src="/{asset_dir}/banner.js" defer {MARK}></script>'
    )


HEAD_TAGS = head_tags()

# Colours are the tertiary role of the shared design system (vendor/design/web/
# aero.tailwind.config.cjs: daylight-tertiary #773F00 on-tertiary #FFFFFF, night-tertiary
# #FFB77C on-tertiary #4D2700). Both pairs are above 4.5:1. The text is the signal too
# ([PR PREVIEW]), not the colour alone.
CSS = """\
:root { --pr-preview-offset: 3rem; }
.pr-preview-banner {
  position: sticky; top: 0; z-index: 2147483647;
  display: flex; flex-wrap: wrap; align-items: center; gap: 0.25rem 1rem;
  box-sizing: border-box; width: 100%; min-height: var(--pr-preview-offset);
  margin: 0; padding: 0.5rem 1rem;
  background: #773F00; color: #FFFFFF;
  font: 600 0.9375rem/1.5 system-ui, sans-serif;
}
.pr-preview-banner a {
  color: inherit; text-decoration: underline; text-underline-offset: 0.2em;
  display: inline-flex; align-items: center; min-height: 24px;
}
.pr-preview-banner a:focus-visible { outline: 2px solid currentColor; outline-offset: 2px; }
.pr-preview-badge {
  font-family: ui-monospace, monospace; letter-spacing: 0.04em;
  padding: 0 0.375rem; border: 1px solid currentColor; border-radius: 0.25rem;
}
.pr-preview-primary { font-weight: 700; }
@media (prefers-color-scheme: dark) {
  .pr-preview-banner { background: #FFB77C; color: #4D2700; }
}
@media print { .pr-preview-banner { display: none !important; } }
"""

# The production link keeps the page's path: the build only knows the site's root.
JS = """\
(function () {
  var a = document.querySelector('.pr-preview-banner a[data-production-base]');
  if (!a) return;
  var base = a.getAttribute('data-production-base').replace(/\\/+$/, '');
  a.href = base + location.pathname + location.search + location.hash;
})();
"""


def banner_html(repo: str, pr: int, production_url: str | None) -> str:
    gh = "https://github.com/" + html.escape(repo, quote=True)
    links = [
        f'<a class="pr-preview-primary" href="{gh}/pull/{pr}">PR #{pr} を開く</a>',
        f'<a href="{gh}/pull/{pr}/files">差分</a>',
    ]
    if production_url:
        base = html.escape(production_url, quote=True)
        links.append(
            f'<a href="{base}" data-production-base="{base}">本番の同じページ</a>'
        )
    links.append(f'<a href="{gh}">リポジトリ</a>')
    return (
        f'<div class="pr-preview-banner" role="region" aria-label="PR Preview" {MARK}>'
        '<span class="pr-preview-badge">[PR PREVIEW]</span>' + "".join(links) + "</div>"
    )


HEAD_CLOSE = re.compile(r"</head\s*>", re.IGNORECASE)
HTML_OPEN = re.compile(r"<html\b[^>]*>", re.IGNORECASE)
BODY_OPEN = re.compile(r"<body\b[^>]*>", re.IGNORECASE)


def inject(page: str, banner: str, tags: str = HEAD_TAGS) -> str:
    """Return the page with the head tags and the banner. Pages already marked are kept."""
    if MARK in page:
        return page
    m = HEAD_CLOSE.search(page)
    if m:
        page = page[: m.start()] + tags + page[m.start() :]
    else:
        m = HTML_OPEN.search(page)
        at = m.end() if m else 0
        page = page[:at] + tags + page[at:]
    m = BODY_OPEN.search(page)
    if m:
        return page[: m.end()] + banner + page[m.end() :]
    # No <body> tag: the parser opens the body at the first content, so put the banner
    # right after the head tags.
    at = page.index(tags) + len(tags)
    m = HEAD_CLOSE.search(page, at)
    if m:
        at = m.end()
    return page[:at] + banner + page[at:]


def run(
    directory: Path, repo: str, pr: int, production_url: str | None, asset_dir: str = ASSET_DIR
) -> int:
    if not directory.is_dir():
        print(f"pr-preview-banner: {directory} is not a directory", file=sys.stderr)
        return 2
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo):
        print(f"pr-preview-banner: --repo must be OWNER/NAME, got {repo!r}", file=sys.stderr)
        return 2
    if not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9_-]*", asset_dir):
        print(f"pr-preview-banner: --asset-dir must be one directory name, got {asset_dir!r}", file=sys.stderr)
        return 2
    if production_url and not re.match(r"https://", production_url):
        production_url = None  # an About value that is not an https URL is not linked
    assets = directory / asset_dir
    assets.mkdir(exist_ok=True)
    (assets / "banner.css").write_text(CSS, encoding="utf-8")
    (assets / "banner.js").write_text(JS, encoding="utf-8")
    banner = banner_html(repo, pr, production_url)
    pages = 0
    for path in sorted(directory.rglob("*.html")):
        if assets in path.parents:
            continue
        text = path.read_text(encoding="utf-8")
        new = inject(text, banner, head_tags(asset_dir))
        if new != text:
            path.write_text(new, encoding="utf-8")
            pages += 1
    print(f"pr-preview-banner: inserted into {pages} page(s) under {directory}")
    return 0


def selftest() -> int:
    failures = 0

    def check(name: str, ok: bool) -> None:
        nonlocal failures
        if not ok:
            failures += 1
            print(f"FAIL {name}", file=sys.stderr)

    b = banner_html("o/r", 12, "https://site.example.workers.dev/")
    page = "<!doctype html><html><head><title>t</title></head><body><p>x</p></body></html>"
    out = inject(page, b)
    check("head tags before </head>", out.index(HEAD_TAGS) < out.lower().index("</head>"))
    check("banner right after <body>", "<body>" + b in out)
    check("idempotent", inject(out, b) == out)
    check("pr link", 'href="https://github.com/o/r/pull/12"' in b)
    check("diff link", 'href="https://github.com/o/r/pull/12/files"' in b)
    check("production link", 'data-production-base="https://site.example.workers.dev/"' in b)
    check("no production link without URL", "data-production-base" not in banner_html("o/r", 1, None))
    check("escaped", "&lt;" in banner_html("o/r", 1, "https://x/<y>"))
    attrs = inject('<HTML lang="ja"><HEAD></HEAD><BODY class="a">c</BODY></HTML>', b)
    check("case and attributes", '<BODY class="a">' + b in attrs and HEAD_TAGS in attrs)
    bare = inject("<p>no head, no body</p>", b)
    check("no head and no body", bare.startswith(HEAD_TAGS + b))
    check("no inline style", "style=" not in b and "style=" not in HEAD_TAGS)
    check("print hides", "@media print" in CSS)

    with tempfile.TemporaryDirectory() as tmp:
        d = Path(tmp)
        (d / "sub").mkdir()
        (d / "index.html").write_text(page, encoding="utf-8")
        (d / "sub" / "a.html").write_text(page, encoding="utf-8")
        (d / "app.js").write_text("x", encoding="utf-8")
        check("run ok", run(d, "o/r", 3, "https://p.example/") == 0)
        check("run nested", MARK in (d / "sub" / "a.html").read_text(encoding="utf-8"))
        check("assets written", (d / ASSET_DIR / "banner.css").is_file() and (d / ASSET_DIR / "banner.js").is_file())
        check("other files untouched", (d / "app.js").read_text(encoding="utf-8") == "x")
        before = (d / "index.html").read_text(encoding="utf-8")
        check("rerun ok", run(d, "o/r", 3, "https://p.example/") == 0)
        check("rerun unchanged", (d / "index.html").read_text(encoding="utf-8") == before)
        check("non-https production url dropped", run(d, "o/r", 3, "javascript:alert(1)") == 0)
        check("bad repo rejected", run(d, "o/r;x", 3, None) == 2)
        (d / "routed").mkdir()
        (d / "routed" / "index.html").write_text(page, encoding="utf-8")
        check("other asset dir ok", run(d / "routed", "o/r", 3, None, "assets") == 0)
        check("other asset dir linked", 'href="/assets/banner.css"' in (d / "routed" / "index.html").read_text(encoding="utf-8"))
        check("other asset dir written", (d / "routed" / "assets" / "banner.js").is_file())
        check("bad asset dir rejected", run(d, "o/r", 3, None, "../x") == 2)
        check("missing dir rejected", run(d / "nope", "o/r", 3, None) == 2)

    if failures:
        print(f"pr-preview-banner selftest: {failures} failure(s)", file=sys.stderr)
        return 1
    print("pr-preview-banner selftest: ok")
    return 0


def main(argv: list[str]) -> int:
    if argv[1:] == ["--selftest"]:
        return selftest()
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--dir", required=True, type=Path)
    p.add_argument("--repo", required=True)
    p.add_argument("--pr", required=True, type=int)
    p.add_argument("--production-url", default=os.environ.get("PR_PREVIEW_PRODUCTION_URL") or None)
    p.add_argument("--asset-dir", default=ASSET_DIR)
    a = p.parse_args(argv[1:])
    return run(a.dir, a.repo, a.pr, a.production_url, a.asset_dir)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
