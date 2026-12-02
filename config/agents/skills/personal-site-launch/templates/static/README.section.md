## Deploy

このサイトは Cloudflare Workers の静的アセットとして配信する。`main` への push で、`.github/workflows/ci.yml` の
`Deploy` ジョブが共通のアクション(`tarotene/dotfiles` の `deploy-worker`)を呼び出す。Cloudflare のトークンは、このリポジトリには置かない。
`Deploy` ジョブが GitHub OIDC と Workload Identity Federation を使い、Secret Manager の共有トークンを読み出す。

- URL: このリポジトリの About にある Website 欄を参照(Worker 名は `__WORKER__`)。
- 閲覧は Cloudflare Access で本人のみに制限する(新規の Worker は配信直後から非公開となる)。
- PR のプレビュー(`Preview` ジョブ)は参考用であり、初回の PR は Worker が存在しないため失敗する。
- 失敗時の確認箇所は、`tarotene/dotfiles` の `docs/agents/deploy-worker.md` にある 「失敗したとき」。
