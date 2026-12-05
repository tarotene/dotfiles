# Google Stitch(UI デザインの生成サービス)のリモート MCP サーバーの登録と、API キーの供給(ADR-0022 の Amendment、
# 設計: docs/agents/stitch-mcp.md)。
#
# 個人 identity 専用(home/identities/personal/ に置く)。キーの gpg 受信者は personal の master fingerprint で、
# GnuPG が [E] サブ鍵に解決する(ADR-0003 Amendment)。会社の機体では復号できないので、全ホストが評価する
# home/modules/ には置かない(esa.nix と同じ理由)。
#
# 公式の Claude Code 向けの設定例(`claude mcp add … --header "X-Goog-Api-Key: …"`)は、キーを ~/.claude.json に
# 平文で残す。ここでは `headersHelper`(Claude Code が接続のたび=セッション開始時と再接続時に実行し、標準出力の
# JSON をヘッダに足す)に補助コマンド(crates/stitch-headers-helper)を据える。キーは gpg 暗号化ファイル
# (~/.config/stitch/api-key.gpg)に置き、補助コマンドが接続の時にだけ復号する。宣言値は Nix store と公開の
# リポジトリに載るが、キーは載らない(載るのはコマンドのパスだけ)。`${VAR}` 展開は使わない: 変数をログインシェルで
# 復号・export する形は ADR-0010 が退役させた(esa.nix の説明と同じ)。
#
# Antigravity(agy)には配られない: agy の mcp_config.json に `headersHelper` はなく、渡せば鍵なしで必ず失敗する
# 登録になる(home/modules/antigravity.nix の `mcpServersForAgy` が、`headersHelper` を持つサーバーを除く)。
#
# `~/.claude.json` への登録は home/modules/claude-mcp-servers.nix が公開する共通の「口」に populate するだけでよい。
{ config, ... }:
let
  helperPath = "${config.home.homeDirectory}/.local/libexec/stitch-headers-helper";
in
{
  dotfiles.binaries.".local/libexec" = [
    "stitch-headers-helper"
  ];

  dotfiles.agents.mcpServers.stitch = {
    type = "http";
    url = "https://stitch.googleapis.com/mcp";
    headersHelper = helperPath;
  };
}
