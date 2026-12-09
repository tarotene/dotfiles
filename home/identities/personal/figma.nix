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
# Antigravity(agy): 共有の宣言から figma を外す。agy での OAuth の扱いを確かめておらず(未確認)、確かめないまま
# 渡すと、認証の通らない登録が agy に残る。agy でも使うと決めたら、`dotfiles.antigravity.mcpServerOverrides`
# に、agy が表現できる形を宣言する(stitch.nix と同じ型)。
{ config, ... }:
{
  dotfiles.agents.mcpServers.figma = {
    type = "http";
    url = "https://mcp.figma.com/mcp";
  };

  dotfiles.antigravity.mcpServers = builtins.removeAttrs config.dotfiles.agents.mcpServers [
    "figma"
  ];
}
