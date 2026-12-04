# Operations — 適用(hms)・flake の更新・新しい道具の置き場

Routine care of the declarative environment. For provisioning and migration,
see [`cutover-runbook.md`](cutover-runbook.md).

## Applying the configuration

The canonical apply is `hms` (from `crates/hms`, deployed to
`~/.local/bin` by `home/modules/packages.nix`), runnable from any directory:

```bash
hms          # apply pushed main (github:tarotene/dotfiles) — the default
hms .        # apply the current checkout/worktree (pre-push verification)
hms <path>   # apply an arbitrary local checkout
```

One command covers the whole apply runbook: the switch itself (with
`-b backup`), the user `daemon-reload`, the fcitx5 unit restart, and the
verification that the running fcitx5 matches the new store path (see
[the fcitx5 section](#fcitx5-needs-an-explicit-unit-restart-after-a-switch)
for why that restart is load-bearing).

The default deliberately references the **remote** main, not a local checkout
path: a checkout is whatever branch it happens to be on (the main checkout
regularly sits on a feature branch), so a path reference is an implicit
branch dependency. Applying a worktree or checkout is legitimate for
pre-push verification — but only ever explicitly, as `hms .`.

For a remote ref, `hms` forces `nix flake metadata --refresh` before the
switch and prints the resolved revision (`==> applying revision <rev>`) —
without it, nix's `tarball-ttl` cache (1h by default) can make `hms` silently
apply an hour-old main right after a merge, and still print `Done.` as if
nothing were wrong. `hms .` skips this — a local path always reads the
current tree, so there is nothing to refresh.

`--refresh` itself can fall back silently: when the anonymous GitHub API rate
limit (HTTP 403) is hit, nix prints `using cached version` and keeps the cached
revision, so a bare `hms` right after a merge applied the previous main and
still printed `Done.` (2026-11-17, F65). A bare `hms` therefore compares the
revision nix resolved with the head of `refs/heads/main` read through `git
ls-remote` (which does not use the anonymous API), and **stops without
switching** when they differ, naming both revisions. Wait a moment and run
`hms` again, or pass the revision explicitly (the dotfiles flake reference followed by `/<rev>`, as the error message prints it).
When `git ls-remote` cannot be read (offline), the check is skipped and `hms`
continues as before. Only a bare `hms` (the `default` mode below) is checked: an
explicit ref (`hms .`, `hms <path>`, `hms github:…/<branch or rev>`) is a
deliberate request for a version other than main, so it is applied as asked.

For a local ref, `hms` instead passes `--option warn-dirty false` to the
underlying `home-manager switch` — a local checkout's git tree is routinely
dirty mid-session (that's the point of `hms .`), and without this nix repeats
`warning: Git tree '<path>' has uncommitted changes` on every switch. The
suppression is local-path-only, not a machine-wide `nix.conf` setting (#149).

On a host with a registered private wrapper flake (ADR-0034), `hms`'s refresh
above only re-resolves the wrapper's own ref — it never re-resolves the
`dotfiles` input pinned inside the wrapper's `flake.lock`. Since dotfiles-side
decisions (e.g. a retired `permissions.allow` rule) only take effect once
their activation script actually runs, a stale wrapper lock can silently
re-apply a pre-merge dotfiles even right after `hms` prints `Done.` (the same
shape of bug #48 fixed, one layer down — see [ADR-0034's 2026-09-25
Amendment](adr/0034-machine-state-wrapper-flake.md) for the full account).
`hms` now detects this from the wrapper's own metadata and overrides
`dotfiles` to pushed main's resolved revision instead of trusting the lock,
printing `==> dotfiles revision <rev> (overriding the wrapper's lock, which
pins <locked-rev>)`; when the lock already matches, it prints `(wrapper's
lock already at this revision)` instead. Offline, it prints a warning and
applies the wrapper's lock as-is rather than failing. This override never
touches the wrapper's own `flake.lock` file — that pin now only matters for
the wrapper flake's own `nix flake check`, not for what `hms` actually
applies.

Both override paths above (the local-apply routing and this lock override)
pass `--override-input`, which implies `--no-write-lock-file` — so nix
prints `warning: not writing modified lock file of flake '<ref>':` plus the
input diff on every such switch. This is expected, not a sign of breakage:
it is the visible trace of the override actually taking effect, and there is
no nix flag to silence only this warning without also hiding unrelated
warnings or breaking the progress display. `hms` prints a one-line note
right before the `home-manager switch` line whenever this warning is coming,
so it doesn't look unexplained. Keeping the wrapper's own `flake.lock`
current (e.g. via Renovate's `lockFileMaintenance`, tracked in the private
wrapper flake itself, [#466](https://github.com/tarotene/dotfiles/issues/466))
is a separate concern — it only affects the wrapper's own `nix flake check`,
and does not make this warning go away, since `hms .` always pins `dotfiles`
to a local path (never something a lock file could already match).

### Only one `hms` applies at a time, and each apply is recorded

Two `hms` runs against the same user environment — typically from two
worktrees or two sessions — used to be able to overlap, and the later switch
could put an older generation back over the earlier one (#1025). Every `hms`
that switches now takes one lock, `~/.local/state/hms/lock`; a second `hms`
prints a `==> …` line saying another `hms` is applying and that it will wait,
then waits until the first has finished. The lock is a plain `flock` on that
file, so it is released
when `hms` exits for any reason, and the child `nix` / `home-manager`
processes do not inherit it. If the lock file cannot be opened at all (for
instance `~/.local/state/hms` cannot be created), `hms` stops with an error
instead of applying without the lock. `--help`, `--version` and a bad option
take no lock.

Right after a successful `home-manager switch` — before the Tailscale,
`daemon-reload` and fcitx5 steps, which can still fail — `hms` records how
that generation was made in `~/.local/state/hms/last-apply.json`:

```json
{ "mode": "default", "rev": "<dotfiles commit>", "generation": "/nix/store/…", "applied_at": 1790000000 }
```

`mode` is `default` for a bare `hms` (pushed main, through the wrapper on a
wrapper host) and `explicit` whenever a ref was passed (`hms .`, `hms <path>`,
`hms github:tarotene/dotfiles/<branch>`) or `--public-only` was given — those
are verification generations, whether the ref is a local path or not. A
verification generation made from a local checkout (`hms .`, `hms <path>`) also
carries `"source": "<absolute path of that checkout>"`; `hms --follow` reads it
to notice that the verification is over (see the table below). The
record is written as a whole file (temp file, then rename), a failed switch
leaves the previous record alone, and an unwritable record only prints a
warning. `hms --follow` (next section) reads the record to tell a generation
`hms` made from main apart from one it did not, without guessing from the
commit.

A verification generation (`explicit`) does not stay: a bare `hms` run by
another session replaces it with main's (the `hms-follow` timer does not touch
it: it only logs that it stops following a verification generation). In one
session this happened three times while a fix was being verified, and the
deployed `ja-polish` went back to the pre-fix version (F33, 2026-11-15).
**Right before relying on a verification
generation** (before the step that runs the code you just applied), read
`~/.local/state/hms/last-apply.json` and check that `mode` is still `explicit`
and `rev` is the one you applied; if not, apply it again with `hms .`.

For a default apply, the record's `rev` is the public dotfiles revision
resolved for this apply, rather than the wrapper flake's own revision or an
unconditionally trusted generation marker. For a direct default apply, `hms` pins the resolved public revision
before build, evaluation, and switch. Through a wrapper, it records the actual
`dotfiles` override revision, or the pinned `dotfiles` input from the wrapper's
lock when offline. The same input is pinned for the operation. The record is
bound to the target generation only after both the profile and `current-home`
resolve to that verified target.
`hms --version` and follow status use that same matching-generation default
record to display the public revision. If the record is not trusted or the
generation is explicit, the display falls back to the generation marker.

An input override with `--no-write-lock-file` can make the generated
`~/.local/share/dotfiles/rev` marker say `unknown (path input, no commit)` even
for a fixed public commit. That marker alone does not show that the host is
behind main. A matching-generation default record provides the applied public
revision; an old `unknown` record is not evidence of a matching commit. See
[ADR-1068's revision Amendment](adr/1068-hms-follow-main.md) and
[Issue 1118, repeated application of the same main](https://github.com/tarotene/dotfiles/issues/1118).

### Following main automatically (`hms --follow`)

A user timer (`hms-follow.timer`, systemd on Linux; a launchd agent on darwin,
log in `~/Library/Logs/hms-follow.log`) runs `hms --follow` five minutes after
boot and every ten minutes after that, only while you are logged in (linger is
forbidden, `assertNoLinger` in `home/modules/gpg.nix`). `hms --follow` resolves
pushed main, and applies it through the same path as a bare `hms` only when
all of these hold:

1. the resolved main revision differs from the applied public revision. A
   matching generation marker can show that it is already applied; otherwise
   the default apply record supplies the revision only after the generation
   and mode checks below;
2. `last-apply.json` exists, names the current profile generation, and says
   `mode = default` (see the previous section) — that is, the running
   generation was made by a bare `hms` and nothing switched it since. Only
   after these checks may its recorded public revision establish that main
   is already applied; foreign or explicit records cannot do so;
3. the three native permission specs, `agent-native/claude-permissions.json`,
   `agent-native/codex-permissions.json` and
   `agent-native/antigravity-permissions.json` (written on every host, applied
   only where Antigravity is enabled), exist and can be read in both the new
   generation's `home-files/.config/` and the deployed config directory
   (`$XDG_CONFIG_HOME`, or `~/.config`). Each complete file must be byte-identical
   to its deployed counterpart. Any difference, missing file, or read error
   skips unattended application and notifies the user to review the native
   settings and run `hms` manually (`docs/agents/agent-permissions.md`). This
   checks the complete specs, without classifying expansion or contraction;
   there is no shared-policy migration prerequisite.

Otherwise it applies nothing and says why once, as a herdr toast (and in the
journal / log):

| Toast | Meaning | What to do |
|---|---|---|
| 一度 hms を当ててください | no record for this generation (it predates the record) | run `hms` once |
| 世代の不一致 | the generation is not the one `hms` recorded (a rollback, or a switch that bypassed `hms`) | run `hms` |
| 検証用の世代 | the generation came from `hms .`, `hms <path>`, `hms <ref>` or `--public-only` | run `hms` when done verifying. A generation made from a local checkout (`hms .`, `hms <path>`) is released on its own once that checkout no longer exists (see below) |
| 許可ポリシーの変更 | any native permission spec differs, is missing, or cannot be read | review the Claude, Codex and Antigravity native settings, then run `hms` manually (`docs/agents/agent-permissions.md`) |
| 自動追従に失敗しました | the apply failed (exit code in the toast) | read the journal: `journalctl --user -u hms-follow` |

**A verification generation from a local checkout ends when the checkout is gone.**
`hms .` and `hms <path>` record the checkout's absolute path (`source`). Once that
path no longer exists, `hms --follow` treats the verification as over and follows
main, still through the permission-spec gate in item 3 above. Worktrees are removed
after their PR is merged or closed, so this is a fact about the verification, not a
guess from commit ancestry (which ADR-1068 rejects: under squash-merge the commits of
a branch are never on main). A verification generation without a `source`
(`hms github:…/<branch>`, `--public-only`, a record written before this field existed)
is still held until a bare `hms`.

**The toast is one-shot; the session start is not.** Whenever `hms --follow` leaves
main unapplied it also writes `stopped` into
`~/.local/state/hms/follow-state.json` (`reason` is one of `no-record`, `foreign`,
`explicit`, `policy`, `failed`; `main_rev`; `since`, kept while the reason stays the
same; and, for `policy`, `candidate`, the store path of the new generation that was
pre-built). `hms --session-start`, registered as a Claude Code `SessionStart` hook
(`startup|resume`), reads that file — no lock, no network — and, only while
`stopped` is set, tells the agent why main is not followed and how to resolve it. For
`policy` it hands over a `diff -u` of the three native specs, deployed against
`candidate`, and leaves the decision to run `hms` to the user. A bare `hms` clears
`stopped` the moment it succeeds; `--follow` clears it when main is applied. This
is for the case where the toast was missed (arcturus, 30 days to 2026-12-04: the
policy gate held it on 12 days, a verification generation on 6) and nothing else
reminded the user to run `hms` by hand.

A toast is repeated only when its cause changes (a different generation, or a
newer main for the policy and failure cases), and is remembered only once herdr
reports it was actually shown (`~/.local/state/hms/follow-state.json`). A commit
whose apply failed is not retried until main moves again. A manual `hms` that is
running makes `--follow` skip that round instead of waiting. `hms --follow`
exits 0 for "did not apply" and "failed" so the unit does not stay failed; a
non-zero exit means the environment is broken (for instance, the lock cannot be
taken).

Two things stay manual, as before: a changed herdr binary still needs the
server restarted from outside herdr (see the section below), and Claude Code
hooks are swapped under a running session.

To stop it: `systemctl --user stop hms-follow.timer` (until the next login), or
set `dotfiles.hmsFollow.enable = false` and apply. Design record: ADR-1068
(`adr/1068-hms-follow-main.md`).

### `hms` applies bleep at its main, verified before the switch

`flake.lock` pins `bleep` (the PreToolUse guard's upstream, a `flake = false`
source tree) to a commit, so without help a stale pin keeps deploying an old
hook until someone bumps it by hand (#604, #628). On a remote apply (`hms`,
not `hms .`), `hms` therefore resolves bleep's main with `nix flake prefetch
--refresh` and, when it differs from the lock pin, **pre-builds** the
activation package with `--override-input bleep github:tarotene/bleep/<rev>`
(`dotfiles/bleep` on a wrapper host) before switching. The build runs the
deployed-hook canary (`config/agents/bleep-canary.sh`, wired as a
`home.checks` derivation in `home/modules/agents.nix`): the *deployed* bash
body and `bleep-hook` are fed canary hook inputs and must still deny/pass as
dotfiles' wiring expects. A failing canary fails the build, so:

- canary passes → `hms` prints `==> bleep revision <rev> (overriding the lock
  pin <locked>; canary passed)` and switches with the override;
- canary or build fails (bleep made a breaking change dotfiles has not
  followed yet, e.g. #675's pre-push/canonical-`gh` change) → `hms` prints a
  warning and applies the **locked pin** instead. Fix it the usual way: bump
  the pin in a PR together with the call sites it changes.

`hms .` / `hms <path>` never override bleep — they verify the checkout's own
pin, which is what a pin-bump PR needs. The override only exists at apply time;
`flake.lock` is not written. The canary is also what CI runs, since the
activation-package build includes `home.checks`.

### `hms` success means the generation it built is the active one

`home-manager switch` returning 0 does not mean the generation it built is the
one in effect: upstream's `doSwitch` runs `nix build --out-link`, then
`nix-env --profile … --set <generation>`, then `activate`, with no
compare-and-swap and no lock. A switch from another worktree or session (an
older `hms` that takes no lock, or a hand-run `home-manager switch`) that lands
in between leaves `profile` and `current-home` on *its* generation while yours
reports success — which is how one session's generation was replaced by
another's with both versions of the hook registrations live at once (#1025).

So `hms`'s "success" has a stricter meaning. Before the switch it asks nix for
the target: `nix eval --raw <ref>#homeConfigurations.<host>.activationPackage.outPath`,
with the same ref and the same `--override-input` / `--option` arguments as the
switch. Nothing is built or linked by this step, and if the target cannot be
evaluated `hms` stops before touching anything (the switch would evaluate the
same thing). Right after the switch returns 0 it reads back both
`~/.local/state/nix/profiles/home-manager` and
`~/.local/state/home-manager/gcroots/current-home`; only when **both** resolve
to the target does it print `==> 世代を照合しました: …` and go on to
`daemon-reload` and the fcitx5 restart. Otherwise it exits 1 without those
steps and prints:

- the apply source: the flake ref, the worktree path for a local ref, and its
  rev (`revision`, or `dirtyRevision` for a dirty `hms .`, from
  `nix flake metadata`);
- the target generation, and the generations `profile` and `current-home`
  actually point at, with the `dotfiles/rev` each carries (a plain `path:`
  input, such as the wrapper route's `dotfiles` override, records
  `unknown (path input, no commit)` there, which is why the apply source's own
  rev is shown separately);
- the next step: merge the other change into one checkout if both are wanted,
  then re-run the same `hms <args>` once the other apply has finished. A
  re-run replaces the actual generation with this one.

The check is one read taken right after the switch: it detects a competing
apply that has already landed, not one that starts later. Appliers that take no
lock (an older `hms`, a hand-run `home-manager switch`) are exactly what it
exists for; the contract here does not depend on `hms` serialising itself.

The lock alone does not cover one more case: an `hms` that waited (on the lock,
or during its own evaluation) can apply an *older* change over a newer
generation another session switched in meanwhile. `hms` remembers the profile's
generation at its start and, just before the switch, prints a
`==> 注意: 待っている間に別の適用が世代を切り替えました` block naming the
generation about to be replaced (Ctrl-C still stops it — nothing has been
switched yet), and repeats the replaced generation after the switch. That apply
itself succeeds: the target is what was asked for, and it is active.

## `~/Downloads` is not storage

`home/modules/downloads.nix` deploys a daily cleanup (`systemd.user.tmpfiles`
on Linux, a `launchd` agent on darwin) that deletes anything under
`~/Downloads` that has gone 14 days without a modification or a fresh
arrival. The 14-day threshold, and why `tmpfs` was rejected in favor of this
age-based cleanup, are recorded in the module's header comment.

The age check uses each entry's timestamps the way `systemd-tmpfiles`
(Linux) and `find`'s `-atime`/`-mtime`/`-ctime` (darwin) do by default: any of
access/modification/status-change time being more recent than 14 days ago
keeps the entry alive. Because `/home` is mounted `noatime`, in practice this
means "since the file was last modified or arrived" — merely opening a file
to read it does **not** reset the clock.

Anything worth keeping belongs in `~/Documents` (or another XDG directory),
not `~/Downloads`. To see what the next cleanup pass would remove without
removing it:

```bash
systemd-tmpfiles --user --clean --dry-run
```

## `/tmp` survives a reboot and ages out after 14 days

Coding agents write their primary artifacts (plans, drafts, outputs) to `/tmp`,
either through `$TMPDIR` (Claude Code's scratchpad is
`/tmp/claude-<uid>/<project>/<session>/scratchpad/`) or by naming `/tmp/...`
directly. The packaged systemd rule is `D /tmp 1777 root root 30d`; its `D` makes
`systemd-tmpfiles-setup.service` (`--create --remove --boot`) empty `/tmp` at
every boot, so a power cut or reboot loses everything (the same loss is reported
upstream: anthropics/claude-code#92166). Redirecting `$TMPDIR` alone would not
save the direct `/tmp/...` writes, so the rule for `/tmp` itself is replaced.

- **Linux (vega, arcturus).** `scripts/install-packages.sh` installs
  `config/tmpfiles/tmp.conf` as `/etc/tmpfiles.d/tmp.conf`, which replaces the
  packaged file wholesale. It says `d /tmp 1777 root root 14d`: `d` keeps the
  daily age sweep (`systemd-tmpfiles-clean.timer`, 15 min after boot and then
  daily) and drops the boot-time removal. The age check is tmpfiles' default
  (any of atime/mtime/ctime newer than 14 days keeps the entry), and `/` is
  `noatime`, so it means "14 days since the last modification". The cost: stale
  lock files and sockets now outlive a reboot (`/tmp/systemd-private-*` is
  still removed at boot by a separate `R!` rule). It takes effect from the next
  boot; to see what the next sweep would remove: `systemd-tmpfiles --clean
  --dry-run`. To confirm which file is in force:
  `systemd-tmpfiles --cat-config | grep -E '^[a-zA-Z]!? +/tmp( |$)'`.
- **darwin (altair).** Two separate paths, because macOS's `/tmp` is swept by
  a different mechanism and is also emptied at reboot (reported in
  claude-code#88773 and #97759; which component does it, and whether it can be
  stopped, is **not verified**).
  - `home/modules/scratch-retention.nix` sets `CLAUDE_CODE_TMPDIR` to
    `~/.local/state/claude-tmp`, so Claude Code's scratchpad tree moves out of
    `/tmp`, and a `launchd` agent sweeps it with the same 14-day `find` rule as
    `~/Downloads`.
  - `scripts/install-packages-darwin.sh` writes
    `daily_clean_tmps_days="14"` to `/etc/periodic.conf.local` (only when that
    file does not exist), moving periodic's daily `110.clean-tmps` from its
    3-day default to 14 days (Apple DTS, developer.apple.com/forums/thread/71382,
    retrieved 2026-10-29). Whether macOS reads that file, and whether
    `daily_clean_tmps_enable` is on, is **not verified** either.
  - Not covered: the `$TMPDIR` that Codex and Copilot use on macOS
    (`/var/folders/...`, swept after 3 days by `dirhelper`) — implementation
    intended, not yet done.

## Disk space: what is swept, and what is not

On 2026-11-29 arcturus' `/` was at 100 % (3 GiB free of 460 GiB) and `hms` could
not build any more. Measured then (read-only, `du`), the space went to:

| Where | Size | What |
|---|---|---|
| `~/.herdr/worktrees` | 190 GiB | 116 worktrees, almost all of it their Cargo `target/` |
| `~/.ghr` (main checkouts) | 85 GiB | one `target/` alone was 49 GiB |
| Cargo `target/`, all of them | 245 GiB | 234 directories; the last build was 7+ days ago for 205 GiB, 14+ days for 182 GiB, 30+ days for 159 GiB |
| `/nix/store` | 48 GiB | 344 `nix profile` and 176 home-manager generations kept it alive |
| `~/.cache` | 20 GiB | uv 7.5, `update-own-tools` 3.8, Copilot 1.6, puppeteer 1.3 |
| `~/.rustup` | 13 GiB | 9 toolchains (`1.81` and `1.81.0`, `1.90` and `1.90.0` are the same release twice) |
| `/tmp` | 16 GiB | 13 GiB under `/tmp/claude-1000` (already swept at 14 days, see above) |
| other | | `.venv` 6.4, `~/.npm` 4.6, flatpak 4.7, `.mypy_cache` 4.2, a directory of experiment data 16 |

The first two rows are the same bytes as the third: what dominates is Cargo's
build output, which `cargo build` regenerates.

### Swept automatically: Cargo `target/` (`home/modules/disk-sweep.nix`)

Two daily user timers, `cargo-target-sweep-worktrees` and
`cargo-target-sweep-checkouts` (a launchd agent of the same name on darwin), run
[cargo-clean-all](https://github.com/dnlmlr/cargo-clean-all) over `~/.herdr/worktrees`
and `~/.ghr` with `--keep-days 14 --yes`. A `target/` is deleted when nothing
under it has been modified for 14 days (the same age as `~/Downloads` and `/tmp`);
the source, `.git` and everything outside `target/` are untouched. A project built
within the last 14 days is listed under "Ignoring" and kept.

- **Why the modification time and not "last used".** `/` is `noatime`, so the
  access time never moves. cargo-sweep reads exactly that time
  (`src/fingerprint.rs`, `accessed()`) and its README says "currently
  unmaintained"; with `noatime`, a dependency that was built once and has been
  reused ever since looks old while in use. kondo also deletes `node_modules` and
  `build`, so it cannot be limited to `target/`.
- **Why age alone is enough** (unlike `git-auto-prune`, ADR-544): a worktree can
  hold commits that exist nowhere else, so deleting one needs evidence. A
  `target/` costs only the rebuild time when it goes.
- **Cargo itself** sweeps only `~/.cargo/registry` and `~/.cargo/git` (automatic
  since Rust 1.88, `cache.auto-clean-frequency`). The Cargo Book says tracking of
  build artifacts "is not yet implemented" (rust-lang/cargo#13136), and
  `cargo clean gc` is unstable (`-Zgc`), so it does not help for `target/`.
- **cargo-clean-all is not in the pinned stable nixpkgs.** It comes from the
  unstable overlay in `flake.nix` (`unstableUntil`); the
  `unstable-overlay-removal` check fails once stable ships it, and the entry is
  dropped in that flake-update PR.
- **Running a sweep by hand / looking at what it would do:**

  ```bash
  nix shell --inputs-from . nixpkgs-unstable#cargo-clean-all \
    --command cargo-clean-all clean-all --dry-run --keep-days 14 ~/.herdr/worktrees
  systemctl --user list-timers 'cargo-target-sweep-*'
  journalctl --user -u cargo-target-sweep-worktrees -n 50
  ```

### Swept automatically: Nix generations and the uv cache (same module)

- **Nix generations**, weekly (a launchd agent of the same name on darwin):
  `home-manager-auto-expire` (home-manager's
  `services.home-manager.autoExpire`, `-30 days`, `store.cleanup = false`) removes
  `home-manager-N-link` generations older than 30 days, and `nix-profile-expire`
  (`nix profile wipe-history --older-than 30d` on the default profile) does the same
  for `profile-N-link`. Older generations can no longer be rolled back to
  (`home-manager --rollback`); the declaration regenerates them.
- **Why `profile` had 344 generations in 3.5 months.** Every `hms` switch runs
  home-manager's `installPackages`, which does `nix profile remove` and then `add`
  of `home-manager-path`: two generations per apply, about three a day. They are
  all the same one package, and they keep old store paths alive.
- **Why no `nix.gc` / `nix-collect-garbage` timer.** This host runs Determinate
  Nix: `determinate-nixd` collects garbage by itself according to free space
  (default `garbageCollector.strategy = automatic`; check the file
  `/etc/determinate/config.json` — absent means the default). Its best-practices
  page recommends against adding a second collector ("for example a
  nix-collect-garbage cron job or a systemd timer"). What it cannot do is free a
  path that a generation still roots, which is why only the generations are expired.
- **What expiring generations frees (measured 2026-11-29, arcturus).** The first
  run of the two timers took `home-manager` from 179 to 23 generations and
  `profile` from 350 to 46. The store paths that nothing roots any more
  (`nix-store --gc --print-dead`, summed with `du`) went from 3,184 paths / 10.4 GiB
  to 23,698 paths / 38.7 GiB, so about 28 GiB became collectable. Nothing is
  returned to `/` until a collector runs.
- **Not explained: the daemon's own collector left 10 GiB uncollected.** The
  `nix-daemon` journal shows `determinate-nixd` collecting every 30 minutes that
  day, in growing steps up to 1 GB, and ending each run with "Rubric called to free
  more bytes, but the GC ran out of bytes to free. Relaxing the rubric." while
  `--print-dead` still listed the 10.4 GiB above. Why it stops there was **not
  investigated**; the daemon is "logged-out" and runs 3.21.5 (3.24.3 is current).
  If the store stays full, `nix store gc` by hand is the way to take the expired
  paths back (it is a one-off, not a timer: see the paragraph above).
- **uv cache**, weekly: `uv-cache-prune` runs `uv cache prune`, which removes only
  unused entries (uv's docs: "safe to run periodically"). `uv cache clean`, which
  empties the whole cache, is not scheduled.
- **Look at / run them by hand:**

  ```bash
  systemctl --user list-timers 'nix-profile-expire' 'uv-cache-prune' 'home-manager-auto-expire'
  ls ~/.local/state/nix/profiles | wc -l
  journalctl --user -u nix-profile-expire -u uv-cache-prune -u home-manager-auto-expire -n 30
  ```

### Deliberately not swept

| What | Why it stays manual |
|---|---|
| `~/.rustup/toolchains` | rustup has no automatic removal of unused toolchains (not found in its book). Whether one is unused depends on every project's `rust-toolchain` file, which a timer cannot judge. Remove with `rustup toolchain uninstall <name>`. |
| `~/.npm`, `.venv`, `.mypy_cache`, flatpak runtimes | Rebuilding is slow or needs the network, and a wipe is all-or-nothing (npm: `cache clean` needs `--force`; "it should never be necessary to clear the cache … other than reclaiming disk space"). Do it by hand when space is short. |
| Experiment or measurement data | Not regenerable. Nothing here may delete it. |
| `nix-collect-garbage -d`, `nix profile wipe-history` run by hand | They remove the rollback targets (Nix manual: "Deleting previous configurations makes rollbacks to them impossible"). |
| `cargo clean` for a whole project | Deletes the entire `target/`, including a build that is in use. |

What may be deleted without anyone looking is a closed list in one declaration
(`cargoTargetRoots` in `disk-sweep.nix`): regenerable build output, by age. Anything
that is not on it is not swept.

## Host-local marker files

Four `${XDG_CONFIG_HOME:-$HOME/.config}/dotfiles/<name>` marker files let
this PUBLIC repository's source stay unaware of host-specific or private
values (ADR-0034 D5: the *schema* is public, the *values* are not).
`style-hub` is never home-manager-managed — declaring it there would put
the value back into a managed, store-symlinked file, defeating the
indirection — so it stays hand-placed indefinitely. `private-hub` used to
follow the same rule, but a hand-placed-only marker left a gap (#567,
2026-09-29 Amendment to ADR-0034): applying the private wrapper flake by
its local path doesn't itself place the marker, so a later plain `hms` (no
wrapper registered yet) silently downgrades to the public-only apply and
drops whatever the wrapper was supplying. `private-hub` is now exposed as
a public *option* (`dotfiles.privateHub.ref`, `home/modules/wrapper-hub.nix`)
whose value only the wrapper's `extraModules` set — the value still never
lives in this repository's source — so placing the marker becomes a side
effect of applying through the wrapper, and `hms` also refuses to silently
downgrade away from a host that had it registered last generation. `host`
is different: each star-codename host module declares its own name with
`dotfiles.host.name`, and `home/modules/host.nix` writes the marker from it
(ADR-0019 D3), so after a host's first
switch under its new name, that declaration is the marker's source of
truth. On Linux it doesn't even need hand-placing: the rename runbook (see
[`cutover-runbook.md`](cutover-runbook.md#renaming-an-existing-host-to-a-star-codename))
sets the OS hostname to the new name first, so `resolve_host()`'s
`hostname` fallback already resolves correctly on the switch that deploys
the marker. Hand-placing is only needed on a host where the OS hostname
cannot (or should not yet) change — macOS (`altair`'s greenfield bootstrap),
or a Linux host being switched before its OS hostname is renamed:

| marker | consumer | required? | fallback when unset |
|---|---|---|---|
| `host` | `crates/hms`'s `resolve_host()`, `bootstrap.sh` (ADR-0019) | optional; needs hand-placing only when the OS hostname doesn't already match, home-manager-managed after the first switch under the new name | `hostname` |
| `private-hub` | `crates/hms`'s `resolve_default_ref()` (ADR-0034, #567) | optional; placed as a side effect of applying through a registered wrapper (`dotfiles.privateHub.ref`, home-manager-managed from then on) | `github:tarotene/dotfiles` (public-only apply) |
| `style-hub` | `writing-style-hub` (`crates/hub-resolve`), for the `writing-style` skill (#115) | required for that skill, always hand-placed | `$WRITING_STYLE_HUB` env var only; otherwise the skill is unusable |
| `desk-hub` | `desk-hub` (`crates/hub-resolve`), for the `my-desk` skill, the `daily-desk-reminder` hook ([`agents/my-desk.md`](agents/my-desk.md)) and the `venue-search` skill (`state/places.toml`). Line 1: the absolute path of this machine's person-state repository, which holds the desk procedure (always at `state/reviews/daily/desk.md` inside it, the same on every side) | optional; always hand-placed. Every machine with a desk sets it (the work machine points it at its own person-state repository) | `$DESK_HUB` env var only; without it the desk is silent in the hook and unresolved in the skills |
| `performance-hub` | `performance-hub` (`crates/hub-resolve`), for the `music-performance-planning` skill ([`agents/music-performance-planning.md`](agents/music-performance-planning.md)). Line 1: the absolute path of the private repository holding the performance plans (at `performances/` inside it), split out of the person-state repository | optional; always hand-placed, personal machines only (it is personal data) | `$PERFORMANCE_HUB` env var only; otherwise the skill is unusable. It does not hold the desk |
| `cloudflare-hub` | `cloudflare-hub` (`crates/hub-resolve`), for the `personal-site-launch` skill ([`agents/personal-site-launch.md`](agents/personal-site-launch.md)). Line 1: the absolute path of the private repository that declares the Cloudflare account as code (its `README.md` must exist). The repository's name is never written in this repo (ADR-0034) | optional; always hand-placed, per machine | `$CLOUDFLARE_HUB` env var only; otherwise the skill stops before the first step |
| `gcp-hub` | `gcp-hub` (`crates/hub-resolve`), for the `personal-site-launch` skill ([`agents/personal-site-launch.md`](agents/personal-site-launch.md)). Line 1: the absolute path of the private repository that declares the Google Cloud projects as code (its `README.md` must exist), where a site repository's numeric id is added to the allowlist | optional; always hand-placed, per machine | `$GCP_HUB` env var only; otherwise the skill stops before the first step |
| `desk-notify-tool` | `desk-github-gate` (`crates/desk-github-gate`), the `my-desk` step-3a gate ([`agents/my-desk.md`](agents/my-desk.md)). Line 1: the command name (one word, or an absolute path) of the notification tool whose `scope --json` / `sync` the gate calls. The tool lives in a private repository, so its name is never written in this repo | optional; always hand-placed, per machine | `$DESK_NOTIFY_TOOL` env var; with neither the gate stops with "通知ツールの名前が未設定" and the agent touches no notification |

Run `dotfiles-doctor` (deployed to `~/.local/bin` by
`home/modules/packages.nix`) to see the current status of the first three at
once — it reports each marker's presence and, for `style-hub`, whether it
actually resolves (via `writing-style-hub`), without ever writing a value
itself (#368). `host`/`private-hub` being unset is reported as `INFO`, not
an error — it's expected before a host's first switch under a star codename,
or for a host that has not been renamed yet (`flake.nix` still carries
migration-era `homeConfigurations` aliases for those, ADR-0019 Amendment).
Only `style-hub` being unresolved is reported as `WARN` (exit 1).

## Routine flake update

Backports to the pinned stable nixpkgs channel are best-effort and batched
upstream, so `flake.lock` drifts silently unless refreshed on a cadence —
weekly is enough:

```bash
nix flake update
nix flake check
hms .        # apply this checkout; commit + push once it proves out
```

To update a single input only:

```bash
nix flake update nixpkgs
```

Notes:

- Nix ≥ 2.19 removed `--update-input` / `--recreate-lock-file`; the positional
  form above is the only syntax. `nix flake lock` no longer updates existing
  inputs — it only creates missing locks.
- If the switch regresses, roll back via generations (see
  [`cutover-runbook.md`](cutover-runbook.md#rollback)).
- **`renovate.json`'s `nix` manager** (beta, opt-in;
  <https://docs.renovatebot.com/modules/manager/nix/>) is *intended* to open
  a weekly `flake.lock` PR via `lockFileMaintenance` (see
  `renovate/policy.json`, `docs/adr/568-renovate-automerge-shared-preset.md`)
  once the Mend Renovate App's repository access covers this repo — as of
  2026-09-29 it does not (0 Renovate PRs against dotfiles to date, confirmed
  via `gh search prs --author 'app/renovate'`), so the manual routine above
  remains the *sole* mechanism until the App's access is widened to "All
  repositories" (a manual runbook step, D5). Once the App runs here, review
  and merge the Renovate PR the same way as any other — `ci.yml`'s CI still
  gates it, and a non-major `flake.lock` bump automerges on green checks
  ([#3](https://github.com/tarotene/dotfiles/issues/3)). The GitHub App
  token + `DeterminateSystems/update-flake-lock` route #3 originally
  proposed was dropped in favor of Renovate: see #3's resolution comment.
- **`nixpkgs-unstable` moves faster than the pinned stable channel it sits
  beside** (ADR-0001 Amendment 2026-08 for `herdr`, 2026-10 for `mise`; the
  2026-09 `gh` entry was dropped once stable caught up, #91). Bump it
  explicitly and separately when regressions land there — `nix flake update
  nixpkgs-unstable` — rather than assuming the weekly `nix flake update` sweep
  is safe for both channels at once. This bump moves **both** `herdr` and
  `mise` together (same overlay, same input). If either package regresses
  after an update, roll back the input by reverting `flake.lock`'s
  `nixpkgs-unstable` node (or the whole generation, per the rollback note
  above) — there is no way to roll back only one of the two packages while
  keeping the other's update, since they share a single input. The `mise`
  entry is dropped once stable ships mise >= 2026.7.5 (#823).
- `herdr`'s overlay entry also carries `patches/herdr-worktree-names.patch`
  (a personal-taste patch renaming generated worktrees after hololive
  talents instead of the built-in adjective-noun list) via `overrideAttrs`.
  This forces `herdr` to build from source locally instead of fetching a
  binary — a `nixpkgs-unstable` bump can shift `src/worktree.rs` enough for
  the patch to stop applying, which fails the build loudly (not silently);
  the fix is to regenerate the patch against the new source. The upstream
  request to make the word list configurable via `config.toml`,
  [herdrdev/herdr#4374](https://github.com/herdrdev/herdr/issues/4374), was
  closed as not planned on 2026-09-19 — herdr's `[worktrees]` config only
  exposes `directory`, so there is no config-driven exit either. This is now
  a **permanent local patch** (decided in #449, 2026-09-25): the word list
  backs the herdr sidebar's `$oshi` fan-mark feature (`config/herdr/
  oshi-marks.tsv` and the CI cross-check), so dropping the patch would drop
  that feature too. Re-fit it against a new source tree by re-diffing
  `generated_branch_slug` and its stability test.

### Herdr plugins

herdr's plugin system (v0.7.0+, "plugin v1") has no declaration in `config.toml`, and
its registry `~/.config/herdr/plugins.json` is a file herdr itself writes, so the source
of truth is the `dotfiles.herdr.plugins` option (`home/modules/herdr-plugins.nix`): plugin
id, GitHub source and the **commit SHA** it is pinned to (the option's type only accepts a
40-hex SHA, so a tag or branch name cannot be written). `home-manager switch` runs `herdr
plugin install <source> --ref <SHA> --yes` only when the registry's
`source.resolved_commit` differs from that SHA, so a normal switch does not touch the
network. A failed install (offline) only warns; the next switch retries. A key to open
the plugin goes in `config/herdr/config.toml` as a `[[keys.command]]` with
`type = "plugin_action"`, as for any other binding (on a host without the plugin, the key
does nothing).

The declaration is written by the identity that wants the plugin:
`home/identities/personal/herdr-plugins.nix`. **Company hosts get no plugins by default**
— a plugin is third-party code run without a sandbox next to the AI agents, the same
reason cloud-connected AI tools stay in the personal identity (#9). To widen the scope,
declare it in a company-side module; ask first.

Plugins run **without a sandbox, as your user** (herdr docs v0.9.5, "Trust and security"),
and their `[[build]]` runs at install time, so before writing a SHA read the plugin's
`herdr-plugin.toml` and the script its build runs. `--yes` is used because a switch has no
terminal to confirm on; the SHA you reviewed is the confirmation.

- **Update**: change `ref` (in the identity's declaration) to the new release commit and
  switch. The README of
  `persiyanov/herdr-reviewr` also updates by reinstalling. The old installation stays on
  disk until herdr cleans it up after the next install or server start.
- **Remove**: delete the entry **and** run `herdr plugin uninstall <plugin id>`; removing
  the entry alone leaves it installed (the activation only installs).
- **`persiyanov.reviewr`** opens itself beside the agent when herdr creates a worktree's
  workspace. To stop that, put `auto_open = false` in
  `~/.config/herdr/plugins/config/persiyanov.reviewr/config.toml` (saving applies at once;
  that directory is herdr's, not managed here). Open it by hand with `prefix+alt+r`.
- The plugin's colour theme defaults to `catppuccin`, which matches this repository's
  palette (`config/herdr/config.toml`).

### Restarting herdr after a switch that changes its binary or hooks

`herdr` (nix-managed, `home/modules/herdr.nix`) is not restarted by
`home-manager switch` — the running `herdr server` and its TUI client keep the
old binary in memory until you kill and relaunch them. Do this from a plain
terminal, **not from inside herdr itself**: it will drop every pane it is
managing, including the one you are running the switch from.

```bash
hms .                       # or hms, once the change is on main
herdr server stop           # from outside herdr — this ends live agent sessions
herdr                       # relaunch; client/server versions must match (wire
                             # protocol is version-gated)
```

Since the binary comes from a pin, client and server always match after a
switch — there is no risk of relaunching a mismatched pair, unlike an
in-place `herdr update` against a moving install.

`hms` itself warns (never fails) when it detects this: after a successful
switch it compares the store path the running `herdr server` process resolves
to against the store path the new generation's `herdr` points at, and prints
the restart instructions above if they differ (#200).

At the start of each session, the `herdr-status-advisory` SessionStart hook reads
`herdr status --json` and says so up front when the client and server protocols
no longer match, before `herdr worktree create` fails with `protocol_mismatch`
(`docs/agents/herdr-status-advisory.md`). It only tells you; stopping the server
ends every pane, so the restart stays a manual step.

### `hms` fails at `checkLinkTargets` with a `.backup` clobber error

```
Existing file '/home/tarotene/.config/<something>.backup' would be
clobbered by backing up '/home/tarotene/.config/<something>'
```

This is `home-manager switch -b backup` refusing to activate because a
retreat path from a *previous* switch is still sitting there when the current
one goes to write a fresh one. It fires whenever a file newly taken under
home-manager management (like `herdr/config.toml` in #57) already exists as a
real file on disk with a stale `.backup` next to it — `checkLinkTargets` runs
before `writeBoundary`, so an `entryAfter [ "writeBoundary" ]` quarantine (the
DAG position used elsewhere, e.g. `quarantineStrayFcitx5Autostart`) never gets
a chance to clear the path first. `home/modules/quarantine.nix` (#64) is the
shared fix: add the new file's `$HOME`-relative path to
`dotfiles.quarantine.managedFiles` and its `entryBefore [ "checkLinkTargets" ]`
activation script moves both the real file and its stale `.backup` out of the
way before the check runs — see `home/modules/herdr.nix` for a module using
it.

### Checking for orphaned hook / statusLine entries after a `--rollback`

`agent-settings-reconcile`'s declarative retirement (`claude-hooks` / `claude-statusline`)
(`retiredHookEntries` in `home/modules/agents.nix`, `retiredStatusLineCommands` in `home/modules/claude.nix`)
only runs as part of the activation script baked into a given home-manager
generation. A **forward** `hms` picks it up; a `home-manager switch --rollback`
to a generation that predates the retirement re-executes *that generation's*
(older) activation, which cannot retire anything it does not know about. If you
roll back across a boundary where a hook or `statusLine` command was added and
later retired, `home.file` will remove the now-unmanaged script but the
`~/.claude/settings.json` entry pointing at it can survive — the exact ENOENT /
broken-status-line symptom issue #44 diagnosed (see
[`claude-permissions.md`](claude/claude-permissions.md) and
[`herdr-sidebar-metadata.md`](agents/herdr-sidebar-metadata.md) for the
mechanism). Treat `--rollback` as an emergency measure, not a way to retire a
feature permanently — retiring permanently means adding to the retired list and
doing a forward `hms`, not rolling back.

After any emergency rollback, check for orphans:

```bash
jq -r '.hooks[]?[]? | .hooks[]? | .command' ~/.claude/settings.json |
  sed -n "s/^bash '\([^']*\)'.*/\1/p" |
  while read -r p; do [ -e "$p" ] || echo "orphan hook: $p"; done

p="$(jq -r '.statusLine.command // ""' ~/.claude/settings.json |
  sed -n "s/^bash '\([^']*\)'.*/\1/p")"
[ -z "$p" ] || [ -e "$p" ] || echo "orphan statusLine: $p"
```

If either script reports an orphan, the fix is a forward `hms .` on the
checkout that has the retirement — not another rollback.

### fcitx5 needs an explicit unit restart after a switch

`app-fcitx5@autostart.service` is **generated** from
`~/.config/autostart/fcitx5.desktop` by `systemd-xdg-autostart-generator`, and its
`Exec=` is a store path. `home-manager switch` runs `daemon-reload` but does **not**
restart a generated unit, so after any switch that moves fcitx5 the old binary is
still running. `hms` performs the restart and verification automatically; the
manual sequence it encodes is:

```bash
home-manager switch --flake .#"$(hostname)" -b backup
systemctl --user daemon-reload
systemctl --user restart app-fcitx5@autostart.service
systemctl --user cat app-fcitx5@autostart.service | grep ExecStart   # expect the new store path
readlink /proc/"$(pgrep -x fcitx5)"/exe                              # and the running process
```

Do **not** use `fcitx5 -r` to pick up the change: `-r` makes the unit's ExecStart
process exit, leaving the unit inactive with a daemon outside it. Details and the
recovery path are in [`ime-chrome-diagnosis.md`](ime-chrome-diagnosis.md).

Because the input method is now pinned rather than distro-supplied, it is only as
current as the flake — which is the point (apt was stuck two years behind a fix),
but it makes the update cadence above load-bearing for Japanese input.

## Periodic updates of the system layer (apt)

`hms` never touches apt (the system layer is the escape hatch, ADR-0001), and
`scripts/install-packages.sh` only runs `apt-get update` and installs the
declared list — nothing in this repository upgrades the system layer. The
kernel, Mesa, firmware and the COSMIC packages therefore stay at whatever was
installed until someone runs a full upgrade by hand. #1053: `vega` was last
upgraded on 2025-11-27 and had 1141 packages waiting on 2026-10-26; nothing
had said so until a GUI slowdown investigation noticed it.

### Detection

`detect-drift` has an `apt-stale` layer (`crates/detect-drift`, the same weekly
timer and the same private `drift` Issue as the other layers, so nothing is
written to a public repository — ADR-0034). It reads
`/var/log/apt/history.log*` and reports when the last `apt` / `apt-get` /
`aptitude` `upgrade`, `full-upgrade`, `dist-upgrade` or `safe-upgrade` is older
than **90 days** (override: `DETECT_DRIFT_APT_STALE_DAYS`). A host whose log
holds no upgrade at all is reported only once the oldest log entry is itself
older than the threshold, so a freshly installed host is left alone. The layer
is skipped when no history log can be read (non-apt hosts).

```bash
detect-drift | grep apt-stale   # a `WARN apt-stale:` line with the date and age, or `OK   apt-stale:`
```

Why 90 days: it is an operating judgement, not a vendor figure. At #1053's
observed rate (1141 packages in 335 days, about 3.4 a day) 90 days is about 300
pending packages, a batch the steps below can still be read through; a shorter
threshold files an Issue in weeks when nothing needs rushing, a longer one lets
fixes for COSMIC (pre-1.0), the kernel and Mesa sit unapplied for months.
`/var/log/apt/history.log*` is kept for 12 rotations, so "no record" also covers
a host that has not been upgraded for longer than the log reaches. Updates made
through Pop!_Shop are counted only if PackageKit logs them as
`role='update-packages'` (inferred from PackageKit's role names, not observed:
the log on `vega` only shows `install-packages`). `unattended-upgrades` is not
installed on `vega` (checked 2026-10-27), so there is no automatic path either.

### Procedure

Do it by hand, one host at a time, with nothing running that you cannot lose —
the compositor and the greeter are among the upgraded packages. Nothing here is
automated: every `sudo` is yours.

1. **Read before upgrading.**

   ```bash
   sudo apt update
   apt list --upgradable 2>/dev/null | tail -n +2 | wc -l   # how many
   apt-mark showhold                                        # held packages
   apt-get -s full-upgrade | grep -E '^Remv|kept back'      # what it would remove / not touch
   apt-cache policy linux-system76                          # kernel: Installed vs Candidate
   ```

   - **Removals.** `apt full-upgrade` "will remove currently installed packages
     if this is needed to upgrade the system as a whole" (apt(8)); `upgrade`
     does not. Read every `Remv` line and stop if one is something you use. On
     `vega` the simulation showed 19 on 2026-10-27.
   - **Held packages.** `apt-mark hold` marks a package "as held back, which will
     prevent the package from being automatically installed, upgraded or
     removed" (apt-mark(8)). `apt-mark showhold` printed nothing on `vega`
     (2026-10-27). For each package it does list, decide whether the hold is
     still wanted before the upgrade (`sudo apt-mark unhold <package>` to let it
     move), and say so in the Issue so the hold is not forgotten again. Packages
     the simulation reports as "kept back" without being held are a dependency
     or phasing matter: read the line, do not force them.
   - **Kernel jump.** On 2026-10-27 `linux-system76` went from 6.17.4 installed to
     a 7.2 candidate. A major version change deserves a fallback: the upgrade log
     records old and new versions (`/var/log/apt/history.log`, the `Upgrade:`
     line), so a single package can be put back with
     `sudo apt install <package>=<old-version>`.
2. **Upgrade.** `sudo apt full-upgrade` (read the removal list once more at the
   prompt; it is the list from step 1 unless the archive moved).
3. **Check whether a reboot is needed.** Do not rely on
   `/var/run/reboot-required`: `needrestart` and `update-notifier-common` are not
   installed on `vega`, so nothing creates it. Compare the running kernel with the
   installed one instead:

   ```bash
   uname -r                                  # running
   dpkg -s linux-system76 | grep '^Version'  # installed
   ```

   If they differ, or the upgrade replaced the compositor or graphics driver
   packages, reboot. A reboot ends every session on the host, including any
   agent session running there, so it is the **last** step: finish and push
   in-flight work first.
4. **After the reboot.** Run `detect-drift | grep apt-stale` and expect the `OK`
   line. Run `sudo apt autoremove` only after the new kernel has booted and you
   are satisfied with it (a procedure choice: the old kernel stays installed
   until then). The weekly timer comments on the open `drift` Issue but never
   closes it — the other layers keep that Issue open — so note the upgrade there
   in a comment instead.

## Rotating a machine-local GPG [S] signing subkey

`gpg-subkey` (`crates/gpg-subkey`, deployed to `~/.local/bin/gpg-subkey`) generates and
rotates the on-disk `[S]` subkey each identity's primary card-backed key
signs Git commits with (ADR-0003 Amendment 2). It was absorbed from the
now-archived private predecessor tool, stripped of that tool's
git-config-writing side effect: `programs.git.signing.key` in
`home/hosts/<host>.nix` is the sole declared source of truth for which
subkey Git actually uses, so this tool never touches git config — it only
prints the next manual step. A daily `systemd.user.timer`
(`gpg-subkey-remind`, `home/modules/gpg.nix`) checks every `[S]` subkey's
expiry and notifies through Herdr (same channel as
`git-audit-worktrees` — not a desktop-notification tool, since nothing else
in this repo declares one) once it is within 30 days of expiring.

"Rotate" means generate a new subkey and revoke the old one — never extend
one subkey's own expiry in place (ADR-0003 Amendment 3). The local
passphrase protecting each generated `[S]` may be reused across rotations
unless it is itself suspected of compromise (same Amendment, grounded in
NIST SP 800-63B's guidance against fixed-schedule secret rotation).

Full rotation sequence (needs the identity's YubiKey inserted — the
primary's `[C]` capability signs the new subkey's binding signature):

```bash
gpg-subkey status                                    # see every [S] subkey and its remaining days
gpg-subkey rotate --key <primary-fpr> --revoke-old    # touch/PIN prompt via pinentry
gpg-subkey export --repo <dotfiles-checkout> --identity <personal|company>
```

`export` re-exports `keys/<identity>.pub` from the local keyring and prints
the new subkey ID to put in `programs.git.signing.key`:

1. Edit `home/hosts/<host>.nix`: `programs.git.signing.key = "<new-subkey-id>";`
2. Commit `keys/<identity>.pub` + the host module together, PR, merge.
3. `hms .` (or `hms` after merge) to apply.

`gpg-subkey remind --threshold 30 --notify` is what the timer runs; run it
by hand to check without waiting for the timer, or `gpg-subkey status` for a
read-only listing with no exit-code side effect.

If `--revoke-old` was skipped (or a rotate failed partway) and `gpg-subkey
status` shows more than one non-revoked on-disk subkey of the same usage,
converge it without generating yet another new key:

```bash
gpg-subkey revoke --key <primary-fpr> --subkey <old-keyid>    # touch/PIN prompt via pinentry
gpg-subkey export --repo <dotfiles-checkout> --identity <personal|company>
gpg-subkey sync --repo <dotfiles-checkout> --identity <personal|company> --fix --yes
```

`revoke` refuses card-backed/stub subkeys the same way `rotate` does (§ above
— that residency is intentional, ADR-0003 Amendment 4, not something to
revoke). A revoke changes the key material, so `sync` will report fresh
GitHub/keyserver drift right after — re-run it until it reports none. See
the `gpg-subkey-rotation` Claude Code skill for the full step-by-step
completion checklist this section maps to.

### Keeping GitHub / keys.openpgp.org in sync after a rotation

`rotate`'s generate+revoke is the one irreversible step in this whole
sequence; the repo's `keys/<identity>.pub`, GitHub's registered GPG key, and
keys.openpgp.org's published copy are all just downstream *copies* of that
local keyring state, and they can drift independently of it and of each
other — this happened for real once (a `gh` CLI quoting bug silently failed
a re-upload, leaving GitHub showing "Unverified" on new commits until
noticed by hand). There is no shared transaction across GnuPG + the GitHub
API + an independent keyserver, so instead of trying to force one, run:

```bash
gpg-subkey sync --repo <dotfiles-checkout> --identity <personal|company>          # report drift
gpg-subkey sync --repo <dotfiles-checkout> --identity <personal|company> --fix    # converge it
```

`sync` compares the local keyring (source of truth) against `keys/*.pub`,
the GitHub GPG key registration, and keys.openpgp.org, and reports what's
out of date. `--fix` re-exports the stale file, and re-registers/re-sends
the updated key where needed (GitHub does not support updating a
registration in place — `--fix` deletes the stale entry and re-adds the
current export). It is safe to run repeatedly regardless of where a
previous attempt stopped. It only checks *this host's* `hosts/<host>.nix` —
`[S]` is per-machine (ADR-0003 Amendment §1), so a second host sharing the
same identity (e.g. a personal laptop alongside a personal desktop) is
expected to carry its own independent subkey, not this machine's — and it
never edits nix files itself; a stale `hosts/<host>.nix` is reported with
the same manual-update instruction `export` prints. If this host resolves
to a marker-less or not-yet-renamed hostname with no matching
`hosts/<host>.nix` at all, `sync` now reports that as drift too (`#423`) —
run `dotfiles/host` marker placement (ADR-0019) or add the host's module
before trusting a clean `sync` exit.

## Publishing the everyday SSH public key (the `[A]` subkey) on GitHub

Each identity's card-backed `[A]` subkey is its everyday SSH key (ADR-0003
Amendment 6), and `services.gpg-agent.enableSshSupport` makes `gpg-agent` serve
it to `ssh` (`home/modules/gpg.nix`). The public half is already committed in
`keys/<identity>.pub`, so deriving it needs no card. Use a throwaway keyring so
nothing is imported into the real one:

```bash
tmp="$(mktemp -d)"; chmod 700 "$tmp"
gpg --homedir "$tmp" --quiet --import keys/<identity>.pub
gpg --homedir "$tmp" --show-keys --with-subkey-fingerprint keys/<identity>.pub   # find the sub line marked [A]
gpg --homedir "$tmp" --export-ssh-key '<[A] subkey fingerprint>!'                # the "!" pins that exact subkey
rm -rf "$tmp"
```

Register the printed `ssh-ed25519 …` line in the GitHub web UI: profile picture →
Settings → "Access" → SSH and GPG keys → New SSH key, key type authentication
(GitHub Docs, "Adding a new SSH key to your GitHub account", retrieved
2026-11-18). It is done by hand on purpose: the `gh` token has no
`admin:public_key` scope, and giving it one would let the token holder add keys
to the account (ADR-0003 Amendment 6, item 4).

Read it back from the public list, which is what a third party sees
("Lists the verified public SSH keys for a user. This is accessible by anyone.",
GitHub Docs, REST "SSH keys", retrieved 2026-11-18):

```bash
curl -s https://github.com/<login>.keys
```

To let a server accept the key, append that output to the server user's
`~/.ssh/authorized_keys`. Removing a key from GitHub does not remove it from a
server that already copied it; revoke it on each server too.

Check that the card really answers (card inserted; the second command asks for
the card PIN and proves the registered public key pairs with the card):

```bash
ssh-add -L          # lists the [A] key as "cardno:…"
ssh -T git@github.com   # "Hi <login>! You've successfully authenticated"
```

## System layer: CPU priorities of the COSMIC desktop (system76-scheduler)

Rationale and measurements: the ADR-0001 Amendment for #1056. Pop!_OS's
`system76-scheduler` gives `/system.slice/*` nice 12, and the whole COSMIC
session inherits it. `config/system76-scheduler/desktop-priority.kdl` is the
correction: session and app scopes nice 0, `nix-daemon` in the packaged `batch`
profile (nice 19, `sched=idle`, I/O idle).

The system-manager declaration in `system/linux.nix` now uses this same source
(ADR-1228). It is evaluated separately from `hms`. Until a host is moved to
system-manager (the next section has the procedure), use the existing installer
below on that host.

Apply (root; a host without `/usr/share/system76-scheduler` skips it):

```bash
./scripts/install-packages.sh --dry-run   # look for "Would install /etc/system76-scheduler/..."
./scripts/install-packages.sh             # installs the file, then restarts com.system76.Scheduler
```

The script also installs the apt packages listed in `apt-packages.txt`.
For the drop-in alone, the two lines it runs are
`sudo install -D -m 0644 config/system76-scheduler/desktop-priority.kdl /etc/system76-scheduler/process-scheduler/desktop-priority.kdl`
and `sudo systemctl try-restart com.system76.Scheduler.service`.
The restart matters: `systemctl reload` re-reads the files but does not
re-assign processes that already have an assignment.

Check (no root needed). Expect nice 0 for `cosmic-session`, `alacritty` and
the other apps, -3 for `cosmic-comp`, 19 for `nix-daemon`:

```bash
ps -eo pid,ni,cls,comm,cgroup | grep -E 'cosmic-session|cosmic-comp|alacritty|nix-daemon'
```

Roll back: `sudo rm /etc/system76-scheduler/process-scheduler/desktop-priority.kdl`
then `sudo systemctl restart com.system76.Scheduler.service`.

The `foreground` assignment does not work under COSMIC, and there is nothing to
configure: the daemon does not look at focus, it only learns the foreground
process when something calls `SetForegroundProcess(pid)` on D-Bus, and the only
caller found is pop-shell, a GNOME Shell extension (#1214; sources and dates in
the ADR-0001 Amendment for #1056). Whole-session nice 0 above is therefore the
whole effect; a foreground/background split would need a COSMIC-side caller.

Things this does not settle: `.service` apps autostarted by the session
(`app-*@autostart.service`) stay at the packaged `session-services` nice 9.

## System layer: applying the system-manager and nix-darwin declarations (ADR-1228)

ADR-1228 declares the system layer in `system/linux.nix` (system-manager,
`systemConfigs.vega` / `systemConfigs.arcturus`) and `system/darwin.nix`
(nix-darwin, `darwinConfigurations.altair`). CI only evaluates and builds them;
applying is a root operation on each machine, kept apart from `hms`. One host
at a time, run from this repository's checkout on that host (`~/.ghr/...`,
`git pull --ff-only` first). The commands use `--inputs-from .`, so the tool is
the revision this flake pins, not a floating `github:` ref. Sources: the pinned
upstream trees (system-manager `8c7a4b84`: `docs/site/how-to/rollback.md`,
`docs/site/reference/cli.md`, `nix/modules/etc.nix` `replaceExisting`;
nix-darwin `d31953cf`: `pkgs/nix-tools/darwin-rebuild.sh` lines 149-150,
`modules/system/etc.nix` lines 82-90), read 2026-11-11.

### vega and arcturus (system-manager)

What it manages: only `/etc/system76-scheduler/process-scheduler/desktop-priority.kdl`
(`replaceExisting = true`). Before the first apply, that path is a regular file
written by `install-packages.sh`. system-manager moves it to
`desktop-priority.kdl.system-manager-backup` and puts its own link in place;
`deactivate`, or removing the entry from the declaration, restores the backup.

1. Before: build the configuration without root, and record the current state.

   ```bash
   nix build .#systemConfigs."$(hostname)" --no-link
   cmp config/system76-scheduler/desktop-priority.kdl /etc/system76-scheduler/process-scheduler/desktop-priority.kdl && echo same
   ls -l /etc/system76-scheduler/process-scheduler/
   ```

2. Apply (asks for the sudo password):

   ```bash
   nix run --inputs-from . system-manager -- switch --flake ".#$(hostname)" --sudo
   sudo systemctl try-restart com.system76.Scheduler.service
   ```

   The restart is the same reason as in the section above: a reload does not
   re-assign processes that already have an assignment. The file's content is
   unchanged by the move, so the priorities do not change.

3. Check: the path is now managed, the backup exists, the content still
   matches the source, and the daemon runs.

   ```bash
   ls -l /etc/system76-scheduler/process-scheduler/desktop-priority.kdl*
   cmp config/system76-scheduler/desktop-priority.kdl /etc/system76-scheduler/process-scheduler/desktop-priority.kdl && echo same
   systemctl is-active com.system76.Scheduler.service
   ps -eo pid,ni,cls,comm,cgroup | grep -E 'cosmic-session|cosmic-comp|alacritty|nix-daemon'
   ```

4. Roll back, either to the previous generation or out of system-manager
   entirely (the second restores the `.system-manager-backup` file):

   ```bash
   sudo nix-env --profile /nix/var/nix/profiles/system-manager-profiles --rollback
   nix run --inputs-from . system-manager -- activate --store-path "$(readlink -f /nix/var/nix/profiles/system-manager-profiles)" --sudo
   # or
   nix run --inputs-from . system-manager -- deactivate --sudo
   ```

   The upstream how-to (`docs/site/how-to/rollback.md`) writes `activate --sudo`
   alone, but in the pinned revision `activate` is a hidden subcommand whose
   `--store-path` is required (`crates/system-manager/src/main.rs` lines
   255-264), so the profile's target is passed explicitly. Not yet run on a
   machine; if it fails, `deactivate` is the fallback.

After the move, do not run the drop-in step of `install-packages.sh` on that
host: its `sudo install -D …desktop-priority.kdl` would replace the managed
link with a regular file. The apt part of the script stays in use (ADR-1228:
apt and the installer remain until the migration is done).

### altair (nix-darwin)

What it manages: Homebrew only. `homebrew.extraConfig` reads the literal
`packages/declarative/Brewfile`, with `cleanup = "none"`, no auto-update and no
upgrade, so activation runs `brew bundle` for what is already declared and
removes nothing. `/etc/periodic.conf.local` (the `/tmp` retention) is not in
this declaration; `install-packages-darwin.sh` keeps installing it.

1. Before: build without activating.

   ```bash
   nix build .#darwinConfigurations.altair.system --no-link
   ```

2. Apply. `darwin-rebuild` refuses `switch`, `activate` and `rollback` unless it
   runs as root:

   ```bash
   sudo nix run --inputs-from . nix-darwin#darwin-rebuild -- switch --flake .#altair
   ```

   If it stops with "Unexpected files in /etc, aborting activation", it lists
   the files it would overwrite. Check that nothing in them is needed, rename
   each to `<file>.before-nix-darwin`, and run the command again.

3. Check: `darwin-rebuild --list-generations` shows the new generation, and
   `brew bundle check --file=packages/declarative/Brewfile` reports that the
   Brewfile's dependencies are satisfied.

4. Roll back: `sudo darwin-rebuild --rollback` (after the first switch,
   `darwin-rebuild` is on the PATH).

Record each host's result (the commands' output and the check above) as a line
in that host's verification ledger (`verify-ledger: <host>`, ADR-1529), not as a
new Issue.

## Freeze trace (vega): atop's raw recording

Rationale: ADR-1237 (#249 is on hold; its first revisit
condition is "the freezes remain in a CPU-heavy interval after the updates").
`home/hosts/vega/atop-trace.nix` runs `atop -w` as a user service on `vega` only:
one raw file per day, `~/.local/state/atop/atop_YYYYMMDD`, every 10 seconds, the
last 3 days kept (about 65 MB a day, measured 2026-10-28). It runs without root,
so short-lived processes that exit between two samples are not recorded.

When the desktop freezes, leave a mark with the time:

```bash
logger -t freeze-mark "UI froze for a few seconds"
```

Read it back later (no root needed):

```bash
journalctl --user -t freeze-mark --since today        # when the marks were left
atop -r ~/.local/state/atop/atop_$(date +%Y%m%d)      # t = next sample, T = previous, b = jump to a time
atop -r ~/.local/state/atop/atop_$(date +%Y%m%d) -P PSI | tail -n 30   # pressure (parseable); avg10 / avg60 / avg300
```

Check the service is recording (after `hms`; the file should grow every 10 seconds):

```bash
systemctl --user status atop-trace.service
ls -l ~/.local/state/atop/
```

How to read it (the decision table in the #249 comment of 2026-10-26): a freeze
that coincides with a high CPU `some` pressure points to the scheduler priorities
first; a freeze with low pressure while `cosmic-comp` spikes in CPU is a
compositor problem to report upstream. Judge only after 1–2 days of recording.
Write the judgement (which freeze, which interval, which reading of the table) into
ADR-1237 itself, not into an Issue: #249 is closed and the ADR is the canonical record
of the hold and its revisit conditions (ADR-1237 "残る作業と未確認の事項", ADR-1529).
To stop: `systemctl --user disable --now atop-trace.service`.

## Obsidian vault backup

`home/hosts/vega/obsidian.nix` installs Obsidian, restic, `bws`, and
`obsidian-backup` on `vega` only. Obsidian is wrapped with nixGL like
the other Electron GUI applications. Three persistent systemd user timers run
a daily backup, weekly retention/health maintenance, and a monthly restore
acceptance test.

The synchronization remote and the backup remote are deliberately separate:
Self-hosted LiveSync uses Cloudflare R2, while restic uses Backblaze B2 through
its S3-Compatible API. Synchronization is not a backup.

### Self-hosted LiveSync (operating notes)

This section holds the rules; real values (bucket, endpoint, entry names,
expiry dates) stay out of this public repository (ADR-0034).

- **What it is.** Self-hosted LiveSync is the Obsidian plugin that
  synchronises the vault between hosts and the phone through an
  object-storage remote (Cloudflare R2 above). The plugin runs only while
  Obsidian has a window, which is why `vega` starts Obsidian at login (#1196).
  Replacing the plugin on `vega` with the official CLI's `daemon` is declared
  (off by default, `dotfiles.obsidian.livesync.enable`) in
  `home/modules/obsidian-livesync.nix` and described in
  [`docs/agents/obsidian-livesync-cli.md`](agents/obsidian-livesync-cli.md);
  it is tracked in #1328 (the investigation is #1327). Until it is enabled on
  `vega`, this section describes the plugin.
- **Where the design record lives.** The history of the setup (remote type,
  encryption method, sync interval and why, credential placement, the
  procedure for adding a device, key expiry) is in a closed Issue of the
  private repository that holds personal state, not in this repository. Search
  that repository, not only this one, before saying "there is no record"
  (2026-11-01: a search limited to this repository gave exactly that wrong
  answer).
- **Where the credentials are.** The connection settings are an ordinary
  password-manager item (login item), **not** a Bitwarden Secrets Manager
  secret — the Secrets Manager project above holds only the restic secrets.
  The item's name is not written here; the private record names it. This
  repository has no unattended reader for an ordinary login item (the existing
  Bitwarden integration reads only Secrets Manager, `crates/obsidian-backup`),
  which is why #1328 keeps a separate copy in Secrets Manager for the daemon.
- **Adding a device.** Generate a new Setup URI on a device that already syncs
  normally, and follow the plugin's "Add another device" procedure on the new
  device. The Setup URI is protected by its own passphrase, separate from the
  vault's end-to-end encryption passphrase; store both securely and do not send
  the URI and its passphrase through the same channel. Do not reuse the initial
  Setup URI produced when the remote was provisioned. Source: the plugin's
  documentation (vrtmrz/obsidian-livesync, `docs/setup_own_server.md`, lines
  198 and 220-226, and the `quick_setup.md` sections it links, "Create a Setup
  URI for another device" and "Add another device"; the setup guide was read on
  2026-11-05, the linked `quick_setup.md` sections were **not** read). The menu
  names on the installed plugin version are unconfirmed; follow the plugin's own
  wizard on the device.
- **Key expiry.** The remote's access key has an expiry date recorded in the
  private record above. This repository does not hold it; check that record and
  the remote's key list before the date, and rotate through a new key plus an
  updated Setup URI on every device.
- **Before touching the sync remote or the daemon.** Stop Obsidian (and the
  daemon, once #1328 lands), take a restore point as in the restore section
  below, and read #1327's finding: starting the daemon against an empty local
  database without the settings write flag makes it re-create every file's
  revision and can delete local files.

### One-time Backblaze and Bitwarden setup

1. Create a private Backblaze B2 bucket with Object Lock disabled. Set its
   lifecycle to **Keep only the last version**; restic's S3 backend hides
   deleted objects, and without this rule B2 retains those hidden versions.
2. Create a bucket-scoped, read-write B2 application key. Record the bucket's
   S3 endpoint.
3. In Bitwarden Secrets Manager, create one project containing exactly these
   secret names:

   | Secret | Value |
   |---|---|
   | `RESTIC_REPOSITORY` | `s3:<B2 endpoint>/<bucket>/<prefix>` |
   | `RESTIC_PASSWORD` | A generated restic repository password |
   | `AWS_ACCESS_KEY_ID` | The B2 application key ID |
   | `AWS_SECRET_ACCESS_KEY` | The B2 application key |

4. Create a machine account with **read-only** access to that project and no
   other project. Generate an access token for this host.
5. Store only that revocable machine token in the login keyring:

   ```bash
   obsidian-backup configure-token
   ```

   The prompt does not echo the token. The token is not a recovery secret:
   do not duplicate it into a file or another vault. Revoke and replace it
   when rebuilding the PC. The four payload secrets remain solely in Secrets
   Manager and are injected by `bws run`; they are never materialized as an
   environment file.

The Home Manager module configures the US Bitwarden service and disables bws
state files. Without that opt-out, bws can reuse an encrypted local session for
up to an hour after the machine token is revoked; the backup path instead
re-authenticates from the Keyring token on every run.

6. Initialize the repository, run the first backup, and inspect the snapshot:

   ```bash
   obsidian-backup init
   obsidian-backup backup
   systemctl --user list-timers 'obsidian-backup*'
   ```

The user manager is tied to the graphical login session (`gpg.nix` rejects
linger), so GNOME Keyring is already unlocked when these timers run. If the
keyring is locked, Bitwarden is unavailable, a secret is missing, or B2
rejects a request, the command exits non-zero; timer failures also emit a
Herdr notification rather than reporting a success-shaped fallback.

### Stale-backup detection (#1170)

`--notify` only reports a unit that starts and then fails. A unit that cannot start at
all (a missing executable, `status=203/EXEC`, as from 2026-10-03 when `obsidian-backup`
was missing from `dotfiles-tools`) or a timer that never fires reports nothing, and the
vault went unbacked-up for about 25 days before `hms` showed a degraded user session.

`obsidian-backup.service` therefore touches a success stamp
(`~/.local/state/dotfiles/obsidian-backup-last-success`) in `ExecStartPost`, which only
runs after a successful `ExecStart`. `obsidian-backup-stale-check.timer` runs daily and
fails `obsidian-backup-stale-check.service` (and raises a Herdr toast) when the stamp is
older than 3 days. The check depends only on coreutils, findutils and herdr, not on the
backup script, so a broken backup body cannot silence it. A missing stamp (the first run
after this check is deployed) is created at that moment, so the 3-day grace starts at the
first check.

```bash
systemctl --user status obsidian-backup-stale-check.service
ls -l ~/.local/state/dotfiles/obsidian-backup-last-success   # mtime = last success
```

### Retention, health checks, and restore tests

The weekly maintenance service retains 7 daily, 5 weekly, and 12 monthly
snapshots, prunes unreferenced data, then runs `restic check`:

```bash
systemctl --user start obsidian-backup-maintenance.service
journalctl --user -u obsidian-backup-maintenance.service
```

The acceptance restore unit restores the latest snapshot into a private
temporary directory and byte-compares three fixtures with the live vault. It
never writes into the live vault:

```bash
systemctl --user start obsidian-backup-restore-test.service
journalctl --user -u obsidian-backup-restore-test.service
```

`obsidian-backup-restore-test.timer` runs this automatically once a month
(`obsidian-backup-maintenance`'s weekly `restic check` only validates
repository metadata, it never reads a snapshot's actual payload back — this is
the layer that does). The three fixtures it compares —
`acceptance/roundtrip.md`, `acceptance/attachment.png`, and
`acceptance/attachment.pdf` — are permanent vault contents, not a
one-time setup artifact: `systemd.user.services.obsidian-backup-restore-test`
in `home/hosts/vega/obsidian.nix` hardcodes those paths, so the unit fails with
"source fixture is missing" if they are ever deleted from the vault.

For an ad-hoc restore test, pass one or more vault-relative files:

```bash
obsidian-backup restore-test journal/2026/2026-09-22.md
```

For a real recovery, first stop Obsidian and LiveSync, then use restic directly
with secrets injected from the same machine account. Restore into an empty
staging directory, inspect it, and only then copy the intended files into the
vault. Never target the live vault with an unreviewed `restic restore`.

### Rotation and removal

- Rotate a B2 application key by updating both AWS-named secrets in Bitwarden,
  running a backup and restore test, then revoking the old B2 key.
- Rotate the machine token with `obsidian-backup clear-token`, revoke it in
  Bitwarden, issue a replacement, and run `obsidian-backup configure-token`.
  Set the Bitwarden access token's own Expiration to roughly one year — the
  same annual cadence ADR-0003 uses to bound the `[S]` GPG subkey — so a
  missed manual rotation still lapses on its own instead of remaining valid
  indefinitely.
- Remove this host's automation by disabling both timers and clearing the
  machine token. Removing the Home Manager module removes the commands and
  units but intentionally does not delete any B2 data.

## Scanned handwritten notes: the `study-intake` timer

`home/modules/study-intake.nix` runs a skill named `study-intake`, which lives in a
private repository, with `claude -p` on a timer. The skill reads the scanned PDFs
from a Google Drive inbox folder, writes per-section transcriptions into the vault,
and writes one notification line to the file named by `--notify-out`. This module
only starts it and shows that line as a Herdr toast. The private repository's path
is not written here; the private wrapper passes it as `dotfiles.studyIntake.workdir`.

It is **off by default** (`dotfiles.studyIntake.enable = false`). Enable it from the
private wrapper only after these have been checked on the host that will run it
(none is verified yet; they need the real scanner and notebook):

- An unattended `claude -p` can call the Google Drive connector tools listed in
  `allowedTools`. A listing or download that asks for a permission fails the run.
- The skill, started from the prompt in the module, is found and runs to the end.
- The transcription of a real handwritten page is good enough to trust.

Notes on operating it:

- Each tick starts `claude -p` once, even when the inbox is empty (the skill's first
  step is the Drive listing), so `calendar` (default every 15 minutes, 07:00-23:59)
  trades latency against Claude usage. Tune it after measuring a day.
- The vault reaches the phone through whichever LiveSync runs on this host (the
  Obsidian autostart, or the LiveSync CLI daemon when enabled). While the host is
  asleep or logged out the timer does not run and nothing syncs.
- The notification goes to the desktop only (Herdr). `PushNotification` does not reach
  a phone from an unattended `claude -p` (measured 2026-11-08: "Mobile push not sent
  (Remote Control inactive)"). The phone route is undecided; when it is, change the one
  `herdr notification show` line in the runner.
- A failed run (non-zero exit, or the `timeout`) shows a toast and leaves the unit
  failed (`systemctl --user --failed`, and `hms` reports it as degraded). The last run's
  output is in `~/.local/state/dotfiles/study-intake/last-run.log`.

## Café Wi-Fi: Tailscale mesh, exit node, host firewall

Rationale and the two-stage (cloud-now, home-later) shape:
[ADR-471](adr/471-cafe-wifi-tailscale-mesh-and-host-firewall.md).

### Joining a device to the tailnet

1. **Linux (`vega`, `arcturus`):** `./scripts/install-packages.sh` installs
   `tailscaled` (via Tailscale's own apt repo) and brings it up on first
   install — a login URL is printed; open it in a browser to authorize the
   device. Re-running the script later is a no-op for this step.
2. **macOS (`altair`):** `./scripts/install-packages-darwin.sh` installs the
   `tailscale-app` cask (Standalone variant — it can use an exit node, which
   is the point of this setup). First launch needs a one-time manual approval
   of its system extension: System Settings > Privacy & Security > allow the
   Tailscale extension, then open Tailscale.app and log in. It cannot run the
   Tailscale SSH server — only the open-source `tailscaled` can, and that
   variant cannot use an exit node (Tailscale KB 1065) — so `altair` is
   reachable by SSH from nowhere over the tailnet; it is an SSH client only.
3. **Phone (iOS/Android):** install the official Tailscale app from the
   App Store / Play Store and log in with the same account. No repo config
   applies to a phone — it participates in the ACL policy below purely by
   virtue of being logged into the same tailnet.

### Firewall

Run `./scripts/setup-firewall.sh` on every joined Linux/macOS host, at home
and on café Wi-Fi alike — the rule set is identical everywhere by design
(ADR-471). `--dry-run` prints the plan without touching anything or
invoking `sudo`.

### Mullvad exit node (until the home Raspberry Pi/K8s stack exists)

Exit node selection is declared, not run by hand on every session:
`home/modules/tailscale.nix` writes a small closed-vocabulary prefs file
(`~/.config/dotfiles/tailscale-prefs`: `exit_node`,
`exit_node_allow_lan_access`, `shields_up`, `ssh`) from its
`dotfiles.tailscale.*` options — the identity modules set the person-level
values, and the private wrapper flake supplies `exit_node` — and `hms` applies
it via
`tailscale-prefs apply` (`crates/tailscale-prefs`, `home/modules/
tailscale.nix`) after every switch — warn-only, so a missing/unauthenticated
Tailscale install never fails the switch. Personal devices stay on the
Mullvad exit node at all times (no per-location toggle); `arcturus` stays
off it by default. One-time setup and the manual override for `arcturus`:

1. In the [Tailscale admin console](https://login.tailscale.com/admin),
   enable the Mullvad exit-node add-on (currently $5/month for 5 devices):
   General settings > Mullvad VPN > Configure, through checkout. Do **not**
   press "Add devices" — which devices may use Mullvad is declared by the
   `nodeAttrs` section of `config/tailscale/policy.hujson` (paste it as
   described in "ACL policy" below), and Tailscale does not allow managing
   that access from the admin console and the policy file at the same time.
2. Run `tailscale exit-node list` to see the available Mullvad nodes, then
   declare the chosen node's name as `dotfiles.tailscale.exitNode`
   (`home/modules/tailscale.nix`) in the private wrapper flake's
   `extraModules` (ADR-0034) — the node name is a private machine-state
   value, so this repository carries only the option, never the value. Do
   not use `auto:any` — it can fall back to a Mullvad node that is not
   currently reachable. Then re-run `hms`; a local edit of
   `~/.config/dotfiles/tailscale-prefs` would not survive, because the next
   switch rewrites it from the declaration. The option must already exist on
   pushed main before the wrapper sets it, or the wrapper's evaluation fails.
   `exit_node_allow_lan_access=true` keeps directly-connected subnets (e.g.
   the home LAN printer) reachable while the exit node is active.
3. On `arcturus` (company), select an exit node manually only while
   actually on café Wi-Fi — this bypasses the declared prefs for the
   current session, and the next `hms` clears it back to unset:
   ```bash
   tailscale set --exit-node=<mullvad-node-name>
   ```
4. Verify: `curl https://am.i.mullvad.net/connected` should report a
   Mullvad IP while an exit node is set.

### ACL policy

`config/tailscale/policy.hujson` is the source of truth for the tailnet's
access boundary (personal devices reach each other and the internet exit;
`arcturus` reaches only the internet exit). Its `ssh` section lets personal
devices SSH to each other, but only a Linux host runs the SSH server
(`dotfiles.tailscale.ssh`, on for Linux personal hosts and off on `arcturus`
and `altair`), so in practice it applies between Linux hosts. Paste its
contents into the admin console's Access Controls editor (Policy File) after any change —
this repository has no API credential to push it automatically, and no
private tailnet name/email is ever written into this file (ADR-0034).

### Printer: static IP, no mDNS discovery

Reserve the printer's IP in the router's DHCP settings so it never changes,
then register it by IP rather than by discovery (mDNS/Bonjour is not opened
through the host firewall above):

```bash
# Linux (CUPS), most modern printers support driverless IPP Everywhere:
lpadmin -p <name> -E -v ipp://<printer-ip>/ipp/print -m everywhere
```

On macOS: System Settings > Printers & Scanners > Add Printer, Scanner, or
Fax… > enter the printer's IP address directly (protocol: AirPrint or IPP).

### Migrating to Headscale (once the home Raspberry Pi/K8s stack exists)

1. Stand up Headscale on the home stack (out of scope for this repository —
   see the ADR's two-stage table).
2. On every device: `tailscale login --login-server <headscale-URL>`
   (Linux/macOS CLI) or the platform-specific "use a custom/alternate
   coordination server" option (iOS/Android/macOS GUI, see Headscale's own
   "Connect" docs for the exact menu path on each platform).
3. Re-paste `config/tailscale/policy.hujson` into Headscale's ACL config.
4. Point the personal devices' exit node at the home stack instead of
   Mullvad, then cancel the Mullvad exit-node add-on.
5. Point Self-hosted LiveSync at the tailnet-internal CouchDB instead of
   Cloudflare R2 (outside this repository's scope; see `obsidian.nix`'s own
   backup section above — the sync remote and the backup remote stay
   separate either way).

## Switching to Codex CLI for a week

For the ADR-0032 Amendment (#531) social experiment ("1 week Claude-off,
Codex CLI instead"). Codex CLI itself is a scoped exception like `claude`
(ADR-457 Amendment) — the native installer is the source of truth, and
`~/.codex/config.toml` is not managed by home-manager at all.

1. **Apply the latest hooks.** `hms` (or `hms .` from a topic worktree)
   deploys `~/.codex/AGENTS.md` (the build-time merge, see
   `docs/agents/global-agents-md.md`) and registers every hook this repo
   owns into `~/.codex/hooks.json`.
2. **Trust the newly registered hooks once.** Codex persists hook trust as
   a hash per `(hooks.json path, event, index)` in `~/.codex/config.toml`'s
   `[hooks.state]` table (see the dump in this repo's own herdr integration
   notes) — a hook this repo just added is untrusted until approved
   interactively. Run `codex` and use the `/hooks` TUI command; it lists
   every registered hook and lets you trust them in bulk. Skipping this
   step does not break anything silently — an untrusted hook simply never
   runs, so the Codex-side parity this repo built (stack-base-guard,
   pr-gate, codex-plan-gate, …) is a no-op until trusted.
3. **Sanity-check the wiring without a real session:**

   ```bash
   echo '{"tool_name":"Bash","cwd":"'"$PWD"'","tool_input":{"command":"git stash pop"}}' \
     | ~/.claude/hooks/git-stash-guard --host codex   # expect a deny JSON
   echo '{"hook_event_name":"Stop","session_id":"smoke","last_assistant_message":"no plan"}' \
     | ~/.codex/hooks/codex-plan-gate   # expect no output (no <proposed_plan>)
   ```

   For an end-to-end pass through Codex's own harness (not just the hook
   script directly), `codex exec --dangerously-bypass-hook-trust` runs a
   one-shot prompt with hook trust bypassed — useful to confirm a hook
   actually fires and its JSON is accepted, but it skips the trust step
   above, so also verify step 2 separately before relying on it day to day.
4. **During the week:** the same completion definition applies (commit →
   push → `gh pr create` in one motion, PR body skeleton, attribution
   footer) — `pr-gate` / `attribution-guard` / `pr-title-guard`
   now gate Codex the same way they gate Claude. `config/codex/
   AGENTS.codex.md` carries the Codex-specific wording for the
   instruction-level half of this (the self-check commands to run before
   emitting a `<proposed_plan>`).
5. **Switching back:** nothing to revert — the hooks stay registered
   permanently (they are agent-scoped by which `hooks.json`/`settings.json`
   they live in, not by a toggle), so a future Codex session picks up
   exactly where this one left off. If a hook's behavior needs to be
   paused without waiting for a PR, every hook in this family has its own
   escape hatch (e.g. `SKIP_STACK_BASE_GUARD=1`,
   `touch ~/.codex/codex-plan-gate/skip` — see each hook's own doc under
   `docs/claude/`).

## spotify-player: your own client ID

`home/identities/personal/spotify-player.nix` (#861) installs `spotify_player` on the
personal hosts. Out of the box it authenticates with ncspot's shared client ID,
whose request quota is shared by every user of it; the first Web API calls after
login came back `429 Too Many Requests`. Registering your own application gives
a quota of your own. The ID is a machine-state value, so it is not written here
([ADR-0034](adr/0034-machine-state-wrapper-flake.md)): the private wrapper flake
sets it, and this section is the rule for getting it.

Prerequisite: a Spotify Premium account (spotify-player's README states it is
required).

1. **Log in to the dashboard.** Open <https://developer.spotify.com/dashboard>
   and sign in with the Spotify account. Done when the page shows a
   **Create app** button.
2. **Create the app.** Press **Create app** and fill in:

   | Field | Value |
   |---|---|
   | App name | `spotify-player` |
   | App description | `terminal client (aome510/spotify-player)` |
   | Redirect URIs | `http://127.0.0.1:8989/login` |
   | API/SDK question | the Web API option |
   | Developer Terms of Service | tick the checkbox |

   Leave **Website** empty unless the form insists, then use
   `https://github.com/aome510/spotify-player`. Press **Save**. Use the
   numeric loopback address: Spotify does not allow `localhost` as a redirect
   URI, and allows plain `http` only for a loopback address. Done when the new
   app's overview page opens and shows a **Client ID**.
3. **Copy the Client ID.** Do not copy the Client Secret; PKCE does not use it.
4. **Hand it to the wrapper flake.** In the private wrapper flake, set
   `dotfiles.spotifyPlayer.clientId = "<Client ID>";` in an extra module and run
   `hms`. Done when `~/.config/spotify-player/app.toml` contains a `client_id`
   line.

Sources: Spotify for Developers, "Apps"
(<https://developer.spotify.com/documentation/web-api/concepts/apps>) and
"Redirect URIs"
(<https://developer.spotify.com/documentation/web-api/concepts/redirect_uri>),
accessed 2026-10-20; the spotify-player README, accessed 2026-10-20. The labels
**Create app** and **Save** were seen on the dashboard on 2026-10-20; the other
field labels follow the documentation and are not confirmed against the
current form.

### First login

Run `spotify_player` (the TUI) once in a terminal. It opens an authorization
page in the browser by itself; approve in that tab only. Tabs left over from an
earlier attempt carry a different one-time challenge, and approving one of them
makes the running process fail with `invalid_grant: code_verifier was
incorrect`. Pasting the printed URL by hand showed `Redirect_uri: Not Present`
once; the cause was not established, so use the tab that opened itself. The
credentials land in `~/.cache/spotify-player`.

What to expect, as observed on 2026-10-20 (vega, 0.25.1):

- The TUI becoming the active device can resume the account's last playback
  immediately, so sound may start on the default output as soon as it comes up.
  Lower the volume first. `spotify_player playback pause` stops it.
- GETs to `me/playlists` and `playlists/` go through the shared ncspot client
  by default (the `ncspot_only_get_endpoints` setting, per spotify-player's
  config documentation), so the playlist list waited about 20 seconds on a
  rate-limit retry even with an ID of our own.
- `spotify_player authenticate` on 0.23.0 only logs in and saves nothing; the
  first TUI start is what stores credentials. Its behaviour on 0.25.1 was not
  tried.
- Once credentials exist, CLI subcommands such as `spotify_player search` work
  without the TUI running, and make no sound.

## Which layer does a new tool go in?

Decision flow for adding a tool, per
[ADR-0001](adr/0001-home-manager-as-source-of-truth.md) /
[ADR-0002](adr/0002-runtimes-and-hybrid-translation.md):

1. **Just trying it out?** Don't install it at all:

   ```bash
   nix shell nixpkgs#<tool>   # throwaway shell with the tool on PATH
   nix run nixpkgs#<tool>     # one-shot run
   , <command>                # comma (home.packages, #4 Layer 1): runs
                               # <command> once via nix-locate, no attribute
                               # name to type when it doesn't match the
                               # binary (e.g. `, rg` finds ripgrep)
   ```

   Nothing lands in any profile, so there is nothing to reclaim later.

2. **Needs root, or is a system service / driver / display-stack piece?**
   → the apt **system layer**: add it to
   `packages/declarative/apt-packages.txt` and install via
   `scripts/install-packages.sh`.

3. **Project-scoped toolchain** (language versions, per-repo pins)?
   → `mise` / `direnv` / `rustup`, declared in the project — not in this repo.

4. **Everything else** (user-space CLI, GUI app, font, prompt tooling)
   → **home-manager**, the default: add it to `home/modules/packages.nix`
   (or the topical module) and run `hms`. The other layers
   are escape hatches, not alternatives.

A tool that already slipped in ad hoc (apt / `cargo install` / `npm -g` /
pipx) should be reclaimed into the right layer. `detect-drift`(#4, Layer 2,
`crates/detect-drift`)reports these on demand:

```bash
detect-drift                                       # human-readable report, exit 1 if drift found
detect-drift --porcelain                           # TSV: layer, name, nixpkgs attribute candidate
detect-drift --file-issue <private-owner>/<private-repo>   # file/comment on a `drift`-labelled Issue
```

The inventory `--file-issue` reports is a machine-state real value (ADR-0034),
so its destination must be a **PRIVATE** repository — `detect-drift` checks
`gh repo view <repo> --json visibility` itself and fails closed (exit 3,
files nothing) on anything else, including the public `tarotene/dotfiles`.
The weekly systemd/launchd timer (`home/modules/drift.nix`) only exists when
`dotfiles.detectDrift.issueRepo` is set — this repo's own source never sets
it (the value is real, ADR-0034), so on a host with no private wrapper flake
module for it, the timer is simply absent and detection is manual-only.

The `--file-issue` exit code reflects delivery, not drift presence: 0 =
delivered (issue filed/commented, or nothing to report after ADR-0025
filtering), 3 = delivery failed (including the visibility check). This
differs from the plain/`--porcelain` contract (0 = clean, 1 = drift) because
cargo/npm/pipx have no declaration file, so every installed package is a
drift candidate — treating drift presence as unit failure would make the
weekly timer's `detect-drift.service` fail permanently.

The apt layer needs a host-local baseline (`detect-drift apt-baseline
--init` at provisioning time, or `--from-history` to retrofit an existing
host) or it reports Pop!_OS's `distinst` seed packages as drift on every
run — see "2b. Snapshot the apt drift baseline" and "Retrofitting the apt
drift baseline on an existing host" in `docs/cutover-runbook.md` (#445).

It never installs, removes, or modifies anything — deciding whether a
drifted package belongs in a layer above, or should stay an intentional
escape hatch, is still the human judgment call this section describes.

Once a tool's layer is decided, a second question applies whenever it needs a
concrete value (a bucket name, a project ID, a ping URL, a PRIVATE repo name):
does this repo need the **rule** (a derivation procedure with a placeholder,
public, this repo) or the **value itself** (private, the wrapper flake,
[ADR-0034](adr/0034-machine-state-wrapper-flake.md))? This repo never
names the wrapper flake — see `crates/hms`'s `private-hub` marker. Note
that `hms .` on a host with that marker registered now routes through the
wrapper by default (ADR-0034 Amendment, 2026-09-27), so every private value
module still applies; `hms . --public-only` is the explicit opt-out that
applies this PUBLIC worktree alone, dropping them.

### Ad-hoc installers must never prepend to PATH

Whatever the layer, an installer that puts its own directory at the **front**
of PATH breaks the whole decision flow above. nix enters PATH at
`/etc/profile.d/nix.sh` — system level, before any user file runs — so a
user-level prepend does not merely "come later", it **always outranks nix**.
The result is silent: a `cargo install`ed alacritty 0.15.1 answered to
`alacritty` for months while `home/modules/desktop.nix` declared 0.17.0-nixgl,
and nine other tools were shadowed the same way
([ADR-0029](adr/0029-path-precedence-enforces-source-of-truth.md)).

The order this repository guarantees:

```
$HOME/.local/bin  →  <nix profile>  →  <system>  →  ad-hoc installer dirs
```

So, when adding anything to the shell startup path:

- **Append, never prepend**, for any `$HOME`-local installer directory
  (`.cargo/bin`, `.deno/bin`, `.bun/bin`, …). `config/shell/common_env` is the
  place for it; `config/shell/profile` (deployed as `~/.profile`) is the one
  that governs the *graphical* session.
- **Do not `source` an installer's env script** if it prepends —
  `. "$HOME/.cargo/env"` is exactly that. Leave the file on disk (it no-ops
  once the directory is already on PATH), just stop sourcing it.
- `rustup-init`, if it is ever run here, needs **`--no-modify-path`**.
  `~/.profile` is a read-only store symlink, so the installer's attempt to
  amend it fails with `could not amend shell profile`. That failure is by
  design and harmless — PATH is already correct at that point — but the flag
  avoids the noise. Note `rustup` itself is declared in
  `home/modules/runtimes.nix`, so `rustup-init` should not be needed at all.

`$HOME/.local/bin` is the one exception to "nix always outranks the rest": it
comes first in PATH on purpose, and one entry there — `claude` — is
deliberately the *only* claude on the system, not a shadow of a nix package
(nixpkgs' `claude-code` is not declared at all — ADR-457, a scoped exception
to ADR-0001). It is a symlink into `~/.local/share/claude/versions/…`, kept
live by the CLI's own self-updater (background auto-update disabled by
declaration, manual `claude update` re-syncs the model pin —
`docs/cutover-runbook.md`'s "Installing Claude Code" section);
`claude-plan-model` (`crates/claude-plan-model`) resolves concrete model IDs from that *installed*
binary's baked-in model catalog, so a Nix-managed copy trailing upstream by
dozens of patches would silently swap the binary `claude-plan-model` depends
on ([#313](https://github.com/tarotene/dotfiles/issues/313)).
Other `.local/bin` names that happen to collide with a nix package (e.g.
`mise`, `uv`, `uvx`) are not exceptions — those should resolve to the nix
profile, and any ad-hoc binary left in `.local/bin` for them is drift to
reclaim, not a case to add here.

To check whether something is currently shadowed:

```bash
comm -12 <(ls ~/.cargo/bin) <(ls ~/.nix-profile/bin)   # names present in both
command -v <tool>                                      # which one actually wins
```

For a **GUI app** landing in step 4, check how it actually reaches fcitx5 — it is
not obvious, it differs per app, and guessing has cost real time here. There are
three routes, and the app picks one:

| route | who takes it | fcitx5 frontend |
|---|---|---|
| `zwp_text_input_v3` | native Wayland apps | `wayland_v2` |
| GTK/Qt immodule (`im-fcitx5.so`, D-Bus) | apt apps, with `GTK_IM_MODULE`/`QT_IM_MODULE` set | `dbus` |
| XIM | X11/XWayland apps | `xcb` |

A nix-installed app cannot load the apt immodule, so it takes route 1 or 3.

**Measure, do not assume.** The most direct answer is fcitx5's own view:

```bash
gdbus call --session --dest org.fcitx.Fcitx5 --object-path /controller \
  --method org.fcitx.Fcitx.Controller1.DebugInfo
```

It lists every input context with its `program:` and `frontend:`, and which one
holds focus. Corroborate with `grep im-fcitx5 /proc/<pid>/maps` (route 2),
`xprop -root _NET_CLIENT_LIST` (empty on this host — nothing is on XWayland at
all), and `WAYLAND_DEBUG=1` for which protocols the app binds.

On `company-pop-new` this currently splits as: **Chrome and Slack Desktop on
`wayland_v2`** (both are native Wayland, despite Slack having been assumed to be
an XWayland/XIM client for a while), everything apt — ghostty, Firefox — on
`dbus`. A mixed-frontend session is not a problem in itself, but it is the
precondition for the trigger-key defect recorded in
[`ime-chrome-diagnosis.md`](ime-chrome-diagnosis.md) / issue #14, so it is worth
knowing which side a new app lands on.
