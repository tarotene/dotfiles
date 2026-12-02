# ADR-1819 — 判断を受ける面の画面の枠と部品は、共有の `config/web/judgment.css` に置く

- Status: Accepted
- Date: 2026-12-02
- Issue: No-Issue(本人の依頼。裁定ページを Plan モードのページと同じ機能・デザインにする。画面の枠・状態の 1 行・固定の帯・カード・目次の規則を、2 つの面が共有する)
- Related: ADR-1710(裁定ページのステップ型。D2 が「共有の部品にしない。2 つ目の面が出たら裁定する」と保留した)、ADR-1794(plan-view のブラウザでの承認)、ADR-1685・ADR-1687(共通基準の原色・役割・部品)

## Context

ADR-1710 D2 は、裁定ページの画面枠、選択肢の固定グリッド、状態の 1 行を「この面の構造に固有で、共有の部品にはしない(使う面が 1 つ。2 つ目の面が出たら裁定する)」と決定した。

2 つ目の面が出た。本人が、裁定ページを Plan モードのページ(`plan-view`)と同じ機能・デザインにしたいと依頼し、画面の形は縦 1 枚に揃える、と答えた(2026-12-02)。`plan-view` は、紙の 1 枚(地の上の `--surface`)・上の固定の操作の行・決定の状態の 1 行・画面の下の固定の帯・要約の格子・本人の番の枠・カード・左の目次・見出し・印刷の土台を持つ。これを裁定ページが同じに持つには、複写するか、共有にするかしかない。

open な PR #1729(全面に通す共通のテーマをやめる)は、面ごとに世界を選ぶ向きの決定を扱う。この ADR は、「判断を受ける」という同じ目的の面だけが共有し、ほかの面には何も強いない。#1729 が先にマージされても、この部品は残る(目的を共有する面の部品であって、全面に通すテーマではない)。

## Decision

### D1: 判断を受ける面の画面の枠と部品を、`config/web/judgment.css` に置く

持つもの: 紙の枠(`html`・`body`)・上の固定の操作の行(`.judge-tools`)・決定の状態の 1 行(`.judge-decision`)・画面の下の固定の帯(`.judge-actions`)・要約の格子(`.judge-summary`)・本人の番の枠(`.judge-turn`)・カード(`.judge-card`)・目次(`.judge-toc`)・見出し・印刷の土台(`@page`・明色への固定)。持たないもの: プランの本文の要素(表・コード・引用・ハイライト)・設計判断の入力欄・差分・図。それは `plan-view.css` が持つ。

`plan-view` は、この部品を `include_str!` で埋め込む。裁定ページの雛形は、次の段で、この部品を取り込む。

軸: 表現不可能 — 単一正本 > 複写+同期。判断を受ける面の見た目が、面ごとの複写の食い違いで別物になる状態を作れなくする。

### D2: class の名前は `judge-` にし、`plan-view` の改名は同じ PR で行う

共有する部品の名前に `plan-` が残ると、裁定ページが `plan-` の名前を使うことになる。責務を端的に表す名前にする(`docs/agents/tooling-conventions.md`)。`plan-tools`→`judge-tools`、`plan-approval`→`judge-decision`、`plan-approval-actions`→`judge-actions`、`plan-summary`→`judge-summary`、`plan-turn`→`judge-turn`、`plan-card`→`judge-card`、`plan-toc`→`judge-toc` など。承認後のモードの選択(`plan-approval-mode`・`plan-approval-note`)と、設計判断の入力欄(`plan-card-review` など)は、`plan-view` 固有なので残す。

軸: 表現不可能 — 宣言 > 手続き。名前で責務を分け、`web_judgment` が必須の部品の欠落を検出する。

### D3: 検査は `web_judgment`。印刷の節だけ 16 進の色を許す

共有部品は、`variables.css` の役割と尺度だけを参照する(`web_components` と同じ規則)。紙は明色に固定するため、`@page` と `@media print` の節だけは 16 進の色を許す。取り込む面が見た目を複写せず、この部品を読み込んでいることも検査する。

軸: 表現不可能 — 型・コンパイル時 > 実行時検査(役割の外の値を書けなくする)。

## Alternatives considered

- **裁定ページの雛形に複写し、`design-pin` で固定する**: 採らない。判断を受ける面の見た目が、2 つの複写の食い違いに戻る。`design-pin` は面が別のリポジトリにあるときの手段であり、同じリポジトリの 2 面には単一正本のほうが適している。
- **`plan-view.css` をそのまま裁定ページが取り込む**: 採らない。プランの本文の要素(表・コード・ハイライト・差分・図)まで持ち込むことになる。
- **`plan-` の名前のまま共有する**: 採らない。D2 のとおり。

## Consequences

- `plan-view` の見た目は変わらない。変更の前後で、同じプランから生成した HTML の全要素の computed style と位置が一致することを実測した(下の Verification)。
- `plan-view.css`(配備先 `~/.claude/hooks/plan-view.css`)と、バイナリに埋め込む `judgment.css` は、`hms` の適用前後で食い違うことがある。古い CSS と新しいバイナリ(またはその逆)の組み合わせでは、決定の状態の帯などが崩れる。適用時はバイナリと CSS を同じ世代で配備するため、この食い違いは適用中の一時的なものにとどまる。
- 裁定ページの雛形への取り込みは次の段階で行う。この PR では `CONSUMERS` に `plan-view` を置くだけとする。

## 執行点

- `config/web/judgment.css`
- `crates/repo-structure-check/src/web_judgment.rs`
- `crates/repo-structure-check/tests/tree.rs`
- `crates/plan-view/src/lib.rs`

## Verification

2026-12-02、vega。同一のプランから、変更前のバイナリ(および変更前の CSS)と変更後のバイナリでそれぞれ HTML を生成し、比較した。

| 条件 | 結果 |
|---|---|
| 画面(明)・幅 390 / 1280 / 1400px。Playwright(Chrome)で、全 515 要素の computed style(カスタムプロパティを除く)と位置 | 差 0 |
| 画面(暗)・同じ 3 つの幅。`prefers-color-scheme: dark` が効いていることも確かめた | 差 0 |
| 印刷の規則(`@page` と `@media print`)を、規則の集合として比べた(変更前の selector に、`plan-` → `judge-` の改名を当てて) | `@page` は同一。`@media print` は、変更前の 45 件が、変更後は 46 件: `display: none` の 1 規則(操作の行・固定の帯・目次と、節ごとのコピー・差分・判断のカードなど)が、共有の節と plan-view の節に 2 つに分かれただけで、宣言と selector の集合は同じ |
| `cargo test -p plan-view -p repo-structure-check` | 通る。印刷の規則を読むテストの補助は、印刷の節が 2 つになったので、全部の節を読むように直した |

未確認: 印刷の見た目そのもの。Playwright の印刷メディアのエミュレーションがこの条件では機能せず(`matchMedia('print')` が偽のまま)、computed style による比較ができなかった。実 Chrome の `--print-to-pdf`(`docs/agents/plan-view.md`「検証」)で PDF を確認する手順は、`hms` への配備後に実施する。
