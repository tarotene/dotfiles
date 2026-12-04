# herdr のプラグインの宣言的な導入。
#
# herdr は config.toml でプラグインを宣言できず、登録簿(~/.config/herdr/plugins.json)は
# herdr 自身が書く可変ファイルなので、正本は `dotfiles.herdr.plugins` のコミット SHA に置く。
# activation が「登録簿の resolved_commit が ref と違うときだけ」
# `herdr plugin install --ref <SHA> --yes` を呼ぶ(浮動しない。switch のたびにネットワークを
# 使わない)。公式も `--ref` での固定を勧めている(herdr docs v0.9.5 plugins、取得 2026-12-04)。
#
# 宣言は、導入するアイデンティティの側が書く(home/identities/personal/herdr-plugins.nix)。
# このモジュールは全ホストが評価するが、宣言が空なら何もしない。プラグインはサンドボックスなし
# で利用者権限で動き、build も導入時に動くので、会社の機体へは既定で入れない(AI エージェントの
# 周辺で動くサードパーティ製の実行コード。範囲を広げるときは先に確認する)。
#
# 運用(更新・撤去・自動オープンの止め方)は docs/operations.md「Herdr plugins」。
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.dotfiles.herdr.plugins;

  # activation の PATH は nix store の最小限なので、herdr がプラグインの build に渡す道具
  # (git の clone、build が使う curl・tar・sha256sum・awk・sed・grep・bash)をここで揃える。
  # CA 証明書も明示する(nix の git・curl は /etc の証明書を当てにしない)。
  toolPath = lib.makeBinPath [
    pkgs.bash
    pkgs.coreutils
    pkgs.curl
    pkgs.gawk
    pkgs.git
    pkgs.gnugrep
    pkgs.gnused
    pkgs.gnutar
    pkgs.gzip
  ];
  caBundle = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";

  installOne = plugin: ''
    installed=""
    if [ -f "$registry" ]; then
      installed=$(${pkgs.jq}/bin/jq -r --arg id ${lib.escapeShellArg plugin.id} \
        '([.[] | select(.plugin_id == $id) | .source.resolved_commit] | .[0]) // ""' \
        "$registry" 2>/dev/null) || installed=""
    fi
    if [ "$installed" != ${lib.escapeShellArg plugin.ref} ]; then
      run env PATH=${toolPath} SSL_CERT_FILE=${caBundle} GIT_SSL_CAINFO=${caBundle} \
        ${pkgs.herdr}/bin/herdr plugin install ${lib.escapeShellArg plugin.source} \
        --ref ${lib.escapeShellArg plugin.ref} --yes \
        || echo "herdr plugin ${plugin.id}: install failed; the next switch will retry" >&2
    fi
  '';
in
{
  options.dotfiles.herdr.plugins = lib.mkOption {
    description = ''
      herdr plugins to install, each pinned to a commit. Removing an entry does not
      uninstall the plugin (run `herdr plugin uninstall <id>`).
    '';
    default = [ ];
    type = lib.types.listOf (
      lib.types.submodule {
        options = {
          id = lib.mkOption {
            type = lib.types.str;
            description = "The plugin id from its herdr-plugin.toml (e.g. `owner.name`).";
          };
          source = lib.mkOption {
            type = lib.types.str;
            description = "GitHub source for `herdr plugin install`: `owner/repo[/subdir]`.";
          };
          ref = lib.mkOption {
            # 40 桁の SHA だけを書ける型にする: タグ・ブランチ名(浮動)は表現できない。
            type = lib.types.strMatching "[0-9a-f]{40}";
            description = "Full commit SHA the plugin is pinned to (a tag or branch name is rejected).";
          };
        };
      }
    );
  };

  config = lib.mkIf (cfg != [ ]) {
    # ゲートは登録簿の resolved_commit(`herdr plugin list --json` と同じ InstalledPluginInfo
    # の `source.resolved_commit`。`herdr api schema --json` で確認、取得 2026-12-04)。
    # `herdr plugin list` は herdr サーバーのソケットを要るので使わず、ファイルを直接読む。
    # 登録簿が読めない・形が違うときは installed が空になり、導入し直す側に倒れる
    # (止まらず、冪等でなくなるだけ)。
    #
    # `install` はサーバーなしでも登録できる(公式、同上)。オフラインなどの失敗で switch を
    # 止めないよう、失敗は警告だけにする: 次の switch でまた試す。`--yes` は確認の表示を
    # 省くので、SHA を書く前に manifest と build が実行するスクリプトを読むこと。
    home.activation.installHerdrPlugins = lib.hm.dag.entryAfter [ "writeBoundary" ] (
      ''
        registry="${config.xdg.configHome}/herdr/plugins.json"
      ''
      + lib.concatMapStrings installOne cfg
    );
  };
}
