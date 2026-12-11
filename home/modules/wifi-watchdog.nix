# wifi-watchdog — ローミングの失敗のあとに Wi-Fi の品質が落ちたまま戻らない状態を検知し、
# 観察モードでは通知と記録だけを、自動モードでは GUI と同じ Wi-Fi のオフ/オンを行う常駐の監視と、
# 手動で 1 回つなぎ直すショートカット(Super+Shift+W)。設計と根拠は docs/wifi-roaming.md。
#
# NetworkManager・iproute2・ping・journalctl はシステム層(apt)のものを PATH の /usr/bin から使う。
# `iw` と `notify-send` だけを、ラッパーが PATH の先頭に足す。
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dotfiles.wifiWatchdog;
  wrapper = pkgs.writeShellApplication {
    name = "wifi-watchdog";
    runtimeInputs = [
      pkgs.iw
      pkgs.libnotify
    ];
    text = ''
      exec ${pkgs.dotfiles-tools}/bin/wifi-watchdog "$@"
    '';
  };
in
{
  options.dotfiles.wifiWatchdog = {
    enable = lib.mkEnableOption "the Wi-Fi roaming watchdog (docs/wifi-roaming.md)";
    mode = lib.mkOption {
      type = lib.types.enum [
        "observe"
        "auto"
      ];
      default = "observe";
      description = ''
        observe: 劣化を検知したら通知と記録だけを行う(通信は切らない)。
        auto: 劣化を検知したら Wi-Fi のオフ/オンでつなぎ直し、事後に通知する(10 分に 1 回、1 時間に 3 回まで)。
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = pkgs.stdenv.isLinux;
        message = "dotfiles.wifiWatchdog uses NetworkManager and a systemd user service; enable it on Linux only";
      }
    ];

    home.packages = [ wrapper ];

    # ログインで起動する常駐の service の pipeline-map のノード(ADR-872)。
    dotfiles.pipeline.timerNodes.wifi-watchdog = "wifi-watchdog";

    systemd.user.services.wifi-watchdog = {
      Unit.Description = "Detect Wi-Fi quality loss after a failed roam (mode: ${cfg.mode})";
      Service = {
        Type = "exec";
        ExecStart = "${lib.getExe wrapper} watch --mode ${cfg.mode}";
        Restart = "on-failure";
        RestartSec = 30;
        # NoNewPrivileges は付けない: 特権なしの ICMP が無効な機体では、/usr/bin/ping が
        # ファイルケーパビリティ(cap_net_raw)に頼っていて、NoNewPrivileges はそれを無効にする。
      };
      Install.WantedBy = [ "default.target" ];
    };

    # 手動でつなぎ直すショートカット。COSMIC は設定ファイルを実行時に書き換えるので、
    # desktop.nix の cosmic-term のフォントと同じく、ファイルがないときだけ置く(symlink にしない)。
    # すでに別のカスタムショートカットがある機体では置かない(手で足す。docs/wifi-roaming.md)。
    home.activation.seedWifiWatchdogShortcut = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
      custom="''${XDG_CONFIG_HOME:-$HOME/.config}/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom"
      if [ ! -e "$custom" ]; then
        run install -D -m 644 ${../../config/cosmic-shortcuts/custom} "$custom"
      fi
    '';
  };
}
