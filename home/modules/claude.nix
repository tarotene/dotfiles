# Claude-specific instructions and display tools; shared tooling is in agents.nix.
{
  config,
  lib,
  pkgs,
  repoConfig,
  ...
}:
let
  hooksDir = "${config.home.homeDirectory}/.claude/hooks";
  settingsReconcile = "${pkgs.dotfiles-tools}/bin/agent-settings-reconcile";
  # pipeline-node: claude-statusline
  statusLineCmd = "'${hooksDir}/claude-statusline'";
  legacyStatusLineCmd = "bash '${hooksDir}/claude-statusline.sh'";
  retiredStatusLineCommands = [ legacyStatusLineCmd ];
  planModelBin = "${pkgs.dotfiles-tools}/bin/claude-plan-model";
  # 「決定の記録に関わる節」を印(agent-mode:decisions)で囲んだ領域と、それ以外に分ける(home/lib/split-regions.nix)。
  splitRegions = import ../lib/split-regions.nix { inherit lib; };
  claudeMdSplit = splitRegions (builtins.readFile (repoConfig + "/claude/CLAUDE.md"));
  hasMidWildcard = rule: builtins.match ".*(\\(| )\\*[[:space:]]+[^)]+.*" rule != null;

  permissionRules_ = [
    "Bash(git add *)"
    "Bash(git commit *)"
    "Bash(git push *)"
    "Bash(gh pr create *)"

    "Bash(git status *)"
    "Bash(git diff *)"
    "Bash(git log *)"
    "Bash(git show *)"
    "Bash(git grep *)"
    "Bash(git rev-parse *)"
    "Bash(git branch *)"
    "Bash(git fetch *)"
    "Bash(git ls-remote *)"
    "Bash(git worktree list *)"
    "Bash(git switch *)"
    "Bash(git checkout -b *)"
    "Bash(git shelve *)"
    "Bash(git shelve)"
    "Bash(git unshelve)"

    "Bash(uv run pytest *)"
    "Bash(uv run ruff *)"
    "Bash(uv run mypy *)"
    "Bash(uv run pre-commit run *)"
    "Bash(uv run docs-check *)"
    "Bash(./scripts/check-*.sh *)"

    "Bash(gh pr view *)"
    "Bash(gh pr list *)"
    "Bash(gh pr diff *)"
    "Bash(gh pr checks *)"
    "Bash(pr-checks-wait *)"
    "Bash(pr-hygiene-check *)"
    # bg-watch (crates/bg-watch, docs/agents/bg-watch.md): reads the tail of a background task's
    # output file and prints one progress line a minute. It writes only its own duration history
    # under ~/.local/state/claude, so it is allowed without a question.
    "Bash(bg-watch *)"
    # show-image (crates/show-image, docs/agents/show-image.md): opens one image file in a Chrome
    # window of its own, on the owner's screen. It takes a path only, starts a fixed browser (no
    # environment variable changes it) and opens only an existing file with an image extension, so
    # it is allowed without a question. It shows, it does not write.
    "Bash(show-image *)"
    # verdict-view (crates/verdict-view, docs/agents/verdict-view.md): serves an adjudication page on
    # 127.0.0.1 and opens it in a Chrome window of its own, then waits for the owner to confirm and
    # prints the verdicts. It takes an items file, an optional run key and --no-open; the build script,
    # the browser and the state directory are fixed (no environment variable changes them). What the
    # owner picks is written under ~/.local/state/claude/verdict-view, nothing else, so it is allowed
    # without a question (the owner approved this and the exclusion below on 2026-12-03).
    "Bash(verdict-view *)"
    "Bash(lpstat *)"
    "Bash(gh issue view *)"
    "Bash(gh issue list *)"

    "Bash(nix fmt)"
    "Bash(nix flake check)"
    "Bash(nix build *)"
    "Bash(home-manager generations)"

    "Bash(npm ci)"
    "Bash(npm run *)"
    "Bash(npm test *)"
  ];

  # #461: 上の `hasMidWildcard` で中間ワイルドカードを含むルールがないことを
  # nix eval 時(`nix flake check`/`nix build`)に確認してから実際に使う値を返す。
  # `permissionRules_`(素の配列)という別バインディングを経由するのは、
  # `permissionRules = assert (中略 permissionRules …); …` のように自分自身を
  # 参照する assert を書くと Nix の遅延評価が自己再帰(infinite recursion)に
  # なるため。
  permissionRules =
    assert lib.assertMsg (lib.all (r: !hasMidWildcard r) permissionRules_)
      "home/modules/claude.nix permissionRules に中間 `*` を含むルールがあります: ${lib.concatStringsSep ", " (lib.filter hasMidWildcard permissionRules_)} — 値受け取り位置への任意オプション挿入を素通しするため書けません(#461)。個別ルールに絞るか、検証付きの allow hook を追加してください。";
    permissionRules_ ++ config.dotfiles.claudePermissions.extraAllow;

  # pkexec-guard(29番)向けの明示 ask ルール。`.permissions.allow` と違い
  # 「常に許可」ではなく「auto mode でも必ず確認を出す」ことが目的
  # (公式ドキュメント "auto mode config" — 明示 ask ルールは分類器より先に
  # 評価される、docs/agents/pkexec-guard.md 参照)。guard 自身が通すのは
  # `/usr/bin/pkexec <許可リスト> ...` の形だけなので、ここも同じ絶対パスで
  # 揃える(裸の `pkexec` はこのルールに一致せず、guard が deny する)。
  # sandbox の中では no_new_privs で `pkexec must be setuid root` になる(2026-11-27、arcturus で実測)。
  # `excludedCommands` には足せない(Claude Code が pkexec を除外の対象から固定で外す。同ファイルの
  # excludedCommands の末尾のコメント)ので、sandbox の外へは、落ちたあとの `dangerouslyDisableSandbox` の
  # 再試行で出る。外では全権限で動くので、歯止めはこの ask と、polkit の認証ダイアログ(パスワードは root 側の
  # 検証プログラムだけが受け取る)である。
  #
  # `google-chrome --headless=new *`(#1334)も同じ型の ask。headless Chrome は sandbox の中では
  # Unix ソケットを作れず失敗するので excludedCommands で外に出すが、外では全権限で動く。歯止めは
  # この ask だけなので、除外と必ず対にする(ask の画面が出ないと分かったら、除外を解除する)。
  # 照合は先頭の語列 + 末尾 `*` だけが効く(excludedCommands のコメント参照)。
  #
  # `hms`(引数なしの正準の適用)と `hms *`(`hms .` など)も同じ型の ask。hms は home-manager の適用で、
  # 実環境に書き、適用ロック(`~/.local/state/hms/lock`)を取るが、そのロックは sandbox の中では
  # `Read-only file system` で取れない(2026-11-08)ので excludedCommands で外に出す。外では全権限で動くので、
  # 歯止めはこの ask だけで、除外と必ず対にする。引数なしの `hms` は `hms *` に一致するかを測っていないので、
  # 両方を書く。
  #
  # `lp *` も同じ型の ask。lp は紙に刷る(家のプリンタへ送る)ので、送るたびに確認を出す。CUPS には Unix ソケットで
  # 届くので、sandbox の中では失敗すると推定して excludedCommands で外に出す(未測定: この機体は CUPS が動いておらず、
  # `lpstat` が「Scheduler is not running」を返した 2026-11-17)。外では全権限で動くので、歯止めはこの ask だけで、除外と必ず対にする。
  askRules = [
    "Bash(/usr/bin/pkexec *)"
    "Bash(google-chrome --headless=new *)"
    "Bash(hms)"
    "Bash(hms *)"
    "Bash(lp *)"
    # 形式検証の性質のファイル(#1929、docs/agents/property-guard.md)。編集の時点で本人を介在させる。
    # `Edit` の規則は Write・MultiEdit にも効き、`**/` で任意の深さに当たる(Anthropic, "Permissions",
    # https://code.claude.com/docs/en/permissions 、取得 2026-12-13)。sandbox の denyWrite は Linux では
    # ファイル単位の glob を受け付けないので置かない。迂回(sandbox の外の git・gh api)は CI の property-guard が拾う。
    "Edit(**/props/**)"
    "Edit(**/*_props.rs)"
    "Edit(**/spec/*.qnt)"
  ];
  retiredAskRules = [ ];

  # かつて配ったが撤回したルール。activation が全ホストの settings.json から削除する。
  # `Bash(git -C * add *)` 等の中間ワイルドカードを含む撤回は、もう個別に
  # ここへ列挙する必要がない(#461) — agent-settings-reconcile claude-permissions が
  # settings.json 上の中間ワイルドカードルールを出自(宣言/promote/実行時
  # プロンプトのどれか)を問わず一律 strip するようになった。このリストに
  # 残す/追加するのは、中間ワイルドカード**以外**の理由で退役したルールだけ。
  #
  # `list-branch-inventory.sh` / `sweep-removed-vendor-symbols.sh` は使い捨ての
  # ワンオフ作業用ルールが陳腐化して残っていたもの(#101)。~/.ghr 配下の全ローカル
  # リポジトリおよび tarotene 名義の全 GitHub リポジトリを検索したが、該当スクリプトは
  # このファイル自身の permissionRules 記述以外に実体が存在しないことを確認済み。
  #
  # `mcp__brave-search__*` / `mcp__github__*` は、対応する MCP サーバーが user scope
  # から消えたことで宛先を失ったルール。brave-search は API キーが失効したまま
  # サーバー自体が撤去され(#299)、github MCP は運用が gh CLI 側に寄った
  # (グローバル CLAUDE.md の gh 前提)結果として
  # home/modules/claude-mcp-servers.nix の reconcile 対象外になった。存在しない
  # ツール名への allow は効果を持たないが、実態と乖離した宣言が残ると次に読む人が
  # 「このサーバーは生きている」と誤読する。
  # `mcp__plugin_context7_context7__*` は plugin 由来で現役なので触らない。
  retiredPermissionRules = [
    "Bash(./scripts/list-branch-inventory.sh *)"
    "Bash(./scripts/sweep-removed-vendor-symbols.sh *)"

    "mcp__brave-search__brave_web_search"
    "mcp__github__issue_write"
    "mcp__github__issue_read"
    "mcp__github__pull_request_read"
    "mcp__github__update_pull_request"
    "mcp__github__list_issues"
    "mcp__github__create_pull_request"
    "mcp__github__search_issues"
  ];
  cfg = config.dotfiles.claudePermissions;

  # Claude の Read ルールは、絶対パス(`/` 始まり)を `//` で書く。`~/…` はそのまま。
  nativeReadPath = p: if lib.hasPrefix "/" p then "/" + p else p;
  secretReadRules = lib.concatMap (p: [
    "Read(${nativeReadPath p})"
    "Read(${nativeReadPath p}/**)"
  ]) cfg.secretPaths;

  # Codex の `dotfiles` 権限 profile(home/modules/codex.nix)と同じ層構造:
  # sandbox は常時有効、sandbox 内のコマンドは確認なし、全シェルは分類器が見る
  # (`classifyAllShell`。Codex の auto_review に当たる)、秘密パスは読ませない。
  # 宣言したキーだけを合わせる。本人が追加した `allowWrite` などには触れない。
  # 層別の対応表: docs/agents/agent-permissions.md。
  permissionsSpec = {
    retire_allow = retiredPermissionRules;
    allow = permissionRules;
    retire_ask = retiredAskRules;
    ask = askRules;
    deny = secretReadRules;
    auto_mode_classify_all_shell = true;
    # Claude Code の `env`(宣言したキーだけを合わせる)。option の `env` を参照。
    inherit (cfg) env;
    # 計画の承認の画面に「文脈を消して実装を始める」選択肢を出す(2.1.81 から既定では非表示。
    # Anthropic, "Settings reference" の `showClearContextOnPlanAccept`、取得 2026-12-06)。Plan で
    # 使った文脈(承認時の中央値 22.8 万トークン)を実装へ持ち越さないための選択肢で、選ぶかどうかは
    # 承認のたびに本人が決める。docs/claude/opusplan-model-aliases.md。
    show_clear_context_on_plan_accept = true;
    # 描画方式を alt-screen の fullscreen に固定する。従来の描画("default")は出力済みの行を端末の
    # スクロールバックに書き捨てるので、herdr のペインを狭めてから戻しても、狭い幅で折り返した行が
    # 残る。fullscreen は表示中のメッセージだけを描き、リサイズのたびに描き直す(Anthropic,
    # "Fullscreen rendering", https://code.claude.com/docs/en/fullscreen、取得 2026-12-15)。
    # 2026-12-15 に herdr の中で `CLAUDE_CODE_NO_FLICKER=1` で試し、折り返しの復活とホイールの
    # スクロールを確かめた。代わりに、端末本来の選択は Shift を押しながらのドラッグになり、端末の
    # 検索は会話を見ない(Claude Code の中では Ctrl+o → /)。research preview の機能である。
    # 本人が `/tui default` で戻しても、次の適用で宣言に戻る。
    tui = "fullscreen";
    # 分類器への例外(`autoMode.allow`、自然言語)。`Bash(git switch *)` などの allow ルールは、
    # `classifyAllShell` が有効なあいだ停止されるので効かない。自分の worktree でのブランチ作成が
    # 「共有資源の変更」(`[Modify Shared Resources]`)として拒否された(#939、2026-10-22 に 1 回)。
    # main の checkout・ブランチの削除・push は含めない。`"$defaults"` は照合側が先頭に追加する。
    auto_mode_allow = [
      "Creating or switching to a branch inside the agent's own linked git worktree (git switch -c, git switch, git checkout -b) is routine local work and not a change to shared resources. This does not cover creating branches in the main checkout of a repository, deleting branches, or pushing."
    ];
    sandbox = {
      enabled = true;
      fail_if_unavailable = true;
      auto_allow_bash_if_sandboxed = true;
      allowed_domains = cfg.sandboxDomains;
      deny_read = cfg.secretPaths;
      allow_write = cfg.allowWrite;
      excluded_commands = cfg.excludedCommands;
      # #1169 が追加したが、途中に `*` を持つパターンは効かないと分かった(#1164、#1173)。
      # 配列は「宣言との和」なので、宣言から除外しただけでは settings.json に残る。
      retire_excluded_commands = [
        "git -C * commit *"
        "git -C * push *"
        "git -C * add *"
      ];
    };
  };
  # 適用のときだけ所有の記録(state)を追加する。宣言から除外した allow(`mcp_allow` から除外した
  # 許可を含む)を、前回の記録をもとに settings.json から消すため(#1161)。
  # `agent-native/claude-permissions.json` には追加しない(そちらは `PermissionsSpec` の
  # 他の読み手に渡る宣言そのもの)。
  # Claude Code の sandbox が起動に必要なコマンド(socat、Linux は bubblewrap)。対話の Claude は
  # home.packages 経由で PATH に載るが、systemd の user unit のような headless の起動の PATH には
  # `~/.nix-profile/bin` がなく、`sandbox.failIfUnavailable` が効いて `socat not installed` で起動を
  # 拒否する(2026-10-28、mailctl-triage.service が 10 分ごとに失敗した)。
  sandboxDeps = [ pkgs.socat ] ++ lib.optionals pkgs.stdenv.isLinux [ pkgs.bubblewrap ];

  claudePermissionsApplySpec = permissionsSpec // {
    state = "${config.home.homeDirectory}/.local/state/dotfiles/managed-allow-claude.json";
  };
in
{
  options.dotfiles.claudePermissions = {
    allowRules = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      readOnly = true;
      default = permissionRules;
      description = ''
        The native `permissions.allow` rules declared for Claude (the narrow Bash prefixes plus
        `extraAllow`). Read-only: another agent's module (home/modules/antigravity.nix) converts
        these into its own rule syntax, so the list has one source.
      '';
    };
    askRules = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      readOnly = true;
      default = askRules;
      description = "The native `permissions.ask` rules declared for Claude. Read-only, same use as `allowRules`.";
    };
    extraAllow = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = config.dotfiles.agentPermissions.mcp_allow ++ [
        # An away run writes the owner's Calendar after the owner has left: it creates
        # events, retitles one with the code the owner chose, and deletes the short blocks the
        # owner's rules permit, each with `notificationLevel: NONE` and each read back.
        # Claude only: Codex does not run it, so this is not in `agentPermissions.mcp_allow`,
        # which both read. `respond_to_event` (declining meetings) is not here.
        "mcp__claude_ai_Google_Calendar__create_event"
        "mcp__claude_ai_Google_Calendar__update_event"
        "mcp__claude_ai_Google_Calendar__delete_event"
      ];
      description = "Additional native Claude permission allowances.";
    };
    sandboxBinPath = lib.mkOption {
      type = lib.types.str;
      readOnly = true;
      default = lib.makeBinPath sandboxDeps;
      description = ''
        PATH entries (colon-separated nix store paths) holding the commands Claude Code's sandbox
        needs to start. A headless unit that runs `claude` (a systemd user service, a timer) puts
        this in its `Environment=PATH=…`; otherwise `sandbox.failIfUnavailable` refuses to start
        with `socat not installed`. Same list as `home.packages` below, so there is one source.
      '';
    };
    secretPaths = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = config.dotfiles.agentPermissions.secret_paths;
      description = "Credential paths denied to the Read tool and to sandboxed commands (same source as Codex's secretPaths).";
    };
    sandboxDomains = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = config.dotfiles.agentPermissions.domains ++ [
        # Read version-pinned upstream sources during investigation, including Plan mode.
        "raw.githubusercontent.com"
      ];
      description = ''
        Network destinations sandboxed commands may reach (same source as Codex's domains).
        WebFetch(domain:...) allow rules also feed the sandbox's allowlist.
      '';
    };
    allowWrite = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      description = ''
        Paths sandboxed commands may write (sandbox.filesystem.allowWrite). Other modules add
        their own: each definition is merged, so a host module can add its state without
        replacing the shared ones. Keep every entry as narrow as a directory the tool owns.
      '';
    };
    env = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = { };
      description = ''
        Environment variables Claude Code puts in every session's environment (`env` in
        settings.json), so a call does not need a `VAR=value` prefix. A prefix outside Claude
        Code's built-in safe list keeps the whole call out of `excludedCommands`, and inside
        the sandbox (docs/agents/sandbox-compound-guard.md). Claude Code does not expand `$VAR`
        or `~` in the values (Anthropic, "Settings reference", `env`, retrieved 2026-11-05), so
        write absolute paths. Other modules add their own: each definition is merged. Only the
        declared keys are written; other `env` keys (claude-plan-model's) are left alone.
      '';
    };
    excludedCommands = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [
        # They need the login keyring (gh's token), gpg-agent or the nix daemon socket,
        # which the sandbox does not show, so they run outside it and go through the
        # regular permission flow: the narrow allow rules above, then the auto-mode
        # classifier. Keep patterns narrow: an excluded command runs with full access.
        #
        # Matching (Anthropic, "Sandboxing", https://code.claude.com/docs/en/sandboxing,
        # retrieved 2026-10-27, and measured on vega 2026-10-28, #1164): the whole call
        # must match, so `git add . && git commit` needs `git add` excluded too, and a `cd`,
        # a redirect to a file or a `$(...)` keeps the call sandboxed. Only patterns with a
        # trailing `*` took effect. `git -C * commit *` (a `*` in the middle) did not, even with a
        # literal path, so run git in the worktree's cwd without `-C`; do not add `git -C *`
        # (it would take every `-C` call out of the sandbox).
        "gh *"
        "git commit *"
        "git push *"
        "git add *"
        # They rewrite or create commits, and `commit.gpgsign=true` re-signs them, which needs
        # gpg-agent: `git rebase` failed with `No secret key` inside the sandbox (measured on
        # vega 2026-10-28). `merge`, `cherry-pick`, `revert` and `tag` sign the same way
        # (not measured yet; docs/agents/agent-permissions.md).
        "git rebase *"
        "git merge *"
        "git cherry-pick *"
        "git revert *"
        "git tag *"
        # `git fetch` and `git pull` read the credential through gh's keyring helper, which the
        # sandbox does not show: `git fetch origin` failed inside it with `fatal: could not read
        # Username for 'https://github.com'` and passed outside (measured on vega 2026-10-28).
        "git fetch *"
        "git pull *"
        # `git switch` and `git branch` write `.git/config` (a branch's upstream: `git switch -c
        # <branch> origin/<ref>` through `branch.autoSetupMerge`; `git branch -D` removes the
        # branch's section). The sandbox keeps `.git/config` read-only by putting a stand-in
        # `config.lock` where the real one would be, so inside it they stop half way with `could
        # not lock config file ... File exists`: the branch and the work tree are updated but HEAD
        # stays on the old branch (measured on vega 2026-11-11, #1534's session; the earlier guess
        # of a clash with a parallel session was wrong). The write is not opened up through
        # `allowWrite`: `.git/config` can declare hooks and aliases, which the sandbox guards on
        # purpose. The two commands run outside it instead, and in auto mode the classifier
        # reviews each call. That these exact patterns take a call out of the sandbox is the same
        # kind as the lines above, and is not measured yet (docs/agents/agent-permissions.md).
        "git switch *"
        "git branch *"
        # `pr-checks-wait` (crates/pr-gate) runs `gh` inside itself, so the call must be
        # outside the sandbox too: started in the background from inside it, it exited 2
        # with `PR の base ブランチを取得できません` (the keyring is out of reach, 2026-10-28).
        # The pattern stays on the tool's own name: an excluded command runs with full access.
        "pr-checks-wait *"
        # `pr-hygiene-check` (crates/pr-hygiene-check) runs `gh` inside itself (a search of the
        # owner's own pull requests), so it too must run outside the sandbox: inside it the tool failed
        # because the owners table and the login name could not be resolved (`gh` is not authenticated
        # there), and every call had to be re-run outside it (F51, the morning desk's step 5a; measured
        # 2026-11-15). The tool only reads. The pattern stays on the tool's own name, like the one above.
        "pr-hygiene-check *"
        # `issue-inbox --collect` and `--collect-diff` (crates/issue-inbox) run `gh issue list` / `gh pr list`
        # inside themselves, so inside the sandbox they failed with `gh issue list ... が失敗した(認証・
        # ネットワーク)` and the morning of `/my-cleanup` always needed one more call outside it (a wrap-up
        # finding of 2026-12-03). Only the two read-only collecting sub-commands are excluded, in both the
        # PATH form and the form the skills and hooks print (`~/.claude/hooks/issue-inbox`). `--add`
        # is NOT excluded: its JSON body often holds backticks, which the compound-command guard
        # rejects next to an excluded command (docs/agents/sandbox-compound-guard.md), and it needs no
        # `gh`. That these exact patterns take a call out of the sandbox is the same kind as the lines
        # above, and is not measured yet (docs/agents/agent-permissions.md).
        "issue-inbox --collect *"
        "issue-inbox --collect-diff *"
        "~/.claude/hooks/issue-inbox --collect *"
        "~/.claude/hooks/issue-inbox --collect-diff *"
        # nix needs socket(AF_UNIX) for its daemon, which the sandbox denies outright
        # (#1050; `cannot create Unix domain socket`), and ~/.cache/nix for its fetcher.
        "nix build *"
        "nix eval *"
        "nix flake *"
        "nix fmt *"
        # `nix develop` failed inside the sandbox writing the fetcher lock under the nix cache:
        # `error: opening lock file ... fetcher-locks ...: Read-only file system` (measured
        # 2026-11-08, started in the background). It is excluded only with `--command`, the
        # non-interactive form an agent uses (`nix develop --command <cmd>`). The inner command
        # then runs with full access too, as `nix build *` above runs arbitrary build code:
        # in auto mode the classifier reviews each call (see the note at the top of this list).
        # The pattern syntax is a `Bash(...)` rule with a trailing ` *` (Anthropic, "Sandboxing",
        # https://code.claude.com/docs/en/sandboxing, retrieved 2026-11-08); that this exact
        # pattern takes a call out of the sandbox is not measured yet.
        "nix develop --command *"
        # `herdr worktree create` exited with `Operation not permitted` inside the sandbox
        # (measured on 2026-10-29, 2026-10-31 and 2026-11-01, each time for a worktree of a
        # repository other than the session's) and passed outside it. Call it alone: the
        # worktree can be cut from a stale local `main`, so `git fetch origin` in it first
        # (config/claude/CLAUDE.md).
        "herdr worktree create *"
        # `show-image` opens a visible Chrome window (`google-chrome --app=file://<image>`), which
        # the sandbox does not let appear: launched inside it, no window came up, and launched
        # outside it, the window did (measured 2026-11-24 on vega, the owner watching the screen;
        # same cause as `ts-browser` below, Chrome cannot create its Unix sockets there). Only this
        # CLI is excluded, not `google-chrome *`: the CLI takes one image path, starts a fixed
        # browser with fixed flags (crates/show-image/src/main.rs), whereas an excluded
        # `google-chrome` would run with any flags outside the sandbox. Call it alone.
        "show-image *"
        # `verdict-view` opens the same kind of visible Chrome window as `show-image`, and listens on
        # 127.0.0.1 for the page's saves and the confirm. Inside the sandbox each command has a network
        # namespace of its own (measured 2026-12-02: a server started by one command refused a
        # connection from another, `/proc/net/tcp` held no entry), so the page in the owner's Chrome
        # could never reach a server that stayed inside. Only this CLI is excluded: it takes an items
        # file path, an optional run key and `--no-open`, and starts a fixed browser and a fixed
        # build script (crates/verdict-view/src/lib.rs). Run it in the background and alone: the
        # end of the command is the notice that the owner confirmed (ADR-1818).
        "verdict-view *"
        # An away run (an attendance sync the owner approves once and then leaves running): none
        # of these may stop for a permission decision nobody is there to answer. `ts-browser` starts a visible Chromium, which creates Unix
        # domain sockets and so cannot run in the sandbox (measured inside it 2026-10-30:
        # `Operation not permitted`); `wl` reaches oauth2.googleapis.com, which is not a declared
        # domain (`TransportError: Tunnel connection failed: 403`, 2026-11-11); and the plan
        # script runs both, plus `sops`, which needs the smartcard the sandbox hides. They run with
        # full access, and `uv run --project <dir>` runs the code at that path in whichever
        # directory the session is in, so a repository with the same path gets the same
        # treatment. There is no `askRules` entry: a question per call is what an away run
        # cannot answer. What bounds a write is the tool itself (a digest-bound preview, a
        # read-back, the write guard, `labor-core away decide`), not the permission layer.
        "uv run --project timesheet/tools ts-browser *"
        "uv run --project worklog/tools wl *"
        "./scripts/work-sync-plan.sh *"
        # Headless Chrome creates Unix domain sockets (its IPC and crash handler), which the
        # sandbox denies (#1334; measured inside the sandbox 2026-11-05). It is excluded only
        # in this exact form, `google-chrome --headless=new <args>`, so a bare `google-chrome`
        # or another flag set stays sandboxed. It runs with full access, so `askRules` above
        # carries the same pattern and every call asks first. A call that chains it with
        # another command, or redirects its output, stays sandboxed (see the matching note
        # at the top of this list): call it alone.
        "google-chrome --headless=new *"
        # `hms` applies the home-manager configuration to the real environment and takes an apply
        # lock under `~/.local/state/hms`, read-only in the sandbox (`適用ロックを取れません:
        # Read-only file system`, measured 2026-11-08). It runs with full access, so `askRules`
        # above carries the same patterns and every call asks first. `hms` alone and `hms *` are
        # both listed because whether the bare form matches the `*` form is not measured. Call it
        # alone (a chained call stays sandboxed, see the matching note at the top of this list).
        "hms"
        "hms *"
        # `lp` hands a job to CUPS over a Unix domain socket, which the sandbox denies: `lpstat`, its
        # read-only sibling, returned `Scheduler is not running` inside the sandbox and the printer's
        # state outside it (measured on vega 2026-11-12, F26); `lp` itself was not run inside it.
        # It is excluded only in this form, `lp <args>`, and runs with full access, so `askRules`
        # above carries the same pattern and every print asks first. Call it alone (a chained call
        # or a redirect stays sandboxed, see the matching note at the top of this list).
        "lp *"
        # `lpstat` reads the printer state from CUPS over the same Unix domain socket (see `lp`
        # above). It only reads, so there is no `askRules` entry: a question per status check would
        # be noise next to the print itself, which does ask.
        "lpstat *"
        # `/usr/bin/pkexec *` is NOT listed, on purpose: it has no effect. Claude Code keeps a fixed set of
        # commands (`sudo`, `doas`, `su`, `runuser`, `pkexec`, `chroot`, `xargs`, `command`, ...) that are
        # never treated as excluded, whatever the entries say, because each one runs another command
        # (checked in the 2.1.322 binary, the set `lnr` read by `TY`, 2026-11-29; measured: with the entry
        # deployed, `/usr/bin/pkexec /usr/bin/systemctl --version` still ended in `pkexec must be setuid
        # root` both in the session that applied it and in a new one). The way out of the sandbox for
        # pkexec is the retry with `dangerouslyDisableSandbox`, which the `askRules` entry below makes ask
        # (docs/agents/pkexec-guard.md).
      ]
      # ja-polish calls `llm`, which reads its key from ~/.config/io.datasette.llm (a secret
      # path the sandbox hides) and reaches generativelanguage.googleapis.com (not a declared
      # domain). It runs outside the sandbox and sends only the paragraphs it is given. Excluded
      # only where it is installed (dotfiles.jaPolish.enable, home/modules/ja-polish.nix): an
      # excluded pattern for a command that is not there is a hole with nothing behind it.
      ++ lib.optional config.dotfiles.jaPolish.enable "ja-polish *"
      # reply-coverage calls `claude -p`, which needs the network and the credentials the sandbox hides
      # (measured 2026-11-15: inside the sandbox `claude -p` fails with `Not logged in` and the
      # network-outbound to api.anthropic.com is denied). Excluded only where it is installed
      # (dotfiles.replyCoverage.enable, home/modules/reply-coverage.nix).
      ++ lib.optional config.dotfiles.replyCoverage.enable "reply-coverage *";
      description = "Command patterns that run outside the sandbox (sandbox.excludedCommands).";
    };
  };
  config = {
    # The tools hooks tell the agent to run through Bash (`issue-inbox`, `session-retrospective`,
    # `worklog`, ...) keep their state here. Inside the sandbox this was read-only, so they
    # failed with `Read-only file system` (measured on vega 2026-10-28, #1164).
    dotfiles.claudePermissions.allowWrite = [ "~/.local/state/claude" ];
    # A commit Claude Code makes has Claude as its Author and the owner as its Committer. git
    # prefers GIT_AUTHOR_* over `user.name`/`user.email`, and falls back to the config for the
    # committer (and the signing key) when GIT_COMMITTER_* is unset, so only the author pair is
    # declared. The `env` of settings.json reaches every subprocess Claude Code starts, so a
    # terminal outside Claude Code is unchanged (Anthropic, "Settings reference", `env`, retrieved
    # 2026-12-04). The e-mail is the one of the `Co-Authored-By` trailer Claude Code appends; the
    # trailer stays, because it carries the model name and survives the squash merge into main.
    # docs/agents/agent-permissions.md.
    dotfiles.claudePermissions.env = {
      GIT_AUTHOR_NAME = "Claude";
      GIT_AUTHOR_EMAIL = "noreply@anthropic.com";
    };
    # Native Claude sandbox dependencies remain available for restored settings.
    home.packages = sandboxDeps;
    xdg.configFile."agent-native/claude-permissions.json".text = builtins.toJSON permissionsSpec;
    # ~/.claude/CLAUDE.md は、config/claude/CLAUDE.md(単一の正本)の「決定の記録に関わる節」を除いた本体で、
    # 除いた節は ~/.claude/CLAUDE.decisions.md に配る。どちらも、CLAUDE.md の先頭の import が読む。
    # agent-mode が、decisions の側を `claudeMdExcludes` で読み込まれなくする(docs/agents/agent-mode.md)。
    home.file.".claude/CLAUDE.md".text = claudeMdSplit.core;
    home.file.".claude/CLAUDE.decisions.md".text = claudeMdSplit.decisions;
    dotfiles.binaries.".claude/hooks" = [
      "claude-statusline"
      "claude-usage"
    ];
    home.activation.registerClaudeStatusLine = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
      run ${settingsReconcile} claude-statusline "$HOME/.claude/settings.json" \
        ${lib.escapeShellArg (
          builtins.toJSON {
            desired = statusLineCmd;
            retired = retiredStatusLineCommands;
          }
        )}
    '';
    home.activation.registerClaudeModelConfig = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
      run env PATH="$HOME/.local/bin":"$PATH" ${planModelBin} sync
    '';
    home.file.".local/bin/claude-plan-model".source = planModelBin;
    home.activation.registerClaudePermissions =
      lib.hm.dag.entryAfter [ config.dotfiles.agentPermissions.retireStep ]
        ''
          # pipeline-node: agent-settings-reconcile
          run ${settingsReconcile} claude-permissions "$HOME/.claude/settings.json" \
            ${lib.escapeShellArg (builtins.toJSON claudePermissionsApplySpec)}
        '';
  };
}
