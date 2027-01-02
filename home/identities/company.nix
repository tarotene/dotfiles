# Identity layer — company (work).
#
# Settings that follow the *person* on their work machines.  Git user.name /
# user.email are set here; the per-machine signing key lives in the host
# module (#211 / ADR-0003).
{
  config,
  lib,
  pkgs,
  ...
}:
{
  home.username = lib.mkDefault "tarotene";
  home.homeDirectory = lib.mkDefault "/home/tarotene";

  # DOTFILES_IDENTITY / DOTFILES_CLAUDE_ACCOUNT are derived from this
  # (home/modules/identity.nix). The Claude account is on the employer's mail
  # domain, the same domain as the git email below (`dotfiles-identity verify`
  # passed on arcturus, 2026-12-25).
  dotfiles.identity = {
    name = "company";
    claudeAccount = {
      match = "domain";
      value = "arkedgespace.com";
    };
  };

  # bleep の repo-ref の検査から外す、組織の中にだけ書くツール(home/modules/agents.nix の
  # dotfiles.bleep.orgWriteTools)。会社の契約の機体は会社側の非公開リポジトリを扱ってよい
  # (AGENTS.core.md「機体の契約の外にある非公開リポジトリを読まない」節)。自分の作業枠の予定の
  # 説明欄と、会社のアカウントの Claude Docs に会社のリポジトリの Issue を書くところで止めない
  # (2026-12-21、5 回止まった)。予定に組織外の出席者がいると説明欄は届くので、出席者のいる
  # 予定に書くときは文面を確かめる(docs/agents/public-publish-guard.md)。
  dotfiles.bleep.orgWriteTools = [
    "mcp__.*Google_Calendar__(create|update)_event"
    "mcp__.*Claude_Docs__(create|update|batch)"
  ];

  # Git identity — company (non-secret).
  programs.git.settings.user = {
    name = lib.mkDefault "Kentaro Sugimoto";
    email = lib.mkDefault "sugimoto-kentaro@arkedgespace.com";
  };

  # Default browser — Chrome on work machines. home-manager takes over
  # ~/.config/mimeapps.list; the DE writes that file on its own, so force
  # is needed to clobber the pre-existing copy (same on every company host).
  #
  # xdg.mimeApps is Linux-only in home-manager (it asserts
  # `cfg.enable -> platforms.linux`, which fails eval outright on darwin) —
  # a future company-identity darwin host would need its own default-browser
  # mechanism (macOS has no mimeapps.list equivalent; LSHandlers/`duti` is
  # the closest analogue) rather than this block. No such host exists yet
  # (ADR-0018 covers only the personal-identity altair host), so this is
  # forward guarding, not a currently-exercised path.
  xdg.configFile."mimeapps.list".force = lib.mkIf pkgs.stdenv.isLinux true;
  xdg.dataFile."applications/mimeapps.list".force = lib.mkIf pkgs.stdenv.isLinux true;

  xdg.mimeApps = lib.mkIf pkgs.stdenv.isLinux {
    enable = true;
    defaultApplications =
      let
        browser = [ "google-chrome.desktop" ];
      in
      {
        "text/html" = browser;
        "application/xhtml+xml" = browser;
        "x-scheme-handler/http" = browser;
        "x-scheme-handler/https" = browser;

        # Carried over from the pre-managed mimeapps.list: claude-cli://
        # deep links for Claude Code login (handler desktop file lives in
        # ~/.local/share/applications/, outside home-manager).
        "x-scheme-handler/claude-cli" = [ "claude-code-url-handler.desktop" ];
      };
  };

  # Antigravity CLI(agy)に、Claude・Codex と同じ正本から権限と大域の規則・hook を配る
  # (home/modules/antigravity.nix)。権限の宣言(`dotfiles.antigravityPermissions.enable`)はこれに従う。
  dotfiles.antigravity.enable = true;

  # 企業・ビジネスアカウントでは sandbox 外実行の自動許可に `unsandboxed(...)` が要る
  # (個人アカウントでは無視され起動時に警告が出るため、`allowUnsandboxed` ごと company 側だけに置く)。
  dotfiles.antigravityPermissions.allowUnsandboxed = true;
  dotfiles.antigravityPermissions.extraAllow = [
    "unsandboxed(uv run ${config.home.homeDirectory}/.agents/skills/natural-japanese/scripts/lint.py)"
    "unsandboxed(uv run ${config.home.homeDirectory}/.agents/skills/natural-japanese/scripts/outline.py)"
  ];

  # Tailscale prefs (ADR-471): `arcturus` stays off the Mullvad exit node by
  # default — `dotfiles.tailscale.exitNode` is left at its empty default, which
  # still emits a clearing `--exit-node=` flag (crates/tailscale-prefs), so any
  # manual `tailscale set --exit-node=...` a previous café-Wi-Fi session left
  # set is reverted on the next `hms`. Select an exit node manually only while
  # actually on café Wi-Fi (docs/operations.md's "Café Wi-Fi" section) —
  # company traffic routing through a personal exit IP by default is not this
  # repo's call to make.
  dotfiles.tailscale.shieldsUp = true;

  # No Tailscale SSH server on the company host: a tagged device cannot SSH
  # into a user-owned device regardless (Tailscale tags KB), and the ACL's
  # `ssh` section deliberately omits tag:company.
  dotfiles.tailscale.ssh = false;

  # Applications used on the company machine (#929).
  services.flatpak.packages = lib.mkIf pkgs.stdenv.isLinux [
    "com.github.PintaProject.Pinta"
    "org.localsend.localsend_app"
  ];
}
