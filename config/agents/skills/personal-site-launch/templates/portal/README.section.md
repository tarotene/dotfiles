## Portal

Cloudflare Workers + D1 によるポータル。GitHub アカウントを持たない人に見せるため、Cloudflare Access は使わず(インフラリポジトリで、この Worker を公開の例外にする)、Worker 自身がグループウェアのログインを検証する(型は `tarotene/dotfiles` の `docs/agents/web-delivery.md`「ポータル」)。URL は本リポジトリの About の Website 欄にある。

- 配信: `main` への push により、`.github/workflows/ci.yml` の `Deploy` ジョブが D1 のマイグレーションを先に適用し、成功時のみ配信する。Cloudflare のトークンは本リポジトリに置かない(WIF 経由で Secret Manager の共有トークンを参照)。
- 権限(誰が利用者で、誰が運営か)は、グループウェア側のロールの 1 か所で決める。
- IdP のクライアントシークレットは、Worker の secret(`IDP_CLIENT_SECRET`)として本人が 1 回だけ設定する。本リポジトリには置かない。
- バックアップの段: __BACKUP_TIER__
