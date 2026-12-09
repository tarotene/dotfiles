# ADR-1907 — Figma のリモート MCP を OAuth で常設し、Web デザインの正本を Stitch から Figma に移す

- Status: Accepted(ADR-1873 D1 の「Stitch の出力のまま」を改める。ADR-0022 の esa の棄却理由との違いを記録する)
- Date: 2026-12-09
- Issue: No-Issue(依頼セッションの中で生じた作業。「今 Google Stitch で作って手元に引き戻したことのある Web デザインを全て Figma に移管したい(コピーしてそっちを参照することにする、という意)。そのため、Figma MCP Server のセットアップから一気通貫で付き合ってもらえると助かる。」)

## Context

本人は、Google Stitch で作成した Web デザインを各リポジトリに引き戻して使ってきた(ADR-1873 の Aero TUI など)。
今後はデザインの置き場を Figma とし、Stitch の画面を Figma にコピーしたうえで、コードと文書から Figma を参照する。
コピーと参照のために、エージェントが Figma のファイルを読み書きできる必要があるが、このリポジトリには Figma の MCP の宣言がない。

Figma の公式の MCP には 2 つの形がある(Figma, "Figma MCP Server Guide", https://github.com/figma/mcp-server-guide、README、取得 2026-12-09)。

- リモートサーバー `https://mcp.figma.com/mcp`。認証は OAuth。Claude Code の手動設定は `claude mcp add --transport http figma https://mcp.figma.com/mcp`。上流の推奨は `claude plugin install figma@claude-plugins-official`。
- デスクトップアプリ内蔵のサーバー。Figma のデスクトップアプリには Linux 版がないため、このリポジトリの主要ホストでは使えない。

同じ README は、Starter プランと View・Collab の席ではツールの呼び出しが月 6 回までと記載している。本人の契約は Professional 以上で、席は Full か Dev(本人の回答、2026-12-09)であるため、この制限には該当しない。

ADR-0022 は、esa の公式リモート MCP(OAuth)を次の 3 点から棄却した: esa が Claude Code からの接続に未対応と明記していたこと、ベータ版だったこと、Claude Code の OAuth トークンの保管が Linux で YubiKey の秘密と同水準か確かめられなかったこと。

## Decision

### D1: Figma の公式リモート MCP を、`dotfiles.agents.mcpServers.figma` に OAuth のまま宣言する

`home/identities/personal/figma.nix` に `type = "http"`・`url = "https://mcp.figma.com/mcp"` だけを宣言する。認証は本人が `/mcp` の「Authenticate」から行い、Claude Code が書き足す `oauth` ブロックを reconcile の deep merge が保持する(`home/modules/claude-mcp-servers.nix`)。
`claude plugin install` と `claude mcp add` は使わない。前者は宣言外の状態を作り(ADR-0009 D2)、後者は次の switch で reconcile が削除する。

ADR-0022 の esa の 3 点との違い:

1. Figma は、Claude Code の設定手順を公式に案内している(上の README)。
2. リモートサーバーに、ベータ版という表示はない(取得した README に記述なし)。
3. トークンの保管水準は esa と同じで、確かめられていない。受け入れる理由は、Linux で使える Figma の経路がこれしかないこと(デスクトップアプリの経路は使えず、REST API の個人トークンではノードを作れない)と、トークンを Figma のアカウント設定から無効にできることである。本人が、この条件で OAuth を受け入れると答えた(2026-12-09)。

先行例: Figma, "Figma MCP Server Guide" README(https://github.com/figma/mcp-server-guide、取得 2026-12-09)、`home/identities/personal/stitch.nix`(リモート HTTP の MCP の identity 層の宣言)
差分: 異なる — 上流の推奨の plugin は使わず、同じ URL を宣言の口に載せる。Stitch と違い、鍵の helper は持たない。
軸: 表現不可能 — 宣言 > 手続き(手動の `claude mcp add`・plugin の状態を作らない)。

### D2: agy には配らない

agy での OAuth の扱いを確かめていない(未確認)。確かめないまま渡すと、認証の通らない登録が agy に残る。`figma.nix` で `dotfiles.antigravity.mcpServers` から `figma` を外す。
agy でも使うと決めたら、`dotfiles.antigravity.mcpServerOverrides` に agy が表現できる形を宣言する(ADR-0022 の 2026-12-05 の Amendment と同じ型)。

軸: 表現不可能 — 認証の通らない登録を、宣言から作れなくする。

### D3: ADR-1873 D1 の正本の記述を改める

ADR-1873 D1 は、`config/web/aero.tailwind.config.cjs` を「Stitch の出力のまま」置き、更新時は「Stitch の出力を再取得して」置き換えるとした。
デザインの正本は、Figma の file に移す。`aero.tailwind.config.cjs` は、Figma の file から導いた値の正本として残し、複写と固定の型(ADR-1685)は変えない。
更新は、Figma の file を直してから、この設定に写す。Stitch の画面は、Figma にコピーした後は参照しない。

軸: 表現不可能 — デザインの正本を 1 か所(Figma)にし、2 つのデザインツールに同じ画面が並ぶ状態で、どちらが正本か迷わないようにする。

## Alternatives considered

- **Figma Console MCP(southleft/figma-console-mcp)**: 書き込みは、Figma のデスクトップアプリで動く Desktop Bridge plugin が前提。Linux で使えないため棄却。
- **Figma の REST API と個人トークン(headersHelper で供給)**: 秘密情報を YubiKey 側に置ける。REST API はノードを作成できず、コピーの用途を満たさないため棄却。
- **上流の plugin(`figma@claude-plugins-official`)**: skill も同梱される。手動の plugin は宣言外の状態になる(ADR-0009 D2)。skill が必要になったら、ADR-1719 と同じ型(flake の入力に rev を固定して `home.file` で配布する)で追加する。

## Consequences

- 本人が、Claude Code の再起動後に 1 回、`/mcp` から OAuth で認証を許可する(`docs/agents/figma-mcp.md`)。
- 会社の機体には登録されない(personal の identity 層)。
- OAuth トークンは Claude Code のローカル認証情報に保存され、YubiKey の保護を受けない。無効化は Figma のアカウント設定で行う。

## 執行点

- `home/identities/personal/figma.nix`

## Verification

- `jq '.mcpServers.figma' ~/.claude.json` が `{"type":"http","url":"https://mcp.figma.com/mcp", …}` を返す。
- `/mcp` で `figma` が connected になり、`whoami` が席と plan を返す。
- `jq '.mcpServers | has("figma")' ~/.gemini/config/mcp_config.json` が `false`。
