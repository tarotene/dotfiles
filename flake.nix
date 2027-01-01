{
  description = "tarotene's standalone home-manager configuration (flake-based)";

  inputs = {
    # Pinned to the latest stable release channel (ADR-0001).
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

    home-manager = {
      # home-manager on the matching release branch.
      url = "github:nix-community/home-manager/release-26.05";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    # Escape hatch for packages not yet in the pinned stable channel:
    #   - herdr: absent from nixos-26.05 entirely.
    # (gh's version-cap escape hatch was dropped once stable shipped >= 2.99.0,
    # see #91.) Drop herdr's overlay entry below once stable catches up too;
    # drop this whole input once it has.
    nixpkgs-unstable.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

    # Quint at the formal-methods baseline (the owner's formal-methods ruling, a private record; #1929: baseline
    # 0.35.0, floor 0.34.0). Neither stable nor unstable ships it yet; this pins the master merge commit
    # of NixOS/nixpkgs#592314 ("quint: 0.33.1 -> 0.35.0", merged 2026-12-22) instead of copying the
    # derivation. `checks.<system>.quint-pin-removal` fails once the stable channel catches up
    # (`quintBaseline` below); drop this input and the overlay entry then. It also fails when the pin
    # moves to a commit whose quint is not the baseline: Renovate bumps this digest to master's head,
    # and its bumps #1948-#1989 landed on commits from before that merge (quint 0.33.1). CI builds the
    # check in the `flake-check` job so such a bump turns red.
    nixpkgs-quint.url = "github:NixOS/nixpkgs/9ed74b9b62525ea73c61659585468a44d83400a0";

    # GL/EGL for nix-built GUI apps on a non-NixOS host (ADR-0006 / #13).
    # `follows` is load-bearing, not tidiness: nixGL ships the mesa and libglvnd
    # that get dlopen'd into our applications, so a second nixpkgs would mean a
    # second glibc and a GLIBC_2.x symbol error at runtime.
    nixgl = {
      url = "github:nix-community/nixGL";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    # public-publish-guard's upstream (ADR-0009): a plain source tree, not a
    # flake (`flake = false`) — we only take `home.file.source` from it, never
    # evaluate it as a flake. Pinned to a commit SHA rather than a branch name
    # so `flake.lock` fully determines the content. This pin is the last
    # known-good rev, not the one `hms` applies: `hms` (remote apply) pre-builds
    # with `--override-input bleep` at bleep's main and applies that only if the
    # deployed-hook canary (`home.checks`, home/modules/agents.nix) passes,
    # otherwise it falls back to this pin (crates/hms). `hms .` and CI use
    # this pin as-is. Renovate's nix manager raises a digest PR that moves it to
    # bleep's main (renovate/policy.json, ADR-568 D3 Amendment 2026-11-29); that
    # PR's CI runs the canary. When bleep makes a breaking change the canary
    # rejects, fix the call sites in that PR (or by hand) so the pin and the
    # call sites switch together. Not bumped to the release tags: this input is
    # taken from git because the crate on crates.io holds only the Rust binary.
    # No `follows` needed: it is
    # only ever `exec`'d as standalone bash, never `dlopen`'d into another
    # package's process (same reasoning as herdr's overlay entry above).
    # Renamed from tarotene/publish-guard (github#28). This rev additionally
    # carries the orgs.txt fail-loud fix (tarotene/bleep#31): scan* now
    # returns ask instead of silently passing when the org denylist is
    # unconfigured (ADR-0034 Amendment). Bumped past the judgement ledger
    # (tarotene/bleep#32) and the `cd ~/...`/`git -C ~/...` HOME expansion
    # fix (tarotene/bleep#39, tarotene/bleep#40) — cd/git -C with a tilde no
    # longer produces a nonexistent push_dir that escalated push-diff checks
    # to ask regardless of the actual diff content. Bumped again (#604,
    # 2026-10-01) to pick up the `gh -R` position-independent destination
    # detection (tarotene/bleep#23, #43 via #45) — the previous pin only read
    # `gh -R X issue create`, so `gh issue create -R X` resolved the target to
    # the cwd repo and let a private-cwd post to a public repo through
    # unchecked — plus the unresolved-shell-variable ask (#34, reason_id
    # `unresolved-var`, recorded by verdict-escalate since #573), the
    # word-boundary fix (#35), and `bleep doctor` (#56). Bumped again (#675,
    # 2026-10-02) to pick up bleep ADR-0003 (tarotene/bleep#74, #75): push is
    # judged from git's pre-push stdin (`scan-push --pre-push`, wired by
    # config/git/hooks/pre-push) instead of guessing a range from the command
    # string, PreToolUse only denies the forms that disable pre-push
    # (`push-hook-bypass`), and gh posts must be in the canonical form
    # (literal `-R OWNER/REPO` + `--body-file <absolute path>`, otherwise
    # `gh-noncanonical`). The pre-push wiring, the verdict schema and the skill
    # examples move in the same PR so the pin and its call sites switch together.
    # Bumped again (#689, #712, 2026-10-05) to pick up ADR-0004 / LEX_PROTOCOL 5
    # (tarotene/bleep#79: a gh post that reads a body file must stand alone as one
    # command, else `gh-noncanonical` / detail `not-alone`), ADR-0005
    # (tarotene/bleep#82: code vs data position by shell syntax structure) and
    # tarotene/bleep#86 (the body-file path is not scanned — an agent scratchpad
    # path that embeds a private project name no longer blocks a public post — and
    # the deny reason names where the match was). That bump pinned the #86 head
    # commit. Re-pinned (2026-10-15) to bleep main d23af90, the #86 squash commit,
    # which also carries tarotene/bleep#93: a substitution inside double quotes
    # (`"$(… '"\(.x)"' …)"`) is no longer cut at an inner quote or operator, so a
    # read-only `gh … --jq` with a double-quoted jq string is not rejected as an
    # unclosed quote. Re-pinned (2026-10-21, #801) to bleep main 2d265fd, which carries
    # tarotene/bleep#105 (a read-only `gh api graphql` query is not a post, so the
    # quoting of the same query no longer changes the verdict, #801) and #104 (a repo-ref
    # deny names the term hash and a runnable `bleep explain` line, so a false positive
    # such as a public library name in an MCP query can be traced to the denylist entry),
    # plus #103 (`--help` and `2>&1` are not post false positives), #107 (allow-tools.txt)
    # and #110 (a variable command name or text piped into a shell is opaque-exec, deny).
    # LEX_PROTOCOL stays 5, so the deployed hooks and the verdict schema are unchanged.
    bleep = {
      url = "github:tarotene/bleep/4e7982d7d7d85594e035fec3899074ec42da4ff5";
      flake = false;
    };

    # frontend-slides: a third-party skill that builds visually distinctive
    # single-file HTML decks (https://github.com/zarazhangrui/frontend-slides,
    # MIT). Plain source tree like bleep, pinned to a rev. It is deliberately
    # NOT placed under ~/.claude/skills/: its description ("Use when the user
    # wants to build a presentation … slides for a talk") would fire on every
    # slide request and compete with the presentation-authoring skill, which writes the
    # speaker script first. It lands in ~/.local/share/frontend-slides/ (outside
    # the skills scan) and presentation-authoring reads its SKILL.md only when the user
    # explicitly asks for a visually elaborate HTML deck. It has no speaker-notes
    # output, so it is a rendering-layer candidate, not the source of truth
    # (docs/agents/presentation-authoring.md). Pinned at main HEAD 9906a34 (2026-06-23).
    frontend-slides = {
      url = "github:zarazhangrui/frontend-slides/9906a34d640d2111f724544cbc50f7f130569ae1";
      flake = false;
    };

    # impeccable: a third-party design skill (1 skill, 24 commands) plus a
    # deterministic detector engine (https://github.com/pbakaus/impeccable,
    # Apache-2.0). Plain source tree like bleep, pinned to the commit of the tag
    # skill-v4.11.0 (2026-11-24). Unlike frontend-slides it IS placed under
    # ~/.claude/skills/ and ~/.agents/skills/: the point is that it fires on UI
    # work. Only the skill directory is deployed. Its hook, plugin, sub-agents and
    # sign-in are deliberately not installed (docs/agents/impeccable.md). The
    # detector engine is pinned separately by sha256 in home/modules/agents.nix
    # (upstream's skill/scripts/engine-checksums.txt, engine 0.1.30), and must be
    # re-pinned together with this rev: the engine version is the one in
    # <skill>/scripts/VERSION.
    impeccable = {
      url = "github:pbakaus/impeccable/3e7440a7fd3aa2f611e2b5b06a1bf294cba7e934";
      flake = false;
    };

    # Rust workspace builder for the hook/CLI migration (ADR-0024, #391).
    # crane over rustPlatform.buildRustPackage because buildDepsOnly caches the
    # whole workspace's dependency graph as one derivation shared by every
    # member, so a one-line change to one hook rebuilds only the workspace
    # crates, not serde & co. (docs/rust-workspace-measurements.md). crane has
    # no flake inputs of its own, so there is nothing to `follows`.
    crane.url = "github:ipetkov/crane";

    # Flatpak declarations for home-manager (ADR-0001 4th escape hatch, #24).
    # home-manager has no built-in flatpak module; this is the de facto
    # standard one (searched: no official home-manager module exists as of
    # 2026-09-29). `follows` is not applicable — this module only shells out
    # to the system's own `flatpak` binary at activation time, it never
    # dlopens anything nixpkgs builds.
    nix-flatpak.url = "github:gmodena/nix-flatpak";

    # System-layer declarations (#274); activation remains a separate operation.
    system-manager = {
      url = "git+https://github.com/numtide/system-manager?rev=8c7a4b84eabbae3236a423ca6f16c142ef3a91b9";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.userborn.url = "git+https://github.com/jfroche/userborn?ref=system-manager&rev=55c2cd7952c207a62736a5bbd9499ea73da18d24";
      inputs.userborn.inputs.flake-parts.url =
        "git+https://github.com/hercules-ci/flake-parts?rev=80daad04eddbbf5a4d883996a73f3f542fa437ac";
      inputs.userborn.inputs.flake-parts.inputs.nixpkgs-lib.follows = "system-manager/userborn/nixpkgs";
      inputs.userborn.inputs.pre-commit-hooks-nix.url =
        "git+https://github.com/cachix/pre-commit-hooks.nix?rev=a1ef738813b15cf8ec759bdff5761b027e3e1d23";
      inputs.userborn.inputs.pre-commit-hooks-nix.inputs.flake-compat.follows =
        "system-manager/userborn/flake-compat";
      inputs.userborn.inputs.pre-commit-hooks-nix.inputs.nixpkgs.follows =
        "system-manager/userborn/nixpkgs";
      inputs.userborn.inputs.pre-commit-hooks-nix.inputs.gitignore.url =
        "git+https://github.com/hercules-ci/gitignore.nix?rev=637db329424fd7e46cf4185293b9cc8c88c95394";
      inputs.userborn.inputs.pre-commit-hooks-nix.inputs.gitignore.inputs.nixpkgs.follows =
        "system-manager/userborn/pre-commit-hooks-nix/nixpkgs";
    };
    nix-darwin = {
      url = "git+https://github.com/nix-darwin/nix-darwin?rev=d31953cf55f9027a56e9be938daf5db8c5655663";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      nixpkgs-unstable,
      nixpkgs-quint,
      home-manager,
      nixgl,
      bleep,
      frontend-slides,
      impeccable,
      crane,
      nix-flatpak,
      system-manager,
      nix-darwin,
      ...
    }:
    let
      inherit (nixpkgs) lib;

      # aarch64-darwin added for the altair host (2022 M2 MacBook Air, ADR-0018).
      linuxSystem = "x86_64-linux";
      darwinSystem = "aarch64-darwin";
      systems = [
        linuxSystem
        darwinSystem
      ];
      forAllSystems = lib.genAttrs systems;

      # `pkgs.nixgl.nixGLIntel`, available to every Linux module without
      # widening extraSpecialArgs. Linux-only: nixGL wraps a Linux OpenGL/EGL
      # loader and has nothing to wrap on darwin, which uses its own native GL
      # stack (ADR-0006). Applied only to Linux pkgs below, never to darwin's.
      #
      # default.nix is imported directly rather than taking
      # nixgl.packages.<system>.nixGLIntel, because nixGL's own flake output
      # hardcodes enable32bits = true on x86_64-linux and there is no way to
      # override it from the outside. Measured: dropping the 32-bit mesa
      # takes the wrapper closure from 2.1 GiB to 1.1 GiB with no behavioural
      # change for any GL consumer we install — all four (alacritty, Chrome,
      # Slack, Zoom) are x86_64. Set it back to true if a 32-bit GL consumer
      # (Steam, wine) ever enters home.packages.
      #
      # enableIntelX86Extensions stays true: it is what puts
      # LIBVA_DRIVERS_PATH at intel-media-driver, i.e. the difference between
      # Chrome having a GPU and Chrome having a GPU that can decode video.
      nixglOverlay = final: _prev: {
        nixgl = import "${nixgl}/default.nix" {
          pkgs = final;
          enable32bits = false;
          enableIntelX86Extensions = true;
        };
      };

      # herdr from unstable (not yet in nixos-26.05). Unlike nixGL this does
      # not need `follows`: herdr is a TUI that never dlopens GL, so a second
      # glibc in its closure is harmless. Remove once stable has herdr.
      #
      # legacyPackages.${system} reuses the input's own already-instantiated
      # nixpkgs rather than `import nixpkgs-unstable { inherit system; }`,
      # which would re-instantiate a second whole nixpkgs for one package
      # and silently drop this flake's `config.allowUnfree = true`.
      #
      # `overrideAttrs` layers patches/herdr-worktree-names.patch on top:
      # a personal-taste patch swapping herdr's hardcoded generated-worktree
      # word list (adjective-noun, e.g. "brave-river") for hololive talent
      # nicknames (e.g. "okayu"). Whatever herdr's own build system does with
      # a patched source tree, this forces a from-source build instead of a
      # binary-cache fetch (a few minutes on `nix build`/CI per system).
      # nixpkgs' herdr derivation declares `meta.platforms = lib.platforms.unix`
      # (darwin gets extra cctools/xcbuild inputs upstream), so this overlay is
      # applied per-system below rather than hardcoded to one.
      # The upstream request to make the word list configurable,
      # https://github.com/herdrdev/herdr/issues/4374 (filed 2026-09-19), was
      # closed as not planned on 2026-09-19 — herdr's `[worktrees]` config
      # only exposes `directory`, so there is no config-driven exit either.
      # This override is a **permanent local patch** (decided in
      # tarotene/dotfiles#449, 2026-09-25): the word list backs the herdr
      # sidebar's `$oshi` fan-mark feature, so dropping it would drop that
      # feature, not just revert cosmetic naming.
      #
      # mise rides the same overlay (ADR-0001 Amendment 2026-10, #823): the
      # pinned stable channel ships 2026.5.12, which asks for `mise trust` in
      # every new worktree. Two upstream fixes cure that — 2026.6.6
      # (jdx/mise#10360: a `[tools]`-only mise.toml loads without trust) and
      # 2026.7.5 (jdx/mise#10890: a linked worktree inherits the trust of the
      # same path in the main checkout). Like herdr it is only ever `exec`'d,
      # never `dlopen`'d, so no `follows`; no override, so it is a
      # binary-cache fetch. Drop the entry once stable ships mise >= 2026.7.5
      # (#823).
      #
      # spotify-player rides it too (#861): the pinned stable channel ships
      # 0.23.0, which cannot parse the Web API responses of a newly created
      # developer app (`missing field followers` / `available_markets`, plus
      # endless "Unknown playback item" warnings). The fix is the rspotify 0.16
      # migration (aome510/spotify-player#973), first released in v0.25.0; the
      # locked unstable rev ships 0.25.1. Like herdr it is only ever `exec`'d,
      # so no `follows`. No override here — the Linux audio backend is chosen
      # in home/identities/personal/spotify-player.nix, because that override is the one
      # that forces a from-source build. Drop the entry once stable ships
      # spotify-player >= 0.25.0 (#861).
      #
      # cargo-clean-all rides it as well (home/modules/disk-sweep.nix): the pinned
      # stable channel (26.05) does not ship it at all; unstable (26.11) has 0.6.5.
      # It is the only maintained tool that deletes a Cargo `target/` by the last
      # modification time of its contents (cargo-sweep reads atime, which a
      # `noatime` root never updates, and says "unmaintained" in its README). Like
      # herdr it is only ever `exec`'d, so no `follows`. Drop the entry once stable
      # ships cargo-clean-all >= 0.6.5; the check below tolerates the attribute
      # being absent from stable until then.
      #
      # typst rides it too: the pinned stable channel ships 0.14.2, while the private
      # repositories whose documents are built with it pin 0.15.1 in CI, so a local build
      # and CI could disagree. The locked unstable rev ships 0.15.1. Like herdr it is only
      # ever `exec`'d, so no `follows`. Drop the entry once stable ships typst >= 0.15.1.
      #
      # The removal conditions are data, not only prose: `unstableUntil` maps
      # each package taken from unstable to the first stable version that
      # makes the entry unnecessary, and `checks.<system>.unstable-overlay-removal`
      # fails once the pinned stable channel ships it. The flake-update PR that
      # moves stable is then the one that turns red, so the entry is dropped
      # there instead of waiting in an Issue (ADR-1529, the TODO-or-die idea of
      # searls/todo_or_die applied at evaluation time).
      unstableUntil = {
        mise = "2026.7.5"; # #823
        spotify-player = "0.25.0"; # #861
        cargo-clean-all = "0.6.5"; # disk-sweep
        typst = "0.15.1"; # the version CI pins where documents are built
      };
      # The Quint baseline (the owner's formal-methods ruling, #1929). `quint-pin-removal` fails once
      # the stable channel ships at least this version.
      quintBaseline = "0.35.0";
      herdrOverlay =
        system:
        (
          _final: _prev:
          {
            herdr = nixpkgs-unstable.legacyPackages.${system}.herdr.overrideAttrs (old: {
              patches = (old.patches or [ ]) ++ [ ./patches/herdr-worktree-names.patch ];
            });
          }
          // lib.mapAttrs (name: _: nixpkgs-unstable.legacyPackages.${system}.${name}) unstableUntil
          // {
            quint = nixpkgs-quint.legacyPackages.${system}.quint;
          }
        );

      # The Rust hook/CLI workspace (Cargo.toml, crates/*; ADR-0024 / #391),
      # exposed as `pkgs.dotfiles-tools` so home modules can point a hook
      # command at "${pkgs.dotfiles-tools}/bin/<name>" — a store path, not a
      # home.file copy. Built with crane; `rustWorkspace` carries the pieces
      # the flake's checks and devShell reuse.
      rustWorkspace =
        pkgs:
        let
          craneLib = crane.mkLib pkgs;
          # cleanCargoSource keeps *.rs / Cargo.* / *.toml only, so editing a
          # bash hook or a doc never invalidates the Rust build. The one exception is
          # crates/model-equivalence/page.html, which render.rs embeds with include_str!
          # (docs/model-equivalence.md): without it the Nix build cannot compile that crate.
          src = pkgs.lib.cleanSourceWith {
            src = ./.;
            filter =
              path: type:
              (craneLib.filterCargoSources path type)
              || (builtins.match ".*/crates/model-equivalence/page\\.(html|css)" path != null)
              # worklog が include_str! で読む、未裁定のメール項目の語彙の正本(docs/agents/mail-lifecycle.md)。
              || (builtins.match ".*/config/agents/mail-lifecycle/vocabulary\\.json" path != null)
              # worklog が include_str! で読む、作業の枠の語彙の正本(docs/agents/task-slot.md)。
              || (builtins.match ".*/config/agents/task-slot/vocabulary\\.json" path != null)
              # worklog の offer が include_str! で読む、日程の提示と仮押さえの語彙の正本と、押さえの題名の印を読む握手の語彙(docs/agents/slot-offer.md)。
              || (builtins.match ".*/config/agents/slot-offer/vocabulary\\.json" path != null)
              || (builtins.match ".*/config/agents/calendar-handshake/vocabulary\\.json" path != null)
              # issue-inbox のテストが include_str! で読む、作業中の気づきの語彙(docs/agents/wrapup-inbox.md)。
              || (builtins.match ".*/config/agents/wrapup-inbox/vocabulary\\.json" path != null)
              # issue-inbox が include_str! で読む、as-code 化の候補の語彙(段・兆候・却下理由)の正本(docs/agents/codify-signals.md)。
              || (builtins.match ".*/config/agents/codify-signals/vocabulary\\.json" path != null)
              # calendar-handshake-reminder が include_str! で読む、握手の印の語彙の正本(docs/agents/calendar-handshake.md)。
              || (builtins.match ".*/config/agents/calendar-handshake/vocabulary\\.json" path != null)
              # pkexec-guard のテストが include_str! で読む、全文を出す polkit action の正本(docs/agents/pkexec-guard.md)。
              || (builtins.match ".*/config/polkit/agent-root\\.policy" path != null)
              # plan-view が include_str! で読む、共通基準の振る舞いの正本と、ページ内の JS・画面のモックの CSS(docs/agents/plan-view.md)。
              || (builtins.match ".*/vendor/design/web/behavior\\.js" path != null)
              || (builtins.match ".*/crates/plan-view/assets/(plan-view\\.js|mock\\.css)" path != null);
            name = "source";
          };
          commonArgs = {
            inherit src;
            pname = "dotfiles-tools";
            version = "0.1.0";
            strictDeps = true;
            # headless_chrome's dependency auto_generate_cdp (browser-settings, #1420) runs rustfmt in its
            # build script to format the generated CDP bindings; the sandbox has no rustfmt otherwise.
            nativeBuildInputs = [ pkgs.rustfmt ];
            # Tests run in CI through `nix develop` (ci.yml's rust job), not in the
            # build sandbox: they read the rest of the repo tree (docs/, config/)
            # and shell out to git and bash.
            doCheck = false;
          };
          # 依存の成果物を 2 つに分ける(CI 高速化の計画の段 2、#1690)。crane の buildDepsOnly は、
          # 既定で `cargo check` と `cargo build` を両方回して 1 つにまとめる(lib/buildDepsOnly.nix)。
          # しかし、check の成果物を使うのは clippy・doc だけで、release の package は build の成果物
          # だけを使う。CI では package を build-host が作り、clippy を rust の job が作るので、
          # まとめると、どちらの job も使わない半分を毎回作っていた(2026-12-09 の Build vega の
          # ログでは、deps 約 305 秒のうち check が約 105 秒)。
          # release の package 用: build だけ。
          cargoArtifacts = craneLib.buildDepsOnly (commonArgs // { cargoCheckCommand = "true"; });
          # clippy・doc 用: check だけ。`--all-targets` で dev-dependencies も含め、clippy の
          # `--all-targets` が依存を作り直さないようにする。
          checkArtifacts = craneLib.buildDepsOnly (
            commonArgs
            // {
              pname = "dotfiles-tools-check";
              cargoBuildCommand = "true";
              cargoCheckExtraArgs = "--all-targets";
            }
          );
        in
        {
          inherit craneLib;
          # release の package 用の buildDepsOnly の出力。package の build 時だけの入力で、どの
          # activationPackage からも参照されない。CI がキャッシュに残すために、
          # checks に名前を付けて出す(下の dotfiles-tools-deps)。
          deps = cargoArtifacts;
          # clippy・doc 用の check だけの依存。CI の rust の job が R2 の binary cache に送る(ADR-1921)。
          checkDeps = checkArtifacts;
          package = craneLib.buildPackage (commonArgs // { inherit cargoArtifacts; });
          clippy = craneLib.cargoClippy (
            commonArgs
            // {
              cargoArtifacts = checkArtifacts;
              cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
            }
          );
          # CI の docs-rust(.github/actions/docs-rust)と同じ条件で API docs を作る:
          # `cargo doc --no-deps --workspace` を `RUSTDOCFLAGS=-D warnings` で回す。手元の
          # `cargo doc --document-private-items` は条件が違い、unresolved link の失敗を再現できなかった。
          doc = craneLib.cargoDoc (
            commonArgs
            // {
              cargoArtifacts = checkArtifacts;
              cargoDocExtraArgs = "--no-deps --workspace";
              RUSTDOCFLAGS = "-D warnings";
            }
          );
          fmt = craneLib.cargoFmt {
            inherit src;
            inherit (commonArgs) pname version;
          };
        };

      rustOverlay = final: _prev: {
        dotfiles-tools = (rustWorkspace final).package;
      };

      # bleep-hook (#561): the `bleep` input's bash body (`hooks/bleep`) is
      # pin-fixed above, but the Rust adapter/lexer it shells out to
      # (`bleep-hook`, resolved via `~/.cargo/bin` by `hooks/bleep.sh`'s
      # `find_hook_bin`) had no nix-managed counterpart — it depended on a
      # manual `cargo install --path <bleep checkout>` that silently drifted
      # from the pinned bash version (real incident, 2026-09-29: the two
      # disagreed on `hash`'s output format after a pin bump). Building it
      # from the same `bleep` input here ties both to one pin: bumping
      # `inputs.bleep` moves the bash body and this binary together. The
      # `bleep-hook` crate that bleep publishes to crates.io (v0.2.1 on) is not
      # used for this: it carries only the Rust binary, not the bash body, so
      # taking it would make the two halves' versions two separate sources.
      # `crateNameFromCargoToml` reads pname/version straight from bleep's
      # own Cargo.toml rather than hardcoding them, so a future rename/bump
      # never needs a matching edit here (same crane placeholder-avoidance
      # as `rustWorkspace` above).
      bleepHookOverlay =
        final: _prev:
        let
          craneLib = crane.mkLib final;
        in
        {
          bleep-hook = craneLib.buildPackage (
            (craneLib.crateNameFromCargoToml { cargoToml = "${bleep}/Cargo.toml"; })
            // {
              src = bleep;
              strictDeps = true;
              doCheck = false;
            }
          );
        };

      # Self-hosted LiveSync の公式 CLI(上流のタグ 1.0.44-cli をソースから build、#1328)。
      # nixpkgs に該当するパッケージがない(stable・unstable の `nix search` で 0 件)ので、
      # 自前の derivation を置く。home/modules/obsidian-livesync.nix が、ラッパーの中でだけ
      # 参照する(生の CLI は PATH に出さない)。
      livesyncCliOverlay = final: _prev: {
        obsidian-livesync-cli = final.callPackage ./nix/obsidian-livesync-cli.nix { };
      };

      # ja-polish が呼ぶ llm + llm-gemini(nixpkgs の版では gemini-3.8-flash を呼べない)。
      # 理由と外す条件は nix/ja-polish-llm.nix の冒頭。home/modules/ja-polish.nix が、
      # dotfiles.jaPolish.enable の機体にだけ入れる(会社の機体には配らない)。
      jaPolishLlmOverlay = final: _prev: {
        ja-polish-llm = final.callPackage ./nix/ja-polish-llm.nix { };
      };

      mkPkgs =
        system:
        import nixpkgs {
          inherit system;
          config.allowUnfree = true;
          overlays = [
            (herdrOverlay system)
            rustOverlay
            bleepHookOverlay
            livesyncCliOverlay
            jaPolishLlmOverlay
          ]
          ++ lib.optionals (lib.hasSuffix "-linux" system) [ nixglOverlay ];
        };

      pkgsFor = forAllSystems mkPkgs;

      # Build a standalone home-manager configuration from a single host module.
      # A host module imports home/common.nix plus exactly one identity module
      # (Identity / Instance two-layer layout — see ADR-0001).
      #
      # extraModules (ADR-0034): additional modules layered on top of
      # hostModule, e.g. a private wrapper flake's own value modules. Kept as
      # a third positional argument rather than folded into hostModule so the
      # four in-repo call sites below stay untouched in shape (`[ ]`) — only
      # an outside caller through the exported `lib.mkHome` ever supplies a
      # non-empty list. Order matters: extraModules come after hostModule, so
      # a private module can override a `lib.mkDefault` the public host
      # module set, but never the reverse.
      mkHome =
        system: hostModule: extraModules:
        home-manager.lib.homeManagerConfiguration {
          pkgs = pkgsFor.${system};
          modules = [
            hostModule
            nix-flatpak.homeManagerModules.nix-flatpak
            # The dotfiles commit this generation was built from, as a one-line
            # file the Rust CLIs read for `--version` (#807). It is NOT compiled
            # into the binaries: a compile-time env var would change the crane
            # derivation on every commit and rebuild the whole workspace, which
            # `cleanCargoSource` (Rust and Cargo files only) otherwise avoids for
            # doc-only commits. A path input (`hms .`) has no rev, so it says so.
            {
              home.file.".local/share/dotfiles/rev".text =
                (self.rev or self.dirtyRev or "unknown (path input, no commit)") + "\n";
            }
          ]
          ++ extraModules;
          # bleep is a plain source tree (flake = false), threaded
          # through as an extra module argument rather than an overlay —
          # agents.nix only needs its store path for home.file.source, not a
          # package derivation (ADR-0009). frontend-slides is threaded the same
          # way (home.file.source only, docs/agents/presentation-authoring.md).
          #
          # repoConfig (this repo's config/) is threaded here, not through `_module.args`:
          # agents.nix derives attribute names from a readDir of it, and a `_module.args`
          # value that decides attribute names is an infinite recursion (the module
          # system needs the attribute names to find `_module.args`).
          extraSpecialArgs = {
            inherit bleep frontend-slides impeccable;
            repoConfig = ./config;
          };
        };
    in
    {
      systemConfigs = {
        vega = system-manager.lib.makeSystemConfig {
          modules = [
            ./system/linux.nix
            ./system/vega.nix
          ];
        };
        arcturus = system-manager.lib.makeSystemConfig { modules = [ ./system/linux.nix ]; };
      };
      darwinConfigurations.altair = nix-darwin.lib.darwinSystem {
        modules = [ ./system/darwin.nix ];
      };

      # Keyed by logical hostname (ADR-0019 star-codename, resolved via a
      # marker file — see crates/hms / bootstrap.sh `resolve_host`, not
      # the OS `hostname`). All three Linux hosts moved off the old
      # `<identity>-pop[-<generation>]` convention (#207 / stage1-prep) to
      # star codenames in #214: personal-pop → vega, company-pop-new →
      # arcturus. company-pop-old was retired outright (no replacement
      # module) rather than renamed.
      homeConfigurations = {
        "vega" = mkHome linuxSystem ./home/hosts/vega.nix [ ];
        "arcturus" = mkHome linuxSystem ./home/hosts/arcturus.nix [ ];

        # First darwin host (2022 M2 MacBook Air) — ADR-0018/ADR-0019.
        "altair" = mkHome darwinSystem ./home/hosts/altair.nix [ ];

        # Transitional aliases (#214): the old hostname-keyed entries, kept
        # pointed at the SAME new host modules, so `hms`'s hostname fallback
        # (resolve_host() when no ~/.config/dotfiles/host marker is placed
        # yet) still resolves on a host whose OS hostname has not yet been
        # renamed via the cutover runbook (docs/cutover-runbook.md,
        # "Renaming an existing host to a star codename", ADR-0019
        # Amendment 2). Drop once every physical host's OS hostname has been
        # renamed (tracked separately, not this PR — see #214's own
        # follow-up note).
        "personal-pop" = mkHome linuxSystem ./home/hosts/vega.nix [ ];
        "company-pop-new" = mkHome linuxSystem ./home/hosts/arcturus.nix [ ];
      };

      # Exported so an outside private wrapper flake (ADR-0034) can build its
      # own homeConfigurations from this flake's host modules plus its own
      # private value modules, without this repo ever taking that flake as an
      # input — flake.lock records an input's `{owner, repo}` in the clear,
      # and that flake's name cannot appear in this PUBLIC repo's source
      # (docs/agents/writing-style.md's same constraint). Dependency direction
      # is inverted instead: the private flake takes this one as an input.
      lib = {
        inherit mkHome;
      };

      # `nix flake check` evaluates every host's activation package, filtered
      # to the check's own system — a darwin host's activationPackage cannot
      # be built (only evaluated) from a Linux `checks.x86_64-linux`, and vice
      # versa, so each system only claims the homeConfigurations whose
      # activationPackage actually targets it.
      #
      # The Rust workspace adds its package, clippy and rustfmt checks on top
      # (ADR-0024 / #391); ci.yml's rust job builds these.
      checks = forAllSystems (
        system:
        let
          rust = rustWorkspace pkgsFor.${system};
        in
        lib.mapAttrs (_name: cfg: cfg.activationPackage) (
          lib.filterAttrs (_name: cfg: cfg.activationPackage.system == system) self.homeConfigurations
        )
        // {
          agent-skills = import ./home/tests/agent-skills.nix {
            pkgs = pkgsFor.${system};
            inherit lib;
            files =
              self.homeConfigurations.${if system == linuxSystem then "vega" else "altair"}.config.home.file;
          };
          dotfiles-tools = rust.package;
          # 依存だけの build(crane の buildDepsOnly)。CI の build-host が R2 の binary cache に
          # 送る(ADR-1921)。どの activationPackage の closure にも入らないので、ここに名前がないと、
          # 参照する手段がない。
          dotfiles-tools-deps = rust.deps;
          # clippy・doc 用の依存(check だけ)。rust の job が R2 の binary cache に送るために名前を付ける。
          dotfiles-tools-check-deps = rust.checkDeps;
          dotfiles-tools-clippy = rust.clippy;
          dotfiles-tools-doc = rust.doc;
          dotfiles-tools-fmt = rust.fmt;
          # ja-polish が呼ぶ llm + llm-gemini。personal identity が dotfiles.jaPolish.enable を
          # 有効にする(home/identities/personal.nix)ので、vega の activationPackage の
          # closure に入り、CI の `Build vega` が build する。名前で出すのは、手元で単体の
          # build を回せるようにするため。
          ja-polish-llm = pkgsFor.${system}.ja-polish-llm;
          # overlay の撤去条件(上の `unstableUntil`)。固定した stable の版が条件を満たしたら失敗する。
          # flake の更新の PR がここで赤くなるので、その PR で overlay の項目を畳む(ADR-1529 の段4)。
          # Quint の版の固定の撤去条件(上の `quintBaseline`)。stable が基準の版に追いついたら失敗するので、
          # その flake の更新の PR で、入力 nixpkgs-quint と overlay の quint を消す。
          quint-pin-removal =
            let
              stable = nixpkgs.legacyPackages.${system};
            in
            pkgsFor.${system}.runCommand "quint-pin-removal" { } (
              if lib.versionAtLeast stable.quint.version quintBaseline then
                ''
                  echo "quint-pin-removal: stable の quint は ${stable.quint.version}(基準 ${quintBaseline})。flake.nix の nixpkgs-quint と overlay の quint を消す" >&2
                  exit 1
                ''
              else
                ''
                  test "${pkgsFor.${system}.quint.version}" = "${quintBaseline}"
                  touch $out
                ''
            );
          unstable-overlay-removal =
            let
              stable = nixpkgs.legacyPackages.${system};
              # `stable ? ${name}`: an entry the stable channel does not ship yet (cargo-clean-all)
              # has not been caught up, so it must not make `stable.${name}.version` fail the evaluation.
              caughtUp = lib.filterAttrs (
                name: min: stable ? ${name} && lib.versionAtLeast stable.${name}.version min
              ) unstableUntil;
              lines = lib.mapAttrsToList (
                name: min: "${name}: stable は ${stable.${name}.version}(条件 >= ${min})"
              ) caughtUp;
            in
            pkgsFor.${system}.runCommand "unstable-overlay-removal" { } (
              if caughtUp == { } then
                "touch $out"
              else
                ''
                  echo "unstable-overlay-removal: stable が追いついた。flake.nix の unstableUntil と overlay から削除する:" >&2
                  echo ${lib.escapeShellArg (lib.concatStringsSep "\n" lines)} >&2
                  exit 1
                ''
            );
        }
        // lib.optionalAttrs (system == linuxSystem) {
          # LiveSync CLI の build(leveldown などのネイティブ依存を含む)。`installCheckPhase` が
          # `--help` と、外に出された依存の読み込みを確かめる(#1328)。どの機体も既定では
          # 有効にしない(dotfiles.obsidian.livesync.enable)ので、activationPackage の
          # closure に入らない。CI の `Nix flake check` が、CLI の定義か flake が変わった
          # PR と main への push で、名前を指して build する(.github/workflows/ci.yml)。
          obsidian-livesync-cli = pkgsFor.${system}.obsidian-livesync-cli;
          # コミットした Aero TUI の CSS が、正本の Tailwind の設定から作り直したものと一致すること
          # (nix/aero-css.nix)。CI の `Aero CSS` ジョブが、面・設定・flake が変わった PR と
          # main への push で、名前を指して build する。
          aero-css =
            (import ./nix/aero-css.nix {
              pkgs = pkgsFor.${system};
              inherit lib;
            }).check;
          # 握手の仕様のモデル検査(config/agents/calendar-handshake/spec)。Apalache のサーバーが
          # ポート 8822 を使うので、derivation ごとの sandbox に分けられる Linux だけで回す。
          calendar-handshake-spec = import ./home/tests/calendar-handshake-spec.nix {
            pkgs = pkgsFor.${system};
            inherit lib;
          };
          # 未裁定のメール項目の寿命の仕様のモデル検査(config/agents/mail-lifecycle/spec)。
          # 握手の仕様と同じ理由で Linux だけで回す。
          mail-lifecycle-spec = import ./home/tests/mail-lifecycle-spec.nix {
            pkgs = pkgsFor.${system};
            inherit lib;
          };
          # 仕様の軌跡(ITF)。crates/worklog/tests/itf_replay.rs が実装の畳み込みに通す。
          mail-lifecycle-itf = import ./home/tests/mail-lifecycle-itf.nix {
            pkgs = pkgsFor.${system};
            inherit lib;
          };
          # private wrapper(`lib.mkHome` の `extraModules`)のように、このリポジトリの外が
          # pipeline-map のノードを持たない timer を追加しても、評価が通ること(#992、
          # home/modules/pipeline.nix)。最初の版は最終の config の名前を全部数えたので、
          # wrapper の timer を未対応として `hms .` の評価を失敗させた。評価するだけで、
          # generation は build しない(`drvPath` を強制した後の空の derivation)。
          pipeline-external-timer =
            let
              cfg = mkHome linuxSystem ./home/hosts/vega.nix [
                {
                  systemd.user.timers.external-example = {
                    Unit.Description = "outside-the-repo timer (pipeline-external-timer check)";
                    Timer.OnCalendar = "daily";
                  };
                }
              ];
            in
            builtins.seq cfg.activationPackage.drvPath (
              pkgsFor.${system}.runCommand "pipeline-external-timer" { } "touch $out"
            );
          # LiveSync CLI の daemon の宣言(home/modules/obsidian-livesync.nix、#1328)。
          # 有効にした vega と既定の vega を評価して、unit の ExecStart・Assert・自動起動の
          # 排他を `assert` で確かめる。build は generation を作らない(上の検査と同じ形)。
          obsidian-livesync = import ./home/tests/obsidian-livesync.nix {
            pkgs = pkgsFor.${system};
            inherit lib;
            enabled =
              (mkHome linuxSystem ./home/hosts/vega.nix [
                {
                  dotfiles.obsidian.livesync = {
                    enable = true;
                    secretKey = "EXAMPLE_LIVESYNC_SETTINGS";
                  };
                }
              ]).config;
            disabled = self.homeConfigurations.vega.config;
          };
        }
      );

      # Addressable alias for the patched herdr build (overlay above). CI's
      # build-host job names it when pushing to the R2 binary cache (ADR-1921),
      # since the patched build is never on cache.nixos.org.
      packages = forAllSystems (system: {
        herdr = pkgsFor.${system}.herdr;
        dotfiles-tools = pkgsFor.${system}.dotfiles-tools;
        # Aero TUI の CSS の生成物(1 枚だけの HTML の面が埋め込む。nix/aero-css.nix)。
        # 手元で生成し直すときに、名前で build する(docs/agents/aero-css.md)。
        aero-css =
          (import ./nix/aero-css.nix {
            pkgs = pkgsFor.${system};
            inherit lib;
          }).generated;
      });

      # `nix develop`: the toolchain for crates/ (ADR-0024). ci.yml's rust
      # job runs cargo test through this shell, so jq/git/bash are here for
      # the tests that shell out to them.
      devShells = forAllSystems (
        system:
        let
          pkgs = pkgsFor.${system};
        in
        {
          default = (rustWorkspace pkgs).craneLib.devShell {
            packages = [
              pkgs.rust-analyzer
              pkgs.jq
              pkgs.git
              pkgs.bashInteractive
              pkgs.hyperfine
              # crates/gpg-subkey のテストは実 GnuPG を一時 GNUPGHOME で走らせる
              # (addkey/revkey の command-file の仕組みそのものが検証対象、#414)。
              pkgs.gnupg
              # crates/github-app-snapshot のテストは実 openssl で RS256 JWT を
              # 署名・検証する(bash 版 selftest と同じ前提、#414)。
              pkgs.openssl
              # Real restic and SQLite integration fixtures for local-state backup.
              pkgs.restic
              pkgs.sqlite
              # crates/pipeline-map の `render` が、manifest から作った .d2 を SVG にする
              # (ELK 同梱の単一バイナリ)。CI の再生成差分検査も同じ d2 を使うので、
              # flake.lock の pin でローカルと CI の出力が一致する(ADR-872)。
              pkgs.d2
              # CI の `Secret scan (gitleaks)` と同じ検査を、push の前に手元で回す:
              #   gitleaks git --config .gitleaks.toml --redact --no-banner --exit-code 1 .
              # CI は `go install ...@v8.30.1` で版を固定している(.github/workflows/ci.yml)。
              # nixpkgs(nixos-26.05)の gitleaks は 8.30.1 で一致する(2026-11-08 に
              # `nix eval` で確認)。版がずれると規則(generic-api-key など)が変わる可能性があるため、
              # ci.yml の版を上げるときは、ここも同じ版か確かめる。
              pkgs.gitleaks
            ];
          };
        }
      );

      # nixfmt-tree, not nixfmt itself (#30). `nix fmt` with no arguments hands
      # the formatter the whole tree, and bare nixfmt reads that as stdin and
      # dies on the first non-Nix file; nixfmt upstream now points at this
      # wrapper by name. It is a treefmt wrapper that walks the tree and feeds
      # nixfmt only the *.nix files, so `nix fmt` works unqualified — which is
      # what CLAUDE.md and the docs tell you to run.
      formatter = forAllSystems (system: pkgsFor.${system}.nixfmt-tree);
    };
}
