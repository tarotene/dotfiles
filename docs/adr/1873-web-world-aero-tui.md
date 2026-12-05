# ADR-1873 — Web の面の世界に、外部のデザインツールで作った Aero TUI を足す

- Status: Accepted(ADR-1723 の続き。「機体のマーキング」を捨てずに、世界をもう 1 つ足す)
- Date: 2026-12-05
- Issue: No-Issue(依頼セッションの中で生じた作業。「このデザインを今後運用・横展開するにあたり邪魔なハーネスやカスタム指示があればそれを削除するようにしてほしい」)

## Context

ADR-1723 は、全面に通す見た目の世界を「機体のマーキング」に決め、役割の名前(17)・状態の色の意味・コントラストを骨格とした。値は `config/web/variables.css`、部品は `components.css`、検査は `repo-structure-check` の `web_*` にある。

本人が外部のデザインツール Google Stitch で別の世界を作った(デザインシステム「SORA Hub — Aero TUI」。淡い水色のガラス面と、等幅の端末風の表示を組み合わせた意匠)。出力は、色・書体・間隔・角丸・動きを YAML で定める DESIGN.md と、Tailwind の設定、画面のマークアップである。本人は、これをそのまま使い、今後の面に運用・横展開したい。

この世界は、機体のマーキングの規則の一部と書き方が合わない。

- 色は、役割の名前(`--bg`・`--surface` …)ではなく、Tailwind の設定の語(`light-primary`・`dark-surface-container-low` …)で書かれている。
- 明暗の切り替え UI を持つ(ページの型の要件 C8 では「持たない」としている)。
- 書体は Space Grotesk・Noto Sans JP・IBM Plex Mono(機体の書体ではなく、自サイトから配信する)。

## Decision

### D1: Aero TUI の正本を、`config/web/` に、Stitch の出力のまま足す

`config/web/aero.tailwind.config.cjs`(Stitch の Tailwind 設定。色・書体・文字サイズ・間隔・アニメーションの値を持つ)を配置する。内容は Stitch の出力のままで、変更しない。各面は、これを `design-pin.toml` で複製して固定する(ADR-1685。`name` は `aero.tailwind.config.cjs`)。正本は、これまでと同様に、このリポジトリの 1 か所である。

Stitch のデザインシステムの本文(DESIGN.md。同じ値の説明文)は、この PR では配置していない。公開前チェック(`public-publish-guard`)が、その 18 行目を非公開リポジトリ名との一致として検出し、停止した。該当の語は伏せられており、手元の端末でしか確認できない。偽陽性と判断された時点で、同じ名前(`aero-design.md`)で追加する。

先行例: docs/adr/1685-web-design-distribution.md(正本を commit と sha256 で固定して配る型。取得 2026-12-05)と、docs/adr/1723-web-design-world-aircraft-markings.md(世界を `config/web/` に置く決定。同日)
差分: 一致 — 配り方は同じ。異なるのは、世界が機体のマーキングだけでなく、2 つになる点。
軸: 表現不可能 — 世界ごとの値の正本を 1 か所にして、面が自分の複写を手で書き換える余地を持たない(単一正本 > 複写+同期)。

### D2: 機体のマーキングは、捨てない。世界は面が選ぶ

`variables.css`・`components.css` と、`web_*` の検査(役割 17 の閉集合・コントラスト・コンポーネントの規則)は、そのまま残す。すでにこれらを複製して固定している面は、動作を変更しない。Aero を選択する面は、`design-pin.toml` に Aero の設定を記述する。

### D3: Aero の面に適用しない規則を、文書に書く

ページの型の要件 C8(明暗の切り替え UI を持たない)は、Aero の面を例外にする(OS の設定を初期値にして、切り替えと保存を持ってよい)。`personal-web-app.md` の「画面の作り方」に、世界が 2 つあることと、Aero の面に適用する規則・しない規則を書く。通信の床(第三者の配信元から書体・スタイル・スクリプトを読み込まない。ADR-1677 D6)・CSP・コントラスト・押す領域・幅 390px は、世界を問わず同じである。

## Alternatives considered

- **機体のマーキングを Aero に差し替える(`variables.css`・`components.css` を書き直し、役割の集合と `web_*` の検査も新しい世界に合わせる)**: 面ごとの複写の固定が、世界の違う版を持つ面を壊し、役割の対応(Aero は Material 3 の語で 40 を超える色を持つ)を、本人の判断なしに決めることになる。ここでは、まず Aero の正本を足し、既存の面を動かさない。差し替えは、面が Aero に移る波(面ごとの台帳の `wave`)に合わせて、別に裁定する。
- **Aero を正本にせず、面ごとに複写する**: 正本が面の数だけ増え、運用・横展開の目的に反する。

## Consequences

- Aero の面は、`design-pin` の検査(CI)で、複製が正本と一致していることを確認する。正本の更新時は、Stitch の出力を再取得して設定ファイルを置き換え、各面が pin を更新する。
- 機体のマーキングと Aero の 2 つの世界を、当面、並べて持つ。役割の名前の骨格は、機体のマーキングの面だけが持つ。
- C8 の例外は要件の文章の注記であり、機械の検査には載らない(C8 の検査は元から目視)。

## 執行点

- `config/web/aero.tailwind.config.cjs`
- `config/web/page-types.toml`

## Verification

- `cargo test -p repo-structure-check`・`cargo test -p docs-index` が成功する。
- `bash .github/actions/design-pin/check.sh --selftest` が成功する。
