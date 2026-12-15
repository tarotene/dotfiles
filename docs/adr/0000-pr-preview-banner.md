# ADR-0000 — PR Preview のバナーは、サイトのビルドでなく、共通の配信 action の preview の段だけが差し込む

- Status: Accepted
- Date: 2026-12-15
- Issue: #1892(全 Web ページに GitHub リポジトリへのリンクと PR Preview のバナーを標準化する)

## Context

静的サイトの PR は、共通の配信 action(`.github/actions/deploy-worker/action.yml`)の preview の段で、PR ごとの preview をアップロードし、URL を PR にコメントする。開いた preview は本番と見分けがつかず、PR・差分・本番の同一ページへ 1 回では戻れない。本人の依頼(2026-12-15): 「PR Preview では然るべき方法でページを出すこと、みたいなのも現状標準化されてなさそう。その Preview ページにバナーをいれることも含めて。」

#1892 は、サイトのビルド時に PR の情報を環境変数で受け取り、preview のときだけバナーを表示する形を提案していた。その形では、出し分けをサイトごとに実装して検査する必要があり、1 箇所でも書き損じると、本番にバナーが混入する経路が残る。

## Decision

### D1: バナーは、共通の配信 action の preview の段が、上げる直前のビルド済みの HTML に差し込む

- 差し込みは `.github/actions/deploy-worker/pr-preview-banner.py`(Python 標準ライブラリのみ)が行う。preview の段だけがこれを呼び出し、本番の段にはこの step がない。そのため、本番にバナーが混入する経路が存在しない。サイト側の変更も不要である。
- 全 HTML の `<body>` の直後にバナーの要素を、`<head>` に同一オリジンの `/__pr-preview/banner.css` と `/__pr-preview/banner.js` を 1 つずつ追加する。インラインの `style` と `script` は使わないため、`style-src 'self'`・`script-src 'self'` のページでも動作する。2 回実行しても結果は変わらない。
- 内容: `[PR PREVIEW]` の文字(色だけに頼らない)、主リンクの PR、差分(`/pull/<N>/files`)、本番の同一ページ(リポジトリの About の Website 欄の URL に、`banner.js` が閲覧中のパスを付加する。欄が空ならリンクを省く)、リポジトリ。
- 見た目: sticky で最上段、色はデザインシステムの tertiary の役割(明 `#773F00` 上に `#FFFFFF`、暗 `#FFB77C` 上に `#4D2700`)、印刷時は非表示、狭い幅では折り返す。`--pr-preview-offset` を宣言する(sticky のサイドバーを持つページは、これで下げる)。

先行例: #1892 の案(ビルド時の環境変数による出し分け、取得 2026-12-15)。Cloudflare, "Previews"(https://developers.cloudflare.com/workers/previews/、団体のリポジトリの ADR-133 が 2026-12-10 に取得。バナーを表示する機能の記述はない)。
差分: 異なる — 出し分けをサイトのビルドに任せず、共通の action の preview の段だけに置く。
本命: action の preview の段で、ビルド済みの HTML に差し込む。
対抗馬: 各サイトのビルドが PR の番号を読み取って出し分ける(#1892 の案。サイトごとに実装と検査が必要)。
外した候補: Worker スクリプトの HTMLRewriter で差し込む — 静的サイトは Worker スクリプトを持たない。
既存手段: .github/actions/deploy-worker/action.yml — 拡張。差し込み処理は自前 — 却下: Node の HTML パーサー(action 側に依存関係の固定が別途必要) 探索: .github/actions/ と Cloudflare の Previews の文書を「banner」「inject」で。
軸: 表現不可能 — 本番の段は差し込み処理を持たない。

### D2: 実装言語は Python の標準ライブラリだけにする

GitHub が提供する Ubuntu のランナーに同梱されており、依存関係の固定が不要である。比較対象の Node は Action 側で依存関係を固定する必要があり、Rust は利用側でビルドを要する。`--selftest` を CI が実行する(`.github/workflows/ci.yml`)。

軸: 還元 — 依存関係を増やさない。

## 対象外

- 入力して保存するアプリは preview を出力しない(`docs/agents/personal-web-app.md`「配信」)。ポータルの preview は、そのリポジトリの Worker が出力する(`docs/agents/web-delivery.md`)。外観と内容を統一する要件は、デザインシステムのページ型の要件(非公開のデザインシステムのリポジトリ。ADR-1925)に置く。
- 通常のページに常設するリポジトリへのリンク(#1892 の 1 項目目)は、各サイトの画面要件であり、同様にページ型の要件に置く。

## 執行点

- `.github/actions/deploy-worker/pr-preview-banner.py`
- `.github/actions/deploy-worker/action.yml`
- `.github/workflows/ci.yml`
