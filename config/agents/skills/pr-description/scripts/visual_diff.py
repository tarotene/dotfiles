#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["playwright==1.63.0", "pillow==11.3.0"]  # playwright は apply-offer-plan と同じ版。上げるときは --selftest --browser を通す
# ///
"""visual_diff.py — 画面を固定の行列で撮り、ページの型の要件を検査する(ADR-1701 の執行点)。

  capture  撮影定義(visual.toml)の全セル(面 × 状態 × 明暗 × 幅)を撮る。画面のファイルは --ref から取り出す。
           撮影定義を書かずに、リポジトリの外の HTML(build の出力を含む)を撮るときは `--html <file>...`(撮影定義の代わり。--ref は要らない)
  audit    面が宣言した型(types)の要件のうち、描画した HTML で測れるものを検査する(page-types.toml。ADR-1701)

PR の Before / After の証跡は、画素の差でなく、形式に合った意味の差分で示す(ADR-0000。pr-description スキル §5b)。
このスクリプトは、単発の画像が要るときの撮影と、audit を担う。要点:
  - 撮る行列は、明・暗 × 幅 390px・1280px。状態は撮影定義が宣言する。
  - --ref で、基準の ref から取り出したファイルを撮れる(audit の違反数を Before と After で比べるとき)。
  - 第三者への要求は遮断する(決定的にするためで、ADR-1677 D6 と同じ線)。遮断した URL は manifest に残す。
  - 画面に差し込むデータは合成データだけ。実データを撮影定義に置かない。

撮影定義 visual.toml(キーは閉じている。未知のキーは誤り):

  [[page]]
  id = "today"                     # 面の識別子([a-z0-9-]+)
  root = "state/reviews/daily"     # リポジトリのルートからの相対。この下を配信のルートにする
  entry = "today-page.html"        # root からの相対(prepare の出力でもよい)
  prepare = "bash build.sh ..."    # 任意。取り出したツリーの中(cwd = root)で実行する
  stub = "visual/stub.js"          # 任意。撮影定義からの相対。ページのスクリプトより前に差し込む(window.claude の疑似など)
  host = "artifact"                # "artifact" = ホストが付ける data-theme を再現 / "site"(既定) = 付けない
  clock = "2026-11-24T09:00:00+09:00"   # 任意。Date を固定する
  types = ["common", "form"]       # 任意。当てはまるページの型(page-types.toml の id)。省略は ["common"]
  [[page.state]]
  name = "failed"                  # 状態の名前([a-z0-9-]+)
  globals = { mode = "fail" }      # 任意。window.__VISUAL__ に入る(疑似が読む)
  steps = [ { click = "#go" }, { press = "Tab" }, { fill = "#q", value = "x" }, { wait = 300 } ]
  shoot = "#panel"                 # 任意。ページ全体でなく、この要素(最初の 1 つ)だけを撮る(8000px を超えるページの、狙った箇所)
"""
from __future__ import annotations

import argparse
import io
import json
import mimetypes
import os
import re
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path
from urllib.parse import unquote, urlparse

THEMES = ("light", "dark")
WIDTHS = (390, 1280)
HOST = "http://visual.test"
DEFAULT_CLOCK = "2026-01-01T09:00:00+09:00"
FONT_CDN_HOSTS = frozenset({"fonts.googleapis.com", "fonts.gstatic.com", "fonts.bunny.net", "use.typekit.net"})
NAME_RE = re.compile(r"^[a-z0-9]+(-[a-z0-9]+)*$")
PAGE_KEYS = {"id", "root", "entry", "prepare", "stub", "host", "clock", "state", "types"}
CHECKS = ("audit", "walkthrough", "visual")
# 描画した HTML への検査(閉じた語彙)。page-types.toml の要件の `audit` は、この中から選ぶ。
AUDITS = (
    "document", "contrast", "targets", "overflow", "third-party",
    "keyboard", "main-button", "default-choice", "confirm", "links",
    "hover", "input-size", "structure",
)
REQ_ID_RE = re.compile(r"^[CLFD][0-9]+$")
# 要件が結びつく原則の ID(vendor/design/web/principles.toml)。実在の照合は repo-structure-check の web_principles が行う。
PRINCIPLE_ID_RE = re.compile(r"^[a-z][a-z0-9-]*$")
STATE_KEYS = {"name", "globals", "steps", "shoot"}
STEP_KEYS = {"click", "press", "fill", "value", "wait"}


class SpecError(Exception):
    pass


# ── 撮影定義 ──────────────────────────────────────────────────────────────────

def load_spec(path: Path) -> list[dict]:
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as e:
        raise SpecError(f"{path}: 読めません({e})") from e
    extra = set(data) - {"page"}
    if extra:
        raise SpecError(f"{path}: 未知のキー {sorted(extra)}")
    pages = data.get("page") or []
    if not pages:
        raise SpecError(f"{path}: [[page]] がありません")
    seen: set[str] = set()
    for p in pages:
        extra = set(p) - PAGE_KEYS
        if extra:
            raise SpecError(f"{path}: page に未知のキー {sorted(extra)}")
        for k in ("id", "root", "entry"):
            if not isinstance(p.get(k), str) or not p[k]:
                raise SpecError(f"{path}: page に {k} がありません")
        if not NAME_RE.match(p["id"]):
            raise SpecError(f"{path}: page.id は [a-z0-9-]+ です: {p['id']!r}")
        if p["id"] in seen:
            raise SpecError(f"{path}: page.id が重複しています: {p['id']}")
        seen.add(p["id"])
        if p.get("host", "site") not in ("site", "artifact"):
            raise SpecError(f"{path}: host は site か artifact です: {p['host']!r}")
        types = p.get("types", ["common"])
        if not isinstance(types, list) or not types or not all(isinstance(t, str) and NAME_RE.match(t) for t in types):
            raise SpecError(f"{path}: types は、型の id([a-z0-9-]+)の配列です: {types!r}")
        root = Path(p["root"])
        if root.is_absolute() or ".." in root.parts or p["root"] in (".", ""):
            raise SpecError(f"{path}: root は、リポジトリの中の下位のディレクトリです: {p['root']!r}")
        states = p.get("state") or [{"name": "initial"}]
        names: set[str] = set()
        for s in states:
            extra = set(s) - STATE_KEYS
            if extra:
                raise SpecError(f"{path}: state に未知のキー {sorted(extra)}")
            if not NAME_RE.match(str(s.get("name", ""))):
                raise SpecError(f"{path}: state.name は [a-z0-9-]+ です: {s.get('name')!r}")
            if s["name"] in names:
                raise SpecError(f"{path}: state.name が重複しています: {p['id']}/{s['name']}")
            names.add(s["name"])
            if "shoot" in s and (not isinstance(s["shoot"], str) or not s["shoot"].strip()):
                raise SpecError(f"{path}: state.shoot は、CSS の選択子の文字列です: {s['shoot']!r}")
            for st in s.get("steps", []):
                extra = set(st) - STEP_KEYS
                kinds = [k for k in ("click", "press", "fill", "wait") if k in st]
                if extra or len(kinds) != 1 or ("fill" in st) != ("value" in st):
                    raise SpecError(f"{path}: step の形が違います: {st}")
        p["state"] = states
    return pages


def html_pages(paths: list[Path]) -> list[dict]:
    """リポジトリの外にある HTML(build の出力を含む)を、撮影定義の面として扱う。ファイルのあるディレクトリをそのまま配信のルートにする
    (取り出し・prepare はしない。ページが fetch する隣のファイル、たとえば build が書いた model.json も届く)。面の id はファイル名から作る。"""
    pages: list[dict] = []
    seen: set[str] = set()
    for path in paths:
        f = path.resolve()
        if not f.is_file():
            raise SpecError(f"{path}: ファイルがありません")
        base = re.sub(r"[^a-z0-9]+", "-", f.stem.lower()).strip("-") or "page"
        pid, n = base, 1
        while pid in seen:
            n += 1
            pid = f"{base}-{n}"
        seen.add(pid)
        pages.append({"id": pid, "root": str(f.parent), "entry": f.name, "state": [{"name": "initial"}], "_site": str(f.parent)})
    return pages


def cell_name(page: str, state: str, theme: str, width: int) -> str:
    return f"{page}--{state}--{theme}--{width}"


# ── 基準の ref からの取り出し ─────────────────────────────────────────────────

def repo_root(start: Path) -> Path:
    out = subprocess.run(
        ["git", "-C", str(start), "rev-parse", "--show-toplevel"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()
    return Path(out)


def materialize(repo: Path, root_rel: str, ref: str, dest: Path) -> None:
    """root_rel の中身を dest に置く。ref が WORKTREE なら作業ツリーの複製、それ以外は git の ref から取り出す。"""
    if ref == "WORKTREE":
        import shutil

        shutil.copytree(repo / root_rel, dest, ignore=shutil.ignore_patterns(".git"))
        return
    raw = subprocess.run(
        ["git", "-C", str(repo), "archive", "--format=tar", ref, "--", root_rel],
        capture_output=True, check=True,
    ).stdout
    dest.mkdir(parents=True, exist_ok=True)
    prefix = root_rel.rstrip("/") + "/"
    with tarfile.open(fileobj=io.BytesIO(raw)) as tf:
        members = []
        for m in tf.getmembers():
            if not m.name.startswith(prefix) or m.name == prefix:
                continue
            m.name = m.name[len(prefix):]
            members.append(m)
        tf.extractall(dest, members=members, filter="data")


# ── 撮影 ──────────────────────────────────────────────────────────────────────

THEME_SCRIPT = """(function (t) {
  var set = function () { document.documentElement.setAttribute('data-theme', t); };
  if (document.documentElement) set();
  else new MutationObserver(function (_, o) { if (document.documentElement) { set(); o.disconnect(); } })
    .observe(document, { childList: true });
})(%s);"""


def _router(site: Path, blocked: list[str]):
    site = site.resolve()

    def handler(route):
        url = route.request.url
        if url.startswith(HOST + "/"):
            f = (site / unquote(urlparse(url).path.lstrip("/"))).resolve()
            if f.is_file() and site in f.parents:
                ctype = mimetypes.guess_type(f.name)[0] or "application/octet-stream"
                route.fulfill(body=f.read_bytes(), content_type=ctype + ("; charset=utf-8" if ctype.startswith("text/") else ""))
            else:
                route.fulfill(status=404, body="")
        elif url.startswith(("data:", "blob:", "about:")):
            route.continue_()
        else:
            blocked.append(url)
            route.abort()

    return handler


def _run_steps(page, steps: list[dict]) -> None:
    for st in steps:
        if "click" in st:
            page.locator(st["click"]).first.click(timeout=5000)
        elif "press" in st:
            page.keyboard.press(st["press"])
        elif "fill" in st:
            page.locator(st["fill"]).first.fill(st["value"], timeout=5000)
        elif "wait" in st:
            page.wait_for_timeout(min(int(st["wait"]), 2000))


def _walk(spec_path: Path | None, ref: str, only: str | None, pages: list[dict] | None = None):
    """撮影定義の面 × 状態を、ブラウザと配信ツリーつきで順に出す。`pages` を渡すと(`--html`)、撮影定義と git の取り出しを使わず、
    面の `_site`(ディレクトリ)をそのまま配信する。"""
    from playwright.sync_api import sync_playwright

    if pages is None:
        spec_path = spec_path.resolve()
        pages = load_spec(spec_path)
        repo = repo_root(spec_path.parent)
    with tempfile.TemporaryDirectory(prefix="visual-diff-") as tmp, sync_playwright() as pw:
        browser = pw.chromium.launch(chromium_sandbox=False)
        try:
            for p in pages:
                if only and only.split(":")[0] != p["id"]:
                    continue
                if p.get("_site"):
                    site = Path(p["_site"])
                else:
                    site = Path(tmp) / p["id"]
                    materialize(repo, p["root"], ref, site)
                    if p.get("prepare"):
                        subprocess.run(["bash", "-c", p["prepare"]], cwd=site, check=True)
                if not (site / p["entry"]).is_file():
                    raise SpecError(f"{p['id']}: entry がない({p['entry']}。ref={ref})")
                stub = (spec_path.parent / p["stub"]).read_text(encoding="utf-8") if p.get("stub") else ""
                for s in p["state"]:
                    if only and ":" in only and only.split(":", 1)[1] != s["name"]:
                        continue
                    yield browser, site, p, s, stub
        finally:
            browser.close()


def capture(spec_path: Path | None, ref: str, out: Path, only: str | None = None, measure: bool = False, html: list[Path] | None = None) -> dict:
    out.mkdir(parents=True, exist_ok=True)
    pages = html_pages(html) if html else None
    manifest: dict = {"ref": ref if not html else "HTML", "spec": str(spec_path.resolve()) if spec_path else None, "cells": []}
    for browser, site, p, s, stub in _walk(spec_path, ref, only, pages):
        for theme in THEMES:
            for width in WIDTHS:
                manifest["cells"].append(_shoot(browser, site, p, s, theme, width, stub, out, measure))
    (out / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    return manifest


def _open(browser, site: Path, p: dict, s: dict, theme: str, width: int, stub: str):
    """面の状態を開いた(状態の操作を終えた)ページを返す。呼び出し側が ctx.close() する。"""
    ctx = browser.new_context(
        viewport={"width": width, "height": 800},
        color_scheme=theme,
        reduced_motion="reduce",
        locale="ja-JP",
        timezone_id="Asia/Tokyo",
        device_scale_factor=1,
    )
    blocked: list[str] = []
    errors: list[str] = []
    dialogs: list[str] = []
    ctx.route("**/*", _router(site, blocked))
    page = ctx.new_page()
    page.on("pageerror", lambda e: errors.append(str(e)[:200]))
    page.on("dialog", lambda d: (dialogs.append(d.type), d.dismiss()))
    page.clock.set_fixed_time(p.get("clock", DEFAULT_CLOCK))
    if p.get("host") == "artifact":
        page.add_init_script(THEME_SCRIPT % json.dumps(theme))
    page.add_init_script("window.__VISUAL__ = %s;" % json.dumps(s.get("globals", {})))
    if stub:
        page.add_init_script(stub)
    page.goto(f"{HOST}/{p['entry']}", wait_until="load")
    page.evaluate("document.fonts ? document.fonts.ready.then(() => true) : true")
    _run_steps(page, s.get("steps", []))
    page.wait_for_timeout(200)
    return ctx, page, blocked, errors, dialogs


SCREENSHOT_RETRIES = 2


def _snap(page, path: Path, shoot: str | None = None) -> None:
    """ページ全体(`shoot` があればその要素だけ)を PNG に撮る。`Unable to capture screenshot` は、新しいブラウザの最初の 1 枚で
    ときどき出る(F40。2026-12-05 に裁定ページの撮影定義で、同じ入力を 4 回撮って 2 回出て、残りは出なかった)ので、少し待って撮り直す。
    原因は特定していない(再現が不安定)。撮り直しても出続けるなら、そのまま失敗にする(撮れなかった画像を、撮れたことにしない)。"""
    last: Exception | None = None
    for _ in range(SCREENSHOT_RETRIES + 1):
        try:
            if shoot:
                page.locator(shoot).first.screenshot(path=str(path), animations="disabled", caret="hide", timeout=10000)
            else:
                page.screenshot(path=str(path), full_page=True, animations="disabled", caret="hide")
            return
        except Exception as e:  # playwright の Error。型を import せず、メッセージで見る
            if "Unable to capture screenshot" not in str(e):
                raise
            last = e
            page.wait_for_timeout(500)
    assert last is not None
    raise last


def _shoot(browser, site: Path, p: dict, s: dict, theme: str, width: int, stub: str, out: Path, measure: bool = False) -> dict:
    name = cell_name(p["id"], s["name"], theme, width)
    ctx, page, blocked, errors, dialogs = _open(browser, site, p, s, theme, width, stub)
    try:
        overflow = page.evaluate("document.documentElement.scrollWidth > window.innerWidth + 1")
        measures = page.evaluate(AUDIT_JS) if measure else None
        _snap(page, out / f"{name}.png", s.get("shoot"))
        height = page.evaluate("document.documentElement.scrollHeight")
    finally:
        ctx.close()
    cell = {
        "cell": name, "page": p["id"], "state": s["name"], "theme": theme, "width": width,
        "overflow_x": bool(overflow), "height": int(height),
        "blocked": sorted(set(blocked)), "page_errors": errors, "dialogs": dialogs,
    }
    if s.get("shoot"):
        cell["shoot"] = s["shoot"]
    if measures is not None:
        cell["measures"] = measures
    return cell


# ── 型の要件の検査(audit) ───────────────────────────────────────────────────

# 描画したページの中で動かす測定。コントラストは、文字を持つ要素ごとに、文字色と背景色(祖先をたどって重ねる)から WCAG 2.2 の式で出す。
AUDIT_JS = """() => {
  const cv = document.createElement('canvas'); cv.width = cv.height = 1;
  const cx = cv.getContext('2d', { willReadFrequently: true });
  const rgba = (css) => { cx.clearRect(0,0,1,1); cx.fillStyle = '#000'; cx.fillStyle = css; cx.fillRect(0,0,1,1); const d = cx.getImageData(0,0,1,1).data; return [d[0], d[1], d[2], d[3]/255]; };
  const lin = (c) => { c /= 255; return c <= 0.03928 ? c/12.92 : Math.pow((c+0.055)/1.055, 2.4); };
  const lum = (c) => 0.2126*lin(c[0]) + 0.7152*lin(c[1]) + 0.0722*lin(c[2]);
  const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x,y)+0.05)/(Math.min(x,y)+0.05); };
  const over = (top, bot) => { const a = top[3] + bot[3]*(1-top[3]); if (a === 0) return [0,0,0,0]; const f = (i) => (top[i]*top[3] + bot[i]*bot[3]*(1-top[3]))/a; return [f(0), f(1), f(2), a]; };
  const probe = document.createElement('div'); probe.style.cssText = 'position:fixed;left:-9999px;background-color:Canvas'; document.body.appendChild(probe);
  const canvasColor = rgba(getComputedStyle(probe).backgroundColor); probe.remove();
  const visible = (el) => { const r = el.getBoundingClientRect(); if (!r.width || !r.height) return false; const s = getComputedStyle(el); return s.visibility !== 'hidden' && s.display !== 'none'; };
  const bgOf = (el) => { const chain = []; for (let e = el; e; e = e.parentElement) { const c = rgba(getComputedStyle(e).backgroundColor); chain.push(c); if (c[3] >= 0.99) break; } let acc = canvasColor; for (let i = chain.length-1; i >= 0; i--) acc = over(chain[i], acc); return acc; };
  const label = (el) => el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + (typeof el.className === 'string' && el.className.trim() ? '.' + el.className.trim().split(/\\s+/)[0] : '');
  // 24px 未満の操作部の出処が分かるように、名前に親要素(最大 2 段。id・class を持つか、構造を表す要素)と、中の文字を付ける。
  const ctxOf = (el) => { const out = []; for (let e = el.parentElement; e && out.length < 2 && e !== document.body && e !== document.documentElement; e = e.parentElement) {
      if (e.id || (typeof e.className === 'string' && e.className.trim()) || /^(nav|header|footer|main|aside|section|article|li|ul|ol|table|form|dialog|details)$/i.test(e.tagName)) out.push(label(e)); } return out; };
  const labelp = (el) => label(el) + (ctxOf(el).length ? ' ← ' + ctxOf(el).join(' ← ') : '');
  const texts = [], seen = new Set(), walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) { const n = walker.currentNode; if (!n.nodeValue.trim()) continue; const el = n.parentElement;
    if (!el || seen.has(el) || ['SCRIPT','STYLE','NOSCRIPT','OPTION'].includes(el.tagName) || !visible(el)) continue; seen.add(el); texts.push(el); }
  const fails = []; let failCount = 0;
  for (const el of texts) { const s = getComputedStyle(el); if (el.closest('[disabled]')) continue;
    const fg0 = rgba(s.color), bg = bgOf(el); let op = 1; for (let e = el; e; e = e.parentElement) op *= parseFloat(getComputedStyle(e).opacity);
    const r = ratio(over([fg0[0], fg0[1], fg0[2], fg0[3]*op], bg), bg);
    const px = parseFloat(s.fontSize), large = px >= 24 || (px >= 18.66 && parseInt(s.fontWeight, 10) >= 700);
    if (r < (large ? 3 : 4.5)) { failCount++; if (fails.length < 8) fails.push({ el: label(el), text: el.textContent.trim().slice(0, 24), ratio: Math.round(r*100)/100, px: px }); } }
  const small = [], smallLinks = [];
  for (const el of document.querySelectorAll('button, a[href], input:not([type=hidden]), select, textarea, summary, [role=button], [role=tab], [role=radio], [role=checkbox]')) {
    if (!visible(el) || el.disabled) continue; const s = getComputedStyle(el);
    if (el.tagName === 'A' && s.display === 'inline' && el.parentElement && el.parentElement.textContent.trim().length > el.textContent.trim().length + 8) continue;
    // ラベルで囲まれた(ラベルに結びついた)ラジオ・チェックボックスは、押せる範囲がラベルの行全体になる(WCAG 2.5.8 の「対象」)
    const r = (el.tagName === 'INPUT' && el.labels && el.labels.length) ? el.labels[0].getBoundingClientRect() : el.getBoundingClientRect(), m = Math.min(r.width, r.height);
    if (m < 24) (el.tagName === 'A' ? smallLinks : small).push({ el: labelp(el), text: (el.textContent || el.getAttribute('aria-label') || '').trim().slice(0, 14), w: Math.round(r.width), h: Math.round(r.height) }); }
  // `:hover` の規則が、`@media (hover: hover)` の外にあるか(スマートフォンで、タップした要素のホバー表示が残る)。読めないシートは数えない。
  const hoverRules = [];
  const walkRules = (rules, gated) => { for (const r of rules) {
      const g = gated || !!(r.media && /\\(\\s*hover\\s*:\\s*hover\\s*\\)/.test(r.media.mediaText));
      if (r.selectorText && r.selectorText.indexOf(':hover') >= 0 && !g) hoverRules.push(r.selectorText.slice(0, 40));
      if (r.cssRules) walkRules(r.cssRules, g); } };
  for (const sheet of document.styleSheets) { try { walkRules(sheet.cssRules, false); } catch (e) { /* 読めないシートは数えない */ } }
  // 入力欄の文字が 16px 未満か(iOS Safari は、フォーカスでページを拡大して戻さない)。チェックボックス・ラジオ・ボタン類は文字入力でないので除く。
  const smallInputs = [];
  const textual = 'input:not([type=hidden]):not([type=checkbox]):not([type=radio]):not([type=range]):not([type=button]):not([type=submit]):not([type=reset]):not([type=color]):not([type=file]):not([type=image]), select, textarea';
  for (const el of document.querySelectorAll(textual)) { if (!visible(el)) continue;
    const px = parseFloat(getComputedStyle(el).fontSize); if (px < 16) smallInputs.push({ el: label(el), px: Math.round(px*10)/10 }); }
  const vp = document.querySelector('meta[name=viewport]');
  return {
    viewportContent: vp ? (vp.getAttribute('content') || '') : '',
    hoverUngatedCount: hoverRules.length, hoverUngated: hoverRules.slice(0, 4),
    smallInputCount: smallInputs.length, smallInputs: smallInputs.slice(0, 4),
    lang: document.documentElement.lang || '', title: (document.title || '').trim(), viewport: !!document.querySelector('meta[name=viewport]'),
    mains: document.querySelectorAll('main, [role=main]').length, h1s: document.querySelectorAll('h1').length,
    contrastFailCount: failCount, contrastFails: fails,
    smallControlCount: small.length, smallControls: small.slice(0, 6), smallLinkCount: smallLinks.length, smallLinks: smallLinks.slice(0, 6),
    mainButtons: Array.from(document.querySelectorAll('.btn-main')).filter(visible).length,
    checkedRadios: document.querySelectorAll('input[type=radio]:checked').length,
    structure: ((document.querySelector('meta[name=page-structure]') || {}).content || '').trim(),
    pageScrollH: document.documentElement.scrollHeight, pageInnerH: innerHeight,
  };
}"""

KEYBOARD_FOCUS_JS = """(i) => {
  const bs = Array.from(document.querySelectorAll('button:not([disabled])')).filter((b) => { const r = b.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(b).visibility !== 'hidden'; });
  const b = bs[i]; if (!b) return null;
  b.scrollIntoView({ block: 'center' }); b.focus(); window.__kb = 0; b.addEventListener('click', () => { window.__kb++; });
  return { label: (b.id ? '#' + b.id : (b.textContent || '').trim().slice(0, 16)), focused: document.activeElement === b };
}"""

KEYBOARD_COUNT_JS = """() => Array.from(document.querySelectorAll('button:not([disabled])')).filter((b) => { const r = b.getBoundingClientRect(); return r.width > 0 && r.height > 0 && getComputedStyle(b).visibility !== 'hidden'; }).length"""

KEYBOARD_BUTTONS_PER_STATE = 4
CONFIRM_RE = re.compile(r"\bconfirm\s*\(")
# viewport が拡大を禁じる書き方。`user-scalable=no`(`0` も同じ)と、2 未満の `maximum-scale`。閾値の 2 は、200% の拡大を妨げないことを
# 基準にした、この検査の判断(mobile-native skill は `user-scalable=no`・`maximum-scale=1` を禁じる。WCAG の条文は、この検査を書いた時点で未参照)。
ZOOM_BLOCK_RE = re.compile(r"user-scalable\s*=\s*(no|0)\b", re.IGNORECASE)
MAX_SCALE_RE = re.compile(r"maximum-scale\s*=\s*([0-9.]+)", re.IGNORECASE)


def _max_scale_below_two(content: str) -> bool:
    m = MAX_SCALE_RE.search(content)
    try:
        return bool(m) and float(m.group(1)) < 2
    except ValueError:
        return False


def load_types(path: Path) -> dict[str, dict]:
    """page-types.toml を読む。キーは閉じていて、検査の種別と名前は閉語彙。型の id → {title, requirements} を返す。"""
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as e:
        raise SpecError(f"{path}: 読めません({e})") from e
    extra = set(data) - {"type"}
    if extra:
        raise SpecError(f"{path}: 未知のキー {sorted(extra)}")
    out: dict[str, dict] = {}
    seen_reqs: set[str] = set()
    for t in data.get("type") or []:
        extra = set(t) - {"id", "title", "requirement"}
        if extra:
            raise SpecError(f"{path}: type に未知のキー {sorted(extra)}")
        if not NAME_RE.match(str(t.get("id", ""))) or not isinstance(t.get("title"), str) or not t["title"]:
            raise SpecError(f"{path}: type には id([a-z0-9-]+)と title が必要です: {t.get('id')!r}")
        if t["id"] in out:
            raise SpecError(f"{path}: type.id が重複しています: {t['id']}")
        reqs = []
        for r in t.get("requirement") or []:
            extra = set(r) - {"id", "text", "check", "audit", "principles"}
            if extra:
                raise SpecError(f"{path}: requirement に未知のキー {sorted(extra)}")
            if not REQ_ID_RE.match(str(r.get("id", ""))):
                raise SpecError(f"{path}: requirement.id の形が違います: {r.get('id')!r}")
            if r["id"] in seen_reqs:
                raise SpecError(f"{path}: requirement.id が重複しています: {r['id']}")
            seen_reqs.add(r["id"])
            if not isinstance(r.get("text"), str) or not r["text"]:
                raise SpecError(f"{path}: {r['id']} に text がありません")
            ps = r.get("principles")
            if (
                not isinstance(ps, list) or not ps
                or not all(isinstance(p, str) and PRINCIPLE_ID_RE.match(p) for p in ps)
                or len(set(ps)) != len(ps)
            ):
                raise SpecError(f"{path}: {r['id']} の principles は、原則の ID([a-z0-9-]+)の、空でない配列です(重複なし): {ps!r}")
            if r.get("check") not in CHECKS:
                raise SpecError(f"{path}: {r['id']} の check は {CHECKS} のどれか: {r.get('check')!r}")
            if (r["check"] == "audit") != ("audit" in r):
                raise SpecError(f"{path}: {r['id']}: audit の名前は、check = \"audit\" の要件だけが持ちます")
            if "audit" in r and r["audit"] not in AUDITS:
                raise SpecError(f"{path}: {r['id']} の audit は {AUDITS} のどれか: {r['audit']!r}")
            reqs.append(r)
        out[t["id"]] = {"title": t["title"], "requirements": reqs}
    if "common" not in out:
        raise SpecError(f"{path}: 型 common がありません")
    audited = {r["audit"] for t in out.values() for r in t["requirements"] if "audit" in r}
    unused = set(AUDITS) - audited
    if unused:
        raise SpecError(f"{path}: どの要件にも結びついていない検査があります: {sorted(unused)}")
    return out


def _examples(items: list[dict], n: int = 3) -> str:
    """小さい操作部の例を、出処が分かる形(`a ← li.item ← nav#toc「目次」 29×21`)で、最大 n 件並べる。"""
    return "、".join(
        f"{i.get('el')}{'「' + i['text'] + '」' if i.get('text') else ''} {i.get('w')}×{i.get('h')}" for i in items[:n]
    )


def cell_findings(cell: dict, host: str, audits: set[str], structures: dict[str, dict] | None = None) -> list[tuple[str, str]]:
    """撮った 1 セルの測定から、(検査の名前, 違反の説明) を作る。測定だけを見る純粋関数(ブラウザなしでテストできる)。
    `structures`(structures.toml の構造パターンの id → パターン)があれば、宣言した構造が語彙にあるかと、構造ごとの測定(measure)も見る。"""
    m = cell.get("measures") or {}
    out: list[tuple[str, str]] = []

    def add(audit: str, detail: str) -> None:
        if audit in audits:
            out.append((audit, detail))

    if host != "artifact":  # Artifact の断片は、ホストの殻が lang と viewport を与える
        if not m.get("lang"):
            add("document", "`<html lang>` が空")
        if not m.get("viewport"):
            add("document", "viewport の `<meta>` がない")
    if ZOOM_BLOCK_RE.search(m.get("viewportContent") or "") or _max_scale_below_two(m.get("viewportContent") or ""):
        add("document", "viewport が拡大を禁じている(`user-scalable=no`、または 2 未満の `maximum-scale`)")
    if not m.get("title"):
        add("document", "`<title>` が空")
    if m.get("mains") != 1:
        add("document", f"`<main>` が {m.get('mains')} 個(1 個だけ)")
    if not m.get("h1s"):
        add("document", "`<h1>` がない")
    if m.get("contrastFailCount"):
        worst = min(m["contrastFails"], key=lambda f: f["ratio"])
        add("contrast", f"基準に届かない文字が {m['contrastFailCount']} 件。最悪は {worst['el']}「{worst['text']}」の {worst['ratio']}:1({worst['px']:g}px)")
    n_small = m.get("smallControlCount", 0) + m.get("smallLinkCount", 0)
    if n_small:
        add("targets", f"24px 未満の操作部が {n_small} 件(例: {_examples((m.get('smallControls') or []) + (m.get('smallLinks') or []))})")
    if m.get("smallLinkCount"):
        add("links", f"24px 未満のリンクが {m['smallLinkCount']} 件(例: {_examples(m['smallLinks'])})")
    if cell.get("width") == 390 and cell.get("overflow_x"):
        add("overflow", "幅 390px で横スクロールが出る")
    if cell.get("blocked"):
        non_font_blocked = [u for u in cell["blocked"] if (urlparse(u).hostname or "").lower() not in FONT_CDN_HOSTS]
        if non_font_blocked:
            add("third-party", f"第三者への要求 {len(non_font_blocked)} 件(例: {non_font_blocked[0]})")
    if m.get("mainButtons", 0) > 1:
        add("main-button", f"主操作(`.btn-main`)が {m['mainButtons']} 個")
    if cell.get("state") == "initial" and m.get("checkedRadios"):
        add("default-choice", f"初期状態で選択済みのラジオが {m['checkedRadios']} 個")
    if "confirm" in (cell.get("dialogs") or []):
        add("confirm", "確認ダイアログ(`confirm`)が開いた")
    if m.get("hoverUngatedCount"):
        first = (m.get("hoverUngated") or ["?"])[0]
        add("hover", f"`@media (hover: hover)` に囲まれていない `:hover` の規則が {m['hoverUngatedCount']} 件(例: {first})")
    if cell.get("width") == 390 and m.get("smallInputCount"):
        first = (m.get("smallInputs") or [{}])[0]
        add("input-size", f"文字が 16px 未満の入力欄が {m['smallInputCount']} 件(例: {first.get('el')} {first.get('px')}px)")
    declared = m.get("structure") or ""
    if not declared:
        add("structure", "`<meta name=\"page-structure\">` がない(ページの構造を宣言する)")
    elif structures is not None and declared not in structures:
        add("structure", f"宣言した構造 `{declared}` が、structures.toml の語彙にない(使えるのは {sorted(structures)})")
    elif structures is not None and structures[declared].get("measure") == "viewport-fit" and m.get("pageScrollH", 0) > m.get("pageInnerH", 0) + 1:
        add("structure", f"構造 `{declared}` は、ページ全体が縦にスクロールしない形だが、スクロールする(高さ {m.get('pageScrollH')}px > 画面 {m.get('pageInnerH')}px)")
    return out


def _keyboard_findings(browser, site: Path, p: dict, s: dict, stub: str) -> list[str]:
    """ボタンにフォーカスして Enter・Space を押し、ボタンが押されるかを見る(ショートカットが標準のキー操作を奪わないか)。
    違反の説明は状態を含まない(状態は、違反を出した場所として別に持つ)。"""
    out: list[str] = []
    ctx, page, *_ = _open(browser, site, p, s, "light", 1280, stub)
    try:
        n = min(int(page.evaluate(KEYBOARD_COUNT_JS)), KEYBOARD_BUTTONS_PER_STATE)
    finally:
        ctx.close()
    for i in range(n):
        for key in ("Enter", "Space"):
            ctx, page, *_ = _open(browser, site, p, s, "light", 1280, stub)
            try:
                info = page.evaluate(KEYBOARD_FOCUS_JS, i)
                if not info or not info["focused"]:
                    continue
                page.keyboard.press(key)
                page.wait_for_timeout(100)
                if page.evaluate("window.__kb") == 0:
                    out.append(f"ボタン「{info['label']}」にフォーカスして {key} を押しても、押されない")
            finally:
                ctx.close()
    return out


def load_structures(path: Path) -> dict[str, dict]:
    """structures.toml を読み、構造パターンの id → パターンの表を返す。形と整合の検査は repo-structure-check の web_structures が行う。"""
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as e:
        raise SpecError(f"{path}: 読めません({e})") from e
    out: dict[str, dict] = {}
    for pat in data.get("pattern") or []:
        if not isinstance(pat, dict) or not NAME_RE.match(str(pat.get("id", ""))):
            raise SpecError(f"{path}: pattern には id([a-z0-9-]+)が必要です: {pat!r}")
        out[pat["id"]] = pat
    if not out:
        raise SpecError(f"{path}: pattern が 1 つもありません")
    return out


def run_audit(spec_path: Path, types_path: Path, ref: str, only: str | None = None, structures_path: Path | None = None) -> dict:
    types = load_types(types_path)
    structures = load_structures(structures_path) if structures_path else None
    pages = {p["id"]: p for p in load_spec(spec_path)}
    for p in pages.values():
        unknown = [t for t in p.get("types", ["common"]) if t not in types]
        if unknown:
            raise SpecError(f"{p['id']}: types に、{types_path.name} にない型 {unknown}")
    report: dict = {"ref": ref, "pages": []}
    cur: dict | None = None
    cells_by_page: dict[str, list] = {}
    keyboard_by_page: dict[str, list[tuple[str, str]]] = {}
    texts_by_page: dict[str, str] = {}
    for browser, site, p, s, stub in _walk(spec_path, ref, only):
        reqs = [r for t in p.get("types", ["common"]) for r in types[t]["requirements"]]
        audits = {r["audit"] for r in reqs if r["check"] == "audit"}
        texts_by_page[p["id"]] = (site / p["entry"]).read_text(encoding="utf-8", errors="replace")
        with tempfile.TemporaryDirectory(prefix="visual-audit-") as shots:
            for theme in THEMES:
                for width in WIDTHS:
                    cell = _shoot(browser, site, p, s, theme, width, stub, Path(shots), measure=True)
                    cells_by_page.setdefault(p["id"], []).append((cell, audits))
        if "keyboard" in audits:
            keyboard_by_page.setdefault(p["id"], []).extend(
                (detail, s["name"]) for detail in _keyboard_findings(browser, site, p, s, stub)
            )
    for pid, cells in cells_by_page.items():
        p = pages[pid]
        reqs = [r for t in p.get("types", ["common"]) for r in types[t]["requirements"]]
        by_audit = {r["audit"]: r for r in reqs if r["check"] == "audit"}
        found: dict[str, dict[str, list[str]]] = {}
        for cell, audits in cells:
            for audit, detail in cell_findings(cell, p.get("host", "site"), audits, structures):
                found.setdefault(audit, {}).setdefault(detail, []).append(cell["cell"])
        if "confirm" in by_audit and CONFIRM_RE.search(texts_by_page[pid]):
            found.setdefault("confirm", {}).setdefault("ページのスクリプトが `confirm(` を呼ぶ", []).append("(静的)")
        for detail, state in keyboard_by_page.get(pid, []):
            found.setdefault("keyboard", {}).setdefault(detail, []).append(f"状態 {state}")
        violations = [
            {"req": by_audit[a]["id"], "text": by_audit[a]["text"], "principles": by_audit[a]["principles"], "detail": d, "cells": c}
            for a, details in found.items() for d, c in details.items()
        ]
        violations.sort(key=lambda v: (v["req"], v["detail"]))
        passed = sorted(r["id"] for r in by_audit.values() if r["audit"] not in found)
        manual = [{"req": r["id"], "check": r["check"], "text": r["text"]} for r in reqs if r["check"] != "audit"]
        report["pages"].append({"page": pid, "types": p.get("types", ["common"]), "violations": violations, "passed": passed, "manual": manual})
    return report


def summarize_audit(report: dict) -> str:
    lines: list[str] = []
    for pg in report["pages"]:
        lines.append(f"[{pg['page']}] 型 {', '.join(pg['types'])}: 違反 {len(pg['violations'])} 件 / 通った検査 {len(pg['passed'])} 件({' '.join(pg['passed'])}) / 人が見る {len(pg['manual'])} 件")
        for v in pg["violations"]:
            where = "、".join(v["cells"][:3]) + (f" ほか {len(v['cells']) - 3} セル" if len(v["cells"]) > 3 else "")
            lines.append(f"  違反 {v['req']}[{' '.join(v['principles'])}]: {v['detail']}  [{where}]")
        manual = " ".join(f"{m['req']}({'WT' if m['check'] == 'walkthrough' else '目視'})" for m in pg["manual"])
        lines.append(f"  未検査(機械では測れない。人が見る): {manual}")
    return "\n".join(lines)


# ── 自己検査 ──────────────────────────────────────────────────────────────────

def selftest(browser: bool) -> int:
    from PIL import Image

    fails: list[str] = []

    def check(cond: bool, msg: str) -> None:
        print(("  ok  " if cond else "  NG  ") + msg)
        if not cond:
            fails.append(msg)

    def solid(w, h, rgb=(250, 250, 250)):
        return Image.new("RGB", (w, h), rgb)

    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        # 撮影定義
        good = t / "ok.toml"
        good.write_text('[[page]]\nid = "a"\nroot = "d"\nentry = "i.html"\n[[page.state]]\nname = "s1"\nsteps = [ { click = "#x" } ]\n', encoding="utf-8")
        check(load_spec(good)[0]["state"][0]["name"] == "s1", "正しい撮影定義を読む")
        for label, body in (
            ("未知のキー", '[[page]]\nid = "a"\nroot = "d"\nentry = "i.html"\nbogus = 1\n'),
            ("root が上位へ出る", '[[page]]\nid = "a"\nroot = "../d"\nentry = "i.html"\n'),
            ("root がルートそのもの", '[[page]]\nid = "a"\nroot = "."\nentry = "i.html"\n'),
            ("id の形", '[[page]]\nid = "A_b"\nroot = "d"\nentry = "i.html"\n'),
            ("step が 2 種", '[[page]]\nid = "a"\nroot = "d"\nentry = "i.html"\n[[page.state]]\nname = "s"\nsteps = [ { click = "#x", press = "Tab" } ]\n'),
            ("fill に value がない", '[[page]]\nid = "a"\nroot = "d"\nentry = "i.html"\n[[page.state]]\nname = "s"\nsteps = [ { fill = "#x" } ]\n'),
        ):
            bad = t / "bad.toml"
            bad.write_text(body, encoding="utf-8")
            try:
                load_spec(bad)
                check(False, f"撮影定義の誤りを拒否する: {label}")
            except SpecError:
                check(True, f"撮影定義の誤りを拒否する: {label}")

        # ページの型の要件(page-types.toml)
        real_types = Path(__file__).resolve().parents[5] / "vendor/design/web/page-types.toml"
        if real_types.is_file():
            ty = load_types(real_types)
            reqs = [r for v in ty.values() for r in v["requirements"]]
            # 要件の件数は決め打ちにしない(正本が要件を足すたびに赤くなる)。ファイルの表の見出しの数と、
            # 読み取った件数が一致することで、読み落としがないことを確かめる。
            declared = sum(1 for line in real_types.read_text(encoding="utf-8").splitlines() if line.strip() == "[[type.requirement]]")
            check(set(ty) == {"common", "study", "form", "dashboard"} and len(reqs) == declared > 0, f"実物の page-types.toml を読める(4 つの型・宣言した {declared} の要件をすべて)")
            check({r["audit"] for r in reqs if "audit" in r} == set(AUDITS), "すべての検査が、どれかの要件に結びついている")
            check(all(r["check"] == "audit" for r in reqs if r["id"] in ("C1", "C2", "C3", "C4", "C9", "C12", "C16", "C17", "F1", "F2", "F4", "D7")), "機械で測れると宣言した要件は、audit")
            check(any(r["id"] == "C15" and r["check"] == "visual" for r in reqs), "最悪のデータでの描画(C15)は、人が見る要件")
            check(all(r["principles"] for r in reqs), "すべての要件が、原則の ID を 1 つ以上持つ")
        for label, body in (
            ("principles がない", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\ncheck = "visual"\n'),
            ("principles が空", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\nprinciples = []\ncheck = "visual"\n'),
            ("principles の ID の形", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\nprinciples = ["Bad_Id"]\ncheck = "visual"\n'),
            ("principles の重複", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\nprinciples = ["a", "a"]\ncheck = "visual"\n'),
            ("未知のキー", '[[type]]\nid = "common"\ntitle = "c"\nbogus = 1\n'),
            ("check が語彙の外", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\ncheck = "maybe"\n'),
            ("walkthrough に audit の名前", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\ncheck = "walkthrough"\naudit = "document"\n'),
            ("audit の名前が語彙の外", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\ncheck = "audit"\naudit = "magic"\n'),
            ("audit に名前がない", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\ncheck = "audit"\n'),
            ("要件の id が重複", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\ncheck = "visual"\n[[type.requirement]]\nid = "C1"\ntext = "y"\ncheck = "visual"\n'),
            ("要件の id の形", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "X1"\ntext = "x"\ncheck = "visual"\n'),
            ("型 common がない", '[[type]]\nid = "form"\ntitle = "f"\n'),
            ("どの要件にも結びつかない検査がある", '[[type]]\nid = "common"\ntitle = "c"\n[[type.requirement]]\nid = "C1"\ntext = "x"\ncheck = "visual"\n'),
        ):
            bad = t / "bad-types.toml"
            if not label.startswith("principles"):  # 他の誤りの fixture は、原則の欄を満たして、狙った理由で拒否する
                body = body.replace('text = "x"\n', 'text = "x"\nprinciples = ["x"]\n').replace('text = "y"\n', 'text = "y"\nprinciples = ["x"]\n')
            bad.write_text(body, encoding="utf-8")
            try:
                load_types(bad)
                check(False, f"型の要件の誤りを拒否する: {label}")
            except SpecError:
                check(True, f"型の要件の誤りを拒否する: {label}")
        good_cell = {
            "cell": "p--initial--light--390", "state": "initial", "width": 390, "overflow_x": False, "blocked": [], "dialogs": [],
            "measures": {"lang": "ja", "title": "t", "viewport": True, "mains": 1, "h1s": 1, "contrastFailCount": 0, "contrastFails": [],
                         "smallControlCount": 0, "smallControls": [], "smallLinkCount": 0, "smallLinks": [], "mainButtons": 1, "checkedRadios": 0,
                         "structure": "document", "pageScrollH": 800, "pageInnerH": 800},
        }
        every = set(AUDITS)
        check(cell_findings(good_cell, "site", every) == [], "測定が基準を満たすセルは、違反なし")
        bad_cell = {
            **good_cell, "overflow_x": True, "blocked": ["https://x.example/a.css"], "dialogs": ["confirm"],
            "measures": {**good_cell["measures"], "lang": "", "title": "", "viewport": False, "mains": 0, "h1s": 0, "contrastFailCount": 2, "structure": "",
                         "contrastFails": [{"el": "p", "text": "薄い", "ratio": 2.1, "px": 16}], "smallControlCount": 1,
                         "smallControls": [{"el": "button#x", "w": 10, "h": 10}], "smallLinkCount": 1, "smallLinks": [{"el": "a", "w": 40, "h": 12}],
                         "mainButtons": 2, "checkedRadios": 1,
                         "viewportContent": "width=device-width, initial-scale=1, user-scalable=no",
                         "hoverUngatedCount": 2, "hoverUngated": ["button:hover", ".card:hover"],
                         "smallInputCount": 1, "smallInputs": [{"el": "textarea", "px": 14}]},
        }
        got = {a for a, _ in cell_findings(bad_cell, "site", every)}
        check(got == every - {"keyboard"}, f"基準を外れた測定は、keyboard 以外のすべての検査が違反を出す({sorted(every - {'keyboard'} - got)} が漏れ)")
        check(cell_findings(bad_cell, "site", {"contrast"}) == [("contrast", cell_findings(bad_cell, "site", {"contrast"})[0][1])] and len(cell_findings(bad_cell, "site", {"contrast"})) == 1, "ページ種別が持たない検査は、違反に数えない")
        art = {a for a, _ in cell_findings({**bad_cell, "width": 1280}, "artifact", {"document", "overflow"})}
        check("overflow" not in art, "横スクロールは、幅 390px のセルだけで見る")
        doc = [d for a, d in cell_findings(bad_cell, "artifact", {"document"})]
        check(not any("`<html lang>` が空" in d or "viewport の `<meta>` がない" in d for d in doc), "Artifact の断片は、lang と viewport を求めない(ホストの殻が与える)")
        check(any("拡大を禁じ" in d for d in doc), "Artifact でも、viewport を自分で書いて拡大を禁じるなら違反")
        check(any("<main>" in d for d in doc) and any("<h1>" in d for d in doc), "Artifact でも、main と h1 は求める")
        rc = {**good_cell, "state": "after-pick"}
        rc["measures"] = {**good_cell["measures"], "checkedRadios": 1}
        check(cell_findings(rc, "site", {"default-choice"}) == [], "選択済みのラジオは、初期状態だけで違反にする")
        # 構造の宣言(F10): 宣言がない・語彙にない・step なのにページが縦にスクロールする、は違反。宣言どおりに収まれば違反なし。
        pats = {"step": {"measure": "viewport-fit"}, "document": {"measure": "none"}}
        def struct_findings(structure: str, scroll_h: int = 800, structures=pats) -> list[str]:
            cell = {**good_cell, "measures": {**good_cell["measures"], "structure": structure, "pageScrollH": scroll_h}}
            return [d for a, d in cell_findings(cell, "site", {"structure"}, structures)]
        check(struct_findings("document", 5000) == [], "構造 document は、ページが縦に長くても違反にしない(測定が none)")
        check(struct_findings("step", 800) == [] and struct_findings("step", 801) == [], "構造 step は、ページ全体が画面に収まれば違反なし(1px の丸めは許す)")
        check(any("スクロールする" in d for d in struct_findings("step", 1200)), "構造 step で、ページ全体が縦にスクロールすれば違反")
        check(any("語彙にない" in d for d in struct_findings("carousel")), "宣言した構造が structures.toml の語彙になければ違反")
        check(any("page-structure" in d for d in struct_findings("")), "構造の宣言がなければ違反")
        check(struct_findings("anything", 5000, None) == [], "語彙を渡さないときは、宣言が在ることだけを見る")
        check(CONFIRM_RE.search("if (confirm('x')) go()") is not None and CONFIRM_RE.search("function confirmAll() {}") is None, "`confirm(` の静的な検出は、confirmAll などを拾わない")

        # viewport の拡大の禁止・ホバー・入力欄の文字の大きさ
        def doc_findings(viewport: str) -> list[str]:
            cell = {**good_cell, "measures": {**good_cell["measures"], "viewportContent": viewport}}
            return [d for a, d in cell_findings(cell, "site", {"document"})]

        check(doc_findings("width=device-width, initial-scale=1") == [], "拡大を禁じない viewport は、違反なし")
        check(doc_findings("width=device-width, maximum-scale=5") == [], "maximum-scale が 2 以上なら違反にしない")
        check(any("拡大を禁じ" in d for d in doc_findings("width=device-width, user-scalable=no")), "`user-scalable=no` は違反")
        check(any("拡大を禁じ" in d for d in doc_findings("width=device-width, user-scalable=0")), "`user-scalable=0` も違反")
        check(any("拡大を禁じ" in d for d in doc_findings("width=device-width, maximum-scale=1.0")), "2 未満の `maximum-scale` は違反")
        check(not any("拡大を禁じ" in d for d in doc_findings("width=device-width, user-scalable=yes")), "`user-scalable=yes` は違反にしない")
        hov = {**good_cell, "measures": {**good_cell["measures"], "hoverUngatedCount": 1, "hoverUngated": ["a:hover"]}}
        check([a for a, _ in cell_findings(hov, "site", {"hover"})] == ["hover"], "囲いのない `:hover` は、hover の検査が拾う(幅によらない)")
        check(cell_findings({**hov, "measures": good_cell["measures"]}, "site", {"hover"}) == [], "`:hover` がなければ、hover は違反なし")
        inp = {**good_cell, "measures": {**good_cell["measures"], "smallInputCount": 1, "smallInputs": [{"el": "textarea", "px": 14}]}}
        check([a for a, _ in cell_findings(inp, "site", {"input-size"})] == ["input-size"], "16px 未満の入力欄は、幅 390px のセルで拾う")
        check(cell_findings({**inp, "width": 1280}, "site", {"input-size"}) == [], "入力欄の文字の大きさは、幅 390px のセルだけで見る(拡大は小さい画面の挙動)")

        # shoot(要素だけを撮る)と、--html(リポジトリの外の HTML)と、セルの絞り込み
        (t / "shoot.toml").write_text('[[page]]\nid = "p"\nroot = "r"\nentry = "i.html"\n[[page.state]]\nname = "a"\nshoot = "#x"\n', encoding="utf-8")
        check(load_spec(t / "shoot.toml")[0]["state"][0]["shoot"] == "#x", "state.shoot(要素だけを撮る選択子)を読める")
        (t / "shoot-bad.toml").write_text('[[page]]\nid = "p"\nroot = "r"\nentry = "i.html"\n[[page.state]]\nname = "a"\nshoot = 3\n', encoding="utf-8")
        try:
            load_spec(t / "shoot-bad.toml")
            check(False, "state.shoot が文字列でなければ誤り")
        except SpecError:
            check(True, "state.shoot が文字列でなければ誤り")
        (t / "out").mkdir()
        (t / "out/My Page.v2.html").write_text("<p>x</p>", encoding="utf-8")
        (t / "out/other.html").write_text("<p>y</p>", encoding="utf-8")
        hp = html_pages([t / "out/My Page.v2.html", t / "out/other.html", t / "out/other.html"])
        check([x["id"] for x in hp] == ["my-page-v2", "other", "other-2"], "--html: 面の id をファイル名から作り、重複は番号で避ける")
        check(all(NAME_RE.match(x["id"]) and x["_site"] == str((t / "out").resolve()) for x in hp), "--html: id は命名規則に合い、ファイルのディレクトリを配信のルートにする")
        try:
            html_pages([t / "out/none.html"])
            check(False, "--html: ないファイルは誤り")
        except SpecError:
            check(True, "--html: ないファイルは誤り")
        # audit の例: 親の文脈と文字を付けて、出処が分かる
        ex = _examples([{"el": "a ← li.item ← nav#toc", "text": "目次", "w": 29, "h": 21}, {"el": "button", "w": 10, "h": 10}])
        check(ex == "a ← li.item ← nav#toc「目次」 29×21、button 10×10", f"audit の例に、親要素と文字を付ける: {ex}")

        # Before は ref から取り、作業ツリーからは取れない
        repo = t / "repo"
        (repo / "site").mkdir(parents=True)
        env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null"}

        def git(*args):
            subprocess.run(
                ["git", "-C", str(repo), "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false", *args],
                check=True, capture_output=True, env=env,
            )

        git("init", "-q", "-b", "main")
        (repo / "site/i.html").write_text("v1", encoding="utf-8")
        git("add", ".")
        git("commit", "-q", "-m", "v1")
        (repo / "site/i.html").write_text("v2", encoding="utf-8")
        materialize(repo, "site", "HEAD", t / "m-head")
        materialize(repo, "site", "WORKTREE", t / "m-work")
        check((t / "m-head/i.html").read_text() == "v1", "Before: ref から取り出した内容は、編集前(v1)")
        check((t / "m-work/i.html").read_text() == "v2", "After: WORKTREE は、編集後(v2)")

        if browser:
            (repo / "site/i.html").write_text(
                '<!doctype html><meta charset=utf-8><title>t</title><style>body{margin:0;background:#fff;color:#000}'
                '@media (prefers-color-scheme: dark){body{background:#000;color:#fff}}</style><div style="height:300px">x</div>',
                encoding="utf-8",
            )
            (repo / "visual.toml").write_text('[[page]]\nid = "t"\nroot = "site"\nentry = "i.html"\n', encoding="utf-8")
            git("add", ".")
            git("commit", "-q", "-m", "v3")
            m1 = capture(repo / "visual.toml", "HEAD", t / "c1")
            capture(repo / "visual.toml", "WORKTREE", t / "c2")
            check(len(m1["cells"]) == len(THEMES) * len(WIDTHS), "撮る行列は 明暗 × 幅")
            from PIL import ImageChops

            def same(x: Path, y: Path) -> bool:
                with Image.open(x) as a_, Image.open(y) as b_:
                    return a_.size == b_.size and ImageChops.difference(a_.convert("RGB"), b_.convert("RGB")).getbbox() is None

            check(all(same(p_, t / "c2" / p_.name) for p_ in (t / "c1").glob("*.png")), "同じ入力で 2 回撮った画像は、画素単位で一致する(決定的)")
            light = Image.open(t / "c1/t--initial--light--390.png")
            check(not same(t / "c1/t--initial--light--390.png", t / "c1/t--initial--dark--390.png"), "明と暗が実際に描き分けられる")
            check(light.width == 390 and Image.open(t / "c1/t--initial--light--1280.png").width == 1280, "幅は要求どおり(Firefox の 0.75 倍にならない)")

            # --html(リポジトリの外の HTML。隣のファイルを fetch できる)と、shoot(要素だけ)
            (t / "ext").mkdir()
            (t / "ext/ext.html").write_text(
                '<!doctype html><meta charset=utf-8><title>e</title><div id="box" style="width:120px;height:40px;background:#c00"></div>'
                '<div style="height:1500px"></div><script>fetch("data.json").then(r=>r.json()).then(d=>{document.getElementById("box").textContent=d.v})</script>',
                encoding="utf-8")
            (t / "ext/data.json").write_text('{"v":"fetched"}', encoding="utf-8")
            mh = capture(None, "", t / "c-html", html=[t / "ext/ext.html"])
            check(len(mh["cells"]) == len(THEMES) * len(WIDTHS) and mh["ref"] == "HTML", "--html: 撮影定義なしで、リポジトリの外の HTML を明暗 × 幅で撮る")
            im = Image.open(t / "c-html/ext--initial--light--390.png")
            check(im.height > 1500, f"--html: ページ全体を撮る(高さ {im.height}px)")
            check(not mh["cells"][0]["blocked"], "--html: 隣のファイルの fetch は、遮断された要求に数えない")
            pg_shoot = [{"id": "ext", "root": str(t / "ext"), "entry": "ext.html", "_site": str(t / "ext"), "state": [{"name": "box", "shoot": "#box"}]}]
            for browser_, site_, p_, s_, stub_ in _walk(None, "", None, pg_shoot):
                c_ = _shoot(browser_, site_, p_, s_, "light", 1280, stub_, t / "c-html")
            sh = Image.open(t / "c-html/ext--box--light--1280.png")
            check(sh.size == (120, 40) and c_.get("shoot") == "#box", f"shoot: その要素だけを撮る({sh.size[0]}×{sh.size[1]}px)")

            # 型の要件の検査: わざと悪いページ(番兵)が、すべての検査で失敗し、良いページが通る
            ids = {"C1": "document", "C2": "contrast", "C3": "targets", "C4": "overflow", "C9": "third-party",
                   "C12": "keyboard", "C16": "hover", "C17": "input-size", "F1": "main-button", "F2": "default-choice",
                   "F4": "confirm", "D7": "links", "F10": "structure"}
            toml_types = '[[type]]\nid = "common"\ntitle = "c"\n' + "".join(
                f'[[type.requirement]]\nid = "{i}"\ntext = "{a}"\nprinciples = ["x"]\ncheck = "audit"\naudit = "{a}"\n' for i, a in ids.items())
            (t / "types.toml").write_text(toml_types, encoding="utf-8")
            (t / "structures.toml").write_text('[[pattern]]\nid = "document"\nmeasure = "none"\n', encoding="utf-8")
            (repo / "site/bad.html").write_text(
                '<!doctype html><title></title><style>body{margin:0;background:#fff;color:#bbb}.wide{width:900px;height:10px;background:#000}</style>'
                '<p>薄い文字</p><button id="tiny" style="width:10px;height:10px">x</button>'
                '<button class="btn-main">a</button><button class="btn-main">b</button><input type="radio" name="r" checked>'
                '<a href="#" style="display:block;height:10px">l</a><div class="wide"></div><img src="https://example.invalid/x.png">'
                '<button id="steal">steal</button><style>button:hover{outline:1px solid red}</style>'
                '<textarea style="font-size:12px"></textarea>'
                "<script>document.addEventListener('keydown',function(e){if(e.target.id==='steal'&&(e.key==='Enter'||e.key===' '))e.preventDefault();});"
                "if(false){confirm('x');}</script>", encoding="utf-8")
            (repo / "site/good.html").write_text(
                '<!doctype html><html lang="ja"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="page-structure" content="document"><title>t</title>'
                '<main><h1>見出し</h1><p>本文</p><button style="min-height:44px;min-width:44px">ok</button>'
                '<label style="display:block;min-height:44px"><input type="radio" name="q">ラベルで囲まれた小さいラジオ(行全体が押せる)</label></main>', encoding="utf-8")
            (repo / "visual.toml").write_text(
                '[[page]]\nid = "bad"\nroot = "site"\nentry = "bad.html"\n[[page]]\nid = "good"\nroot = "site"\nentry = "good.html"\n', encoding="utf-8")
            rep = run_audit(repo / "visual.toml", t / "types.toml", "WORKTREE", structures_path=t / "structures.toml")
            by = {pg["page"]: pg for pg in rep["pages"]}
            got = {v["req"] for v in by["bad"]["violations"]}
            check(got == set(ids), f"悪いページは、13 の検査のすべてで失敗する(漏れ: {sorted(set(ids) - got)})")
            check(by["good"]["violations"] == [] and sorted(by["good"]["passed"]) == sorted(ids), "良いページは、13 の検査のすべてを通る")
            tv = [v for v in by["bad"]["violations"] if v["req"] == "D7"]
            check(tv and all("a" in v["detail"] and "「l」" in v["detail"] for v in tv), f"小さいリンクの違反は、中の文字つきで出処が分かる: {[v['detail'] for v in tv][:1]}")
            kb = [v for v in by["bad"]["violations"] if v["req"] == "C12"]
            keys = sorted(k for v in kb for k in ("Enter", "Space") if k in v["detail"])
            check(kb and all("steal" in v["detail"] for v in kb) and keys == ["Enter", "Space"], f"キーを奪うボタンだけを、キーの名前つきで拾う(他のボタンは拾わない): {[v['detail'] for v in kb]}")

    print("OK" if not fails else f"NG: {len(fails)} 件")
    return 1 if fails else 0


# ── CLI ───────────────────────────────────────────────────────────────────────

def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="visual_diff.py", description=__doc__.split("\n")[0])
    ap.add_argument("--selftest", action="store_true", help="自己検査(ブラウザ無しで走る)")
    ap.add_argument("--browser", action="store_true", help="--selftest に、実際の撮影の検査を追加する(Chromium が必要)")
    sub = ap.add_subparsers(dest="cmd")
    c = sub.add_parser("capture")
    c.add_argument("--spec", type=Path, help="撮影定義 visual.toml(--html を使わないとき)")
    c.add_argument("--ref", help="画面のファイルを取り出す git の ref。作業ツリーなら WORKTREE(--spec のとき必須。--html では使わない)")
    c.add_argument("--html", nargs="+", type=Path, help="撮影定義の代わりに、この HTML(リポジトリの外でもよい。build の出力を含む)を撮る。ファイルのあるディレクトリを配信のルートにする")
    c.add_argument("--out", required=True, type=Path)
    c.add_argument("--only", help="面[:状態] に絞る(--html の面の id は、ファイル名から作る)")
    a = sub.add_parser("audit", help="面が宣言した型の要件のうち、描画した HTML で測れるものを検査する")
    a.add_argument("--spec", required=True, type=Path)
    a.add_argument("--types", type=Path, help="page-types.toml(既定: このスクリプトのあるリポジトリの vendor/design/web/page-types.toml)")
    a.add_argument("--structures", type=Path, help="structures.toml(既定: このスクリプトのあるリポジトリの vendor/design/web/structures.toml)")
    a.add_argument("--ref", default="WORKTREE", help="画面のファイルを取り出す git の ref。既定は作業ツリー")
    a.add_argument("--only", help="面[:状態] に絞る")
    a.add_argument("--json", type=Path, help="結果を JSON で書く先")
    args = ap.parse_args(argv)

    if args.selftest:
        return selftest(args.browser)
    try:
        if args.cmd == "capture":
            if bool(args.html) == bool(args.spec):
                raise SpecError("--spec と --html のどちらか 1 つだけを渡してください")
            if args.spec and not args.ref:
                raise SpecError("--spec には --ref が要ります(作業ツリーなら WORKTREE)")
            m = capture(args.spec, args.ref or "", args.out, args.only, html=args.html)
            print(f"{len(m['cells'])} セルを {args.out} に撮った(ref={m['ref']})")
            for cell in m["cells"]:
                notes = []
                if cell["blocked"]:
                    notes.append(f"遮断した第三者への要求 {len(cell['blocked'])} 件")
                if cell["page_errors"]:
                    notes.append(f"ページのエラー {len(cell['page_errors'])} 件")
                if cell["overflow_x"]:
                    notes.append("横スクロールあり")
                if notes:
                    print(f"  {cell['cell']}: " + "、".join(notes))
        elif args.cmd == "audit":
            types_path = args.types or Path(__file__).resolve().parents[5] / "vendor/design/web/page-types.toml"
            structures_path = args.structures or Path(__file__).resolve().parents[5] / "vendor/design/web/structures.toml"
            report = run_audit(args.spec, types_path, args.ref, args.only, structures_path)
            print(summarize_audit(report))
            if args.json:
                args.json.write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
            return 1 if any(pg["violations"] for pg in report["pages"]) else 0
        else:
            ap.print_help()
            return 2
    except SpecError as e:
        print(f"error: {e}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
