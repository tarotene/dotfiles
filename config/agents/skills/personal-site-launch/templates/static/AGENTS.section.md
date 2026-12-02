## 配信(Cloudflare Workers + Access)

- `wrangler.jsonc` の `name`(Worker 名)は、インフラのリポジトリの Access の宣言が Worker を参照する名前である。変更しない。
- Cloudflare の token・アカウント ID・Access の値を、このリポジトリに書かない(`wrangler.jsonc`・workflow・secret・変数のどれにも)。
  `Deploy` job が、WIF で Secret Manager の共有 token を読み込む。`id-token: write` を外さない。
- 公開サイトにしない。ログインなしで本文が見えるときは、`Deploy` の `access-login-check` が失敗する。
