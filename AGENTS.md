# dotfiles agent instructions

See [README.md](README.md) for what this repository is and does, and
[CONTRIBUTING.md](CONTRIBUTING.md) for what Issues and pull requests are
accepted.
This file is for agent operating instructions only (ADR-0016) — it does not
duplicate README/CONTRIBUTING content.

## Project Overview

Declarative, flake-based **standalone home-manager** configuration for one
person's user environment across two Pop!_OS hosts (`vega`, `arcturus` —
star codenames, ADR-0019; a third, retired `company-pop-old`, was
decommissioned rather than renamed, #214) plus one darwin host (`altair`),
and two identities (personal, company).

**Core purpose**: home-manager is the single source of truth for the user
environment, so a fresh machine is provisioned to an identical setup with
near-zero manual steps. Migrated from the old procedural shell-script installer
(epic #207). See `README.md` and `docs/adr/` for the full charter.

## Three-layer model

| Layer | Owns | Managed by | ADR |
|-------|------|------------|-----|
| **User environment** (source of truth) | shell, git, terminal, user-space CLIs, fonts, prompts, per-user services, GPG agent, GUI apps, **fcitx5 daemon + mozc**, **herdr (binary + sidebar config)** | home-manager | ADR-0001 (+ Amendment) |
| **System layer** (escape hatch) | root, a system service, kernel/driver integration, **or code loaded into an apt-installed process**: build toolchain, cross C toolchain, `scdaemon`, fcitx5 *immodules* (`fcitx5-frontend-all`), login-shell fallback, the Flatpak runtime itself (D-Bus system service + portal, `flatpak`), **configuration a system service reads from `/etc`** (the system76-scheduler priority drop-in, #1056; the `/tmp` retention override in `/etc/tmpfiles.d` so agent artifacts survive a reboot, and its darwin counterpart `/etc/periodic.conf.local`; the built-in camera's `/dev/udmabuf` udev rule and v4l2loopback module options, with the v4l2loopback DKMS package — arcturus only) | apt — pacman + AUR on a CachyOS host, ADR-1237 Amendment — (`scripts/install-packages.sh`) | ADR-0001 (+ Amendment) |
| **Per-project runtimes** (escape hatch) | language toolchains, project-local versions | `mise` / `direnv` / `rustup` launchers (installed by home-manager; toolchains stay project-scoped) | ADR-0002 |

Note on graphics: the driver stack itself is root-owned and stays in the system
layer, but nix GUI apps cannot use it — they load **nix's own mesa** through a
per-package `nixGL` wrapper (the shared wrapper module, ADR-0006), applied to
Linux GUI packages in the desktop module and identity-scoped ones like
`warp-terminal` (the personal identity module, #9).

Note on `herdr`, `mise` and `spotify-player`: not yet in the pinned stable nixpkgs
channel at the version we need. They come from one `nixpkgs-unstable` overlay in
`flake.nix` (ADR-0001 Amendment, #42, #823, #861); `flake.nix` declares each entry's
removal condition as data (`unstableUntil`), and `checks.<system>.unstable-overlay-removal`
fails once the pinned stable channel catches up — drop the entry in the flake-update PR
that turns red (ADR-1529). `herdr` also carries a permanent local patch
(`patches/herdr-worktree-names.patch`, decided in #449). Unlike `nixgl`, this overlay
does not need `inputs.nixpkgs.follows`: these packages are only ever `exec`'d, never
`dlopen`'d into another package's process, so a second glibc in their closure is
harmless. (`gh`'s own version-capped escape hatch on this same overlay was dropped once
stable shipped >= 2.99.0, see #91.)

Note on `claude`: not managed via nix at all — the native installer is the
source of truth on every host (ADR-457, a scoped exception to ADR-0001).
Background auto-update is disabled by declaration; updates go through
`claude update`, which the zsh wrapper follows with a sync of the Opus Plan
Mode model pin, so the pin never trails the installed binary.

Note on `codex`: same ADR-0001 scoped exception as `claude` (ADR-457
Amendment, #531) — the native installer is the source of truth, and Codex's
own config file is never deployed as a whole (no read-only symlink), since
Codex itself writes hook-trust hashes, project trust, and model selection back
into it at runtime. `home/modules/codex.nix` reconciles `tui.terminal_title`;
native approval settings and the named `dotfiles` permission profile are declared
in that same module (`docs/agents/agent-permissions.md`). Shared permission
ownership checks are retired. The credential launcher remains and checks native
protections before handing credentials to Codex, independently of shared
ownership records. Other fields, including
model selection and hook trust, remain writable.
Auto-review handles eligible
approval requests in both Default and Plan modes; Plan still restricts work
to investigation and planning. What home-manager *does* deploy is Codex's global instructions (a
build-time merge of the shared canon with a Codex-specific file, ADR-0032) and
the hook registrations (adapters over the same decision engines Claude uses —
see ADR-0032 Amendment). A newly registered hook needs a one-time manual trust
via Codex's `/hooks` TUI command after `home-manager switch`.

## Project Structure

Top-level layout, roughly: the flake + home-manager modules (the source of
truth), literal config deployed verbatim, escape-hatch and home-manager-
deployed scripts, the apt package list, architecture/operating docs,
source patches applied via the flake's package overlay, committed public
keys, and the greenfield installer. Browse the tree directly (GitHub's
file view, or a local checkout) for the full breakdown — see
[the docs index](docs/README.md) for the by-directory list of the
design-rationale docs (generated from each document's H1, `docs/agents/docs-index.md`).

## Architecture Decision Records

Full list, generated from each ADR's H1: [`docs/README.md`](docs/README.md#architecture-decision-records)
(kept as the single index — do not duplicate it here, ADR-0033). Browse
`docs/adr/` directly for the full text of any decision.

## Development Rules

### Agent tooling names and layout

Follow [the agent tooling conventions](docs/agents/tooling-conventions.md) when adding,
renaming, or splitting agent-facing tools. Shared sources live in `config/agents/`,
shared docs in `docs/agents/`, and shared deployment declarations in `home/modules/agents.nix`.
Preserve the compatibility contracts and removal conditions in the migration document.

### Nix modules
- Modules are the source of truth. A host module imports the shared module
  plus exactly one identity module. `home/modules/` is the set of modules
  **every host evaluates**: `home/common.nix` derives its `imports` from the
  directory (`importDir`, `home/lib/import-dir.nix`), so a new module placed
  there is evaluated with no list to update (#1071). Anything that is not
  evaluated everywhere lives elsewhere: a module for one identity goes in
  `home/identities/<identity>/` (the identity module imports that directory),
  a module for one host in `home/hosts/<host>/` (the host module imports it),
  and a plain function that is not a module (`nixgl.nix`) in `home/lib/`. A
  non-`*.nix` file in an imported directory fails the evaluation.
- A module never writes a host's name. Each host module declares its own with
  `dotfiles.host.name` (`home/modules/host.nix`, which also writes the
  `~/.config/dotfiles/host` marker), and a module that needs it reads
  `config.dotfiles.host.name`; `repo-structure-check` rejects a host name in a
  string outside that host's own files.
- `homeConfigurations.<hostname>` in the flake is keyed by hostname so
  `home-manager switch --flake .#"$(hostname)"` auto-selects per machine.
- Identity-scoped values (git `user.name`/`email`, browser default) go in
  the identities directory; per-machine values (signing key bound to the
  host's YubiKey/[S] subkey) go in the hosts directory.
- Format with `nix fmt` (nixfmt-tree — a treefmt wrapper that feeds nixfmt
  every Nix file, so no arguments are needed). CI runs `nix fmt -- --fail-on-change`
  (the `Nix flake check` job) and fails on an unformatted file.

### Private machine-state values vs. public rules (ADR-0034)
- **Before writing where a new declaration goes** (a new module, a tool's source and path, an internal CLI, a service): decide first whether its value
  *and its comments* may appear in this public repository. Anything that depends on a workplace or a private matter (an internal CLI's description, its install
  path or source) goes into the private wrapper flake, not `home/identities/*.nix` or `home/modules/*.nix`. A plan that only avoids naming a private repository
  in a comment has not made this decision (2026-12-02: a plan put a workplace tool's declaration in the public layer and was sent back before approval; nothing
  reached the public repository). There is no machine check for "is this content private"; if the same miss repeats, add a `置き場: 公開|非公開 — <理由>`
  field to the plan's `Dn` block (ADR-543 promotion).
- This repo is PUBLIC. Write the **rule, schema, or derivation procedure** for
  a machine-state decision here, with a placeholder standing in for any real
  value (see the operations doc's B2 endpoint example). Do **not**
  write the value itself — a real bucket name, GCP project ID, Healthchecks
  ping URL, backup-identity UUID, PRIVATE repository name, owned domain, or a
  private wrapper flake's own path/name — anywhere in this repo's source,
  Issues, or PRs. Those go in the private wrapper flake instead (ADR-0034);
  this repo never takes that flake as an input (`flake.lock` would record its
  `{owner, repo}` in the clear) and never names it — resolve it only through
  the private-hub marker (see the `hms` apply wrapper's resolver).
- ADR-0025's "don't write the target's existence at all" class (pre-release
  tool names bound for the update-own-tools registry) overrides everything
  else in this section unconditionally — no placeholder, no schema entry,
  nothing.
- Grandfathered exceptions (ADR-0007 precedent — no retroactive bulk fix):
  the committed public keys, the company identity module's work email, the
  three Linux hosts' literal hostnames, the herdr sidebar's fan-mark lookup
  table. Do not use these as precedent for adding new real values elsewhere.

### Hybrid translation (ADR-0002)
- **Keep working config files literal** and deploy them via `xdg.configFile` /
  `home.file` (the zsh modules, starship, alacritty, sheldon configs, ...).
  Do not translate a literal file into Nix DSL where nothing is interpolated:
  the literal file is already the single source and stays checkable by its own
  tools (`zsh -n`, shellcheck), so the DSL would add a layer that carries no
  value (ADR-0035 axes 1–2; rewrite effort is not a reason, ADR-751; re-ruled from
  a blank sheet and kept, #750).
- **Use Nix DSL only where interpolation pays** — per-host/identity values, or
  where a `programs.*` module removes real boilerplate.
- Track literal configs worth nixifying later in the nixification doc (`docs/nixification.md`).

### Shell-extension init (ADR-0005)
- `eval "$(tool init …)"` / `source <(tool …)` MUST gate only on binary
  existence (`command -v`), never on auth credentials (e.g. `GITHUB_TOKEN`).
  Suppress tool warnings with `2>/dev/null`, not by skipping the loader — a
  token-gated loader breaks in the token-less home-manager session.

### Git sync guards (herdr's parallel worktrees)
- The git module sets `pull.ff=only` / `fetch.prune` / `push.autoSetupRemote` /
  `rerere.enabled` / `merge.conflictStyle=zdiff3` machine-wide — herdr creates a
  worktree from the parent checkout's HEAD without fetching or setting an upstream.
- The repo-local `pre-commit` git hook blocks a direct commit on `main`/`master`.
  Bypass with `GIT_ALLOW_MAIN_COMMIT=1`, **not** `--no-verify` — `--no-verify`
  would also skip the chained repo-local pre-commit (other repos' ruff/mypy).
- `git prune-branches` (deployed to the user's local bin directory, resolved
  via git's `git-<subcommand>` mechanism, no alias) deletes local branches
  whose upstream is `[gone]`, after listing them and asking once. Full
  rationale: the git-sync operations doc.

### Escape-hatch scripts
- Keep the surviving scripts small and POSIX/bash-lint clean (shellcheck
  severity=error in CI). Support `--dry-run` where it makes sense.
- `install-packages.sh` installs the **system layer only** — user-space CLIs
  belong in `home/modules/packages.nix`, not apt or pacman.

### CI (nix-centric)
- `ci.yml` is the single Linux CI workflow (ADR-591). Its jobs run `nix flake check` and a
  per-host activation build (vega, arcturus), a rust job (crane package/clippy/rustfmt
  checks and `cargo test --workspace`, including the migration-allowlist audit,
  ADR-0024/#389), and a slim shell pass: shellcheck the surviving scripts, the installer
  scripts' `--dry-run` paths, a zsh module syntax check, every script's `--selftest`, and
  a full-history gitleaks scan. `darwin-build.yml` builds the darwin host (altair) on macOS.
- Rust bins carry no `--selftest` (ADR-0024: the cases are `#[test]`, run by
  `cargo test --workspace`); the `--selftest` in the bullet above means the
  shell and perl scripts.
- Run the secret scan before pushing, in the dev shell (gitleaks is pinned
  to the same version as CI): `nix develop --command gitleaks git --config
  .gitleaks.toml --redact --no-banner --exit-code 1 .` — a test fixture such
  as a fictional `"key": "..."` JSON literal can trip `generic-api-key` and
  only show up red in CI otherwise. The PR-title check's workflow naming
  rules (job names start uppercase, `ci-passed`'s `needs` lists every job)
  also run on local files: `cargo run -p pr-contract-check --bin
  workflow-naming-check -- --dir .`.

### Tool-adoption Issues (#688)
- Before filing an Issue that proposes adding a tool to home-manager (the
  `feat(packages)` kind), try it on the host without any permanent change:
  `nix shell nixpkgs#<pkg> -c <cmd>`, `nix run`, or a temporary directory.
- Run it on the real input and take it through to the real output; a
  `--version` alone is not a check.
- Put a "手元での実現可能性の確認" section in the Issue body: date, platform,
  command, result, and anything that tripped (warnings, option quirks,
  default-behaviour differences). #687 is the model.
- If it could not be tried (no such host, no permission), say that in the
  section and give the reason.
- Isolate the trial's state: point `HOME` (and `XDG_CONFIG_HOME` /
  `XDG_CACHE_HOME` if needed) at a temporary directory instead of relying on a
  per-tool flag, because even `--help` can write default files under the real
  `~/.config` and `~/.cache` (#861). Read back afterwards that nothing was
  created under the real `HOME`.
- Before trying, compare the pinned version with the latest upstream release
  and read the known issues in between (Issues, release notes). If they
  differ, try the latest one too — a README alone is not evidence for the
  pinned version (#861: 0.23.0 could not parse a new app's responses; the fix
  first shipped in 0.25.0).
- Tell the user before starting anything that can make a sound, change the
  account's state (playback, follows, purchases) or send a notification.
- Scope: tool-adoption proposals to this repo only — not investigation-only
  Issues or other repos. Whether prose is enough or an Issue-template field
  is warranted is decided by whether the same miss repeats (ADR-543).

### Scope inventory (Claude Code only)
- A request with multiple items (a Tracking Issue with sub-issues, a bulleted
  ask) gets a `## 要求インベントリ` (requirement inventory) at the top of its
  plan: every item, verbatim, with an `Rn` id, before design starts.
- Every `Rn` gets a disposition: which stage implements it, or one of the
  closed tags `Blocked-Upstream:` / `Obsolete:` / `User-Excluded:`. Size,
  effort, or session length are never valid reasons to drop an item.
  A referenced Issue that isn't an implementation target gets
  `Reference-Only: #N — <reason>` instead of being silently ignored.
- The `PreToolUse`/`ExitPlanMode` hook (`plan-scope-gate`) enforces this:
  it cross-checks referenced Issues' sub-issues (or unchecked task-list items
  as a fallback) against the plan's inventory, and separately checks the
  inventory section's internal consistency (every `Rn` has a disposition,
  tags are from the closed set, no duplicates). It calls no LLM. Full
  rationale + how-to: `docs/agents/requirements-inventory.md`, skill:
  `config/agents/skills/requirements-inventory/`.

### Pipeline map (automatically fired mechanisms)
- Every mechanism that fires without a human typing its name (a hook, a timer or
  launchd agent, a workflow, a git hook, a herdr periodic command) is a node in
  `pipeline-map.toml`, and its registration points at that node: the `node`
  attribute on a Claude Code hook declaration, a
  `dotfiles.pipeline.timerNodes.<name> = "<id>";` line next to a systemd timer or
  launchd agent, and a `pipeline-node: <id>` comment right above the registration
  everywhere else. A pointer that is missing or points nowhere fails the nix
  evaluation (hook declarations, timers, launchd agents) or `cargo test`
  (everything else; plus a node with no registration at all). Manual CLIs and skills are drawn as `auto = false` nodes and
  need no pointer. Rules and rationale: ADR-872.
- An automatically fired hook (a node in a `session = true` lane) also points at a
  `doc` — a document that explains its design (ADR-0007 §5, no orphan hooks). A hook
  without its own `docs/agents/<name>.md` may point at the feature-level doc or the ADR
  that decided its recording; `cargo test -p pipeline-map` fails otherwise.

### Pull request descriptions
- A coding task is **not done** until the PR exists: commit → push →
  `gh pr create` in one motion, without pausing to ask. The Stop hook
  (`G_pr` in pr-gate) enforces this.
- Every PR body **must** either close an issue or say why there is none:
  - `Closes #<n>` — one line per issue (`Fixes`/`Resolves` and
    `owner/repo#<n>` work too). Without this, merging does not touch the issue
    and a finished piece of work sits open until someone re-triages it by hand —
    which is exactly how #28 and #29 survived months after being solved.
  - `No-Issue: <reason>` — when the work genuinely has no issue behind it
    (feature work born mid-session is the common case). This is a real escape
    hatch, not a formality: do not file a throwaway issue just to have a number.
- Keep the keyword **out of code spans and fences**. GitHub ignores
  `` `Closes #1` `` and anything inside ``` fences, so a quoted example does not
  link anything — and the gate deliberately reads the body the same way GitHub
  does.
- The `G_link` judgement in the PR-completion Stop hook blocks the Stop hook
  when neither is present. Rationale: the hook's design doc under
  `docs/claude/`.
- Closing keywords only fire when the PR targets the **default branch**. On a
  stacked PR the gate says so, but it will not stop you — carry the keyword on
  the stage that actually closes that issue (the `stacked-pr` skill, §6): each
  stage's `Closes #N` / `No-Issue:` line reflects what *that stage* completes,
  not the stack as a whole. GitHub auto-retargets a stage's base to the
  default branch once the stage below it merges, so a stage's own keyword
  fires once it lands — you don't need to close by hand unless a stage never
  merges on its own.
- **Dependent PRs go into a stacked PR**, not parallel PRs off `main`: when a
  later change references an earlier PR's output, or edits the same section
  of the same file, base it on the parent branch instead. Full rationale +
  how-to: the `stacked-pr` skill's design doc and the skill itself.
  A `Stack: base #<parent>` line (no stage count — it goes stale, #657)
  goes next to `Closes #N` / `No-Issue:` when stacking; the PR-completion
  gate does not check it.
- Every PR body follows a 5-section skeleton (full rationale + how-to: the
  `pr-description` skill's design doc and the skill itself):
  ```
  Closes #N / No-Issue: <reason>

  ## 課題
  ## 解決策
  ## Before / After
  ## 検証
  ## 要確認   (omit the whole section if there is nothing)
  ```
- `## Before / After` needs one of: an uploaded image (`gh pr create|edit
  --attach` with an alt-text-tagged path, gh >= 2.99.0), a fenced code block
  under that heading for text-only diffs, or `No-Visual: <reason>` when the
  change has no visible effect (GUI/Web **and** terminal/TUI appearance both
  count as visible). The `G_visual` judgement in the same PR-completion gate
  blocks the Stop hook when none of the three is present — it rides the same
  terminal block as `G_link`, so both body fixes cost one round trip.

## Verification / Testing
- After adding, retitling or moving a document under `docs/`, run
  `cargo run -p docs-index -- render`; `cargo test --workspace` fails on a stale
  `docs/README.md` index (`docs/agents/docs-index.md`).
- `nix flake check` — evaluates every host's activation package.
- `nix build .#checks.x86_64-linux.dotfiles-tools-doc --no-link` — the API-docs condition CI's
  `docs-rust` uses (`cargo doc --no-deps --workspace` with `RUSTDOCFLAGS=-D warnings`). A local
  `cargo doc --document-private-items` is a different condition and does not reproduce an
  `unresolved link` failure.
- **Before pushing a Rust change, run the three conditions CI fails on** (#1564's rustdoc link and #1567's
  dependency-graph test were red only in CI, because only clippy had been run by hand, 2026-11-12):
  `cargo test --workspace --no-fail-fast`, `nix build .#checks.x86_64-linux.dotfiles-tools-clippy --no-link`
  and the `dotfiles-tools-doc` build above, plus `cargo fmt --all --check`. `nix flake check` contains the
  nix checks (clippy, doc, fmt, the host builds) but **no tests**: `flake.nix` sets `doCheck = false`, and the
  tests run in CI's `rust` job through `nix develop`. So the repo-structure and dependency-graph tests are
  reproduced only by `cargo test --workspace`. Inside the sandbox it shows known reds (sockets, gpg-agent;
  see `config/claude/CLAUDE.md`), so read which crates failed, not the exit code.
- **Before pushing a change to any Nix file (`home/**/*.nix`, `flake.nix`, …), run `nix fmt -- --fail-on-change`.**
  CI's `Nix flake check` job runs exactly that and fails on an unformatted file, and the clippy/doc/test conditions
  above do not cover it (a `codex.nix` formatting violation was noticed only after the PR was out, 2026-11-15).
  Run it as a single command inside the repository root; it rewrites the files in place when it finds a difference,
  so commit the result before pushing.
- `nix build .#homeConfigurations.<host>.activationPackage --no-link` — build a host.
- `hms` — canonical apply (pushed main); `hms .` applies the current
  checkout/worktree for pre-push verification (wraps switch + daemon-reload +
  fcitx5 restart; see `docs/operations.md`).
- A change that affects nix evaluation (`home/modules/*.nix`, `flake.nix`,
  `assertions`) must also be checked through the private wrapper's evaluation,
  not only the dotfiles-only builds above: `hms .` evaluates through the wrapper
  with its `dotfiles` input overridden to this checkout, so an assertion can fail
  there for options and timers the wrapper defines (#1092, #1083 passed the
  dotfiles-only `nix eval` and failed in `hms .`). Run `hms .` (or the wrapper's
  `nix eval` with `--override-input dotfiles path:<this checkout>
  --no-write-lock-file`, resolved through the private-hub marker like `hms`
  does) before stacking the change; never write the wrapper's name here (ADR-0034).
- `home-manager switch --flake .#"$(hostname)" -b backup` — the raw switch
  `hms` wraps (see runbook).
- Rollback via generations: `home-manager generations`, then `--rollback`.
- Provisioning procedures: `docs/cutover-runbook.md`.
- Routine flake update + which layer a new tool goes in: `docs/operations.md`.

## Scope boundaries
- Do **not** manage drivers, the display stack, or anything root-owned through
  Nix — that stays in the thin apt system layer.
- Do **not** re-introduce the procedural symlink/dev-tool/keybase installers;
  they were retired in Phase 4 (#218). Git history preserves them.
- Do **not** add a root-level `*.md` file outside the root allowlist
  (`ROOT_ALLOWLIST_EXACT` in `crates/github-audit/src/domains/charters.rs`, plus `LICENSE*`) —
  deep documentation goes in `docs/` (ADR-0016).
