# ADR-1660 — 入力と保存を持つ private な個人用 Web アプリは、Worker + D1 + Access を標準にし、マイグレーションと About の URL を共通 action に載せる

- Status: Accepted
- Date: 2026-11-20
- Issue: No-Issue(登山の計画を管理する個人用リポジトリのダッシュボードを作りたいという依頼から始まり、入力は Artifact でなく Web アプリとして設計し、標準設計を中央に置きたい、という本人の指示で決まった。今回は設計までで、その app 本体は作らない)

## Context

private リポジトリの閲覧専用の静的サイトの標準は、ADR-1553 が決めた(Worker の静的アセットを Cloudflare Access で本人だけに閉じる。`docs/agents/deploy-worker.md`)。画面から入力して保存する個人用のアプリには、標準が無かった。先行例は団体向けの先行例のリポジトリ(Worker + D1。団員が Discord でログインする)で、ここでは認証が違う。

2026-11-20 に調べて分かったこと。

- 静的アセットを持つ Worker は、内部のルータの後ろで動き、そのルータは `ctx.access` をスクリプトに渡さない。Cloudflare の文書: 「Workers with Static Assets execute behind an internal router Worker.」「However, the router does not pass `ctx.access` to the user Worker.」(Cloudflare Access for Workers、https://developers.cloudflare.com/workers/configuration/cloudflare-access/ 、取得 2026-11-20)。
- Worker の JWT の検証は、文書では `ctx.access` を使えば要らないと書かれている(「You do not need to parse or validate the JWT.」、Validate JWTs、https://developers.cloudflare.com/cloudflare-one/access-controls/applications/http-apps/authorization-cookie/validating-json/ 、取得 2026-11-20)。アセット付きではその経路が使えない。
- About の Website 欄は、`gh repo list` で、Cloudflare に置いた学習サイト(workers.dev)、Pages に置いた 2 つのサイト(`github.io`)、公開の crate(crates.io)に入っている。その手順を決めた文面は、この ADR を書く時点で、dotfiles の `docs/adr`・Issue・個人用の記録のリポジトリに見つからなかった。インフラのリポジトリの Issue #20 の手順 6 に `gh repo edit --homepage` がある。

## Decision

標準の本体は `docs/agents/personal-web-app.md`。この ADR は、その決定と、先行例との対比を残す。

### D1: 標準は dotfiles の ADR と `docs/agents/personal-web-app.md` に置き、閲覧専用の標準の表から指す

先行例: ADR-1553 D2 とその分岐表 docs/adr/1553-deploy-worker-action.md (取得 2026-11-20)
差分: 一致 — 置き場の分岐の正本を 1 つの表に集める型を、入力を持つ app の行へ広げる。
軸: 表現不可能 — 単一正本 > 複写+同期。

### D2: 形は 1 Worker に静的アセットとスクリプトと D1 を載せ、`run_worker_first: true`、`preview_urls: false` にする

先行例: 団体向けの先行例 ADR-29 D1 と `wrangler.jsonc`(団体向けの先行例のリポジトリ、取得 2026-11-20)。Cloudflare, Static Assets の binding と billing(https://developers.cloudflare.com/workers/static-assets/binding/ 、取得 2026-11-20)
差分: 一致 — Free では、`run_worker_first` で通した要求が Worker 呼び出しに数えられ、超過で 429(billing 文書の「Important note for free tier users」)。個人用の量には収まる。
軸: 表現不可能 — Access の例外を誤って足しても、Worker が検証するので、アセットと API が開かない。

### D3: Access の門に加え、Worker が JWT を `jose` で検証し、本人のメールだけを通す

本命: なし — Cloudflare の文書の標準の例が `jose` を使う。文書の例から出発した。
対抗馬: WebCrypto だけの自前検証(同じ評価軸「署名・`iss`・`aud`・`exp` の検査を、検証済みの部品に任せるか」。依存は増えないが、手書きの検査が残る)。
外した候補: `ctx.access` に頼る案 — 分析で外した(上の Context。アセット付きでは渡されない)。
既存手段: docs/agents/personal-web-app.md — 採用: jose (https://github.com/panva/jose)。呼び方は Cloudflare の文書の例と同じ。
実測: 未実測 — アセット付きの Worker が、アカウント全体の Access から JWT のヘッダを受け取るか。確かめるには配信した Worker にログインして触れる必要があり、今回は app を配信しない。最初の app の初回配信の完了条件に書いた。
未確認: `jose` の保守表示と最終 commit。アカウント全体の Access の AUD タグが Worker ごとに違うか。
先行例: Cloudflare, Validate JWTs(上の URL、取得 2026-11-20)
差分: 異なる — 文書は Worker なら検証が要らないと書くが、アセット付きでは `ctx.access` が使えないので、手動の検証を標準にする。
軸: 表現不可能 — 宣言(Access)と実体(Worker)の二重で、片方の宣言の誤りが公開に直結しない。

### D4: 経路は `access` を型で必須にした表で宣言し、書き込みの関門を入口の 1 か所に置く

先行例: 団体向けの先行例 ADR-29 D2・D3(取得 2026-11-20)
差分: 一致 — 区分は `owner` と、明示した `public` の 2 つにする(個人用)。
軸: 表現不可能 — 型・コンパイル時 > 実行時検査。

### D5: 項目ごとに正本を 1 か所にし、アプリが受ける鍵は、ビルドが git から導く閉集合だけにする

先行例: 団体向けの先行例 ADR-28 D1(取得 2026-11-20)
差分: 異なる — 団体向けの先行例は全部を D1 へ移した。ここは、人が読む計画と一次情報の引用を git の文書の正本に残し、D1 にはアプリで入れる状態だけを持つ。
軸: 表現不可能 — 単一正本(項目単位)+ 閉語彙。

### D6: 実装言語は TypeScript にし、テストは Node 組み込みの SQLite で D1 の代用品を作る。依存は完全一致で pin する

本命: なし — 団体向けの先行例の決定が既にあり、白紙の評価として比べ直した。
対抗馬: Rust(workers-rs)(同じ評価軸「保存状態の不変条件をどこで担保するか」。保存状態は SQL のスキーマが担うので、言語の型の強さは差を生まない。D1 対応と UI の言語数が差を決めた、と団体向けの先行例 ADR-28 D3 が記す。原文の確認は未)。
外した候補: Python Workers — 感触で外した(別に JavaScript の UI が要る点が気になった)。分析ではない。
既存手段: docs/agents/personal-web-app.md — 拡張: 団体向けの先行例の `app/` の構成を骨子として文書に載せる。共有の部品にはしない。使う app が 1 つのあいだは、複写で足りる。2 つ目の app が出たら裁定する。
先行例: 団体向けの先行例 ADR-28 D3 と ADR-29 D6(取得 2026-11-20)
差分: 一致
軸: 検出のみ — 骨子の複写は、ずれを検出できるだけ。

### D7: マイグレーションと配信の順序を、共通 action `deploy-worker` の入力 `d1-database` に持たせる

`mode: deploy` に `d1-database` を渡すと、配信の前に `wrangler d1 migrations apply <名前> --remote` を実行し、失敗したら配信しない。`mode: preview` との併用は拒否する(プレビューの version が本番の D1 を指さないことを、確かめていない)。

先行例: 団体向けの先行例 ADR-29 D5 と ADR-1553 D1 docs/adr/1553-deploy-worker-action.md (取得 2026-11-20)
差分: 異なる — 団体向けの先行例は workflow の step の並びで順序を保つ。ここは action の 1 呼び出しにして、順序を間違えられない形にする。seed は標準に入れない。
軸: 表現不可能 — 手続き(step の並び)より宣言(1 呼び出し)。

### D8: バックアップは、再入力できるかで段を分ける

先行例: 団体向けの先行例 ADR-86(取得 2026-11-20)。Cloudflare, D1 limits(Time Travel は Free で 7 日、https://developers.cloudflare.com/d1/platform/limits/ 、取得 2026-11-20)
差分: 異なる — ADR-86 は団員の出欠が戻せないので必須。個人の状態は再入力できる場合があるので、app が README に段を宣言する。
軸: 検出のみ — 宣言を読んで判断するだけで、強制はしない。

### D9: 配信の最後に About の Website 欄を埋め、action は配信のあとで欄を読み戻して、空なら警告する

先行例: Cloudflare に置いた学習サイト（workers.dev）、Pages に置いた 2 つのサイト（`github.io`）、公開の crate（crates.io）の実態と、インフラのリポジトリの Issue #20 の手順 6（非公開のため URL は書かない、取得 2026-11-20）
差分: 一致 — ただし、決めた文面は見つからなかった。設定そのものは管理者権限が要り、`GITHUB_TOKEN` では行えない見込み（未確認）なので、設定は人かエージェントが行い、action は読み戻しの警告だけを持つ。
軸: 検出のみ — 設定の欠落を表現不可能にはできず、警告で見える形にする。

## Alternatives considered

D3 の対抗馬と外した候補、D6 の対抗馬と外した候補を参照。入力を claude.ai の Artifact(db つき)で受ける案は、置き場がリポジトリの CI・配信・About の URL と一続きにならないので、この標準の対象から外した(本人の指示)。

## Consequences

- D7 と D9 は、`deploy-worker` の action が執行する。D2〜D6 と D8 は、この標準を使う最初の app が、型・テスト・CI で執行する(その app の PR で執行点が付く)。この ADR の執行点は、action だけである。
- D1 を持つ app の deploy token には、D1 の書き込み権限が要る。インフラのリポジトリの `bootstrap/sites.tf` の token は `Workers Scripts Write` だけで、サイト一覧に D1 の印を足す宣言が要る(`bootstrap/` は人が適用する。インフラのリポジトリの Issue #20 に追記する)。
- 既存の呼び出し(`d1-database` を渡さない静的サイト)の挙動は変わらない。配信のあとに、Website 欄が空なら警告が出る(失敗にはしない)。

## 執行点

- `.github/actions/deploy-worker/action.yml`

## Verification

- `zizmor` 1.32.0(`--offline`)を `action.yml` に当てて、指摘は 0 件(2026-11-20)。取り出した `run:` の 4 つのブロックに `shellcheck` を当て、指摘は既存の SC2153(info、`WRANGLER` は step の env)だけ。
- `yq` で `run:` のブロックを取り出し、偽の `wrangler` と偽の `gh` で動かした(2026-11-20)。(1) `d1-database` あり: `d1 migrations apply <名前> --remote` のあとに `deploy`。(2) マイグレーションが失敗: 配信の step は走らない。(3) `d1-database` なし: `deploy` だけ(従来どおり)。(4) token が空: 何もせず警告。(5) `mode: preview` と `d1-database` の併用、`-` で始まる名前: エラー。(6) Website 欄が空: 警告、入っている: notice、読めない: 警告。`if:` の条件は、この試験では手で再現した(Actions の評価器では動かしていない)。
- 実在のリポジトリで、読み戻しの式 `gh api repos/<repo> --jq '.homepage // ""'` を確かめた: Cloudflare に置いた学習サイトは workers.dev の URL、欄が空の個人用リポジトリは空。
- 未実施: Cloudflare に対する実行(`d1-database` の実行と、アセット付きの Worker への JWT のヘッダの到達)。最初の app の初回配信で確かめる。`actionlint` は、この機体に入っておらず、当てていない。

## Amendment (2026-11-21): 最初の app の初回配信で分かったことを、action と標準に反映する

最初の app の初回配信(2026-11-20)は、人手と往復が多かった。D1 の ID と Access の値を設定ファイルに手で複写し、
初回配信は `10007` で落ち、Website 欄の例は `gh repo edit` の形が誤っていた。インフラのリポジトリの Issue #32 が、
その実測と仕込みの案を束ねている。この Amendment は、そのうち配信の action と標準の側で執行できる分を決める。

### D10: 初回配信の `10007` は action が再試行で吸収し、共通の値は宣言から `vars` で渡し、門は配信のたびに確かめる

- **`10007`。** 新しい Worker の最初の配信は、アップロードとマイグレーションが成功したあとの
  `GET …/workers/workers/<名前>` が `10007`(Worker does not exist)で落ちることがある。配信の失敗ログで、この順序を読んだ。
  cloudflare/workers-sdk#17069 は、Worker を作った直後の数分、そのエンドポイントが 404 を返し、`wrangler` が再試行するのは
  5xx と 429 だけだと報告している(2026-11-21 に open、メンテナのコメントなし。原因は報告であって、確かめた事実ではない)。
  action は、`10007` のときだけ、`wrangler triggers deploy` を間隔を空けて(30・60・90・120・150・150 秒)最大 6 回再試行する。
  ほかの失敗は再試行しない。
- **`vars`。** `NAME=値` の行を `wrangler deploy --var NAME:値` で渡す。`--var` は最初の `:` だけで名前と値に分けるので、
  `https://…` の値も欠けない。同じ名前が `wrangler.jsonc` の `vars` にあれば、CLI の値が優先される
  (どちらも `wrangler@4.166.0` のソースで読んだ)。値が空の行は、アップロードの前に落とす。検証に必要な値を持たない
  Worker が本番に出ないため。`mode: preview` との併用は拒否する。インフラのリポジトリは、Access のチーム名・AUD・本人のメールを
  サイトのリポジトリの Actions 変数として宣言する(インフラのリポジトリの ADR-16 Amendment 2026-11-21)。サイトの
  `wrangler.jsonc` は、その値を持たない。
- **`access-login-check`。** `'true'` を渡すと、配信のあとでログインなしの要求を送り、302 で `cloudflareaccess.com` の
  ログインへ転送されることを確かめて、転送されなければ落とす(完了条件 1 の機械化)。完了条件 3 の「検証を壊した状態で 401」は、
  本番の Worker を壊すので、使い捨ての別名の Worker にせず、app の単体試験(JWT の異常系)で代える(本人の裁定、2026-11-21)。
- **D1 の作成。** 配信の action は D1 を作らない。インフラのリポジトリが、サイト一覧の印から宣言して作る
  (同 Amendment。マイグレーションは配信より先に走り、D1 が無いとそこで失敗するため、D1 は最初の配信より前に要る)。
  `wrangler` は `database_name` から D1 を名前で引くので、サイトの `wrangler.jsonc` は `database_id` を持たない。

D9 の訂正: 設定の形は `gh repo edit OWNER/REPO --homepage URL` である(`gh repo edit` はリポジトリを引数に取り、`-R` を取らない)。
`GITHUB_TOKEN` は Website 欄を書けない: workflow の `permissions:` のキーに `administration` が無く、その権限は、ブランチ保護・
ruleset・リポジトリの削除・移管にも届く(GitHub Docs, Update a repository と Permissions required for GitHub Apps、
取得 2026-11-21)。よって action は、読み戻して空なら警告するだけにとどめる。`homepage` だけを書き換えるより狭い権限は、
文書に記述がない。

先行例: cloudflare/workers-sdk Issue #17069 と `packages/deploy-helpers/src/triggers/deploy.ts`(`getWorkerSubdomain`)、`packages/wrangler/src/utils/collectKeyValues.ts`(タグ `wrangler@4.166.0`、取得 2026-11-21)。ADR-1553 D1(配信の手順を 1 つの action に集める)。
差分: 異なる — upstream の修正がまだ無いので、action が `10007` のときだけ再試行する。値の複写は、`vars` の入力にして、宣言から流す。
軸: 検出のみ — `10007` は `wrangler` の中の呼び出しで、action からは失敗を見て再試行することしかできない。値の複写と門の開閉は、宣言が単一の正本になり、確認は配信のたびに行うが、事故を表現不可能にはしない。

### 執行点

- `.github/actions/deploy-worker/action.yml` — D10(`10007` の再試行、`vars`、`access-login-check`、Website 欄の警告文の訂正)。

Verified on 2026-11-21: `zizmor` 1.32.0(`--offline`、`uvx` で PyPI から取得)を `action.yml` に当てて、指摘は 0 件。取り出した
`run:` の 3 つのブロック(入力の検査、配信、門の確認)に `shellcheck` を当て、指摘は既存の SC2153(info)だけ。`yq` で `run:` を
取り出し、偽の `wrangler` と偽の `curl` で 25 項目を動かした: 値が空・形が誤り・名前が誤りの `vars` は落ちる、`vars` なしは
従来の `wrangler deploy` だけ、`--var TEAM_DOMAIN:https://…` が欠けずに渡る、`10007` のあと `triggers deploy` で成功する、
`10007` が続けば 6 回で落ちる、それ以外の失敗は再試行しない、302 で `cloudflareaccess.com` なら通り、200 と別のホストへの 302 は落ち、
出力に URL が無ければ警告だけ。`if:` の条件は、手で再現した(Actions の評価器では動かしていない)。`actionlint` は、`action.yml`
(workflow でない)には当てていない。未実施: Cloudflare に対する実行。再試行で通る間隔は、次に新しい Worker を足すときに確かめる
(2026-11-20 に本人が手で `wrangler triggers deploy` を実行して通ったのは、数分後だった)。

## Amendment (2026-12-02): 2 つ目の app が出たので、雛形は skill の `templates/` に正本を置き、新設の手順は skill が持つ

D6 は「共有の部品にはしない。使う app が 1 つのあいだは、複写で足りる。2 つ目の app が出たら裁定する」と書いた。2 つ目の
D1 付きの app が現れ(`ci.yml` の `deploy` job は、2 つの app で `needs` と `d1-database` の名前以外が一致する)、裁定の時期を迎えた。
同時に、サイト追加の手順は、共有の配信トークンが Secret Manager に移った(インフラリポジトリの ADR-16 Amendments 2026-12-01 と
2026-12-02)ため、数値のリポジトリ ID 1 行と、`bootstrap/` の適用のみとなった。インフラリポジトリの Issue #32 の D が、その手順を
1 つの skill にまとめる。

### D11: 雛形は skill `personal-site-launch` の `templates/` に正本を置き、新規サイトにだけ複写する。既存サイトへの同期はしない

- 雛形は、`static`(静的サイト)と `app`(Worker + D1)の 2 種類で、`wrangler.jsonc`・`ci.yml`・`package.json`・`.gitignore` と、
  README・AGENTS.md の節を持つ。2 種類に共通なのは `mise.toml` である。`renovate.json` と `.github/zizmor.yml` は持たない
  (`repo-governance` の種まきが正本で、複写すると 2 か所になる)。アプリの Worker 本体(JWT の検証、経路表、migrations)は雛形に含めない。
- 置換の印は `__X__`(`repo-governance` の `astro-site` の雛形と同じ型)とし、置換の漏れは、skill の手順にある `grep` が空になることで確認する。
  複写スクリプトは作成しない(散文の手順で始め、同じ手順が逐語的に繰り返されたらスクリプトへ昇格する。ADR-543)。
- deploy の中身は共通の action(ADR-1553)が持ち、雛形が持つのは、checkout・setup-node・`npm ci --ignore-scripts`・download-artifact の
  貼り合わせのみである。
- 2 つのインフラリポジトリ(Cloudflare を宣言するもの、Google Cloud を宣言するもの)の名前は、公開リポジトリの skill に書けない
  (ADR-0034)ため、`crates/hub-resolve` の `cloudflare-hub`・`gcp-hub`(マーカーまたは環境変数)で場所を引く。

本命: なし — 本人の裁定(2026-12-02)で、複写型に決定した。
対抗馬: dotfiles に再利用できる workflow(`workflow_call`)を置き、サイトは数行で呼び出す。deploy job の正本が 1 か所になる。
外した候補: 再利用できる workflow — 分析により除外(呼び出された workflow 内で GitHub OIDC と WIF が通るかが未実測であり、実サイトの初回配信まで確認できない。実測できたら載せ替える余地は残す)。複写のスクリプト — 感触により除外(置換の印が 5〜6 個であり、散文と `grep` で足りると見ている。分析ではない)。
既存手段: config/agents/skills/personal-site-launch/templates/static/wrangler.jsonc — 拡張: `repo-governance` の `astro-site` の `templates/` と `__X__` の置換の型、`docs/agents/deploy-worker.md` と本文書の雛形(散文のコードブロック)を実体ファイルに起こす。
先行例: tarotene/dotfiles `config/agents/skills/repo-governance/astro-site/`(取得 2026-12-02)と、本文書 D6、実在する 2 つの app と 2 つの静的サイトの `ci.yml`(GitHub 上の `main`、取得 2026-12-02)。
差分: 異なる — 先行例は `copy-files.sh` で置換するが、ここでは手順の安定性が確認されていないため、散文で始める。
戻せない: 人手 — 複写後のサイトリポジトリは、サイトごとに人が保守する(同期の仕組みを置かない)。
軸: 還元 — deploy の中身は共通の action が持つため、複写するのは貼り合わせのみである。

D9 の補足: Website 欄は、skill が `gh repo edit OWNER/REPO --homepage URL` の 1 行を出力し、人が `!` 付きで実行する。GitHub App は作成しない
(権限の範囲が、ブランチ保護やリポジトリの削除にも及ぶため。D9 の訂正と同じ根拠)。

### 執行点

- `config/agents/skills/personal-site-launch/templates/static/.github/workflows/ci.yml` — D11(静的サイトの build・deploy・preview)。
- `config/agents/skills/personal-site-launch/templates/app/.github/workflows/ci.yml` — D11(app の build・deploy)。
- `config/agents/skills/personal-site-launch/templates/static/wrangler.jsonc` — D11。
- `config/agents/skills/personal-site-launch/templates/app/wrangler.jsonc` — D11(`database_id` と `vars` を書かない形)。
- `crates/hub-resolve/src/lib.rs` — D11(`CLOUDFLARE_HUB`・`GCP_HUB`)。

Verified on 2026-12-02: 雛形を空のディレクトリに複写して置換し、`grep` で `__X__` の取りこぼしが 0 件であること、`ci.yml` が `yq` で構文として通ること、
`wrangler.jsonc` が(コメントを除いて)`jq` で通ることを確かめた(結果は PR 本文)。置換した 2 つの `ci.yml`(`static`・`app`)に対し、
`actionlint`(nixpkgs。この機体に入っていないため `nix run` で実行)は指摘 0 件(終了コード 0)、`zizmor` v1.32.0(`--offline`、`tarotene/*` だけを ref-pin まで緩める設定)は
指摘 0 件だった(`2 suppressed` と表示。`--persona auditor` で読むと、`static` の `pull-requests: write` と `app` の `id-token: write` に説明のコメントがない各 1 件(`undocumented-permissions`、重要度 low)だけで、雛形にコメントを足した。コメントを足したあとの再実行はしていない)。未実施: skill の初回実走(次に新しいサイトを追加するとき)、
新しい Worker での D1 の束縛(`database_id` なし)、初回配信の `10007` の再試行が通る間隔。

## Amendment (2026-12-15): GitHub アカウントを持たない人に見せるポータルの型を、標準の 1 つに加える

この標準は、本人だけが使うアプリ(Access + GitHub ログイン)を前提にしてきた。GitHub アカウントを持たない人たち(団体の団員・運営)に見せる Worker は、団体のリポジトリで Discord ログインを用いて作った実績(同リポジトリの ADR-30、ADR-46、ADR-133)があるだけで、dotfiles の標準にも skill にも型として載っていなかった。本人の依頼(2026-12-15): 「単にこれまでの実績でしかないのであれば手順なり何なりをスキルか決定論的な何かにまとめてほしい」。

### D12: ポータルは、Access の公開の例外 1 行と、Worker 自身によるグループウェアのログインの検証で作る

- Access は使わない。Cloudflare を宣言するリポジトリで、その Worker を公開の例外として 1 行足す。全 Worker を閉じる既定(インフラリポジトリの ADR-16 D2)は変えない。
- Worker が IdP の OAuth(`/login` → `/callback`)を持つ。`state` は乱数を Cookie に紐付け、使用後に削除する。IdP のアクセストークンは権限の確認後に破棄する。
- セッションはサーバー側(D1)に保持する。Cookie は意味のない乱数のみとし、テーブルには検証値・利用者 ID・権限フラグ・有効期限のみを保存する。
- 権限は IdP 側のロール 1 か所で判定する。GitHub 経由のログイン経路を OR 条件で追加しない。
- PR Preview は名前を 1 つに固定する(IdP のリダイレクト URL の登録を 1 回で済ませる)。専用の D1 にダミーデータを投入し、渡すシークレットは IdP のものだけにする。
- 配信の雛形(`ci.yml`、設定、README と AGENTS.md の節)は skill の `templates/portal/` に置く。Worker の実装(OAuth、セッション)は雛形に含めず、先行例を複製して用いる。2 つ目のポータルで同じ手順をそのまま繰り返した段階で、雛形へ昇格させる(ADR-543)。
- 全体の見取り図は `docs/agents/web-delivery.md`(本 Amendment と同時に新設)に置く。

先行例: 団体のリポジトリの ADR-30 D1・D2(Discord ログインとサーバー側のセッション)、ADR-133 D1・D2(preview の入り口を 1 つにし、名前を固定する)(取得 2026-12-15)。インフラのリポジトリ `account/access.tf` の公開の例外のアプリ(取得 2026-12-15)。
差分: 一致 — 実績の形をそのまま型にする。団体固有の部分(Discord のロール名、ダミーの団)は型に含めない。
軸: 表現不可能 — 全 Worker を閉じる既定は残し、開くのは宣言した 1 行だけにする。

### 執行点

- `config/agents/skills/personal-site-launch/templates/portal/.github/workflows/ci.yml` — D12(配信に `access-login-check` と `vars` を渡さない)。
- `config/agents/skills/personal-site-launch/templates/portal/wrangler.jsonc` — D12(IdP のクライアント ID だけを平文で持ち、秘密は Worker の secret にする)。
- `config/agents/skills/personal-site-launch/SKILL.md` — D12(種類 `portal` の入力と、公開の例外・IdP の登録・実装の写し方の節)。
- `docs/agents/web-delivery.md` — D12(型の選び方と、2 つの認証の型の見取り図)。

## Amendment (2026-12-15): About の Website 欄の漏れを、配信の外でもリポジトリ横断で拾う

D9 では、配信の action が配信後に欄を読み戻し、空であれば警告する形にした。しかし、警告は配信の run を開いた人にしか見えず、配信が止まったままのリポジトリでは表示されない。
2026-12-15 の横断監査では、配信中である 2 つのリポジトリで欄が空だった(REST の `homepage` が null であることを読み戻して確認した)。

### D13: `github-audit` の `docs` ドメインが、配信しているリポジトリの欄の空を drift にする

- 配信している状態とは、`.github/workflows/` のいずれかが、共通の配信 action(ref は問わない)または `actions/deploy-pages` を `uses:` で使っていることを指す(コメント行は除外する)。
- 欄は GraphQL の一括取得に `homepageUrl` を 1 項目追加して取得する(REST の呼び出しは増やさない)。null、空文字、空白のみの場合は空とみなす。
- 修正は手動で行う(`gh repo edit OWNER/REPO --homepage URL`)。書き込み権限が広すぎる理由は D9 の訂正と同じである。

先行例: D9(配信 action の読み戻しと警告。`.github/actions/deploy-worker/action.yml`、取得 2026-12-15)。同じ `docs` ドメインの `private-pages-enabled`(ADR-640 D7。公開物の配置場所の検査)。
差分: 異なる — 配信の run 外で、リポジトリを横断して検出する。書き込みは手動のままとする。
本命: `github-audit` の `docs` ドメインへの追加。
対抗馬: 配信 action を警告から失敗に変更する(配信が止まるだけで、配信していないリポジトリは検出できない)。新しいドメインを追加する(既定の出力と fixture 全件の変更を伴い、利点がない)。
既存手段: crates/github-audit/src/domains/docs.rs — 拡張。
軸: 検出のみ — 欄の書き込みには管理者権限が必要であり、自動では入力できない。

### 執行点

- `crates/github-audit/src/domains/docs.rs` — D13(`site-homepage-missing`)。
- `crates/github-audit/src/gh.rs` — D13(`homepageUrl` の取得)。

## Amendment (2027-01-02): D1 を持つアプリにも PR のプレビューを出す

D2 は `preview_urls: false` とし、`docs/agents/web-delivery.md` は「preview 専用の D1 を宣言できたら出す」を再訪の条件にしていた。Worker Previews は束縛を本番と別に宣言するため、条件が満たされた。D2 のうち `preview_urls: false` を取り下げる。

### D14: プレビューは、専用の D1 を束縛した Worker Previews で、PR ごとに作る

- PR の job には D1 用の token を渡さない。D1 の権限は DB を 1 つに絞れず、渡すと本番の D1 も書き込めるためである。プレビューの D1 のマイグレーションは、`main` の配信 job が適用する。
- プレビューも、アカウントの全 Worker を本人に閉じる Access の内側にある。action は、作成直後に転送を確認し、開いていれば削除する。

本命: なし — レビュー前のコードが本番のデータに触れられるかで比べた。
対抗馬: Version URL(本番の束縛をそのまま使う。Durable Object を持つ Worker には URL が出ない)。
外した候補: プレビュー専用の別 Worker — 感触で外した(Worker の数が倍になる)。分析ではない。
既存手段: .github/actions/deploy-worker/action.yml — 拡張: .github/actions/deploy-worker/action.yml
先行例: Cloudflare, "Previews", https://developers.cloudflare.com/workers/previews/ (取得 2027-01-02)、団体向けの先行例のリポジトリの ADR-133(取得 2027-01-02)
差分: 異なる — 先行例は IdP の登録の都合で名前を 1 つに固定した。Access の内側では、PR ごとに名前を分けられる。
軸: 表現不可能 — 宣言 > 手続き: プレビューの設定に、本番の束縛が現れない。

未実測: `Workers Scripts Write` だけの token で、D1 を束縛したプレビューを作成できること。最初に導入するアプリの PR で確かめる。

### 執行点

- `.github/actions/deploy-worker/action.yml` — D14(`preview-kind`・`d1-preview-database`・転送の確認と削除)。
- `.github/workflows/deploy-worker.yml` — D14(プレビューにも Access の値を渡す)。

### D15: 配信しているのにプレビューを出さないリポジトリを、`github-audit` の `docs` ドメインが drift にする

配信の印は D13 と同じで、共通の workflow と、`gh-pages` ブランチへ配信する action を加える。プレビューの印は、共通の action の `mode: preview` か `rossjrw/pr-preview-action` である。

先行例: D13(取得 2027-01-02)
差分: 一致
軸: 検出のみ — サイトの workflow は各リポジトリが持つため、欠落は検出するしかない。

### 執行点(D15)

- `crates/github-audit/src/domains/docs.rs` — D15(`site-preview-missing`)。
