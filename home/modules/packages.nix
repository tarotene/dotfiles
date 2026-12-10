# User-space packages (#213).
#
# CLI tools live here in nixpkgs for reproducibility.  The system layer (apt)
# retains only what needs root or a system service — see #216.
# starship + sheldon come from their programs.* / shell module; direnv/mise/rustup
# are dev-runtime escape hatches (#215).
{ pkgs, lib, ... }:
{
  home.packages =
    with pkgs;
    [
      # Core CLIs (were apt user-space)
      # git is provided by programs.git (#210) — not duplicated here.
      coreutils
      neovim
      vim
      tree
      curl
      wget
      gh
      # Declares jq for the bash scripts that depend on it unconditionally (the
      # skill scripts under config/agents/skills/*/scripts, scripts/vocab-graph-check,
      # config/agents/bleep-canary.sh) — a stray /usr/bin/jq may exist on an
      # inherited host but was never declared anywhere (#28), so they would
      # silently emit nothing on a freshly provisioned machine.
      jq
      # mikefarah's yq (binary `yq`): the slot-availability skill's slot-hit.sh and
      # verification scripts in private repos read TOML through it. A hand-placed
      # ~/.local/bin/yq (4.50.1) was the only copy on vega, and CI pins its own
      # version, so the same input could give different results (#813). The stable
      # channel's yq-go is 4.53.2 — the version CI installs
      # (.github/workflows/ci.yml, "Install yq"); keep the two equal.
      yq-go
      shellcheck
      # Graphviz's `dot`: WireViz renders wiring-harness diagrams through it
      # (a work repository's `make derive`), and nothing on the machine provided
      # it, so every diagram failed with `ExecutableNotFound: dot`.
      graphviz
      zip
      unzip
      # Per-file GPG/age decryption for SOPS-managed secrets in private repos
      # outside this one (direnv `.envrc`, their scripts and skills call `sops`
      # directly). Removed by ADR-0022 Decision 6 on the premise that no such
      # consumer remained; that premise was wrong, so ADR-0022's Amendment
      # (#451) restores it as a plain user-space CLI.
      sops
      # Upload local files (PDF, images) to a dedicated Google Drive folder by path (#769).
      # The claude.ai Drive connector takes file contents as base64 strings and the local
      # gdrive MCP server is read-only, so neither can upload a multi-megabyte PDF. Scope is
      # `drive.file` (rclone can touch only what it created) -- see docs/gdrive-upload.md and
      # the drive-upload skill. rclone.conf stays hand-written: `programs.rclone` regenerates
      # it and would overwrite the existing read-only remote and rclone's own token refresh.
      rclone

      # Rust-tool CLIs (were cargo-binstall)
      bat
      zellij
      git-interactive-rebase-tool
      # siketyan/ghr (repo manager, `ghr cd` — what 30-tools-ghr.zsh expects).
      # Plain `pkgs.ghr` is tcnksm/ghr, a GitHub Release uploader. Binary: `ghr`.
      siketyan-ghr

      # Search tools. ripgrep is installed by programs.ripgrep (below), which also
      # writes its default arguments.
      fd

      # Document conversion. The plan-view hook (home/modules/agents.nix) renders
      # plans to HTML with it. A stray /usr/bin/pandoc may exist on an inherited
      # host but is not declared in packages/declarative/apt-packages.txt, so the
      # declarative answer is to own it here (ADR-0001: user-space CLIs are the
      # home-manager layer). ~/.nix-profile/bin precedes /usr/bin on PATH.
      pandoc

      # Slide decks from a speaker script (presentation-authoring skill,
      # docs/agents/presentation-authoring.md). The script lives in HTML comments of one
      # Markdown file; `marp --notes` derives the plain-text script from it and
      # plain `marp` renders the HTML deck (presenter view on `p`). Chosen over
      # Slidev / reveal.js because only Marp CLI exports the notes alone as text.
      # PDF/PPTX export needs a browser and is only used when asked.
      marp-cli

      # Terminal-look capture for PR Before/After evidence (pr-description
      # skill, docs/agents/pr-description.md — G_visual in pr-gate enforces
      # that evidence exists). Binary: `freeze`. Chosen over termshot (also in
      # stable) because freeze renders ANSI text piped on stdin
      # (`cmd | freeze -o out.svg`), so a "Before" state captured before a
      # change can still be turned into an image afterwards; termshot instead
      # re-executes the command live in a pty, which cannot reproduce a
      # already-lost pre-change state. Use `.svg` or `.webp` output, not
      # `.png` — this build's PNG encoder segfaults on this host (Go runtime
      # crash reproduced on trivial input; SVG/WebP unaffected). `gh --attach`
      # (>= 2.99.0, shipped in the pinned stable channel since #91) accepts
      # SVG/WebP along with PNG.
      charm-freeze

      # Embedded flashing/debugging CLI (probe-rs, cargo-flash, cargo-embed
      # in one package). Unprivileged user-space CLI, so home-manager is the
      # right layer (ADR-0001) — the apt system layer already provisions its
      # device permissions (packages/declarative/apt-packages.txt's
      # gcc-arm-none-eabi/libnewlib-*/build-essential/libudev-dev/pkg-config,
      # plus /etc/udev/rules.d/69-probe-rs.rules from install-packages.sh),
      # but nothing previously installed the tool itself (#20).
      probe-rs-tools

      # Claude Code is intentionally *not* declared here — the native
      # installer (~/.local/bin/claude) is the source of truth, a scoped
      # exception to ADR-0001 (ADR-457). nixpkgs' `claude-code` trails
      # upstream releases by dozens of patches, which does not fit a tool
      # whose model catalog `claude-plan-model` reads changes underneath it.
      # See "Installing Claude Code (native installer)" in
      # docs/cutover-runbook.md and AGENTS.md's "Note on `claude`".

      # Declarative Gmail filter management for a personal filters repo,
      # built on mbrt/gmailctl. Unlike vhs (a one-shot-per-PR tool used
      # elsewhere that falls back to `nix shell nixpkgs#vhs` when absent
      # from PATH), gmailctl's diff/apply/edit are run repeatedly during
      # normal filter maintenance, so it's declared here instead of
      # re-fetched per invocation.
      gmailctl

      # Google Apps Script (GAS) CLI, official (google/clasp). Lets GAS
      # projects be pushed/run from the terminal instead of copy-pasting
      # into script.google.com and reading results off the browser
      # execution log (ADR-0030 — a GAS script's Logger-only URL output was
      # missed and cost a re-run). Setup/login/day-to-day usage is the
      # gas-clasp-ops skill (docs/agents/gas-clasp-ops.md); credentials stay
      # host-local, not managed here.
      google-clasp

      # Layer 1(Issue #4): ad-hoc install の動機そのものを減らす — 試用の
      # 摩擦が高いと「とりあえず apt/cargo/npm/pipx」に流れる。
      # comma(`, <cmd>`)は nixpkgs のパッケージをインストールせず一度だけ
      # 実行する。nix-index は `nix-locate` を提供し、Layer 2 の
      # `detect-drift --porcelain` がコマンド名→nixpkgs 属性の候補注記に
      # 使う(ADR-0005: nix-locate がなければ注記なしで黙って続行)。
      # 初回のみ手動で `nix-index` を実行してローカル DB を作る必要がある
      # (`nix-community/nix-index-database` の事前ビルド版は新規 flake
      # input になり撤収コストが導入コストを上回るため見送った、
      # docs/adr/0035-selection-grounding.md の3軸)。
      comma
      nix-index

      # Reclaimed from ad-hoc cargo installs: each of these has a tagged,
      # stable nixpkgs entry, so ADR-0025's pre-release-only exception
      # doesn't apply — they belong in home.packages like bat/zellij above,
      # not the update-own-tools registry.
      just
      delta # git-delta; binary is `delta` (git.nix's pager config expects it)
      skim # binary: `sk`
      mdbook
      mdbook-mermaid
      cargo-llvm-cov
      cargo-machete
      cargo-binstall
      cocogitto # binary: `cog`
      typstyle

      # Reclaimed from ad-hoc apt/npm installs: unprivileged user-space
      # CLIs with no system-service/root/kernel dependency, so
      # home-manager is the right layer (ADR-0001), same rationale as the
      # "Core CLIs" group above. cmake in particular is only a build
      # orchestrator — the apt-managed system libraries it links against
      # on this host (vega.nix's -dev headers group) stay apt, but cmake
      # itself has no such tie.
      cmake
      glow
      tmux
      whois
      ffmpeg
      git-lfs

      # gRPC サーバを手元から呼んで確かめる CLI(curl の gRPC 版)。公開の道具で、
      # 機体の側に依らず要るので、全機体共通のこの層に置く。nixpkgs の安定版
      # (1.9.x)を pin で固定する。
      grpcurl
    ]
    # X11 clipboard CLI — meaningless on darwin (pbcopy/pbpaste are the OS
    # equivalent and already on PATH). Not referenced by anything under
    # config/, so dropping it on darwin is a pure subtraction, not a gap.
    ++ lib.optionals pkgs.stdenv.isLinux [
      pkgs.xsel

      # notify-send (#462): was in the nix store but not on PATH — nothing
      # under home/modules/packages.nix declared it, so it never got
      # symlinked into the profile (same "in the store but not on PATH"
      # pattern as #447/#286). A systemd user timer's ExecStart depending
      # on `%h/.nix-profile/bin/notify-send` failed silently until this was
      # added. darwin has no equivalent consumer (macOS notifications go
      # through osascript/terminal-notifier, not libnotify), so this stays
      # Linux-only like xsel above.
      pkgs.libnotify

      # release-plz: nixpkgs marks it `meta.broken = true` on aarch64-darwin
      # at this pin (verified: `nix eval` on the aarch64-darwin legacyPackages
      # for this flake's pinned nixpkgs rev raises "Refusing to evaluate
      # package 'release-plz-...' ... broken: This package is broken.",
      # caught by dotfiles' own `build altair` CI). x86_64-linux and
      # aarch64-linux are unaffected — scope the exclusion to darwin only,
      # not a blanket Linux-only guard, so a future aarch64-linux host still
      # gets it.
      pkgs.release-plz

      # Reclaimed from ad-hoc apt installs: both are meaningless on darwin
      # the same way xsel is above — wl-clipboard is Wayland-specific
      # (pbcopy/pbpaste cover macOS), and zenity is a GTK dialog front-end
      # for Linux desktop scripts.
      pkgs.wl-clipboard
      pkgs.zenity

      # xvfb-run (#687): a virtual X display for headless draw.io export
      # (`xvfb-run -a drawio -x ...`, see desktop.nix). Linux-only: macOS has no X
      # server to fake, and drawio draws without one there.
      pkgs.xvfb-run

      # rsvg-convert (#1334): SVG -> PNG without a browser, for the PR Before/After
      # evidence of a diagram (config/agents/skills/pr-description/SKILL.md §5). It runs
      # inside the Claude sandbox, whereas headless Chrome cannot create its Unix sockets
      # there. Linux-only like the rest of this list: the sandbox is the reason it is here.
      pkgs.librsvg

      # d2: the diagram renderer `cargo run -p pipeline-map -- render` calls
      # (docs/pipeline-map.md, ADR-872). flake.nix's devShell has it too, but `nix develop`
      # cannot run inside the Claude sandbox (it needs the nix daemon socket), so the
      # sandboxed agent needs it on PATH to regenerate the diagrams. The devShell entry
      # stays: CI and darwin use it, and the flake.lock pin is the shared version.
      pkgs.d2
    ];

  dotfiles.binaries.".local/bin" = [
    # The canonical apply wrapper (docs/operations.md).  Deployed to ~/.local/bin
    # (on PATH via 10-path.zsh) so `hms` works from any directory — the whole
    # point is not depending on being inside a checkout.
    # Rust 実装(crates/hms、#414)。シェル状態を呼び出し元に残す処理はない独立の
    # 実行ファイルなので全体を移した。
    "hms"
    # git-shelve / git-unshelve: worktree 単位で所有権が分かる stash の
    # ラッパー(docs/agents/git-stash-guard.md)。~/.local/bin に置くだけで
    # git のサブコマンド解決に乗り、`git shelve` / `git unshelve` と呼べる
    # (alias 不要)。git-stash-guard(crates/git-stash-guard)の deny 案内が
    # ここへ誘導する。Rust 実装(crates/git-shelve、#416)の bin を指す。
    "git-shelve"
    "git-unshelve"
    # git-prune-branches: delete local branches whose upstream is [gone]
    # (docs/git-sync.md), or (--auto) branches backed by content-preservation
    # evidence (C2/C3, docs/worktree-lifecycle.md) — the latter is what
    # home/modules/worktree.nix's git-auto-prune timer calls, hourly and
    # unattended. Same "executable in ~/.local/bin, no alias needed" placement
    # as git-shelve/git-unshelve above — used to be a `config/git/hooks/
    # prune-branches.sh` + `alias.prune-branches` pair, but it isn't a git
    # hook and doesn't need core.hooksPath's indirection.
    "git-prune-branches"
    # pr-title-check: checker 単一ソース for the PR-title commit-message
    # contract (ADR-0031, docs/agents/pr-title-contract.md). Rust 実装
    # (crates/pr-title-check、#415)の bin を指す。client-side guard
    # (crates/pr-title-guard)は同じ crate の check_title を直接リンクして
    # 呼び、サーバ側 required check(.github/actions/pr-title)は同じ crate を
    # build して呼ぶ — 文法は 1 箇所にしか存在しない。手元で
    # `pr-title-check "<title>"` と打てるようにするために配備する。
    "pr-title-check"
    # pr-checks-wait: PR の CI を「赤 1 件で即 NG、required 全緑で即 OK」で待つ CLI
    # (crates/pr-gate、docs/agents/pr-gate.md)。Stop の G_CI と同じ判定関数を使う。
    # `gh pr checks --watch` の代わりに run_in_background で呼ぶ(config/claude/CLAUDE.md
    # 「待ち方」)。PATH で解決される実行可能ファイルなので ~/.local/bin に置く。
    "pr-checks-wait"
    # bg-watch: 背景に出した処理の出力ファイルを読み、約 1 分ごとに、経過・進み具合・残り時間の
    # 見込みを 1 行で出す監視コマンド(crates/bg-watch、docs/agents/bg-watch.md)。エージェントが
    # Monitor に渡して呼ぶので PATH に置く。読むだけなので sandbox の中で動く(除外には入れない)。
    "bg-watch"
    # pr-hygiene-check: 自分の open PR の汚れ(衝突・済んだコミットの混入・base の消失・
    # merge commit・遅れ)を見つけるだけの CLI(crates/pr-hygiene-check、
    # docs/agents/pr-hygiene-check.md)。母集団は、この機体の契約の側と同じ側の持ち主だけ
    # (docs/agents/repo-scope-guard.md)。直す手順は stacked-pr スキル §4。朝の机の段 5 が呼ぶ
    # ので PATH に置く。
    "pr-hygiene-check"
    # worktree-lease: 同じ linked worktree を別のセッションが使っている印を見る・解除する CLI
    # (crates/worktree-lease、docs/agents/worktree-lease.md)。判定はルータが呼ぶので hook の
    # 登録はない。deny されたとき、ユーザーが `! worktree-lease release` で解除するために PATH に置く。
    "worktree-lease"
    # decision-colocation-check: checker 単一ソース for the ADR-396 decision-
    # colocation rule (docs/agents/decision-colocation.md — 決定成果物
    # (ADR/設計文書/skill)の新規追加、または既存 ADR への `## Amendment`
    # 追加に、その決定を執行する実ファイルの同梱を要求する決定). Since #415
    # (ADR-0024 Stage 4a) it is a Rust binary (crates/decision-colocation);
    # the client-side PreToolUse deny (decision-colocation-guard) calls the same
    # library function, and .github/workflows/ci.yml's required check builds and
    # runs this binary, so the rule never drifts between the two enforcement
    # points. Same "executable in ~/.local/bin, no alias needed" placement as
    # git-prune-branches above.
    "decision-colocation-check"
    # github-audit: read-only cross-repository GitHub audit, unified across
    # eleven domains (rulesets/#130, charters, naming, settings, renovate,
    # titles/ADR-0031, lifecycle/#275, releaser, routines, workflows, docs —
    # ADR-0015; docs/github-audit.md) plus the opt-in `annotations` domain
    # (named explicitly, Rust only; ADR-961). Replaces the former sibling scripts
    # github-audit-rulesets/github-audit-charters. Manual command, no timer —
    # unlike git-audit-worktrees this has no Herdr notification integration
    # yet, so it stays in packages.nix rather than worktree.nix's
    # systemd.user.services pattern. Rust, from crates/github-audit via
    # pkgs.dotfiles-tools (ADR-0024, #414). The bash version
    # (scripts/github-audit) is gone; the settings/workflows judgements are shared
    # with the required checks in crates/pr-contract-check.
    "github-audit"
    # writing-style-hub: resolves the private style-guide hub's absolute path
    # (marker file or env var indirection — never hardcoded, #115) for the
    # writing-style skill. docs/agents/writing-style.md has the design.
    # Rust 実装(crates/hub-resolve、#414)の bin を指す。
    "writing-style-hub"
    # performance-hub: resolves the private repository that holds the performance
    # plans (split out of the person-state repository) for the
    # music-performance-planning skill (same marker-file/env-var indirection as
    # writing-style-hub above).
    # docs/agents/music-performance-planning.md has the design (that repository's
    # own ADR-0009).
    "performance-hub"
    # desk-hub: resolves the person-state repository holding THIS machine's
    # morning-desk procedure for the my-desk skill and the daily-desk-reminder
    # hook, and for the venue-search skill (state/places.toml) — every machine with
    # a desk sets it; the work machine points it at its own person-state repository.
    # Same marker-file/env-var indirection as the two above. docs/agents/my-desk.md
    # has the design.
    "desk-hub"
    # cloudflare-hub / gcp-hub: resolve the two infrastructure repositories (the one that
    # declares the Cloudflare account and the one that declares the Google Cloud projects)
    # for the personal-site-launch skill. Same marker-file/env-var indirection as the hubs
    # above; the repositories' names are never written here (ADR-0034).
    # docs/agents/personal-site-launch.md has the design.
    "cloudflare-hub"
    "gcp-hub"
    # desk-github-gate: the my-desk step-3a gate (ADR-523, #1575) — succeeds, printing
    # the notification tool's scope report, only when this machine's identity and the
    # tool's [github] side agree and its cache is current. The tool's name is never
    # written here: a marker file or env var names it (ADR-0034). The same gate serves
    # the personal and the work desk. Rust, from crates/desk-github-gate via
    # pkgs.dotfiles-tools; docs/agents/my-desk.md has the design.
    "desk-github-gate"
    # dotfiles-identity: `verify` succeeds only when this machine's declared
    # identity (DOTFILES_IDENTITY) and the Claude account actually logged in
    # (DOTFILES_CLAUDE_ACCOUNT, set from `dotfiles.identity` in
    # home/modules/identity.nix) agree. Lets a tool decide which side of a shared
    # external account it may act for. Rust, from crates/dotfiles-identity via
    # pkgs.dotfiles-tools (ADR-0024); docs/dotfiles-identity.md has the design.
    "dotfiles-identity"
    # update-own-tools (ADR-0025, #276): builds self-authored, not-yet-released
    # CLIs from origin/<branch> per a host-local registry
    # (~/.config/update-own-tools/registry.toml — never in this repo). Rust,
    # from crates/update-own-tools via pkgs.dotfiles-tools (ADR-0024);
    # docs/update-own-tools.md has the schema and the exit procedure.
    "update-own-tools"
    # dotfiles-doctor: reports the presence/resolvability of every host-local
    # marker this repo resolves indirectly (dotfiles/host ADR-0019,
    # dotfiles/private-hub ADR-0034, dotfiles/style-hub #115/#368) without
    # ever writing a real value itself (ADR-0034 D5: schema is public, values
    # are private). Detector only, manual command, no timer.
    # Rust、crates/dotfiles-doctor(ADR-0024、#414)経由で pkgs.dotfiles-tools から配備。
    "dotfiles-doctor"
    # github-rulesets-apply(ADR-503): a thin
    # multi-repo loop over apply-rulesets.sh — it owns no ruleset logic and no
    # longer takes a repository "type" (rust/typst/astro/core/dotfiles); the
    # declaration lives in each target repository's own
    # `.github/rulesets/*.json`. Manual command, no timer.
    # Rust、crates/apply-rulesets(ADR-0024、#414)の bin。呼び先の
    # `apply-rulesets` は自分の隣(同じ dotfiles-tools の bin/)から探す。
    "github-rulesets-apply"
    # show-image: 本人にその場で見せる図・画像を、手元の別ウィンドウ(Chrome の専用ウィンドウ)に出す入口
    # (crates/show-image、ADR-1694、docs/agents/show-image.md)。エージェントが単体で呼ぶので
    # PATH に置く。sandbox の除外と許可は home/modules/claude.nix。SVG を PNG にする rsvg-convert
    # は上の librsvg。
    "show-image"
    # verdict-view: 裁定ページを手元の待受けで配り、確定を待つ入口(crates/verdict-view、
    # docs/agents/verdict-view.md)。エージェントが背景で単体で呼ぶので PATH に置く。sandbox の除外と許可は
    # home/modules/claude.nix。
    "verdict-view"
  ];

  # Shadow the system `open`/`xdg-open` (both resolve to xdg-utils 1.1.3,
  # which blocks in the foreground on COSMIC — unrecognized DE → generic
  # mode execs the MIME handler's Exec directly, so Ctrl+C kills the
  # viewer/browser along with the blocked shell). ~/.local/bin precedes
  # /usr/bin on PATH (10-path.zsh), so both names resolve here instead.
  # Also the $BROWSER target (config/shell/common_env exports it) — gh
  # browse and anything else honoring $BROWSER wait for it to exit, so it
  # needs the same detaching behavior.
  #
  # Rust 実装(crates/detach-open、#414)。
  #
  # Linux-only, deliberately: detach-open hardcodes `setsid -f
  # /usr/bin/xdg-open`, neither of which exists on darwin. macOS's own
  # `/usr/bin/open` already returns immediately (it hands off to
  # LaunchServices and exits), so there is no foreground-blocking problem to
  # work around there — shadowing it would only risk breaking a tool that
  # already works.
  home.file.".local/bin/open" = lib.mkIf pkgs.stdenv.isLinux {
    source = "${pkgs.dotfiles-tools}/bin/detach-open";
  };
  home.file.".local/bin/xdg-open" = lib.mkIf pkgs.stdenv.isLinux {
    source = "${pkgs.dotfiles-tools}/bin/detach-open";
  };

  # adr-number-check: checker 単一ソース for ADR 採番規約 (ADR-380,
  # docs/agents/adr-numbering.md — 番号を導入 PR の番号にすることで採番
  # 衝突を構造的に不可能にする決定). Both .github/workflows/ci.yml's
  # required check and the adr-number hook (crates/adr-number) call
  # this one script, so the rule never drifts between the two enforcement
  # points. Same "executable in ~/.local/bin, no alias needed" placement as
  # pr-title-check/git-prune-branches above.
  home.file.".local/bin/adr-number-check" = {
    source = ../../scripts/adr-number-check;
    executable = true;
  };

  # ci-consumers: 編集するパスを入力にしている CI の検査を列挙する CLI
  # (docs/agents/ci-consumers.md)。pr-description スキル §6a と stacked-pr スキル §3 が
  # 「どのリポジトリのルートでも」引くよう求めるので、このリポジトリの `scripts/ci-consumers` だけに
  # 置かず PATH に置く(スクリプトは cwd の git のルートを見る)。ないリポジトリで exit 127 に
  # なる問題への対処(スキル側にも `git grep` の代替がある)。adr-number-check と同じ置き方。
  home.file.".local/bin/ci-consumers" = {
    source = ../../scripts/ci-consumers;
    executable = true;
  };

  # detect-drift(Issue #4)の配備 + systemd/launchd timer は
  # home/modules/drift.nix にまとめてある(worktree.nix が
  # git-audit-worktrees をタイマーと同居させているのと同じ理由 —
  # git-audit-worktrees/dotfiles-doctor/github-rulesets-apply のように
  # タイマーを持たない手動コマンドはここ packages.nix に留める)。

  # apply-rulesets.sh(ADR-503)自身の PATH
  # 配備。宣言(.github/rulesets/*.json)は remote(contents API)または
  # --from-dir から読むため、このリポジトリ自身の宣言を別途 xdg.configFile で
  # 配備する必要はもうない(旧: RULESETS_DIR の 3 段フォールバック・
  # dotfiles/rulesets/*.json の複写。単一正本 > 複写+同期)。
  #
  # Rust 化(ADR-0024、#414)後の実体は crates/apply-rulesets の
  # `apply-rulesets` だが、repo-governance skill の各 profile の seed.sh(配布テンプレート)
  # と docs が PATH 上の `apply-rulesets.sh` という名前を参照している
  # (`GOVERNANCE_APPLY_RULESETS_BIN` の既定値)ので、配備先の名前は旧名の
  # まま保つ。配布先の bash を書き換えずに済ませるための互換名。
  home.file.".local/bin/apply-rulesets.sh".source = "${pkgs.dotfiles-tools}/bin/apply-rulesets";

  # ADR-0020 closed vocabularies for github-audit's naming domain (PUBLIC
  # repos only — PRIVATE-repo entries live in a *.local.tsv sibling that
  # this module does not manage, written directly to disk instead).
  xdg.configFile."github-audit/codename-registry.tsv".source =
    ../../config/github-audit/codename-registry.tsv;
  xdg.configFile."github-audit/descriptive-species.tsv".source =
    ../../config/github-audit/descriptive-species.tsv;
  xdg.configFile."github-audit/site-domains.tsv".source = ../../config/github-audit/site-domains.tsv;
  # lifecycle ドメイン(ADR-0026)の closed set(PUBLIC repos only — 同じ
  # PUBLIC/PRIVATE 分離)。#524: 他の *.tsv と同じ配線が欠けていたため、
  # 新規マシンでは `github-audit` が存在しないファイルを読んで
  # closed set が無警告で空集合に縮退していた。
  xdg.configFile."github-audit/lifecycle-species.tsv".source =
    ../../config/github-audit/lifecycle-species.tsv;
  # routines ドメイン(ADR-519)の auditor
  # sources 列(PUBLIC repos only — 同じ PUBLIC/PRIVATE 分離)。
  xdg.configFile."github-audit/routines-auditor-sources.tsv".source =
    ../../config/github-audit/routines-auditor-sources.tsv;

  # ripgrep は既定で隠しディレクトリ(`.github/` など)を読まない。ファイルを移すときの旧パスの
  # 参照探しで `.github/workflows/ci.yml` の参照を取りこぼし、CI の Escape-hatch dry-run が
  # 失敗した(2026-11-09)。`--hidden` を既定にし、`.git/` は除く。`.gitignore` の無視は従来どおり効く
  # (`.claude/` などは除かれたまま)。home-manager が ripgreprc を書き、`RIPGREP_CONFIG_PATH` を
  # 設定する(新しいシェルから効く)。
  programs.ripgrep = {
    enable = true;
    arguments = [
      "--hidden"
      "--glob=!.git/"
    ];
  };

  # gh-stack 拡張(stacked-pr スキルが使う `gh stack link` の提供元、#124)を
  # 宣言的に管理する。`gh extension install` は ~/.local/share/gh/extensions/
  # へ直接 git clone するだけなので、これまで home-manager 管理外のまま当機に
  # 残っていた(ADR-0001 の source of truth 原則からのドリフト、#132)。--pin
  # でバージョンを固定し、home.packages と同等の再現性を得る。
  # herdr.nix の installHerdrClaudeIntegration と同じ形:
  # ファイル存在ゲート(二重インストールを避ける)+ `${pkgs.gh}/bin/gh` を
  # 直書き(activation の PATH は ~/.nix-profile/bin を含まないため `command -v`
  # は使えない、同ファイルのコメント参照)+ `|| true` で fail-open
  # (トークン未設定機・オフライン環境でも switch 自体は止めない)。
  home.activation.installGhStackExtension = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
    if [ ! -e "$HOME/.local/share/gh/extensions/gh-stack" ]; then
      run ${pkgs.gh}/bin/gh extension install github/gh-stack --pin v0.1.1 || true
    fi
  '';
}
