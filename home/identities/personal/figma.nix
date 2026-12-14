# Figma のリモート MCP サーバーの登録(ADR-1907、設計: docs/agents/figma-mcp.md)。
#
# 個人 identity 専用(home/identities/personal/ に置く)。Figma のアカウントは personal のもので、会社の機体に
# 登録すると、認証できない登録が毎セッション「needs authentication」を出す。
#
# 認証は OAuth で、Claude Code が `/mcp` の「Authenticate」でブラウザの許可を受け、`oauth` ブロックを
# ~/.claude.json に書き足す。home/modules/claude-mcp-servers.nix の reconcile は宣言した key を deep merge
# するので、switch で `oauth` は消えない。宣言に載るのは URL だけで、秘密は載らない。
# Stitch のような API キーの helper(headersHelper)は要らない: Figma のリモートサーバーは OAuth だけを受け付け、
# Figma の REST API の個人トークンでは、デザインのノードを作れない。Figma のデスクトップアプリ内蔵のサーバーは、
# Linux 版のアプリがないので使えない。
#
# Antigravity(agy): 共有の宣言 `dotfiles.agents.mcpServers.figma` から `home/modules/antigravity.nix` の
# `mcpAllowedKeys` フィルタ(`url` のみを残し `type` を落とす)経由で `~/.gemini/config/mcp_config.json` にも
# 配布する(ADR-1907 Amendment 2026-12-14)。agy の OAuth トークンは `~/.gemini/antigravity-cli/mcp_oauth_tokens.json` に
# 保存され、設定ファイル側は `url` だけを持つため `mcpServerOverrides` は不要。
{ ... }:
{
  dotfiles.agents.mcpServers.figma = {
    type = "http";
    url = "https://mcp.figma.com/mcp";
  };
}
