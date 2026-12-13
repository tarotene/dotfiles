# Profile: rust (Rust workspace repository)

The `rust` profile replicates the telepath reference implementation into any
Rust workspace repository. Bundle: `~/.claude/skills/repo-governance/rust/`.
`SKILL.md` has the shared procedure; this file has only what differs.

## What this profile adds (Step "What this Skill does", item 1 and 4)

Beyond the shared file set, it copies `release-plz.yml`,
`release-binaries.yml`, `release-reminder.yml`, `nav-docs.yml` + composite
action, and the config files `release-plz.toml`, `cog.toml`,
`rust-toolchain.toml`, `Justfile`.

- The `ci.yml` template includes a `docs` job (`API docs`) that calls
  `tarotene/dotfiles/.github/actions/docs-rust@main` — the strict
  (`-D warnings` + doctest) stack-standard API doc build, ADR-640 in
  tarotene/dotfiles — and lists it in `ci-passed.needs`. GitHub Pages deploy
  (`docs-pages.yml`) and the weekly external link check
  (`docs-linkcheck.yml`) are opt-in templates under `repo-governance-common`
  — see `github-audit-triage` for when to add them.
- The `ci.yml` template also has a `stack-stage` job
  (`tarotene/dotfiles/.github/actions/stack-stage@main`, ADR-1005 D8) that
  tells whether a PR is a middle stage of a stacked PR; the `msrv` job (p75 of 68 s
  and 127 s in the two real repositories — the only template job that reaches
  the 2-minute guideline) takes it in `needs:` and skips itself in a middle stage. To skip another job that grows
  past 2 minutes, give it the same `needs: stack-stage` and
  `if: ${{ !cancelled() && needs.stack-stage.outputs.intermediate != 'true' }}`.
- Browser flows (item 4): GitHub App creation, and — only for repositories that
  actually distribute on crates.io — the bootstrap publish and Trusted
  Publishing registration. Publishing is opt-in: the `release-plz.toml`
  template ships `publish = false`, so a seeded repository tags and releases on
  GitHub but does not touch crates.io until someone deliberately turns it on.

## Step 0: profile parameters

| Parameter | Flag | Example |
|-----------|------|---------|
| MSRV (short) | `--msrv` | `1.88` (default; used by `ci.yml`'s `msrv` job regardless of Renovate pin status) |
| MSRV (full) | `--msrv-full` | 適用先が実際に `Cargo.toml` の `rust-version` や CI で特定バージョンを固定している場合のみ渡す(例 `1.88.0`)。省略すると `renovate.json` の `constraints.rust` ブロックと対応する保護用 packageRule は丸ごと省略される(#222 — `dtolnay/rust-toolchain@stable` のようなチャンネル名運用に架空の MSRV pin を作り込まない) |
| Canonical crate | `--canonical-crate` | `my-lib-core` — the crate that owns the git tag |
| CLI crate | `--cli-crate` | `my-cli` — the excluded crate under `tools/` |
| Firmware? | (no flag — manual) | `ci.yml`'s `firmware` job is always copied; delete it (and its entry in `ci-passed`'s `needs:`) manually if the project has no embedded firmware — see `rust/reference/manual-steps.md`. ADR-591 removed the old `--with-firmware` flag: required contexts no longer vary per job, so there is nothing left for the flag to gate |

Prerequisites beyond the shared ones:

```
command -v just
```

## Steps 1–2: commands

`<profile flags>` = `--canonical-crate CANONICAL --cli-crate CLI`:

```bash
~/.claude/skills/repo-governance/rust/scripts/seed.sh \
  --owner OWNER --repo REPO \
  --canonical-crate CANONICAL --cli-crate CLI \
  --dest /path/to/repo \
  --dry-run
```

## Step 3: ADJUST checklist (profile rows)

| File | What to update |
|------|----------------|
| `.github/workflows/ci.yml` — `host` job | `PATTERNS` regex — replace `telepath-(wire\|server\|...)` with your crate names |
| `.github/workflows/ci.yml` — `tools` job | `PATTERNS` regex; feature flags in `clippy-tools` and `mcp-test` Justfile recipes |
| `.github/workflows/ci.yml` — `msrv` job | `PATTERNS` regex — all workspace + excluded crate paths. Keep `needs: stack-stage` and the `if:` (ADR-1005 D8); `stack-stage` itself stays in `ci-passed`'s `needs:` |
| `.github/workflows/ci.yml` — `firmware` job | Chip name, target triple, example path. **Delete this whole job** (and its entry in `ci-passed`'s `needs:`) if no embedded firmware |
| `.github/workflows/release-plz.yml` | Additional excluded crates: extend `just bump-excluded` and TREE_PAYLOAD; `install-libudev` of the PR job |
| `.github/workflows/release-binaries.yml` | `bin` (if the binary name differs from the crate), release feature flags, `include` (license files, README path). Keep the runner pins (see "Release pipeline standard") |
| `.github/workflows/release-reminder.yml` | AGENTS.md anchor URL |
| `renovate.json` | `cargo.managerFilePatterns` — add your excluded crate paths; adjust embedded HAL package list |
| `release-plz.toml` | `[[package]]` entries — add your workspace crates; keep `release = false` only for members that must never be released (delete the `host-pty-server` block otherwise) |
| `cliff.toml` | Usually nothing. Commit grouping follows `cog.toml` (`chore`/`ci` omitted) |
| `CHANGELOG.md` | Copied only when absent. An existing changelog: see "Migrating an existing CHANGELOG" below |
| `Justfile` | Smoke test assertions in `host-pty-smoke`; feature combos in `clippy-tools` and `mcp-test` |

## Release pipeline standard

Proven on tarotene/telepath (#272–#274, 2026-12-13) after its v0.2.4 release left
a draft with an empty body and 2 of 4 assets. The template encodes these decisions;
a repository should not diverge from them without a recorded reason.

| Concern | Standard | Why |
|---|---|---|
| Release order | release-plz creates a **draft** (`git_release_draft = true`); `release-binaries.yml` builds → attests → uploads to the draft → publishes | With GitHub immutable releases the tag and assets lock on publication and `gh release upload` returns 422; only title and notes stay editable ([GitHub Docs, Immutable releases](https://docs.github.com/en/code-security/supply-chain-security/understanding-your-software-supply-chain/immutable-releases), retrieved 2026-12-13). The previous template used `release: published` and could never attach assets to an immutable release |
| Build / package | [`taiki-e/upload-rust-binary-action`](https://github.com/taiki-e/upload-rust-binary-action) in dry-run mode (build, archive with leading dir, `.sha256`), then our own `gh release upload` | Same pairing as release-plz's own `cd.yml`; replaces hand-written staging/archiving. Upload is ours so it can come after the attestation |
| Provenance | [`actions/attest`](https://github.com/actions/attest) on each archive (`id-token`/`attestations: write`) | GitHub recommends attesting "binaries people will run" ([Artifact attestations](https://docs.github.com/en/actions/concepts/security/artifact-attestations), retrieved 2026-12-13); ripgrep does the same. `attest-build-provenance` is now a wrapper of `actions/attest` |
| Runners | Pinned OS versions: `ubuntu-22.04` / `ubuntu-22.04-arm`, `macos-26`, `windows-2025`; never `-latest` | The Linux runner sets the glibc floor (22.04 → binaries need ≤ GLIBC_2.34 on telepath); `macos-14` was retired under the old template. release-plz and git-cliff also build gnu on 22.04 |
| Backfill | Two checkouts (workflow ref for tooling + `src/` for the tag) and a `dry-run` dispatch input | Rebuilding an old tag must use today's setup, not the broken one frozen into the tag; the rehearsal touches no release |
| Changelog | git-cliff (`cliff.toml`) over **all paths** per `vX.Y.Z` tag range; release-plz `changelog_update = false`; `just changelog` in the release PR job; `just release-notes` sets the body at publish | release-plz writes one section per package into a shared file (duplicate version sections → `failed to parse changelog` → empty release body) and cannot see workspace-excluded crates ([release-plz, Single changelog](https://release-plz.dev/docs/extra/single-changelog), retrieved 2026-12-13) |
| Release PR race | `release-plz-pr` `needs: release-plz-release` | In parallel, release-pr saw the registry before the publish and re-opened a PR for the version just released (tarotene/telepath#271). The release-plz quickstart runs them in parallel |
| Action pins | `taiki-e/install-action` pinned by **exact version** comment (`# v2.91.1`), not `# v2` | The floating `v2` digest moves almost daily, so Renovate's 3-day `minimumReleaseAge` (shared preset) is never met and the pin silently goes stale |
| Manifest lints | `cargo check` stderr, not `cargo metadata` | `cargo metadata` never runs cargo's lint pass; `unused_workspace_*` warnings went unnoticed |

Considered and not adopted (2026-12-13):

- **cargo-dist** (`dist`, v0.34.0): generates and owns `release.yml` (hand edits are
  treated as errors; uv now maintains a fork of the generated workflow by hand), and
  with `create-release = false` it always undrafts the release
  ([axodotdev/cargo-dist#2520](https://github.com/axodotdev/cargo-dist/issues/2520)),
  which leaves no place to set notes before publishing. Attestations are experimental.
- **Hand-written matrix build** (the previous template): checksums, packaging and
  their bugs re-implemented in every repository.
- **musl / cargo-zigbuild glibc suffix**: lowers the floor further but was not
  measured against crates that link libudev; revisit when `ubuntu-22.04` is retired.

### Migrating an existing CHANGELOG

`copy-files.sh` does not overwrite an existing `CHANGELOG.md`. To move one to git-cliff:

1. Keep the hand-written preamble; below it put the two lines
   `<!-- BEGIN GENERATED: git-cliff (cliff.toml) -->` and `<!-- END GENERATED -->`
   (they also exclude the region from prose rewriting by `ja-polish`).
2. `git cliff --config cliff.toml --strip all -o /tmp/sections.md` and paste the
   output between the two lines (every past `vX.Y.Z` gets one section).
3. Re-sync each existing GitHub Release body:
   `gh release edit vX.Y.Z -R OWNER/REPO --notes-file <(just release-notes X.Y.Z)`.
   Notes stay editable on immutable releases; assets do not — a published release
   without binaries cannot get them, so say so in its body instead.

**`pr-title.yml`**: `tarotene/dotfiles/.github/actions/pr-title` re-verifies the
context match at runtime on every PR via `rulesets-context-check` (every
declared and live `required_status_checks` context) and `workflow-naming-check`
(both in `tarotene/dotfiles`' `crates/pr-contract-check`) (the `ci.yml`
`needs:` coverage and `name:` casing basis, ADR-591).

## Step 4: manual steps (browser flows)

Follow `rust/reference/manual-steps.md` (under `~/.claude/skills/repo-governance/`) for:

1. **GitHub App** — install the existing shared releaser App on this
   repository (do not create a new one — see
   `repo-governance-common/reference/releaser-app.md`), set
   `RELEASER_APP_CLIENT_ID` and `RELEASER_APP_PRIVATE_KEY` as repo secrets.
2. **crates.io publishing (opt-in, skip by default)** — only for repositories
   that distribute crates on crates.io. In this order: bootstrap first publish
   with a one-time `publish-new` token, register the Trusted Publishing entry
   (owner/repo/workflow=`release-plz.yml`), *then* drop `publish = false` from
   `release-plz.toml`. Out of order, every release run fails and a green CI run
   hides it (tarotene/dotfiles#659).

Short version of the secrets:
```
gh secret set RELEASER_APP_CLIENT_ID --repo OWNER/REPO --body "<client-id>"
gh secret set RELEASER_APP_PRIVATE_KEY --repo OWNER/REPO --body "$(cat key.pem)"
```

Release runbook (retrigger, recovery, Trusted Publishing): `rust/reference/releasing.md`.

## Step 5: verification (profile checks)

```bash
# Try a Conventional Commit (should pass)
cd /path/to/repo && echo "feat: test" | just commit-check /dev/stdin
```

CI gates: `CI passed` aggregates `fmt`, `host`, `msrv`, `firmware`, `tools`
(and the `docs` and `stack-stage` jobs) via `needs:`.

## Template structure reference

```
~/.claude/skills/repo-governance/rust/
├── templates/                    ← files copied by copy-files.sh
│   ├── .github/
│   │   ├── CODEOWNERS
│   │   ├── actions/rust-setup/action.yml
│   │   └── workflows/
│   │       ├── ci.yml             required: CI passed (aggregate of fmt/
│   │       │                      host/msrv/firmware/tools via needs:,
│   │       │                      ADR-591 in tarotene/dotfiles)
│   │       ├── release-plz.yml    release: draft + tag + crates.io publish,
│   │       │                      release PR (version bump + git-cliff changelog)
│   │       ├── release-binaries.yml  release: 4-target builds, .sha256, attestations,
│   │       │                      notes from CHANGELOG, publish
│   │       ├── release-reminder.yml  maintenance: weekly stale PR nudge
│   │       └── pr-title.yml       required: PR title (calls tarotene/dotfiles'
│   │                              composite action, ADR-0031/ADR-591)
│   ├── .github/rulesets/            (quality.json is a symlink to repo-governance-common)
│   ├── .githooks/{commit-msg,pre-commit,pre-push}
│   ├── renovate.json  release-plz.toml  cliff.toml  cog.toml  CHANGELOG.md
│   └── rust-toolchain.toml  Justfile  .gitignore-snippet
├── scripts/                      seed.sh, copy-files.sh (+ the shared two)
└── reference/
    ├── releasing.md      release runbook (retrigger, recovery, Trusted Publishing)
    └── manual-steps.md   browser-flow checklist (App creation, crates.io setup)
```
