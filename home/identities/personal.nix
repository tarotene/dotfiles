# Identity layer — personal.
#
# Settings that follow the *person* on their personal machines, independent of
# which host they sit at.  Git user.name / user.email are set here; the
# per-machine signing key lives in the host module (#211 / ADR-0003).
{
  config,
  lib,
  pkgs,
  ...
}:
let
  # nixGL wrapper (#13 / ADR-0006), shared with desktop.nix. Only needed on
  # Linux — darwin has its own native GL stack.
  nixGLWrap = import ../lib/nixgl.nix { inherit pkgs; };
  importDir = import ../lib/import-dir.nix { inherit lib; };
in
{
  # Every module in ./personal is evaluated by this identity and by no other:
  # personal-account services (esa, LINE, spotify-player) stay off company
  # hosts. Each module's header says why. The typed identity declaration
  # (`dotfiles.identity`, set below) comes from home/modules/identity.nix,
  # which every host evaluates.
  imports = importDir ./personal;

  home.username = lib.mkDefault "tarotene";
  home.homeDirectory = lib.mkDefault "/home/tarotene";

  # DOTFILES_IDENTITY / DOTFILES_CLAUDE_ACCOUNT are derived from this
  # (home/modules/identity.nix); `dotfiles-identity verify` checks them against
  # the Claude account actually logged in.
  dotfiles.identity = {
    name = "personal";
    claudeAccount = {
      match = "exact";
      value = "tarotene@gmail.com";
    };
  };

  # bleep の repo-ref の検査から外す、組織の中にだけ書くツール(home/modules/agents.nix の
  # dotfiles.bleep.orgWriteTools)。個人の契約の機体は会社側の非公開リポジトリに触れないので、
  # 何も足さない(会社の側は home/identities/company.nix)。
  dotfiles.bleep.orgWriteTools = [ ];

  # warp-terminal (#9): cloud-connected AI terminal. Identity-scoped rather
  # than in desktop.nix on purpose — desktop.nix is imported unconditionally
  # by common.nix for every host, including company ones, and a cloud AI
  # tool must not silently land there. Was previously installed ad hoc via
  # apt (a third-party source with an expired signing key that prints a
  # scary GPG warning on every `apt-get update`); this replaces that
  # unmanaged install, reclaiming it into the layer ADR-0001 says it
  # belongs in (unprivileged user-space GUI app → home-manager).
  #
  # Linux only for now, needing the nixGL wrap (same GL bootstrap problem as
  # alacritty/Chrome/Slack/Zoom in desktop.nix — Warp is GPU-accelerated and
  # looks for its driver under the NixOS-only /run/opengl-driver).
  #
  # darwin (altair) is excluded, not just left unwrapped: the pinned
  # nixpkgs' `warp-terminal` derivation fails to build there entirely.
  # Upstream switched to an APFS-formatted .dmg, and nixpkgs' `undmg`-based
  # unpackPhase only understands HFS+ ("only HFS file systems are
  # supported") — a currently-open nixpkgs bug
  # (https://github.com/NixOS/nixpkgs/issues/516928, confirmed against this
  # pin by the `build altair` CI job failing with that exact message).
  # Revisit once the pinned channel picks up a fix.
  home.packages = lib.optionals pkgs.stdenv.isLinux [ (nixGLWrap pkgs.warp-terminal) ];

  dotfiles.binaries.".local/libexec" = [
    # user scope の MCP サーバー(`~/.claude.json` の `.mcpServers`)。
    # `home/modules/claude-mcp-servers.nix` が reconcile する — ここと
    # `./personal/esa.nix` に挙がっていない user scope のサーバーは switch のたびに
    # 削除される。company ホストはこのファイルを import しないので user scope は
    # 空になる(意図した動作)。
    #
    # identity 層に置くのは warp-terminal(#9)や esa(ADR-0022)と同じ判断 —
    # どちらも外部サービスに繋ぐ経路であり、common.nix に置くと company ホストへ
    # 黙って配備される。
    # playwright の起動ラッパー(crates/playwright-mcp-launcher)。esa と同じく
    # ~/.local/libexec に置き、下の mcpServers.playwright.command が指す。
    "playwright-mcp-launcher"
  ];

  # 日本語の文書を Gemini(llm 経由、無料の API キー)に書き直させる。今は、送り先の扱いを確かめ
  # 済みのこの経路だけで有効にしている。会社の identity への横展開は、会社契約の Gemini の要件を
  # 確かめてから(home/modules/ja-polish.nix の冒頭)。
  dotfiles.jaPolish.enable = true;

  # Antigravity CLI(agy)に、Claude・Codex と同じ正本から権限と大域の規則を配る
  # (home/modules/antigravity.nix)。クラウドの AI の道具なので、warp-terminal(#9)と同じく個人の
  # identity だけで有効にする。権限の宣言(`dotfiles.antigravityPermissions.enable`)はこれに従う。
  dotfiles.antigravity.enable = true;

  dotfiles.agents.mcpServers = {
    # PR の Before/After 視覚証跡(docs/agents/pr-description.md の G_visual)と
    # Web UI の実地確認に使う。普段の Firefox のログイン状態をそのまま使うため、
    # 起動ラッパー(crates/playwright-mcp-launcher)が普段のプロファイルを
    # 専用の複製へ rsync で差分同期し、その複製で素の Firefox を操作させる。
    # 普段のプロファイルを直接渡さないのは、Playwright が起動のたびにプロファイルへ
    # user.js を書くため(docs/claude/claude-mcp-servers.md)。
    #
    # @playwright/mcp の版の pin(0.0.83)はラッパー側の PLAYWRIGHT_MCP が持つ。
    # `--` より後ろはそのまま Playwright MCP へ渡る。--output-dir は snapshot と
    # console log を作業ツリーの外へ逃がす(#849)。ないとサーバーは cwd 直下に
    # `.playwright-mcp/` を作り、worktree が汚れる。screenshot に `filename` を明示
    # すると cwd に出力される(0.0.83 の README)ので、git.nix も `.playwright-mcp/` を
    # ignore する。
    #
    # --headless は追加ウィンドウを画面に出さないため。Playwright の BiDi 版 Firefox は
    # persistent context で起動時のウィンドウを使わず新しく作るので、headed だと普段の
    # Firefox のほかに 2 枚出る(docs/claude/claude-mcp-servers.md)。
    playwright = {
      type = "stdio";
      command = "${config.home.homeDirectory}/.local/libexec/playwright-mcp-launcher";
      args = [
        "--rsync"
        "${pkgs.rsync}/bin/rsync"
        "--clone"
        "${config.xdg.cacheHome}/playwright-mcp-profile/firefox"
        "--"
        "--headless"
        "--output-dir"
        "${config.xdg.cacheHome}/playwright-mcp"
      ];
    };

    # 画面に出る、使い捨ての Chrome。デザインの目視(localhost・file://・公開ページ)のために、本人が
    # 同じ画面で見られるようにする。ログイン状態も複製も持たない(上の `playwright` と役割を分ける。
    # ログインが必要な作業は、上の headless の Firefox を使う)。同じ起動ラッパーの `--chrome` の形で、
    # @playwright/mcp の版の pin は PLAYWRIGHT_MCP の 1 か所に保つ。`--chrome` は Firefox の複製の
    # 引数(--rsync・--clone)と併用できない(ラッパー側で拒否する)。
    #
    # Chrome は、Firefox の BiDi 版と違い、persistent context の起動時のウィンドウをそのまま使うので、
    # ウィンドウは 1 つしか出ない(2026-11-26 実測、docs/claude/claude-mcp-servers.md)。--output-dir は
    # `playwright` と同じ理由(worktree を汚さない)で作業ツリーの外へ逃がす。
    playwright-chrome = {
      type = "stdio";
      command = "${config.home.homeDirectory}/.local/libexec/playwright-mcp-launcher";
      args = [
        "--chrome"
        "--"
        "--output-dir"
        "${config.xdg.cacheHome}/playwright-mcp-chrome"
      ];
    };
  };

  # Git identity — personal (non-secret).
  programs.git.settings.user = {
    name = lib.mkDefault "Kentaro Sugimoto";
    email = lib.mkDefault "tarotene@gmail.com";
  };

  # Tailscale prefs (ADR-471): personal devices stay on the Mullvad exit
  # node at all times, not just on café Wi-Fi — there is no per-location
  # toggle to remember or forget. The module's defaults already carry the
  # person-level values (`exitNodeAllowLanAccess = true` keeps the home LAN
  # printer reachable while the exit node is active; `shieldsUp = false`).
  #
  # The exit node's real name is deliberately NOT set here (ADR-0034 — this
  # repo is PUBLIC, and the value only exists once the Mullvad add-on is
  # enabled). The private wrapper flake's extraModules set
  # `dotfiles.tailscale.exitNode` (home/modules/tailscale.nix); until it does,
  # `exit_node=` is empty and crates/tailscale-prefs just clears the exit node.
  # The node is a pin from `tailscale exit-node list`, not `auto:any` — see
  # docs/operations.md's "Café Wi-Fi" section.
  #
  # Tailscale SSH server (the ACL's `ssh` section, config/tailscale/
  # policy.hujson): on for Linux personal hosts only. The macOS Standalone app
  # cannot be a Tailscale SSH server — only the open-source tailscaled can,
  # and that variant cannot use an exit node (Tailscale KB 1065, accessed
  # 2026-10-05) — so altair keeps Standalone for the exit node and stays off.
  # Declared by platform rather than a per-host override, so `tailscale set
  # --ssh` is never attempted where it cannot work.
  dotfiles.tailscale.ssh = lib.mkDefault pkgs.stdenv.isLinux;
}
