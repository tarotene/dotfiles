# web-delivery — private リポジトリのページを Cloudflare Workers に配る標準の全体図(Design Doc のハブ)

図解: Figma「Web 配信の設計 — 個人用サイトとポータル」 https://www.figma.com/design/nSYx34r3C5ejbFiRdLVmmX?node-id=3-29 (本人のアカウントの非公開ファイル)
詳細の正本: [`deploy-worker.md`](deploy-worker.md)(閲覧だけの静的サイトと共通の配信 action)、[`personal-web-app.md`](personal-web-app.md)(入力と保存を持つアプリ)、[`personal-site-launch.md`](personal-site-launch.md)(新設の skill)
決定: `docs/adr/1660-personal-web-app-standard.md`(ポータルの型は Amendment 2026-12-15)

この文書は、散らばった標準を 1 枚で見渡すための索引である。手順・値・根拠は上の各文書が正本で、ここには複写しない。食い違えば各文書を正とする。
Cloudflare と Google Cloud を宣言する 2 つのインフラのリポジトリは非公開なので、名前を書かず役割で呼ぶ(ADR-0034)。配信の CLI は `cf`(Cloudflare の `wrangler` の後継)である。

## どれを選ぶか

誰が見るかで型が決まる。置き場の分岐の正本は [`deploy-worker.md`](deploy-worker.md) の「どちらに置くか」である。

| 誰が見るか | 置き場 | 認証(IdP) | PR Preview |
|---|---|---|---|
| 誰でも | `GitHub Pages`(公開。`repo-governance` の `astro-site`) | なし | `gh-pages` ブランチの `pr-preview/` に PR ごとに置く(雛形 `docs-preview.yml`)。誰でも読める |
| 本人だけ(閲覧) | Workers の静的アセット | Cloudflare Access + GitHub | 共通の action が preview を作り、バナーを差し込む |
| 本人だけ(入力して保存) | Workers + D1 | Access + GitHub。Worker も JWT を検証する | 共通の workflow が、専用の D1 を束縛した隔離プレビューを作る |
| GitHub アカウントを持たない人たち(団体の団員など) | Workers + D1 | グループウェア(Discord)のログインを Worker が検証する。Access はその Worker だけ公開の例外 | 名前を 1 つに固定 + 専用の D1 |

## 2 つの認証の型

どちらの型も、入口(IdP)を 1 つにして、人の出入りを外す場所を 1 か所にする。

### 本人用: Access が門、GitHub でログイン

- Cloudflare を宣言するリポジトリが、アカウントの**全 Worker を本人だけに閉じる** Access のアプリを持つ。IdP は GitHub の OAuth App。新しい Worker は配信した瞬間から閉じている。
- 入力して保存するアプリは、Worker が `Cf-Access-Jwt-Assertion` を自分でも検証する(`iss`・`aud`・`exp`・`email`)。経路の表は `access` を型で必須にする。詳細は [`personal-web-app.md`](personal-web-app.md) の「認証」「経路と書き込み」。
- 共同開発者に見せるときは、インフラのリポジトリで、その Worker の許可にメールか Org のチームを 1 行足す。

### ポータル: Worker がグループウェアのログインを検証する

GitHub アカウントを持たない人(団体の団員・運営)に見せるときの型。先行例は、団体のリポジトリの Discord ログインの Worker である(そのリポジトリの ADR-30・ADR-46・ADR-133)。

- Access は使わない。Cloudflare を宣言するリポジトリで、その Worker を**公開の例外**に 1 行足す(門番は Worker 自身)。
- Worker が `/login` → IdP の OAuth → `/callback` を持つ。`state` は乱数で Cookie に結び、使ったら消す。IdP のアクセストークンは権限の確認に使ったら捨て、保存しない。
- セッションはサーバー側(D1)に持つ。Cookie は意味のない乱数だけで、テーブルには検証値・利用者 ID・権限の印・期限だけを置く。
- 権限(団員か運営か)は IdP 側のロール 1 か所で決める。GitHub でも入れる経路を OR で足さない(人が抜けたときに外す場所が 2 か所になる)。
- 手動の作業は、IdP 側の開発者画面にリダイレクト URL を登録する 1 手順だけ。

新設の手順は skill `personal-site-launch` の「ポータル」の節にある。Worker の実装(OAuth・セッション)は雛形に持たず、先行例を写す(2 回目の実走で雛形に昇格させる。ADR-543)。

## as-code の分担

| リポジトリ | 持つもの |
|---|---|
| Cloudflare を宣言するもの | Access のアプリ(全 Worker・公開の例外・共有)と GitHub の IdP、サイト一覧から D1 と、サイトの Actions 変数(`TEAM_DOMAIN`・`POLICY_AUD`・`OWNER_EMAIL`・`D1_DATABASE_ID`) |
| Google Cloud を宣言するもの | WIF の許可リスト(サイトのリポジトリの数値 ID)と、Secret Manager の共有の配信トークン |
| サイトのリポジトリ | 設定(`cloudflare.config.ts`)と `ci.yml` だけ。秘密も ID も持たない。deploy は dotfiles の共通 action を呼ぶ |

手動の作業は、2 つのインフラのリポジトリでの `bootstrap/` の適用と、About の Website 欄の 1 行だけ。Cloudflare と Google Cloud のコンソールは触らない。

## 新しいサイトを足す流れ

skill `personal-site-launch` が 1 回の起動で進める(手順の正本は skill)。

1. Google Cloud を宣言するリポジトリの許可リストに、対象リポジトリの数値 ID を 1 行追加する(PR)。
2. D1 を持つアプリ・JWT を検証するアプリ、またはポータルの場合は、Cloudflare を宣言するリポジトリのサイト一覧(ポータルは公開の例外)に 1 行追加する(PR)。
3. 本人が 2 つのリポジトリで `bootstrap/` を適用する。plan に `replace`・`destroy` があれば中断する。
4. サイトのリポジトリに雛形を配置する(PR)。
5. `main` にマージされると、初回の配信で Worker が生成される。本人用の型については、ログインなしで 302 を返すかを action が検証する。
6. 本人が About の Website 欄に URL を設定する(`gh repo edit OWNER/REPO --homepage URL`)。

## PR Preview

| 型 | 出し方 |
|---|---|
| 静的サイト | 共通の action の preview の段が、PR ごとに `cf` で preview を作り、URL を PR の 1 件のコメントに上書きで載せる。HTML に PR Preview のバナーを差し込む |
| 入力して保存するアプリ、Durable Object を持つサイト | 隔離プレビュー(`wrangler preview`)。`previews` に書いた束縛だけを持ち、本番の D1 と Durable Object に触れない([`deploy-worker.md`](deploy-worker.md) の「隔離プレビュー」、[`personal-web-app.md`](personal-web-app.md) の「プレビュー」) |
| ポータル | 名前を 1 つに固定する(IdP のリダイレクト URL の登録を 1 回で済ませる)。専用の D1 にダミーのデータを入れる。渡す秘密は IdP のものだけ(通知の Webhook などは渡さない) |

バナーはサイトのビルド時ではなく、共通 action の preview ステップでのみ差し込む。本番ステップには差し込む処理がないため、本番環境にバナーが混入する経路はない。内容(PR・差分・本番の同一ページ・リポジトリへのリンク)と見た目は [`deploy-worker.md`](deploy-worker.md) の「PR Preview のバナー」 に準ずる。ポータルの preview でも、Worker が同様の内容のバナーを出力する。

## About の URL

private・public を問わず、配信したリポジトリは About の Website 欄に URL を設定する(ADR-1660 D9)。設定には管理者権限が必要なため、手動で `gh repo edit OWNER/REPO --homepage URL` を 1 行実行する。

## 機械で守っている点

| 何を | どこで |
|---|---|
| 宣言のない Worker は非公開から始まる | Cloudflare を宣言するリポジトリの、全 Worker を閉じる Access のアプリ |
| 門が開いていない | 共通の action の `access-login-check`(配信のたびに、ログインなしで 302 になるかを確かめる) |
| About の URL が空でない | 共通の action の配信後の警告と、`github-audit` の `docs` ドメインのリポジトリ横断の検査(`site-homepage-missing`) |
| PR のプレビューが出る | `github-audit` の `docs` ドメインのリポジトリ横断の検査(`site-preview-missing`) |
| 本番にバナーが混ざらない | バナーを差し込む処理は、共通の action の preview の段にしかない |
| 書き込みの経路に認証の書き忘れがない | アプリの経路の表が `access` を型で必須にする |
| サイトに値を複写しない | Access の値と D1 の ID は、インフラのリポジトリが Actions 変数として配る |
