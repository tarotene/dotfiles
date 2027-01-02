# ADR-1553 — 静的サイトの配信を composite action `deploy-worker` に集め、private リポジトリの静的サイトは Workers に置く

- Status: Accepted
- Date: 2026-11-12
- Issue: No-Issue(`/grill-me` セッションで、private リポジトリの静的サイトを、GitHub のアカウントで認証して自分と共同開発者にだけ見せる標準を持ちたい、という依頼から始まった)

## Context

private リポジトリの静的サイトを `GitHub Pages` で出す標準は、閲覧を絞れない。GitHub の文書は
「To publish a GitHub Pages site privately, your organization must use GitHub Enterprise Cloud.」と述べる
(GitHub Docs, "Changing the visibility of your GitHub Pages site",
<https://docs.github.com/en/pages/getting-started-with-github-pages/changing-the-visibility-of-your-github-pages-site>、取得 2026-11-12)。
個人のアカウントは組織ではないので、リポジトリを private にしても、サイトを非公開にする手段が無い。

一方、静的アセットだけの `Cloudflare Worker` は、`Cloudflare Access` を Worker 自体に結び付けられる。
`workers.dev`・独自ドメイン・プレビュー URL のすべてが同じ門で守られ、アカウントの全 Worker をまとめて守って、
公開したい Worker だけ外すこともできる(Cloudflare, "Cloudflare Access" の Workers 版の文書、
<https://developers.cloudflare.com/workers/configuration/cloudflare-access/>、取得 2026-11-12)。
このリポジトリの利用者のサイトは、すでに「GitHub Actions でビルドし、`wrangler` で Workers へ配信する」形で動いており、
配信の手順(token が無いときの扱い、PR のプレビュー)が、サイトのリポジトリごとの複写になっていた。

## Decision

### D1: 配信の手順は composite action `deploy-worker` に 1 つだけ置く

`.github/actions/deploy-worker/action.yml` が、`mode: deploy`(本番)と `mode: preview`(PR のプレビュー)の 2 つを担う。
token が空なら、落とさずに警告して成功で終わる(token を渡す前に `main` を赤くしない)。wrangler は呼び出し側の
lockfile で固定し、`wrangler` 入力で呼ぶ。依存の導入とビルド成果物の取得は呼び出し側が済ませる(token を持つ job で、
この action が依存のスクリプトを走らせない)。

先行例: tarotene/dotfiles `.github/actions/pr-title/action.yml`(ADR-591 D3。共通の検査を composite action に置き、呼び出し側を数行にする) (取得 2026-11-12)
差分: 一致 — reusable workflow でなく composite action を選ぶ理由(呼び出し側 job の名前だけが check の名前になる)も同じ。
本命: なし — 雛形の複写だけの案と比べて決めた。
対抗馬: 雛形(workflow)を各リポジトリに複写する(手順の修正が全リポジトリへの同期になる)。`cloudflare/wrangler-action` を中に包む(wrangler の導入と版の扱いが action の内側に入り、呼び出し側の lockfile と二重になる)。
外した候補: なし
既存手段: 既存のサイトの CI の deploy・preview の手順 — 拡張: 同じ手順を action に持ち上げる。
軸: 表現不可能 — 配信の手順の正本が 1 つになり、サイトごとの複写がずれる状態を作れない。

### D2: private リポジトリの静的サイトは Workers に置き、public の静的サイトは `GitHub Pages` のままにする

private のサイトだけが、閲覧を絞る必要を持つ。public のサイトは、Workers に寄せても得るものが無い(門を外す宣言が
増えるだけ)。分岐の判断と、新しいサイトの手順は `docs/agents/deploy-worker.md` に置く。

先行例: GitHub Docs, "Changing the visibility of your GitHub Pages site"(上の Context) (取得 2026-11-12)
差分: 異なる — GitHub が private 公開を組織の Enterprise Cloud に限っているので、個人のアカウントの private リポジトリは別の置き場を要する。
本命: なし — public も Workers に寄せる案と比べて決めた。
対抗馬: public の静的サイトも Workers に寄せる(配信の型は 1 つになるが、公開したい Worker ごとに門を外す宣言が要る)。
外した候補: 組織を Enterprise Cloud にして private Pages を使う — 感触で外した(プランの変更を伴う。比較は行っていない)。
既存手段: `GitHub Pages` — 採用(public のサイト)。
軸: 還元 — 閲覧を絞る仕事をしないサイトの配信の型を、増やさない。

## Alternatives considered

D1 と D2 の「対抗馬」と「外した候補」を参照。ほかには検討していない。

## Consequences

- 呼び出し側は、`wrangler.jsonc`(静的アセットだけ)と、build(secret なし)と deploy(secret あり)を分けた workflow を持つ。
  雛形は `docs/agents/deploy-worker.md` にある。
- token と `Cloudflare Access` の宣言は、この action の外(アカウントのインフラを宣言するリポジトリ)にある。
  この action は、それらが宣言済みであることを前提にする。
- action は `@main` で呼ばれる。入力を変えるときは、呼び出し側を壊さない追加にする。

## 執行点

- `.github/actions/deploy-worker/action.yml`

## Verification

- `zizmor` 1.31.1(`--offline`)を `action.yml` に当てて、指摘は 0 件(2026-11-12)。
- `docs/agents/deploy-worker.md` の workflow の雛形を実ファイルにして、`actionlint` 1.7.12 は指摘 0 件。`zizmor` は、`deploy-worker@main`
  への `unpinned-uses` 2 件だけを返した。`repo-governance` が播く `zizmor.yml` の `tarotene/*: ref-pin` が、この型を許可する
  (既存の `pr-title@main` と同じ。雛形に `zizmor.yml` を当てた実行はしていない)。
- 未実施: action 自体の実行。最初の利用者のサイトの CI で確かめる。

## Amendment (2026-12-01): Cloudflare の資格情報を、action が WIF で Secret Manager から読む

Consequences の「token と `Cloudflare Access` の宣言は、この action の外にある」のうち、token の渡し方が変わる。
サイトのリポジトリの Actions secret に Cloudflare の token を書く方式(インフラのリポジトリの ADR-16 D5)をやめ、権限の組み合わせごとの共有 token を Secret Manager に置き、サイトの deploy job が GitHub OIDC と WIF で読み取る(インフラのリポジトリの ADR-16 Amendment 2026-12-01、Google Cloud を宣言するリポジトリの ADR-0007)。読み取りはサイトごとに重複しがちな処理のため、この action が担う(D1 と同じ理由)。

- 呼び出し側の job は、`permissions:` に `id-token: write` を足すだけで、`api-token`・`account-id` を渡さない。`d1-database` を渡す
  サイトは D1 用の token とサービスアカウント(main への push のみ)を、渡さないサイトは静的サイト用を読み取る。
- WIF の provider、サービスアカウント、アカウント ID は、認証情報ではなく、action の 1 か所に書く(各サイトの変数に複製しない)。
- `api-token` の入力は、サイトの移行が完了するまでの間だけ残す(渡されれば、それを使う)。全サイトの移行完了後の変更で、入力ごと削除する。
  `id-token` が付与されず `api-token` もない呼び出し(fork の PR を含む)は、従来どおり警告を出して成功終了する。

先行例: インフラのリポジトリの `.github/workflows/plan.yml` 38〜48 行(`google-github-actions/auth` と `get-secretmanager-secrets` の呼び出し、SHA 固定) (取得 2026-12-01)
差分: 異なる — 読み取りを行う job が、インフラのリポジトリの CI ではなくサイトのリポジトリの job であり、認証を共通の action 内に持つ。
軸: 表現不可能 — 単一正本 > 複写+同期: provider とサービスアカウントの名前をサイトごとの変数へ複写せず、action の 1 か所に置く。

### 執行点

- `.github/actions/deploy-worker/action.yml` — 認証と取得の step、token の取得元の判定(`api-token` → WIF → 警告)。

未確認: WIF による取得がサイトリポジトリの job で実際に動作すること(Google Cloud 側とインフラ側の `bootstrap/` を手動で適用した後、
最初に移行するサイトの PR のプレビューで確認する)。`ACTIONS_ID_TOKEN_REQUEST_URL` が composite action の `run` の環境に存在することは、
GitHub のドキュメントでは未確認のため、同じ canary で確認する。

## Amendment (2026-12-02): `api-token`・`account-id` の入力を削除する

2026-12-01 に、6 サイトの本番配信がこの action の WIF 経由で成功した(各サイトの main の Deploy job のログで、サービスアカウントへのサインイン、Secret Manager の読み取り、`Uploaded`、`Deployed … triggers` を確認した。D1 を使う 2 サイトは、D1 のマイグレーションと Access のログイン転送の確認も通った)。前の Amendment で「サイトが移るまでの間だけ残す」とした入力 `api-token`・`account-id` は、呼び出しが 0 件になったため削除した。`ACTIONS_ID_TOKEN_REQUEST_URL` が composite action の `run` 環境にあることも、同じログで確認できた(判定が WIF 経由になっていた)。`id-token` が付かない呼び出し(fork の PR を含む)は、警告を出して正常終了する。

軸: 還元 — 呼び出しのない入力と、`api-token` を優先する分岐は、より単純な形(WIF のみ)で足りる役割しか果たしていない。

### 執行点

- `.github/actions/deploy-worker/action.yml` — 2 つの入力と、`api-token` を優先する分岐の削除。token の取得元の判定は、WIF か警告のみになった。

## Amendment (2026-12-15): `cf` の経路を加え、移行の間は `wrangler` と並べる

Cloudflare は Wrangler の後継の CLI として `cf` を出した(Cloudflare, "Introducing cf: the agentic CLI for the entire Cloudflare API", https://blog.cloudflare.com/cloudflare-cf-cli-launch/ 、2026-09-28、取得 2026-12-15)。open beta が終わると、Wrangler は最後のメジャー版を出し、その後 18 か月で保守を終える(同記事)。本人の裁定(2026-12-15)により、サイトは Wrangler を依存から外して `cf` に移る。全サイトがこの action を `@main` で参照しているため、1 回で切り替えると、移行していないサイトの配信が壊れる。そこで、移行の間は `wrangler` と `cf` のどちらか一方の入力を受け付ける。

`cf` の経路は、次の 4 点で `wrangler` の経路と異なる。いずれも cf@1.1.0 で 2026-12-15 に実測した。

- ビルドと配信を分離する。`cloudflare.config.ts` と Vite の設定はコードであるため、トークンを持たないステップでビルド出力(`.cloudflare/output`)を生成し、トークンを持つステップでは `cf deploy --prebuilt --no-provision` で出力をアップロードするだけにする。静的アセットのみのサイトは `cf build` がディレクトリを受け取らないため、`cf deploy <ディレクトリ> --dry-run` で出力を生成する(入力 `assets-directory`)。この場合、Vite も Wrangler も不要となる。
- `vars` は、ビルドステップの環境変数として渡す。`cf deploy` に `--var` は存在しない。`cloudflare.config.ts` はビルド時に `process.env` を読み込み、その値がビルド出力に含まれる。値が空の場合は、サイト設定側でビルドを失敗させる。
- D1 は名前ではなく ID で渡す(入力 `d1-database-id`)。`cf d1 migrations apply` は ID のみを受け取り、`--local` を指定しなければリモートへ適用する。ID は、インフラリポジトリが Actions 変数 `D1_DATABASE_ID` として宣言する(インフラリポジトリの ADR-16 Amendment 2026-12-15)。
- ゲートの確認に用いる URL は、`cf` の出力に workers.dev の URL が含まれない場合、ビルド出力の Worker 名とアカウントの workers.dev サブドメイン(`GET /accounts/<id>/workers/subdomain`)から組み立てる。組み立てられない場合は失敗させる。

`cf` で再現するか不明な点は、次の 2 つである。10007 の再試行(`cf workers triggers deploy --prebuilt`)は、コード `10007` を文字列として検索する。プレビュー URL は、`cf workers versions create` が標準出力に返す JSON のうち、workers.dev の URL で別名 `pr-<番号>` を含むものを優先して取得する。いずれも、最初に移行するサイトの CI で検証する。

先行例: Cloudflare, "Migrate from Wrangler", https://developers.cloudflare.com/cf/wrangler/migrate/ (取得 2026-12-15)、Cloudflare, "Continuous integration", https://developers.cloudflare.com/cf/ci/ (取得 2026-12-15。`npx cf build` のあとに `npx cf deploy --prebuilt` を実行する例)
差分: 異なる — 公式の例は、ビルドと配信を同じジョブの連続したステップで実行し、トークンをジョブ全体に渡している。この action は、トークンをビルドステップに渡さない。
軸: 還元 — 全サイトの移行完了後に `wrangler` の経路を削除し、依存を `cf` の 1 つに集約する。

### 執行点

- `.github/actions/deploy-worker/action.yml` — 入力 `cf`・`assets-directory`・`d1-database-id`・`d1-migrations-dir`、`cf` のビルドステップ、経路ごとの配信・マイグレーション・プレビュー・ゲートの確認。

## Amendment (2027-01-02): 配信の job を再利用できる workflow にし、アプリを足すたびの人手の適用をなくす

アプリを 1 つ追加するには、インフラの 2 つのリポジトリにリポジトリの ID や名前を 1 行ずつ追加し、手作業でそれぞれ適用する必要があった。片方の適用には、管理画面で発行する有効期限 1 日の鍵も必要だった。本人の指摘(2027-01-02、#2028)は、初回の準備は受け入れるが、追加のたびに管理画面を操作することは受け入れない、というものだった。

配信の job を `.github/workflows/deploy-worker.yml` に置き、Google Cloud は「この workflow の main 版の中で動く、本人のリポジトリの job」を信頼する。GitHub は、再利用可能な workflow の job の OIDC トークンに、呼び出された workflow の名前と ref(`job_workflow_ref`)を含めて署名する。リポジトリの一覧が不要になるため、アプリを追加してもインフラ側の変更や適用は発生しない。

- 手順の本体は、これまでどおり composite action が保持する。workflow は、checkout・Node・成果物の受け取りと、Access の値の読み出しのみを追加する。
- JWT の検証に使う値(チームのドメイン、AUD、本人のメール)は全アプリで共通であり、認証情報ではない。共通の 1 か所から、アプリのコードを checkout しない job で読み出す。アプリのリポジトリに Actions 変数は不要である。
- action を直接呼び出す既存のサイトはそのまま動作する。移行が完了したあとに許可リストを削除する。

ADR-1660 の D11 は、再利用可能な workflow の案を、「呼び出された workflow の中で WIF が通るかが未実測」という理由で見送っていた。この Amendment は、最初のアプリの配信でそれを実測する。

先行例: GitHub, "Using OpenID Connect with reusable workflows", https://docs.github.com/en/actions/how-tos/secure-your-work/security-harden-deployments/oidc-with-reusable-workflows (取得 2027-01-02)
差分: 一致
本命: なし — 本人の指摘を受けて、アプリを追加する際に必要な操作の数で比較した。
対抗馬: 許可リストを残し、CI に適用させる(信頼の条件を CI が書き換えられるようになり、CI の権限が広がる)。
既存手段: .github/workflows/deploy-worker.yml — 拡張: .github/actions/deploy-worker/action.yml
軸: 表現不可能 — アプリごとの許可がなくなるため、登録漏れも適用の待ち時間も発生しない。

### 執行点

- `.github/workflows/deploy-worker.yml` — 共通の配信 job と、Access の値の読み出し。

未実測: 再利用可能な workflow の job が、WIF で共有の token を読めること。インフラ側の適用後、最初のアプリの配信で確かめる。

## Amendment (2027-01-02): プレビューの作り方を 2 つにする

`mode: preview` に `preview-kind` を追加する。既定の `version` は変更しない。バインディングのない静的サイトには隔離する対象がないためである。D1 または Durable Object を持つ Worker には `isolated` を渡す。判断の理由は ADR-1660 D14 に記載した。

軸: 還元 — 稼働中の静的サイトの経路には、新しい仕組みを追加しない。

### 執行点

- `.github/actions/deploy-worker/action.yml` — 入力 `preview-kind`・`preview-banner-path`・`d1-preview-database`。
