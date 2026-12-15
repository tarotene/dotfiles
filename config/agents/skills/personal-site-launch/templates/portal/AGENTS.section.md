## ポータル(app/・scripts/)

- 門番は Worker 自身。すべての経路は、ログインとセッションの確認を通してから処理する。ログインなしで開く経路は、`/login` と `/callback` だけにする。
- ログインは IdP の OAuth。`state` は 256 bit の乱数を `__Host-` の Cookie(HttpOnly・Secure・SameSite=Lax)に結び、`/callback` で定数時間比較を行い、成否にかかわらず破棄する。遷移先は固定し、呼び出し側から受け取らない。
- IdP のアクセストークンは、権限の確認に使ったら破棄する。保存しない。
- セッションは D1 に保持する。Cookie は意味のない乱数だけにし、テーブルにはその SHA-256・利用者 ID・権限のフラグ・期限だけを格納する(生のトークン・IP・User-Agent の列を作らない)。
- 権限はグループウェアのロールの 1 か所で決める。GitHub など別の入口を OR で追加しない。
- 状態を変える要求(PUT・POST・DELETE)は、`Origin` が Worker 自身の origin と完全に一致し、`Content-Type` が `application/json` のときだけ通す。
- `IDP_CLIENT_SECRET`、Cloudflare のトークン、アカウント ID を、このリポジトリにコミットしない。`Deploy` ジョブの `id-token: write` を外さない。
- 個人情報(連絡先・実名)の入力欄を、必要なもの以外に作らない。
