## Dashboard

Cloudflare Workers + D1 による個人用 Web アプリ。Cloudflare Access で本人以外を遮断し、Worker も `Cf-Access-Jwt-Assertion` を検証する(標準は `tarotene/dotfiles` の `docs/agents/personal-web-app.md`)。URL は本リポジトリの About の Website 欄にある。

- 配信: `main` への push により、`.github/workflows/ci.yml` の `Deploy` ジョブが D1 のマイグレーションを先に適用し、成功時のみ配信する。Cloudflare のトークンは本リポジトリに置かない(WIF 経由で Secret Manager の共有トークンを参照)。
- D1 および JWT の検証に必要な値(`TEAM_DOMAIN`・`POLICY_AUD`・`OWNER_EMAIL`)は、インフラリポジトリで宣言する。各値は本リポジトリの Actions 変数として渡される。
- バックアップの段: __BACKUP_TIER__
