# github-audit — 全リポジトリを横断する GitHub の読み取り専用の監査

Read-only audit across eleven domains (plus one opt-in domain,
`annotations`, below) — reports drift for every one of
tarotene's owned repositories without applying or modifying anything.
Unifies the former sibling scripts `github-audit-rulesets` (#130) and
`github-audit-charters` (ADR-0013), and has since grown eight more domains:
naming (ADR-0014), settings, renovate, titles (ADR-0031), lifecycle (#275,
ADR-0023), releaser (grill-me セッション調べ), routines
(ADR-519), workflows (ADR-591), and docs
(ADR-640). Its findings feed the
`github-audit-triage` skill
(`docs/agents/github-audit-triage.md`), which is the only place an LLM
enters this loop — this script never calls one.

The `releaser`/`routines` domains additionally read a snapshot
`github-app-snapshot` writes (ADR-590, ADR-436 Amendment
2026-09-30) to detect GitHub App install-state / cloud-reach drift, and a
separate account-level sibling command, `github-app-registry-check`,
checks App *registration* drift the same way — see each domain's own
section below, and the account-level section after `routines`.

**Implementation (#414, ADR-0024 Stage 4e).** The deployed `github-audit`
command is the Rust crate `crates/github-audit` (a library plus a thin
binary, shipped through `pkgs.dotfiles-tools`). Its output — the `--json`
findings array, the human report and the ledger — was byte-identical to the
former bash implementation (`scripts/github-audit`), which a differential test
checked by running both on the same fixtures until the bash version was
deleted (2026-10-24, ADR-0024 Amendment 4). The three required checks that used
to `source` it (`pr-merge-settings-check`, `rulesets-context-check`,
`workflow-naming-check`) are now dependency-free Rust in `crates/pr-contract-check`.
Its `settings::judge_settings` and `workflows::judge_workflows` are the single
source for the `settings` and `workflows` domains here as well: this crate only
builds their inputs from its serde model.

## Why this lives in dotfiles, not a dedicated inventory repo

A separate personal repository already called itself the "canonical
cross-repository governance rules" meta repository, which made it the
obvious first candidate. It was ruled out on inspection (2026-09-10): its
CI/Renovate/weekly data-release automation had been failing daily for
unrelated reasons, and it already had an open plan to fold its
responsibilities *into* dotfiles — building a new feature into a repo that
is planning to retire itself would run backwards against that plan. Its own
drift-detection issue is effectively superseded by this tool and should be
closed pointing here.

Given that, the tool (this script + its home-manager deployment) lives in
dotfiles. The **ledger data does not** — dotfiles is a `PUBLIC` repository,
and the ledger necessarily lists private repository names alongside their
governance state. Ledger output goes to
`$XDG_STATE_HOME/github-audit/ledger.json`, a purely local file.

## Why one script, not five siblings (ADR-0015)

Each new domain (naming, settings, renovate, titles) shares the same skeleton as
the original two — list repositories, judge, write a ledger, support
`--selftest` and an overrides exempt file. Five sibling scripts would mean
five copies of that skeleton and five ledgers for an LLM triage step to
merge. Instead, `github-audit` is a single command that takes a list of
domains (default: all), shares one repository listing and one GraphQL
batch fetch across whichever domains need file content, and writes one
ledger keyed by repository → domain → finding.

The old two-script overrides files (`$XDG_CONFIG_HOME/github-audit-
rulesets/overrides.tsv`, `$XDG_CONFIG_HOME/github-audit-charters/
overrides.tsv`) are not migrated automatically — the new format
(`<repo><TAB><domain-or-*><TAB>exempt`, in
`$XDG_CONFIG_HOME/github-audit/overrides.tsv`) needs a domain column the
old files didn't have, so re-adding a handful of exempt lines by hand
after the cutover is simpler than writing a one-shot migration script for
a single-user tool.

## Domains

### rulesets (#130, ADR-0020)

Reports which repositories' default-branch rulesets have drifted from the
account-wide baseline.

**`required_status_checks` is derived from CI presence, not required
unconditionally (ADR-0020).** A repository with no `.github/workflows`
has no status check to require, so this one rule type is excluded from the
baseline loop for it — but that exclusion is never silent. Such a
repository is still reported `drifted`, with `ci-absent` in `missing`
instead of `required_status_checks`. This matters because a plain
`not-applicable` (as used by the `renovate` domain below) would remove the
repository from view entirely, and CI never gets a reason to exist —
`ci-absent` keeps it visible so `github-audit-triage` can propose {a
minimal CI-seeding PR / a CI-seeding Issue / an exempt} for a human to pick.

**Why judgement is by rule-type union, not ruleset name/count.** The
`repo-governance` skill's per-profile `templates/.github/rulesets/*.json` files
describe a 3-file core layout — Security, Quality, Workflow — with
byte-identical Security/Workflow content across skills (plus a 4th,
opt-in `review.json` file — see below; Quality differs per ecosystem's
job names, ADR-503). It was tempting to
judge a repository by "does it have exactly these rulesets, by name".
Checking the actual account (2026-09-10)
showed that would produce false positives: some repositories split
`copilot_code_review` into its own ruleset instead of bundling it into
Workflow as the skill templates used to; others cover every baseline rule
type below except `required_status_checks` through a single catch-all
ruleset; others have no ruleset at all.

The only thing that stayed constant across every legitimately-governed
shape observed is the **union of rule types** active on the default
branch. So judgement here never looks at ruleset names or count — only at
that union, plus the `pull_request` rule's parameters
(`required_review_thread_resolution`, `allowed_merge_methods`).

**Two layers, not one baseline (ADR-0021).** Prior to ADR-0021, the
baseline bundled a mandatory review-approval workflow — Copilot code
review auto-requested plus required conversation resolution before
merge — into the same single baseline as basic branch protection. For an
early-stage or pre-release repository, forcing that review round trip on
every commit was judged excessive and noisy, without a way to opt out
short of exempting the whole `rulesets` domain (losing coverage of
`deletion`/`non_fast_forward`/etc. too). The baseline is now two layers:

- **Core layer** — always required, unconditionally. `BASELINE_RULE_TYPES`
  in `crates/github-audit/src/domains/rulesets.rs`:

  ```
  deletion, non_fast_forward, required_signatures, required_linear_history,
  required_status_checks, pull_request
  ```

  (`pull_request`'s `allowed_merge_methods` must resolve to squash-only —
  see the aggregation note below.)

- **Review layer** — an opt-in addin, judged only if a repository has
  opted into it. Presence is detected by either half showing up: the
  `copilot_code_review` rule type, or any active `pull_request` rule with
  `required_review_thread_resolution: true`. A repository with neither is
  reported `review_layer=absent` — informational, never drift (mirroring
  the existing `required_status_checks` check-name precedent below: this
  audit collects and reports what it can't or shouldn't force a judgement
  on). A repository with one half but not the other is `review_layer=
  partial-drift` — `missing` carries `review_layer.copilot_code_review` and/
  or `review_layer.required_review_thread_resolution` as needed. Both
  halves present is `review_layer=complete`.

  A phase-tracking mechanism (a declared "development stage" signal, e.g.
  via GitHub topics or Release presence) was considered and rejected — see
  ADR-0021 for why. The addin is presence-based, not declaration-based.

**Aggregating `pull_request` across two rulesets.** Once the review layer
lives in its own ruleset (`review.json`, applied independently of the core
3-file layout — see the `repo-governance` skill), a repository that has
opted in carries *two* active `pull_request` rules on its default branch:
the core one (squash-only) and the review layer's (squash-only + thread
resolution). GitHub aggregates same-type rules across active rulesets by
applying the most restrictive value per parameter (GitHub Docs, "About
rulesets", rule-layering section). The audit mirrors that: thread
resolution is an OR across every `pull_request` rule found, and
`allowed_merge_methods` is an intersection across every rule that
specifies it.

`required_status_checks`' actual check-name list (e.g. `MSRV (1.88)`,
`Format check`) is inherently project-specific (CI job titles) — the audit
reports those names for a human to read, but never machine-judges them
beyond confirming the rule type itself is present.

"Applies to the default branch" must accept both the `~DEFAULT_BRANCH` and
`~ALL` special ref-name values — a ruleset scoped to `~ALL` still
constrains the default branch, and at least one governed repo in the
account carries `copilot_code_review` exclusively through such a ruleset.

**Layout drift: duplicate rule types across rulesets, name-agnostic
(#349).** The rule-type-union judgement above cannot see when the SAME
type is carried by more than one active ruleset — dotfiles' own account
had exactly this: `required_status_checks`/`deletion`/`non_fast_forward`
sat in a legacy ruleset literally named "Ephemeral Initial" that should
have been retired once Security/Quality were split out, and its
`pull_request` rule duplicated the one already in "Workflow". A check
keyed on ruleset *name* (e.g. "`pull_request` must live in a ruleset named
Workflow") was considered and rejected for the same evidence-based reason
as above — it would misfire on the legitimately-varied shapes already
seen in this account. Instead, `judge_rulesets()` counts, per rule type,
how many *distinct* active rulesets (by id, not name — fixtures and some
real repos leave `.name` absent) carry it; two or more is reported as
`duplicate-ruleset:<type>:<name-or-id>,<name-or-id>`. `pull_request` is
exempt from this check whenever `review_layer_present` is true, because
the two-ruleset split described just above (core + review) is the
*intended* shape, not drift.

### Declaration as source of truth (ADR-503)

Required status check drift used to be undetectable by this domain — the
"why judgement is by rule-type union, not ruleset name/count" note above
explicitly says `required_status_checks`' actual check-name list is
project-specific and only reported for a human to read, never
machine-judged. Since the required context declaration now lives in the
target repository itself (`.github/rulesets/{security,quality,workflow}
[,review].json`, not a `repo-governance` skill template outside the
repository), the rulesets domain can machine-judge three more things:

- `rulesets-declaration-missing` — the repository has a live governed
  ruleset but no `.github/rulesets/quality.json` (etc.) declaration at
  HEAD. Remedy: seed one via the matching `repo-governance` profile's
  `copy-files.sh` (or `repo-governance-common`'s, for the `core` type).
- `rulesets-declaration-drift:<name>` — the declared and live ruleset
  (matched by name: Security/Quality/Workflow/Review) differ after
  normalizing both to `{name,target,enforcement,conditions,bypass_actors,
  rules:(rules sorted by type)}`. Remedy: `apply-rulesets.sh <owner>/
  <repo> --reconcile` once the declaration change has merged. Add
  `--dry-run` first to see the required-context difference between the
  declaration and the live ruleset (`-` only live, `+` only declared) instead
  of just `would PUT` (#744). The comparison is "the declaration is a subset of
  live" (#816), not equality: every key the declaration writes must be present
  in live with an equal value, and keys only live has are ignored. GitHub fills
  rule parameters a hand-written declaration omits with server-side defaults
  (a freshly applied `pull_request` rule came back with
  `require_extra_approval_for_unattributed_changes: true`, observed
  2026-10-16), so equality reported correct declarations as drifted. Arrays are
  compared element-wise at the same length, so the set of rule types and the
  list of required status checks stay exact. The cost: a hand edit to a live key
  the declaration never wrote is not detected.
- `required-context-unreportable:<context>` — a live required_status_checks
  context that no job actually reported on the repository's most recent
  PR's head commit (the same "#337 permanently Expected" failure mode
  `titles`' `pr-title-context-mismatch` catches, generalized to every
  context, not just "PR title"). "Most recent PR" means the most recently
  updated PR aimed at the **default branch** that is **open or merged** (#843).
  A PR that was only closed (commenting and closing it makes its `updated`
  the newest, yet its head ran an old workflow) and a stacked PR (base is not the
  default branch, so a `ci.yml` limited to `branches: [main]` does not run) are
  skipped; both made live-correct rulesets look unreportable. Skipped (not
  judged) when the repository has no such PR yet to check against — that is
  "unverifiable", not "unreportable". Remedy depends on which side is wrong: either the
  declaration/live ruleset still names an old job, or the workflow job
  itself was renamed without updating the ruleset.

The `declaration` field on each rulesets finding is `present`, `missing`,
or `not-judged` (the pre-existing `ungoverned` verdict, where there is no
live ruleset to compare a declaration against in the first place).

### charters (ADR-0013 + ADR-0016 + ADR-0017)

Reports which repositories lack a machine-checkable "why this repository
exists, and which Issues belong in it" charter, and (since ADR-0016/ADR-0017)
which repositories' documentation drifts from the fixed document canon.

**Why the schema changed (ADR-0016).** The original schema's `In:`/`Out:`
Scope labels and README-embedded Issue litmus had no precedent in
established README practice (standard-readme, GitHub's own docs, Art of
README) — a mechanical bulk application of that schema to a private
repository (see `docs/agents/public-publish-guard.md` for why this
document doesn't name it) produced README content those sources actively
warn against (timestamped history, Issue-number citations, long litmus
prose). ADR-0016 replaces it with a schema grounded in those sources.

**Why CONTRIBUTING.md got its own fixed schema, and "Issue litmus" is
retired (ADR-0017).** ADR-0016 only moved the litmus section out of README
and into CONTRIBUTING.md; it never grounded CONTRIBUTING.md's own structure
in anything, and the file that shipped as ADR-0016's own self-application
(`## Issue litmus` with `判定問:`/`採用例:`/`棄却例:` labels) mixed Japanese
and English in a file ADR-0016 Decision 4 fixes to a single English
original. A primary-source survey (GitHub Docs, opensource.guide,
`nayafia/contributing-template`; see ADR-0017) found no standard-readme-
equivalent spec for CONTRIBUTING.md, but converged on two headings across
every source: how to file an issue, and how to send a pull request. ADR-0017
fixes CONTRIBUTING.md to that pair plus an optional third, and retires the
self-invented "Issue litmus" vocabulary in favor of the judging-
question-plus-examples *content* under a plain `## Issues` heading — that
content shape has no precedent either (contributors are increasingly AI
agents, a case no source above addresses), so it stays, just renamed.

Judged items:

- `readme-missing` / `contributing-missing` — the file could not be
  fetched.
- `no-purpose-paragraph` — no non-blank paragraph follows the README's
  first `# ` heading.
- `purpose-mismatch` — the README's purpose sentence, normalized
  (whitespace collapsed, markdown emphasis/links stripped, trailing
  `.`/`。` dropped), does not literally equal the normalized GitHub
  description. Intentionally strict: the point is to force an explicit
  edit that keeps both in sync, not to approve near-misses.
- `readme-banner-missing` (ADR-0028 Amendment) — no line containing `<img`
  appears before the README's first `# ` heading. Position only: the image
  source, its path, and any attribution line are not judged, so a hand-made
  logo satisfies it as well as a third-party illustration.
- `readme-schema-incomplete-or-out-of-order` — the required headings
  (`## Install`, `## Usage`, `## Scope`, `## Development`, `## License`)
  are missing or not in that relative order. `## Background` is optional
  and, if present, must precede `## Install`.
- `readme-stray-heading:<names>` — a `##` heading outside the allowed set
  (`Background`, `Install`, `Usage`, `Scope`, `Development`, `License`).
- `litmus-not-migrated` — README still has a `## Issue litmus` heading
  (it belongs in CONTRIBUTING.md now, under the current `## Issues` name).
- `contributing-schema-incomplete-or-out-of-order` (ADR-0017) — the
  required headings (`## Issues`, `## Pull requests`) are missing or not in
  that relative order. `## Expectations` is optional and, if present, comes
  last.
- `contributing-stray-heading:<names>` (ADR-0017) — a `##` heading outside
  the allowed set (`Issues`, `Pull requests`, `Expectations`). A leftover
  `## Issue litmus` heading is caught here, not by a dedicated check — the
  retired vocabulary is simply not in the allowed set.
- `readme-cjk-present` / `contributing-cjk-present` (ADR-0017) — the
  document, after stripping fenced/inline code and URLs, has a CJK-script
  character count at or above `CJK_PRESENCE_THRESHOLD` (5). ADR-0016
  requires README/CONTRIBUTING to be a single English original, so unlike
  the retired two-script "mixing" heuristic this predecessor superseded, CJK
  presence alone is drift — Latin content does not need to co-occur. This
  only judges the two files this audit fetches, not every markdown file in
  the repository — the rest is each repository's own per-repo CI's job.
  **Declared exception (ADR-805, `docs/agents/lang-ja-declaration.md`).** A
  repository carrying the topic `lang-ja` declares Japanese as the canonical
  language of README/CONTRIBUTING, and neither token is reported for it; every
  other check (heading literals, section order, purpose match, nav-doc) is
  unchanged.
- `lang-ja-stale` (ADR-805) — the topic `lang-ja` is declared but the README
  has a CJK count below `CJK_PRESENCE_THRESHOLD`, i.e. the declaration no
  longer matches the document. Remove the topic (or restore the Japanese
  README).
- `no-topics` — `repositoryTopics` is empty.
- `root-doc-not-allowlisted:<names>` — a root-level `*.md` file outside
  `README.md` / `README.ja.md` / `CONTRIBUTING.md` / `CHANGELOG.md` /
  `AGENTS.md` / `CLAUDE.md` / `LICENSE*` (`README.ja.md` joined in #932: ADR-0016
  Decision 4 allows it as a Japanese translation of an English-only README).
- `claude-md-not-routed` / `claude-md-routed-but-agents-md-missing` —
  `CLAUDE.md` exists but does not start with an `@AGENTS.md` import line,
  or does but `AGENTS.md` itself is missing.
- `skills-not-routed:<names>` — an entry directly under `.claude/skills/`
  is a real directory (git mode other than `120000`/`40960` — REST's
  `git/trees` API returns the symlink mode as the octal string `"120000"`,
  GraphQL's `TreeEntry.mode` returns the same mode as the decimal `40960`;
  both are accepted, #259) instead of a symlink into
  `../.agents/skills/<name>`.
- `nav-doc-tree-fence:<file>` (ADR-0033) — a fenced code block in README,
  CONTRIBUTING.md, AGENTS.md, or CLAUDE.md contains a box-drawing character
  (`├`/`└`/`│`), i.e. a hand-drawn directory tree.
- `nav-doc-path-inventory:<file>:<heading>:<n>` (ADR-0033) — a
  heading-delimited section (any level, `#` through `######`) has `n`
  unique path-like tokens at or above `NAV_DOC_PATH_THRESHOLD` (4) — a
  hand-written file/content listing rather than incidental mentions. Only
  *list-shaped lines* are counted (#932): a fenced line's first word, and the
  backtick-quoted spans of a list item or table row whose head is a path
  (a table: its first cell) or whose characters are mostly paths. A path
  named in the middle of prose is not counted, so a conventions document
  (AGENTS.md) that names real files in its rules does not trip the check. A
  token contains `/` or ends in a known extension.
- `nav-doc-exempt-malformed:<file>` (ADR-0033) — a
  `<!-- nav-doc-exempt: <check> — <reason> -->` marker is missing the check
  name (`path-inventory` or `tree-fence`), the `—` separator, or the reason.
- `nav-doc-exempt-unused:<file>:<check>` (ADR-0033) — a well-formed
  `nav-doc-exempt` marker guards a block that would not have drifted
  anyway (a `tree-fence` exemption on a fence with no box-drawing
  characters; a `path-inventory` exemption on a section whose *raw*,
  unexempted token count is still below threshold) — mirrors ESLint's
  `reportUnusedDisableDirectives` / Ruff's `RUF100`.
- `agentsMd`/`claudeMd` are now fetched as full text (previously existence
  only) so the nav-doc checks above can scan them alongside README and
  CONTRIBUTING.md.

**Why judgement is by literal presence/match, never an LLM call.** Every
item above is decidable without reading for quality — a litmus test with a
weak judging question still passes; catching a weak-but-present litmus
test is a human review problem (the `repo-charter` skill's interview
step), not this audit's job. The one exception this domain hands off
rather than judges is transcribed file contents (a README copy of another
file's schema/config) — detecting that requires semantic comparison
against the source file, which isn't decidable by presence/match; it is
left to the `github-audit-triage` LLM node (ADR-0015 Decision 4b).

### naming (ADR-0014 + ADR-0020 + ADR-0026)

Reports naming-class declaration and pattern conformance. Every repository
should carry exactly one `naming-*` GitHub topic — `naming-codename` /
`naming-coined` / `naming-descriptive` / `naming-pj` / `naming-site`, five
classes as of ADR-0026 (it split the original four-class ADR-0014 system's
`naming-codename` in two; see below) — and the repository name should
match that class's pattern.

- `class-undeclared` — zero `naming-*` topics. Reported for an archived
  repository too (ADR-833 Amendment, which withdrew ADR-833 D1's waiver): an
  archived repository's topics are read-only, so satisfying it takes an
  unarchive / re-archive round trip, which the owner accepted so that the
  repository can be entered and salvaged later with a name that says what it
  is. Its lifecycle candidates are computed as before.
- `class-ambiguous` — two or more `naming-*` topics.
- `pattern-mismatch:<class>` — exactly one class declared, but the name
  doesn't match its pattern (e.g. `naming-pj` requires a `pj-` prefix).
- `class-unknown:<class>` — a `naming-*` topic outside the five defined
  classes.

**`naming-codename` vs `naming-coined` (ADR-0026, #278).** Both are a
single lexical token (`^[a-z0-9]+$`) with no hyphen, but they differ in
*why* the name has no descriptive meaning: `naming-codename` is a
meaningless arbitrary label drawn from a closed cast (see the registry
check below); `naming-coined` is a meaningful, author-specific coinage
(a deliberate morphological pattern, evaluated on its own merits per
repository) that has no closed vocabulary to check against — the split
exists specifically *because* no mechanical rule can tell these two apart
from the name alone. Reclassifying which of the pre-ADR-0026
`naming-codename` declarations are actually `naming-coined` is therefore
not something this audit does; it is the human judgement `github-audit-
triage` surfaces (#278 scope).

`.github` is permanently exempt (GitHub reserves the name; there's no
class it could meaningfully declare). This audit never decides *which*
class a repository should declare — that's a human judgement call the
`github-audit-triage` skill surfaces from these findings (as of ADR-0020,
via **blind re-derivation**: a class + canonical name is derived from the
repository's contents with its actual name hidden, then compared back
against the real name).

**ADR-0020 closed vocabularies.** Beyond the lexical pattern above, three
classes draw their variable slot from a closed, repo-tracked vocabulary:

- `codename-not-registered` — a `naming-codename` repository whose name is
  not in the codename registry (`config/github-audit/codename-registry.tsv`
  plus a `~/.config/github-audit/codename-registry.local.tsv` overlay for
  PRIVATE repositories, which cannot be named in this PUBLIC repository's
  tracked files). Applies to **every** `naming-codename` declaration,
  regardless of when the repository was created — the registry's
  default-deny gate is meant to start now, not only for future repos.
- `species-unrecognized:<token>` — a `naming-descriptive` repository whose
  trailing `-<token>` is not in the species closed set
  (`config/github-audit/descriptive-species.tsv`). Only checked for
  repositories created after ADR-0020's cutoff (`created_at` grandfather,
  same idea as ADR-0007's no-retroactive-rename rule).
- `domain-unrecognized` — a `naming-site` repository whose name is not in
  the site domain closed set (`config/github-audit/site-domains.tsv` +
  local overlay). Same cutoff rule as species above.

The species closed set intentionally excludes action nouns (e.g.
`cleanup`, `migration`) — a completable action belongs to `naming-pj`, not
`naming-descriptive`. See ADR-0020's Context for the incident that
motivated this. It also excludes research-subject nouns (a phenomenon or
field name) — one word per subject would make the set grow without bound,
defeating the point of a closed vocabulary; a completed/frozen research
record uses `archive` regardless of subject (ADR-0020's Amendment).

**Lifecycle axis, orthogonal to the class (ADR-0026, #278).**
`lifecycle-timeboxed` and `lifecycle-study` are separate GitHub topics —
0 or 1 of each, independent of which `naming-*` class a repository
declares. As with class assignment, this audit only surfaces *candidates*
in a `lifecycle_candidates` array on the finding — never `missing`, so it
never affects `verdict`, the same "candidate list, not a drift judgement"
treatment `lifecycle` (the dormancy domain, #275) gives its own findings.
The final topic assignment is `github-audit-triage`'s human-judgement job.

- `lifecycle-study-candidate:<token>` — the description contains a token
  from the closed vocabulary (`config/github-audit/lifecycle-species.tsv`:
  `study`, `research`, `seminar`, `exam`, `coursework`, `thesis`,
  `graduate`), and `lifecycle-study` is not already declared. Fires for
  both archived and non-archived repositories (ADR-0026: this topic covers
  completed *and* in-progress study/research).
- `lifecycle-timeboxed-candidate` — the repository is `naming-pj`, not
  archived, and does not yet carry `lifecycle-timeboxed`: a live timeboxed
  project that could declare it.
- `lifecycle-timeboxed-removal-candidate` — the repository carries
  `lifecycle-timeboxed` but *is* archived: ADR-0026 says the topic may be
  removed once the project is complete, and archival is the strongest
  available completion signal this audit can observe.

**Archived repositories are now included in the account listing (#278).**
Before this, `list_repos_meta()` passed `--no-archived` to `gh repo list`,
so an archived repository never appeared in any domain's output at all —
which meant `naming`'s `isArchived`-dependent lifecycle candidates above
could never fire for exactly the repositories ADR-0026's own motivating
example was about (completed, already-archived research repos). Archived
repositories are now fetched like any other, but every domain except
`naming` and `charters` reports `not-applicable` for one instead of judging it —
`rulesets`/`settings`/`renovate`/`titles`/`docs`/`workflows` because CI, rulesets
and settings added to a repository that no longer runs buy nothing, and
`lifecycle` (#275) because an already-archived repository has already been
triaged: scoring it as a fresh "dormancy candidate" would just be redundant
noise, not new signal.

`naming` and `charters` are judged so that an archived repository can be entered
and salvaged later (ADR-833 Amendment): `naming` judges the class declaration like a
live repository (and still reads `isArchived` for the lifecycle candidates
above), and `charters` runs the same `judge_charters` and keeps only the tokens
of a closed allowlist (`ARCHIVED_CHARTERS_TOKENS` in
`crates/github-audit/src/domains/charters.rs`): the top README's purpose,
schema, banner and nav-doc tokens, `purpose-mismatch` and `no-topics`.
`contributing-*`, `root-doc-not-allowlisted`, `claude-md-*` and `skills-not-routed`
are not required. Fixing a finding takes an unarchive → PR → merge → re-archive
round trip (`docs/agents/github-audit-triage.md`).

### settings

Reports GitHub repository-settings drift against nine baseline
expectations:

- `merge-not-squash-only` — squash merges not exclusively allowed (`gh repo
  list`).
- `delete-branch-on-merge-disabled` (`gh repo list`).
- `default-branch-not-main` (`gh repo list`).
- `wiki-enabled` / `projects-enabled` — unused GitHub features left on (`gh
  repo list`).
- `squash-title-not-pr-title` / `squash-message-not-blank` (ADR-0031) —
  the merge-title contract's foundation: `squash_merge_commit_title` must
  be `PR_TITLE` and `squash_merge_commit_message` must be `BLANK`, so the
  squash commit landing on the default branch is exactly the PR title with
  no extra body text. These two fields are **not** exposed by the
  Repository GraphQL type that `gh repo list --json` uses (confirmed
  2026-09-22 — `gh repo list --json squashMergeCommitTitle` errors with
  "Unknown JSON field"), so they come from one extra REST call per
  repository (`gh api repos/OWNER/REPO`), made only when the `settings`
  domain is actually requested. A repository whose REST call fails is
  reported drifted on these two tokens (fail-open to drift, the same
  convention `judge_rulesets()`'s per-ruleset REST fetch uses) — it is
  never silently treated as compliant.
- `plan-free-private-stale` (`docs/agents/free-plan-declaration.md`) — the
  `plan-free-private` topic declares "private and on a plan without
  auto-merge or rulesets", and while it is declared the `auto-merge-disabled`
  expectation below is not applied (the `rulesets` and `titles` domains
  likewise stop requiring a live ruleset). This token fires when the
  declaration contradicts reality: the repository is public, or
  `allow_auto_merge` is `true` (the `rulesets` domain reports it when a live
  default-branch ruleset exists). Remove the topic after upgrading the plan.
  The declaration is read from the same REST object (`.topics`, `.private`) —
  no extra fetch, and CI (`GITHUB_TOKEN`) sees the same value.
- `auto-merge-disabled` / `dependabot-security-updates-enabled`
  (`docs/adr/568-renovate-automerge-shared-preset.md` D2/D5b) — same REST
  object as the two squash fields above (`.allow_auto_merge`,
  `.security_and_analysis.dependabot_security_updates.status`), no extra
  fetch. Automerge safety depends on GitHub-native auto-merge being
  enabled (D2); Dependabot's own fix-PR generation must stay off so
  Renovate's `vulnerabilityAlerts` is the single fix-PR channel for a
  given advisory (D5b). Same fail-open-to-drift convention as the squash
  fields.

  **Reading the token name.** `dependabot-security-updates-enabled` means
  "Dependabot's fix-PR generation is *enabled*" — that is the drift. It was
  misread as "should be enabled" in #678's original text (2026-10-01), which
  then described the fix as turning them on. The fix is to turn them **off**:
  `gh api -X DELETE repos/OWNER/REPO/automated-security-fixes` (or
  `apply-repo-settings.sh`, which also re-applies the merge settings and sets
  `has_wiki`/`has_projects` to false — prefer the single call when only this token
  drifted). Dependabot *alerts* stay on; they feed Renovate's
  `vulnerabilityAlerts`. Turn the fix-PR generation off only where Renovate is
  actually running (the `renovate` domain reports neither
  `renovate-dashboard-missing` nor `renovate-config-missing`) or the repository
  has nothing for Renovate to update (`not-applicable`); otherwise a vulnerable
  dependency would have no fix-PR channel at all.

  **Private repositories.** The repo object omits `security_and_analysis` for
  private repositories (GitHub returns it for public ones and for private ones
  that have the paid code-scanning add-on), so the status was always absent and the token stayed
  drifted after the setting was switched off (#678, 2026-10-05). When absent,
  `fetch_repo_settings` asks `GET repos/OWNER/REPO/automated-security-fixes`
  (`{"enabled": bool}`) and folds it in; if that is unreadable too, the repository
  is still reported drifted.

### titles (ADR-0031)

Presence-detection for the PR-title commit-message contract's enforcement
mechanism — **not** a re-check of any individual open PR's title. That
distinction matters: the client guard (`crates/pr-title-guard`) and the required check (`.github/workflows/
pr-title.yml`) already judge individual titles; if this domain re-judged
them too, a repository could show `drifted` here while every open PR is
green, or vice versa, with no way to tell which layer to trust
(`docs/agents/pr-title-contract.md`).

Three checks, all informational about whether the *mechanism* exists and
actually works:

- `pr-title-workflow-missing` — no `.github/workflows/pr-title.yml` caller
  workflow (checked by filename against the same `workflowsDir` GraphQL
  data the `renovate` domain reads, not by content — every repository is
  expected to name its caller `pr-title.yml` per the Stage 5 rollout
  template).
- `pr-title-check-not-required` — the active default-branch ruleset's
  `required_status_checks` does not include the context this domain
  accepts (reuses `default_branch_rulesets()`, the same helper the
  `rulesets` domain uses). **Exact match only, as of the 2026-09-26
  Amendment**: `"PR title"` (dotfiles' own self-applied job) or
  `"PR Title / PR title"` (every other repository's workflow_call-connected
  form — the caller template pins `name: PR Title` on its job, so this is
  always the exact string). An earlier version of this check accepted any
  context ending in `" / PR title"`, which is how #337's rollout seeded a
  context that could never be satisfied (the caller template had no job
  `name:` at the time, so the actual check name was `"check / PR title"`,
  which also happened to satisfy the loose suffix match) without being
  caught for 15 repositories.
- `pr-title-context-mismatch` — the required context registered on the
  ruleset does not match the job name the latest `pr-title.yml` run
  actually reported (`fetch_latest_pr_title_job_names()`, a REST call to
  `actions/workflows/pr-title.yml/runs` + `actions/runs/{id}/jobs`, only
  made when a caller workflow was found). This is the ground-truth check
  that would have caught #337's mismatch directly, instead of relying on
  the (looser, now-tightened) string convention above. A repository whose
  `pr-title.yml` has never run (`[]`) is not flagged — there is no ground
  truth yet, and `pr-title-workflow-missing`/`pr-title-check-not-required`
  already cover that case.

Repositories with no `.github/workflows` at all are `not-applicable` —
there is no CI to register a required check against, the same convention
`renovate` uses.

`.github/actions/pr-title` (the composite action that `pr-title.yml` calls) also
carries its own runtime self-check (`rulesets-context-check` in
`crates/pr-contract-check`, ADR-503 — a generalization of the
PR-title-only check this domain historically covered) as a required check
step, independent of this (manually run) audit domain: it compares the
caller repository's declared and live `required_status_checks` contexts
against job names actually reported by the PR's head commit, so a
mismatch fails CI immediately instead of only showing up the next time
someone runs `github-audit titles`/`rulesets` by hand.

### renovate

Reports Renovate config presence for every repository that has at least one
`.github/workflows/` file. Renovate's `github-actions` manager updates the
`uses:` references in those workflows, so a repository with no language
manifest (KiCad, exam prep, config-only, Typst) is covered too. A repository
with no workflow is reported as `not-applicable`, a fourth verdict alongside
`ok`/`drifted`/`exempt` — excluded from applicability, not silently judged
and passed.

Applicability used to require a language manifest (`Cargo.toml`,
`package.json`, `pyproject.toml`, `go.mod`, `flake.nix`, or Typst as the
primary language) as well. A repository whose only dependencies are Actions
therefore stayed `not-applicable` and fell outside ADR-568 D4's rollout of
the shared policy, so its Actions major updates waited for a human
(ADR-568 Amendment 2026-10-23, "audit applicability"). `flake.nix` stays
relevant on the Renovate side: its `nix` manager
(<https://docs.renovatebot.com/modules/manager/nix/>, beta, opt-in via
`{"nix": {"enabled": true}}`) updates `flake.lock` inputs (#3).

Mend App installation status (which repositories the App's *repository
access* is scoped to) is still not checked directly — GitHub's REST API
does not expose it deterministically for a user's own OAuth token
(`/user/installations` needs a user-to-server token and returns 403
otherwise, confirmed 2026-09-25). As of ADR-568 D5 the App's access is
account-wide ("All repositories"), documented as the runbook in
`config/agents/skills/repo-governance-common/reference/renovate-app.md`.
Since #465 (2026-09-25), the domain detects a proxy signal for the case
where the App has not (yet) run on a repository: when config is present,
`dependencyDashboard` is not explicitly disabled in it, and no open Issue
titled by Renovate's Dependency Dashboard feature exists
via a GraphQL `filterBy: {createdBy: ...}` query), the domain reports `drifted:
renovate-dashboard-missing`. This is not gated by Renovate's `schedule`
option — Renovate's `ensureDependencyDashboard()`
(`lib/workers/repository/index.ts`,
<https://github.com/renovatebot/renovate>, confirmed 2026-09-25) runs
unconditionally at the end of every repository run regardless of
`schedule`, so a repository whose config has landed and whose App access
is correctly scoped gets a Dashboard Issue within its next run
(observed same-day to 2-day latency across this account's other
repositories) — a first run simply not having happened yet is now the
dominant remaining explanation for one never appearing (with the App
account-wide, an install-scope gap is no longer the default assumption).

When a complete snapshot contains the owned `renovate` App, the Dashboard
author is derived from its observed slug (`<slug>[bot]`) and the domain
also reports `renovate-app-not-installed` for a repository absent from the
personal account's observed installation. Other organizations' installations
are not treated as personal targets. Before that snapshot exists, the author
remains `renovate[bot]` and installation is not judged. Snapshot API failures
stop the snapshot update rather than turn a failed page into an empty list.
The self-hosted App has not yet been registered or verified in operation.

Since ADR-568 D4 (2026-09-29), the domain also reports `drifted:
renovate-policy-preset-missing` when config is present but its `extends`
array does not contain the exact, unpinned shared-preset reference
(`github>tarotene/dotfiles//renovate/policy` by default, overridable via
`GITHUB_AUDIT_RENOVATE_POLICY_PRESET`). The check first tries a structured
array-membership test on the parsed JSON, then falls back to a fixed-string search for
the ref wrapped in its own JSON string quotes (`"<ref>"`) so a JSON5/JSONC
config with comments still matches — deliberately not a bare substring
search, since the pin-free ref is itself a prefix of any `#tag`-pinned
variant of it, and D4 requires the reference to stay unpinned (floating on
the preset's default branch). Both `renovate-dashboard-missing` and
`renovate-policy-preset-missing` can be reported together.

### lifecycle (#275, ADR-0023)

Different in kind from the other six domains: they check for governance
*drift* (a repository not matching a required declared state); this one
scores *dormancy* — whether a repository's activity looks like it has
stopped — and surfaces a candidate list, never a pass/fail judgement.
`docs/repo-lifecycle.md` already defines the triage criteria (Maintain /
Archive / Delete) and the deprecate-then-archive checklist; this domain
feeds that human decision with signals it previously had no way to
collect except a manual survey (a `grill-me` round every few months,
2026-09's covering 32 repositories across 3 parallel agents). The 2026-09
decision (`#261`) was to add this as a **deterministic** node — no LLM —
mirroring the other six domains, with the explicit non-scope that the
final Maintain/Archive/Delete call stays a human decision.

Four signals, all derived from data github-audit already fetches for
other domains (`list_repos_meta`'s `pushedAt`, the shared GraphQL batch
extended with `releases`/`issues`, and one lazy REST call to the Actions
API — the same "only fetch when the domain is actually judged" pattern
`settings` uses for squash-commit-title/message):

- **Days since last push** — always counted (`pushedAt` is always
  present).
- **Days since the latest tagged release** — counted only if a release
  exists at all. A repository that has never done a tagged release (this
  repo included — ADR-0004: "no semver releases") is not penalized for
  something it never opted into; the signal is simply absent for it.
- **Days since the most recently updated open issue** — counted only if
  at least one open issue exists. Zero open issues is not evidence of
  dormancy (it can just as easily mean nothing is currently broken).
- **CI presence and latest-run outcome** — `ci-absent` if the repository
  has no `.github/workflows` at all; `ci-failing` if it does but the most
  recently completed run's conclusion is `failure`. These are mutually
  exclusive (a repository with no CI cannot also be failing it).

Each triggered signal is a token in `missing` (`stale-push:<n>d`,
`stale-release:<n>d`, `stale-issues:<n>d`, `ci-absent`/`ci-failing`) and
contributes to an integer `score`. Thresholds
(`LIFECYCLE_STALE_PUSH_DAYS_WARN`/`_HIGH`, `LIFECYCLE_STALE_RELEASE_DAYS`,
`LIFECYCLE_STALE_ISSUE_DAYS`, `LIFECYCLE_CANDIDATE_SCORE_THRESHOLD` in
`crates/github-audit/src/domains/lifecycle.rs`) are deliberately simple constants, not a tuned model, so a human
reading a candidate list can reconstruct exactly why a repository scored
the way it did.

`score >= LIFECYCLE_CANDIDATE_SCORE_THRESHOLD` reports
`verdict: dormancy-candidate` — a **fifth** verdict value, alongside
`ok`/`drifted`/`exempt`/`not-applicable`/`ungoverned`, and the only one of
them `any_drift()` explicitly excludes from its pass/fail computation. A
dormant repository is not wrong the way a missing `README.md` is wrong;
treating it as a run-failing condition would make `github-audit`'s exit
code (and `github-audit-triage`'s "propose a fix PR" flow) misfire on a
repository whose correct next action might be "leave it alone, it's
finished" rather than any code change.

### releaser

Detects drift in the releaser GitHub App's secret wiring for repositories
that claim the releaser App. A repository is a claim when it has a
`release-plz.yml` or `release-please.yml` caller workflow, **or** any
workflow whose `actions/create-github-app-token` step reads a
`RELEASE*`-named credential (`secrets.RELEASE_APP_PRIVATE_KEY`,
`vars.RELEASE_APP_ID`, ...) — the content is read from the same
`workflowsDir` GraphQL data the `renovate`/`titles` domains read, so a
release workflow named `release-pr.yml` or `release.yml` is no longer
missed (#613, ADR-436 Amendment 2026-10-01). A step that mints a token
for some other App (no `RELEASE*` name) is not a claim. Repositories with
no claim are `not-applicable`, the same convention `renovate`/`titles` use.

Background: a `grill-me` session (2026-09-24) found that the releaser App
had been created **per repository** (`config/agents/skills/
repo-governance/rust/reference/manual-steps.md` used to name it
`<REPO>-release-plz` and install it on that repository only), producing 4
separate Apps on the personal account. The decision was to consolidate to
**one** App (a bot identity is a permission set, not a per-repository
resource — `actions/create-github-app-token` already scopes the minted
token to the current repository when `owner`/`repositories` are omitted,
so per-repo Apps bought no additional blast-radius containment over a
single shared App). No file in this repository lists which repositories
that App is installed on or holds its private key — see the next
paragraph for why.

Workflow-content verdict (#613):

- `releaser-workflow-refs-nonstandard` — a claiming workflow reads a
  `RELEASE*`-named credential outside the canonical set (for example a
  repo variable `vars.RELEASE_APP_ID`, or a `secrets.RELEASE_APP_PRIVATE_KEY`
  that predates the `RELEASER_APP_*` unification). It is reported even when
  the `RELEASER_APP_*` repo secrets exist, because the workflow does not
  actually use them.

Release-run verdict (#673):

- `releaser-release-failing` — the latest completed run of the repository's
  `release-plz.yml` / `release-please.yml` concluded `failure`. The
  `lifecycle` domain's `ci-failing` signal cannot see this: it looks only at
  the single most recently completed run across *all* workflows, so a
  succeeding `CI` run hides a failing release run (the #659 incident: a
  release job failed for two days while `CI` kept passing). It is reported
  even when the `RELEASER_APP_*` secrets exist, and it is added to any other
  releaser finding rather than replacing it. A repository with no completed
  release run (or an unreadable one) is not flagged.

Secret-presence verdicts:

- `releaser-app-secrets-missing` — neither `RELEASER_APP_CLIENT_ID` nor
  `RELEASER_APP_PRIVATE_KEY` (or only one of the pair) is set as a repo
  secret.
- `releaser-app-id-deprecated` — the repository still carries the numeric
  `RELEASER_APP_ID` (the value `actions/create-github-app-token`'s
  deprecated `app-id` input took) next to `RELEASER_APP_PRIVATE_KEY`, but
  no `RELEASER_APP_CLIENT_ID` yet (#615). Not yet migrated, as opposed to
  missing.
- `releaser-app-id-leftover` (`advisory`) — a complete
  `RELEASER_APP_CLIENT_ID`/`RELEASER_APP_PRIVATE_KEY` pair is set, but the
  old `RELEASER_APP_ID` secret is still there (#633). Advisory, not
  drifted: until the repo's migration PR merges, its workflow may still
  read the old name. It surfaces a forgotten deletion that `ok` used to
  hide.
- `releaser-secret-name-legacy` — the repository still carries a complete
  pre-consolidation pair under the old tool-specific names
  (`RELEASE_PLZ_APP_ID`/`RELEASE_PLZ_APP_PRIVATE_KEY` for the rust
  skill, or `RELEASE_PLEASE_APP_ID`/`RELEASE_PLEASE_APP_PRIVATE_KEY` for
  the astro skill) instead of the tool-neutral `RELEASER_APP_*` pair.

**Install-state verdicts (ADR-436 Amendment 2026-09-30)**: the domain
originally deliberately skipped install-state detection, reasoning that a
missing install fails loudly on the next release-triggering push
(`actions/create-github-app-token` cannot mint a token for a repository
the App isn't installed on) and duplicating that here would just be a
second, slower way to learn the same thing. That reasoning held only while
install state was expensive to observe. `github-app-snapshot`
(ADR-590) now writes `$XDG_STATE_HOME/github-audit/app-snapshot.json` —
the releaser App's live `GET /app/installations` result, JWT-authenticated,
no repo-by-repo REST cost — so `github-audit` reads it lazily (one file
read for the whole run, not a per-repo call) and reports:

- `releaser-app-not-installed` — a release workflow exists, secrets are
  present, but the snapshot's install-target list doesn't include this
  repository (`drifted`).
- `releaser-app-installed-unclaimed` — the snapshot's install-target list
  *does* include this repository, but it has no release workflow at all
  (`advisory` — an info-level verdict, excluded from `any_drift()`; an
  over-grant worth a look, not a broken state to fail the run over).

If `app-snapshot.json` doesn't exist yet (`github-app-snapshot` never run,
or its Bitwarden Secrets Manager machine account not yet configured —
`docs/github-app-snapshot.md`), both verdicts above are silently skipped
and the domain falls back to its original secret-only judgement. This
domain still requires no secret of its own (ADR-436 D4) — it only ever
reads a file another script already wrote.

There is also no repository-listing "registry" file for this domain to
read against — unlike the naming domain's closed vocabularies, the
applicable-repository set here is derived purely from `workflowsDir`
(dynamic, per the "Why this lives in dotfiles" scoping above), not from a
static list. A prior decision (`docs/adr/0025-update-own-tools-local-
registry.md`) already rejected statically enumerating repository names in
this PUBLIC repository for a structurally identical reason: doing so would
itself leak which private repositories exist. The App's *registration*
(permissions/events) has its own separate account-level drift check —
`github-app-registry-check`, below.

Setup and rotation live in `docs/github-app-snapshot.md` (Manifest flow,
secret distribution, rotation) and `config/agents/skills/
repo-governance-common/reference/releaser-app.md` (per-repo install
checklist), referenced by every `repo-governance` profile that ships a
releaser workflow template.

### routines

Detects Claude Code routine (scheduled cloud agent) declarations
(`.claude/routines/*.json`, `docs/claude/claude-routines.md`) that the
weekly self-audit routine's `sources` list doesn't cover — the same
declaration-visible-but-unreconciled gap the `rulesets` domain's
`rulesets-declaration-missing`/drift findings close for required status
checks, but for routines instead (ADR-519).

A repository is `not-applicable` unless its `.claude/routines/` directory
contains at least one `*.json` entry (checked via the same shared
`routinesDir` GraphQL field the other file-existence domains use — no
extra API call). For repositories that do declare a routine, the domain
checks whether `<owner>/<repo>` appears in the self-audit routine's
declared `sources` (a necessarily private list — the auditor's own
declaration lives in a private person-state repository, `docs/claude/
claude-routines.md`). Absent from `sources` means the weekly auditor never
clones this repository, so its declaration silently never gets
reconciled — reported as `routines-sources-missing`.

Same PUBLIC/PRIVATE `.tsv` pair shape as the naming domain's closed
vocabularies (`config/github-audit/routines-auditor-sources.tsv`, repo-
tracked but in practice always empty since dotfiles itself never declares
a routine, plus a `routines-auditor-sources.local.tsv` sibling that is
never committed). This domain deliberately does **not** re-derive the
declaration ⇄ live comparison itself — that is `routines-plan.sh`'s job,
run by the auditor routine, not this cross-repo audit (same "audit stays
read-only, doesn't re-check what another mechanism already checks"
boundary `titles` draws between enforcement presence and individual PR
conformance).

**Cloud reach is not audited here.** Claude's cloud sandbox reaches a
repository through the Claude GitHub App's install list or a `/web-setup`
token, neither of which this domain can read (ADR-590 Amendment
2026-10-01). An earlier design that probed a fine-grained PAT was withdrawn:
`/web-setup` does not accept fine-grained PATs, and `permissions.push` on a
public repository reports the owner's role, not the token's.

### workflows

Detects drift from the CI workflow naming basis established by a
`/grill-me` session (`docs/adr/591-ci-workflow-naming.md`). Unlike
`titles`/`renovate`/`rulesets`, a repository with **no** `.github/
workflows` at all is `drifted` here, not `not-applicable` — every
repository should eventually carry a `ci.yml` (`ci-yml-missing`).

Checks (via the shared `workflowsDir` GraphQL field, plus two new blob-text
fields — `declCi`/`declPrTitle`, the `ci.yml`/`pr-title.yml` contents at
`HEAD`):

- **Filenames**: every `.github/workflows/*` entry must end in `.yml`
  (`file-not-yml`) and be kebab-case (`file-not-kebab`).
- **`ci-passed` aggregate job**: `ci.yml` must have a job whose id is
  `ci-passed`, and every other job in the file must appear in that job's
  `needs:` array (`ci-passed-job-missing`, `ci-passed-needs-missing`,
  `ci-passed-needs-incomplete:<job-id>`) — GitHub has no `needs: *`, so
  this coverage is not otherwise checkable at the platform level.
- **`ci-passed` shape** (ADR-1005 D6): when `ci.yml` has at least one gate job
  (a job other than `ci-passed`), the `ci-passed` job must carry an `if:`
  containing `always()` (`ci-passed-not-always`) and a failure-check
  expression — a non-comment line with both `needs.*.result` and `failure`
  (`ci-passed-failure-step-missing`). Without the second, a failing gate job
  leaves `CI passed` green and the required check never blocks. Shared
  with the per-PR `workflow-naming-check` (same `judge_workflows`).
- **No gate jobs** (`ci-gate-empty`, ADR-1005 D7): `ci.yml` has `ci-passed`
  and nothing else. **Audit only** — not in `judge_workflows`, because a
  required per-PR check would block every PR of a repository that has not
  added its first gate job yet. Reported like `ci-absent`: triage chooses
  {add a gate job / guidance Issue / exempt}, using the criteria in
  ADR-1005 D1 (a job belongs in `ci.yml` only if a failing main would break
  an invariant of main, and it is not flaky, not dependent on external state
  or a shared queue, and not over 10 minutes at p75).
- **Workflows outside `ci.yml`** (ADR-1005 D3, D4; audit only — read from the
  same `workflowsDir` blobs plus one REST call per repository with CI):
  - `advisory-workflow-no-push:<file>` — a workflow other than `ci.yml` /
    `pr-title.yml` runs on `pull_request` (`types` omitted, or including
    `opened`/`synchronize`) but never on the default branch (no `push` whose
    `branches` matches it, no `schedule`; `tags`-only `push` does not count),
    so D4 has nothing to read for it. A workflow that uses a PR's context
    (`github.event.pull_request`, `github.event.number`, `gh pr `) is skipped:
    previews, plan comments and PR-body link checks cannot run on a push. The
    first real scan (2026-10-25, 24 repositories) found 5 such workflows and
    would have flagged all 5 without this exclusion. Being outside `ci.yml` is
    not itself a finding. The `on:` block is read line by line
    (`parse_triggers`), like `ci.yml`.
  - `default-branch-run-failed:<file>` — the latest completed run of that
    workflow on the default branch concluded `failure`. One REST call
    (`/actions/runs?branch=<default>&status=completed`, latest run per
    workflow); dynamic workflows with no file in `.github/workflows/`
    (`dependabot-updates`, `pages-build-deployment`) and workflows whose file
    was deleted are not reported. Unlike `annotations`, which reads warnings and
    leaves failures to CI itself, this reads the failure of a workflow that is
    not required and so cannot block a PR.
- **`name:` presence and casing**: both the workflow-level `name:` and
  every job's `name:` must be present (`workflow-name-missing`,
  `job-name-missing:<job-id>`) and must not start with a lowercase ASCII
  letter (`workflow-name-lowercase`, `job-name-lowercase:<job-id>`).
- **`quality.json` required_status_checks canonical match**
  (`quality-json-not-canonical`): compared against the single source of
  truth — this repository's own `config/agents/skills/repo-governance-
  common/templates/.github/rulesets/quality.json`, read from disk at
  audit time, not a hardcoded duplicate (ADR-0035 単一正本 > 複写+同期).
  A repository with no `quality.json` at all is not double-reported here
  — that is the `rulesets` domain's `rulesets-declaration-missing`.
- **Legacy reusable-workflow call** (`legacy-reusable-pr-title-call`): a
  still-live `uses: tarotene/dotfiles/.github/workflows/pr-title.yml@`
  in `pr-title.yml`, superseded by the composite-action caller form.

`ci.yml`'s job structure is parsed with a line-based scan (`parse_ci_yaml`,
a port of the bash version's `awk` scan; 2-space
indent, `jobs:` last in the file — the shape this repository's own
templates control), not a general YAML parser: no existing script in this
repository's `rulesets`/`github-audit` family depends on `yq`, and a
general structural YAML parser would do more work than this narrowly-
scoped check needs (ADR-543 Q1 — existing means checked first).

### docs (ADR-640)

Detects repositories that should build their stack-standard API docs in CI
but do not. Applicability is decided by a **closed manifest → tool table**
(`DOCS_STACK_ACTIONS` in `crates/github-audit/src/domains/docs.rs` is its
single source; ADR-640
D3), not by the repository's primary language:

| Manifest at the repo root | Stack | Composite action |
|---|---|---|
| `Cargo.toml` | `rust` | `docs-rust` |
| `pyproject.toml` | `python` | `docs-python` |
| `package.json` declaring `exports` / `main` / `types` | `typescript` | `docs-typescript` |

A repository that matches no row is `not-applicable` (Astro sites, Nix,
Go, Typst, GAS, config-only repos) — never drift. An unparseable
`package.json` is also treated as non-library: a false negative is
preferable to flagging an app or a site as missing API docs. Adding a stack
means adding a row, the `.github/actions/docs-<stack>` action, and a
`docs_stacks_for()` detection arm.

Checks (via the shared `cargoToml` / `pyprojectToml` / `packageJson` /
`declCi` GraphQL fields — `packageJson` now also fetches its `text`):

- **`docs-absent:<stack>`**: `ci.yml` has no `uses:` of
  `tarotene/dotfiles/.github/actions/docs-<stack>@main`. A repository with no
  `ci.yml` at all is reported the same way (the `workflows` domain reports
  `ci-yml-missing` separately). `tarotene/dotfiles` itself applies its own copy
  by relative path (`./.github/actions/docs-<stack>`), so a PR that changes
  the action is checked by that same PR.
- **`docs-wrong-ref:<stack>`**: the action is called but not at `@main`
  (ADR-640 D2 — the strict criteria live in one place and change for every
  repository at once).
- **`private-pages-enabled`**: a `PRIVATE` repository has GitHub Pages
  enabled. On a personal account a private repository's Pages site is
  public, so this is a disclosure risk regardless of stack (ADR-640 D7). The
  REST `has_pages` field is fetched only for `PRIVATE` repositories, so other
  repositories never pay the extra call.

That the docs job is in `ci-passed.needs` is **not** judged here — the
`workflows` domain already requires every `ci.yml` job to appear there
(ADR-591 D1), and duplicating that check would give two sources of truth.

### annotations (ADR-961, opt-in)

Reads the `warning` annotations of the latest completed run of every
workflow on the default branch, across every job of that run. The warnings
this finds — a Node.js 20 deprecation, a cache that finds no dependency file
or whose service answered 400 — appear only in a run's annotations: a
workflow lint cannot see them, because they come from the runner or from a
configuration that disagrees with the repository's contents, and GitHub has
no setting that turns a warning into a failure.

**Opt-in.** It runs only when named (`github-audit annotations`), is not in
`Domain::ALL`, and exists in the Rust version only (the
bash version it was added beside has since been deleted). Every job of every
latest run is read (runs → jobs → annotations, about 1 + W + W×J REST calls per
repository with CI), so a whole-account run takes minutes (3.5 minutes for 24
repositories, 2026-10-23) and is kept out of the default run.

- **`missing=<kind>@<workflow>/<job>`**, sorted and de-duplicated. `kind`:
  `node20-deprecated:<actions>` (the action refs the runner names, joined by
  `+`; a SHA ref is cut to 12 characters), `cache-dependency-file-not-found`
  (setup-go / setup-python / setup-uv found no dependency file),
  `cache-restore-failed`, `cache-save-failed`, or `other:<first 60
  characters>`. Whitespace becomes `-` and `,` becomes `;` so the token
  survives the `missing=` list.
- **Only the default branch.** A run on a pull-request branch is not read: a
  warning that exists only there (for example a stale `PR title` job) is
  fixed or merged away by then.
- **Only `warning`.** `failure` is a red run, which CI reports by itself;
  `notice` is informational.
- `not-applicable` for a repository with no `.github/workflows`. No
  completed run, or a failed fetch, reads as `ok` (an empty fetch is not
  evidence of a warning, and not evidence of a clean run either — read it as
  "nothing observed").
- One page (100) of runs, jobs, and annotations. A repository past that
  loses the 101st onward.

Where a finding is fixed: `node20-deprecated` clears when Renovate merges the
Actions major bump (ADR-568 Amendment 2026-10-23); a cache kind is a
repository's own workflow (`cache: false`, or a `cache-dependency-glob` that
names a file that exists).

### gate-health (ADR-1005 D5, opt-in)

Reads the job history of `ci.yml` and reports the two exclusion conditions of
ADR-1005 D1 ② that a machine can measure. Whether a job guards an invariant of
`main` (D1 ①) and whether it depends on external state are judgements about
what the job means; they are made by a person reading the criteria, not here.

**Opt-in.** It runs only when named (`github-audit gate-health`) and is not in
`Domain::ALL`: it reads the job list of each of the latest 20 completed `ci.yml`
runs of pull requests into the default branch (1 + 20 REST calls per
repository with a `ci.yml`), the same cost class as `annotations`.

- **`gate-job-slow:<job>`**: the p75 (nearest-rank) of the successful runs'
  duration of that job exceeds 600 s (ADR-1005 D2). A job with fewer than 3
  successful samples is not judged. Failed, cancelled and skipped runs and runs
  with no start/end time are not counted. A matrix job is reported under its
  expanded name (`Build vega`).
- **`gate-job-flaky:<job>`**: on the same head SHA, the same job concluded both
  `failure` and `success` (a re-run passed). Jobs are read with `filter=all`,
  so the earlier attempts of a re-run are included.
- Runs whose base is not the default branch (the middle of a stacked PR) are not
  read; neither are `push` runs.
- Tokens are sorted and de-duplicated; whitespace becomes `-` and `,` becomes `;`.
- `not-applicable` for a repository with no `ci.yml`. No run, or a failed fetch,
  reads as `ok` ("nothing observed"). One page (50) of runs is requested, of which
  the latest 20 for the default branch are read.

Where a finding is fixed: a slow job is split or moved outside `ci.yml` (D1 ②);
a flaky job is fixed at its cause, or moved outside `ci.yml` until it is.

## Account-level: `github-app-registry-check` (ADR-436 Amendment 2026-09-30)

A sibling command (Rust, `crates/github-app-registry-check`; it calls no
`github-audit` function, so it does not depend on that crate — #414), not a
`github-audit` domain — an owned App's
*registration* (permissions/events) is an account-level fact with no
repository to attach a `repo x domain` finding to, unlike everything
above. It compares each `config/github-app-manifests/<name>.json`
declaration (ADR-590 D2) against `app-snapshot.json`'s matching entry and
reports, per App:

- `app-snapshot-missing` — no `app-snapshot.json` exists at all (run
  `github-app-snapshot` first).
- `app-registry-missing-in-snapshot` — the manifest's declared App name
  has no matching entry in the snapshot (its Secrets Manager `ID`/`PEM`
  secrets aren't configured yet, so `github-app-snapshot` skipped it).
- `app-registry-permissions-drift` / `app-registry-events-drift` — the
  live `permissions`/`events` no longer match the Manifest.

It cannot auto-repair drift it finds — GitHub's REST API has no endpoint
to modify an existing App's permissions/events (`docs/github-app-
snapshot.md`), only the creation-time Manifest flow.

```console
$ github-app-registry-check
app=tarotene-releaser verdict=ok
total: 1 app(s), ok=1 drifted=0
```

## Usage

`github-audit --version` (and `hms --version`) print the dotfiles commit of the
home-manager generation that installed the binary (#807), e.g.
`github-audit 0.1.0 (generation <commit>)`. Compare it with `origin/main` before
trusting a verdict: a stale binary once reported drift that ADR-792's
`plan-free-private` declaration had already resolved. The commit comes from the
one-line `~/.local/share/dotfiles/rev` that `mkHome` (flake.nix) writes into each
generation, read at run time rather than compiled in, so a documentation-only
commit does not rebuild the Rust workspace. `--version` is deliberately absent
from `--help`: the bash and Rust help texts must stay byte-identical (the
differential test). A `hms .` apply (a path input) has no commit, so it prints
`generation unknown (path input, no commit)`.

```console
$ github-audit
verdict=ok domain=rulesets repo=telepath
verdict=drifted domain=charters repo=<private-repo> missing=readme-schema-incomplete-or-out-of-order,litmus-not-migrated
verdict=drifted domain=naming repo=<private-repo> missing=class-undeclared
total: 170 finding(s) across 34 repo(s)
  ok=18
  drifted=100
  ungoverned=16
  exempt=2
  not-applicable=34
  dormancy-candidate=3
```

(Illustrative, not a literal transcript — see
[Private-repository specifics](#private-repository-specifics).)

Run a subset of domains: `github-audit naming settings`. Run every personal owner:
`github-audit --all-owners` (see below). Exit status is
`1` if any non-exempt/non-not-applicable finding is not `ok`, `0`
otherwise. `--json` prints the findings as a JSON array (one object per
repository, with a `domains` map) instead of the table. A ledger snapshot
(`{generated_at, repos: [...]}`) is always written to
`$XDG_STATE_HOME/github-audit/ledger.json`
(`GITHUB_AUDIT_STATE_DIR` overrides the directory).

### Running against another owner (#533)

`GITHUB_AUDIT_OWNER` already accepts any owner, but the default `gh repo
list --limit 500` truncates a large org (e.g. a company org with 1000+
repos), and there is no way to narrow the result to only the repos this
account administers. Two env vars close both gaps:

```console
$ GITHUB_AUDIT_OWNER=<other-org> GITHUB_AUDIT_VIEWER_PERMISSION=ADMIN \
    GITHUB_AUDIT_REPO_LIMIT=2000 github-audit
```

`GITHUB_AUDIT_VIEWER_PERMISSION` filters the repo list to a single
`viewerPermission` value (`ADMIN`/`WRITE`/`READ`/`TRIAGE`/`MAINTAIN`,
per `gh repo list --json viewerPermission`) before any domain runs.
`GITHUB_AUDIT_REPO_LIMIT` raises `gh repo list`'s own `--limit` (default
`500`) — `gh` paginates internally up to that limit, so no wrapper script
is needed just to page through more repos.

### Every personal owner at once: `--all-owners`

The personal account is not the only personal owner: the personal organizations
hold repositories too, and a single-owner run never looked at them (a first audit on
2026-12-03 found two organizations with three repositories, all drifted).
`github-audit --all-owners` audits every owner of the **same side as this machine's
contract** in the owners table (`~/.config/dotfiles/github-owners.toml`; the table and
its reader `repo-scope` are the single source, so no owner list is copied into this
tool's configuration, ADR-1830). On a personal machine a company-side owner never
enters, so the rule that a personal contract does not read company-side private
repositories (`docs/agents/repo-scope-guard.md`) stays intact.

- Only repositories the account administers (`viewerPermission` `ADMIN`) are judged
  unless `GITHUB_AUDIT_VIEWER_PERMISSION` says otherwise, so a repository someone else
  owns on a listed owner is never counted. Forks are left out as before (`--source`).
- It cannot be combined with `GITHUB_AUDIT_OWNER` (exit 2), and a machine without the
  table does not carry the side rule, so `--all-owners` is refused there (exit 2).
- `--json` and the ledger carry `owner` on every repository (also in a single-owner
  run), and the key of a finding is `owner` + `repo`: `.github` exists under more than
  one owner. The human report writes `repo=<owner>/<repo>` only when more than one
  owner is present.
- The owner is the lowercase login from the table. The releaser install check compares
  `owner/repo` against the App snapshot without folding case, so an owner whose login
  has capitals may be reported `releaser-app-not-installed` until the snapshot is
  matched (the Renovate check folds case).

### Exempting a repository

```
# repo<TAB>domain-or-*<TAB>exempt
example-coursework-repo	*	exempt
example-paper-repo	rulesets	exempt
example-org/shared-name	naming	exempt
```

in `$XDG_CONFIG_HOME/github-audit/overrides.tsv`
(`GITHUB_AUDIT_OVERRIDES_FILE` overrides the path). `*` exempts every
domain; a specific domain name exempts only that one. An exempt
repository/domain pair is reported as `exempt` and is never judged.

The first column is either `<repo>` (the repository of that name under **every** owner,
which is what a name such as `.github` needs) or `<owner>/<repo>` (that owner's
repository only; the owner is matched without regard to case). Existing bare lines keep
their meaning. A separate overrides file per organization is no longer needed.

## Scope

In scope: read-only inventory + drift detection across the nine domains
above. Out of scope, tracked for a follow-up (wrap-up inbox / #153):

- **Applying** a fix to a drifted/ungoverned repository — that's the
  `github-audit-triage` skill's job (decision loop: this audit → triage
  → human GO → applied → re-audit, ADR-0015), or the relevant
  `repo-governance` skill for settings/renovate/ruleset application.
- A "new repository created → baseline auto-applied" hook (#153).
- Scheduled/periodic execution (a systemd user timer, mirroring
  `git-audit-worktrees` — `docs/worktree-lifecycle.md`). This is a manual
  command today.
- Judging litmus-test or Scope-text *quality* — a present-but-weak litmus
  test still passes charters. Catching that is a human review problem
  (the `repo-charter` skill's interview step).
- The full-repository (every markdown file, not just README/CONTRIBUTING)
  language-mixing check — that's each repository's own per-repo CI
  (seeded by the `repo-governance` skill templates).

As of the ADR-0016 schema change, every owned repository reports
`drifted` under `charters` again — expected re-initialization, not a bug.
Adoption is incremental via `github-audit-triage`, repository by
repository.

## Private-repository specifics

Which repositories were found drifted, and any one repository's own
follow-up on its own issue tracker, are intentionally omitted from this
document — see `docs/agents/public-publish-guard.md` for why dotfiles
never names private/company repositories in its own tree.

## Library API (ライブラリ API)

`crates/github-audit` is a library first (#414): every judgement and fetch
the bash version exposed as a sourceable function is a `pub` Rust function
with typed inputs and outputs (ADR-0035 D1, a single source of truth). The
`settings` and `workflows` judgements themselves live in
`crates/pr-contract-check` (dependency-free, shared with the required checks that
other repositories run); the functions here build their inputs from the serde types. Inputs are the serde
types in `github_audit::model` (`RepoMeta` = one `gh repo list --json`
element, `RepoGql` = one repository's slice of the GraphQL batch with the
query's aliases as fields, `RepoRest` = the REST `repos/OWNER/REPO` fields
the judges read); every judge returns a `Finding` (`verdict`, `missing`,
and a per-domain `Detail`), whose `to_j()` is the exact JSON object the
bash version printed.

Where the bash version read a global (`OWNER`, `GH_BIN`, the `.tsv` paths,
`RENOVATE_POLICY_PRESET`, `WORKFLOWS_CANONICAL_QUALITY_FILE`,
`GITHUB_AUDIT_LIFECYCLE_NOW`), the Rust function takes it as a parameter —
`Config::from_env()` reads the same `GITHUB_AUDIT_*` variables, and a
caller that used to overwrite `OWNER` builds its own `Gh::new(bin, owner)`.

| bash function | Rust (`github_audit::…`) |
|---|---|
| globals (`OWNER`, `GH_BIN`, paths) | `Config::from_env()`, `Config::gh()`, `Gh::new(bin, owner)` |
| `list_repos_meta` | `Gh::list_repos_meta(limit, viewer_permission) -> Result<Vec<RepoMeta>, FetchError>` |
| `fetch_latest_run_conclusion` | `Gh::fetch_latest_run_conclusion(repo) -> String` |
| `fetch_latest_release_run_conclusion` | `Gh::fetch_latest_release_run_conclusion(repo, workflow_file) -> String` |
| `fetch_repo_settings` | `Gh::fetch_repo_settings(repo) -> RepoRest`; raw JSON: `Gh::fetch_repo_settings_raw(repo) -> serde_json::Value` |
| `fetch_repo_secrets` | `Gh::fetch_repo_secrets(repo) -> Vec<String>` |
| `fetch_run_job_names` | `Gh::fetch_run_job_names(repo, run_id) -> Vec<String>` |
| `fetch_latest_pr_title_job_names` | `Gh::fetch_latest_pr_title_job_names(repo) -> Vec<String>` |
| `fetch_head_sha_job_names` | `Gh::fetch_head_sha_job_names(repo, sha) -> Vec<String>` |
| `fetch_latest_pr_head_job_names` | `Gh::fetch_latest_pr_head_job_names(repo) -> Vec<String>` |
| `fetch_rulesets_list` / `fetch_ruleset_detail` | `Gh::fetch_rulesets_list(repo)` / `Gh::fetch_ruleset_detail(repo, id)` (`Option<String>`, raw) |
| `default_branch_rulesets` | `Gh::default_branch_rulesets(repo) -> Vec<serde_json::Value>` |
| `build_graphql_query` | `gh::build_graphql_query(owner, names) -> String` |
| `fetch_graphql_batch` | `Gh::fetch_graphql_batch(names) -> Result<HashMap<String, RepoGql>, FetchError>` |
| `read_overrides` / `read_tsv_col1` / `read_closed_set_json` / `is_exempt` | `vocab::read_overrides(path)` / `vocab::read_tsv_col1(path)` / `vocab::read_closed_set(file, Option<local_file>)` / `vocab::is_exempt(owner, repo, Domain, &overrides)` |
| `judge_rulesets` | `domains::rulesets::judge_rulesets(&Gh, repo, has_workflows, &RepoGql, &job_names)`; pure core `judge_rulesets_with(&rulesets, …)`; `required_contexts(&rulesets)` |
| `extract_purpose` / `first_sentence` / `normalize_text` / `strip_for_lang` / `count_cjk` / `is_cjk_present` / `doc_headings` | same names in `domains::charters` |
| `nav_doc_path_tokens` / `nav_doc_scan` | same names in `domains::navdoc` |
| `judge_charters` | `domains::charters::judge_charters(description, topics, &RepoGql)`; archived: `judge_charters_archived(description, topics, &RepoGql)` (the same result narrowed to `ARCHIVED_CHARTERS_TOKENS`) |
| `judge_naming` | `domains::naming::judge_naming(repo, &topics, created_at, &NamingVocab, description, is_archived)` |
| `judge_settings` | `domains::settings::judge_settings(&RepoMeta, &RepoRest)` |
| `judge_renovate` | `domains::renovate::judge_renovate(&RepoGql, primary_language, preset)` |
| `releaser_workflow_refs` / `judge_releaser` | `domains::releaser::releaser_workflow_refs(&RepoGql)`, `has_releaser_workflow(&RepoGql, &refs)`, `judge_releaser(&ReleaserInput)` |
| `judge_routines` | `domains::routines::judge_routines(owner, repo, &RepoGql, &sources)` |
| `judge_titles` | `domains::titles::judge_titles(&Gh, repo, &RepoGql, &run_jobs)`; pure core `judge_titles_with(&rulesets, …)` |
| `parse_ci_yaml` / `judge_workflows` | `domains::workflows::parse_ci_yaml(text) -> CiYaml`, `quality_status_checks(text)`, `judge_workflows(&RepoGql, canonical_quality_file)` |
| `docs_stacks_for` / `judge_docs` | `domains::docs::docs_stacks_for(&RepoGql)`, `judge_docs(repo, visibility, &RepoGql, &RepoRest)` |
| `lifecycle_days_since` / `judge_lifecycle` | `domains::lifecycle::lifecycle_days_since(ts, now)`, `judge_lifecycle(pushed_at, has_workflows, &RepoGql, ci_conclusion, now)` |
| `parse_domains` / `audit` | `parse_domains(&args)`, `audit(&Config, &domains) -> Result<Vec<RepoFindings>, FetchError>`; every owner: `audit_owners(&Config, &[owner], &domains)` with the owners from `owners::same_side_owners()` |
| `write_ledger` / `render_report` / `any_drift` | `write_ledger(state_dir, &findings)`, `render_report(&findings) -> String`, `any_drift(&findings) -> bool` (true **when drift exists** — the bash function's exit status was the inverse) |
| (findings JSON) | `findings_to_json(&findings)` (the `--json` line), `findings_from_json(text)`, `Finding::to_j()` |

Arguments the bash functions accepted but never read (`judge_charters`'
and `judge_workflows`' `$1=repo`, `judge_lifecycle`'s `$1=repo`) are
dropped. The bash `--selftest` lives on as `cargo test -p github-audit`:
`tests/pipeline.rs` and `tests/judges.rs` carry each of its 178 checks one
to one (tagged `bash#N`). A differential test compared both implementations byte
for byte until the bash version was deleted.
