## アプリ(app/・scripts/)

- Worker は、すべての経路を `access: "owner"` にし、`Cf-Access-Jwt-Assertion` を検証する。`public` の経路を追加しない。
- `TEAM_DOMAIN`・`POLICY_AUD`・`OWNER_EMAIL` と本番の D1 の ID は、`wrangler.jsonc` に書かない。値はインフラのリポジトリで宣言し、配信ジョブが `wrangler deploy --var` で渡す。手元で `wrangler dev` するときは、`.dev.vars`(gitignore 済み)に書く。値が空または欠けている Worker は、どのアクセスも通さない。
- 状態を変える要求(PUT・POST・DELETE)は、`Origin` が Worker 自身の origin と完全に一致し、`Content-Type` が
  `application/json` のときだけ通す。受ける鍵は manifest の閉語彙だけで、未知の鍵は 400 にする。
- Cloudflare のトークンやアカウント ID を、このリポジトリに書かない。`Deploy` ジョブの `id-token: write` を外さない。
- 個人情報(連絡先・実名)の入力欄を作らない。
- PR のプレビューは、プレビュー専用の D1 だけを束縛する。`wrangler.jsonc` の `previews` と `wrangler.preview-migrations.jsonc` の `database_id` は同じ値にし、本番の D1 を書かない。
