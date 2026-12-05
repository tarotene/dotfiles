# Google Stitch(UI デザインの生成サービス)のリモート MCP サーバーの登録と、API キーの供給(ADR-0022 の Amendment、
# 設計: docs/agents/stitch-mcp.md)。
#
# 個人 identity 専用(home/identities/personal/ に置く)。キーの gpg 受信者は personal の master fingerprint で、
# GnuPG が [E] サブ鍵に解決する(ADR-0003 Amendment)。会社の機体では復号できないので、全ホストが評価する
# home/modules/ には置かない(esa.nix と同じ理由)。
#
# Claude Code: 公式の設定例(`claude mcp add … --header "X-Goog-Api-Key: …"`)は、キーを ~/.claude.json に
# 平文で残す。ここでは `headersHelper`(Claude Code が接続のたび=セッション開始時と再接続時に実行し、標準出力の
# JSON をヘッダに足す)に補助コマンド(crates/stitch-headers-helper の `stitch-headers-helper`)を据える。キーは
# gpg 暗号化ファイル(~/.config/stitch/api-key.gpg)に置き、補助コマンドが接続の時にだけ復号する。宣言値は
# Nix store と公開のリポジトリに載るが、キーは載らない(載るのはコマンドのパスだけ)。`${VAR}` 展開は使わない:
# 変数をログインシェルで復号・export する形は ADR-0010 が退役させた(esa.nix の説明と同じ)。
#
# Antigravity(agy): agy の mcp_config.json に `headersHelper` はなく、HTTP の `headers` は静的な値(平文で残る)で、
# `${X}` の差し込みはプラグインの設定だけ(agy 1.5.24 同梱の migrate-agent-settings、取得 2026-12-05)。共有の宣言
# (上の `headersHelper`)をそのまま渡すと、鍵なしで必ず失敗する登録になるので、home/modules/antigravity.nix の
# `mcpServersForAgy` は除く。代わりに、`dotfiles.antigravity.mcpServerOverrides` で、agy が表現できる形を宣言する:
# stdio の起動ラッパー `stitch-mcp-launcher`(同じ crate の 2 つ目の bin)が、同じ gpg ファイルを起動のときにだけ
# 復号し、環境変数 `STITCH_API_KEY` に載せて、版を固定したブリッジ(mcp-remote)を exec する。宣言に載るのは
# コマンドのパスだけで、引数は固定(ラッパーが持つ)。
#
# `~/.claude.json` への登録は home/modules/claude-mcp-servers.nix が公開する共通の「口」に populate するだけでよい。
{ config, ... }:
let
  libexec = "${config.home.homeDirectory}/.local/libexec";
in
{
  dotfiles.binaries.".local/libexec" = [
    "stitch-headers-helper"
    "stitch-mcp-launcher"
  ];

  dotfiles.agents.mcpServers.stitch = {
    type = "http";
    url = "https://stitch.googleapis.com/mcp";
    headersHelper = "${libexec}/stitch-headers-helper";
  };

  dotfiles.antigravity.mcpServerOverrides.stitch = {
    command = "${libexec}/stitch-mcp-launcher";
    args = [ ];
  };
}
