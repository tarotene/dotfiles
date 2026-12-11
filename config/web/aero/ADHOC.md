# その場で組むページを Aero TUI にする

作業記録や監査結果、1 日の計画のように、雛形を持たずにその場で 1 枚だけ組むページ(Artifact に出すものを含む)の手順。雛形は作らず、見本ページの生成物をそのまま使う。

## 手順

1. `config/web/specimen.css`(見本ページの CSS。生成物)の全文を、ページの `<style>` に入れる。書体(欧文の 2 種)もこの中に含まれる。外部の配信元からは何も読み込まない(Tailwind の CDN も Google Fonts も使わない)。
2. `<body>` は、見本ページと同じ class にする(`config/web/specimen.html` の `<body>` の行を写す)。背景色とグラデーション、本文の書体と色が適用される。
3. 中身は、下の「使える部品」と、見本ページが使っているユーティリティ(`flex`・`gap-gutter-md`・`font-mono`・`text-body-md`・`text-daylight-primary dark:text-night-primary` など)だけで組む。**見本ページにないユーティリティは生成物に含まれていないため機能しない。** 迷ったときは、見本ページの該当する節のマークアップを写す。
4. 配色の明暗は、何もしなくても OS の設定に従う。切り替えを付けるときは、`<html>` の class に `dark` か `light` を指定する(`config/web/specimen.js` の「明暗」の部分)。
5. `<head>` に `<meta name="viewport" content="width=device-width,initial-scale=1">` を入れ、`<html lang="ja">` にする。幅 390px で横スクロールが発生しないこと、タップ領域が 24px 以上あることを確認する。

## 使える部品

| class | 役割 |
|---|---|
| `glass` | 外側のガラスのカード(角丸 16px)。1 画面に 1〜2 枚まで。暗い画面と印刷では平坦になる |
| `glass-bar` | 上端に固定する帯(`sticky top-0` と合わせる) |
| `pane` | 内側の平坦なペイン(角丸 8px、1px の罫)。表・一覧・コードはここに置く |
| `key`・`keys` | キー案内の札(`<kbd class="key">a</kbd>`)と、キー案内の行 |
| `choice-row` | 選択肢の行(キーの札つき。選んだ行は `aria-pressed="true"`) |
| `btn`・`btn-main`・`btn-link` | ボタン。主操作(`btn-main`)は、1 画面に 1 つ |
| `tabs`・`tab` | タブ(`role="tablist"`・`role="tab"`・`aria-selected`) |
| `cell` | 表のセルの余白 |
| `status` | 状態の表示(`data-state` は `saving`・`saved`・`failed`) |
| `alert`・`alert-ok`・`alert-warn`・`alert-ng` | 知らせ(緑 = 済み、橙 = 注意、赤 = 誤り)。色だけでなく、文でも伝える |
| `empty` | 空の状態 |
| `section-title`・`section-no` | 節の見出しと、その番号 |
| `note`・`mono` | 補足の文、等幅の語 |

数字・時刻・件数は等幅(`font-mono tabular-nums`)で表記する。進捗は、テキストのメーター(`[###-----] 3/8`)で表現できる。

## 足りないとき

同じ種類のページを繰り返し作成するようになったら、その場で組むのをやめ、面として入力の CSS を定義する(`README.md` の「面を足す」)。必要なユーティリティとコンポーネントを、その面の入力に記述できる。
