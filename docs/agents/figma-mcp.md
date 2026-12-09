# figma-mcp — Figma のリモート MCP サーバーの登録と認証

Figma のリモート MCP サーバー `https://mcp.figma.com/mcp` を、personal 機体の Claude Code から使える状態に保つ。
宣言は `home/identities/personal/figma.nix` の `dotfiles.agents.mcpServers.figma`(登録の仕組みは [`claude-mcp-servers.md`](../claude/claude-mcp-servers.md))。
裁定は ADR-1907(Figma の MCP を OAuth で常設し、Web デザインの正本を Stitch から Figma に移す)。

## 認証(本人が 1 回だけ行う)

1. home-manager の switch 後、Claude Code を再起動する。
2. Claude Code で `/mcp` を入力し、一覧から `figma` を選んで 「Authenticate」 を選択する。
3. ブラウザで Figma の認可画面が開く。Figma の personal アカウントでログインし、「Allow access」 を押す。
4. 完了確認: `/mcp` の一覧で `figma` が `connected` になる。

根拠: Figma, "Figma MCP Server Guide" README(https://github.com/figma/mcp-server-guide、取得 2026-12-09)の Claude Code の節。認可画面のボタン名は、実際の画面で確かめた表記に直す(初回の認証で確認して反映する)。

## 無効化

トークンを無効化するときは、Figma のアカウント設定で Claude Code の接続を取り消す(画面の経路は未確認。初回取り消し時に確かめて追記する)。
登録そのものをやめるときは、`figma.nix` を削除して switch する。reconcile により `~/.claude.json` の `figma`(`oauth` ブロックごと)が削除される。

## 使い方の注意

- Starter プランおよび View・Collab シートでは、ツールの呼び出しが月 6 回までに制限される(上記 README 参照)。本人のシートは Full または Dev(2026-12-09 時点)。
- 上流の plugin(`figma@claude-plugins-official`)は入れない(ADR-0009 D2)。Figma の skill が必要になったら、ADR-1719 と同じ型で、版を固定して配る。
- agy には配らない(ADR-1907 D2)。
