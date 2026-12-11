# config/web/themes — Aero TUI のトークン

Aero TUI の値は、Figma の file「Aero TUI — Core」(https://www.figma.com/design/PZoFj4lGl2DuyLKl5LfIOb)の変数が正本である。ここには、その書き出し結果と、書き出しに使うスクリプトを置く。決定の詳細は ADR-1916 を参照。

```
Figma の変数 ──(figma-export.js。ハッシュで照合)──▶ *.json ──(aero-themes render)──▶ ../aero.tailwind.config.cjs ──▶ 各面の CSS
```

## 置いてあるもの

| パス | 役割 |
|---|---|
| `core.json` | 中心。原始値(`primitive`)、役割の集合(`theme`。既定のテーマ Daylight の値)、テーマの一覧(`$extensions.aero-tui.themes`) |
| `<接頭辞>.json` | 派生テーマ。継ぐ先(一覧の `extends`)から変える値だけを持つ |
| `figma-export.js` | Figma の変数を正規形(1 変数 1 行)にして、行数・長さ・ハッシュを返すスクリプト。Figma の MCP の `use_figma` に渡す |
| `../aero.tailwind.config.cjs` | 生成物(Tailwind の設定)。手で編集しない |
| `../../../crates/aero-themes` | 読み込み・照合・生成の道具と、コミットした設定がトークンと一致することの検査 |

形式は DTCG の形式(`$value`・`$type`・別名の `{primitive.a.b}`)に寄せてある。型は `color`・`number`・`string` の 3 つで、`string` は DTCG にない型である(書体名・予備の書体リスト・イージング式)。

## 値を変える(Figma で直して、書き出す)

1. Figma の file「Aero TUI — Core」で変数の値を修正し、見本ページで 6 テーマの表示を確認する。
2. エージェントのセッションで、Aero TUI の変数の再抽出を依頼する。エージェントは次の順で進める。
   1. `cargo run -q -p aero-themes -- canon` で、手元の行数・長さ・ハッシュを出力する。
   2. `figma-export.js` の内容を `use_figma`(file キーは `PZoFj4lGl2DuyLKl5LfIOb`)に渡し、Figma 側の行数・長さ・ハッシュを取得する。一致していれば変更はない。
   3. 不一致の場合は `cargo run -q -p aero-themes -- canon --known` の出力をスクリプトの `KNOWN` に貼り付け、再度実行する。手元と異なる行(`changed`)と、Figma に存在しない名前(`missingInFigma`)が返る。
   4. `changed` の行をファイルに書き込み、`cargo run -q -p aero-themes -- import --patch <そのファイル> --remove '<鍵>' … --fnv1a <Figma のハッシュ>` を実行する。再構成した全体のハッシュが Figma の値と一致する場合のみ、トークンと設定が書き込まれる。一致しなければ何も書き込まれない(転送中の行の欠落または改変)。
3. 面の CSS を再生成する(`../aero/README.md` の 「生成し直す」)。
4. `cargo test -p aero-themes` と `nix build .#checks.x86_64-linux.aero-css` をパスさせてコミットする。

Figma の MCP は変数をファイルとして書き出せない(2026-12-11 実測、ADR-1916 D3)。そのため、値そのものではなくハッシュと差分行のみを転送する。

## テーマを足す・消す・改名する

テーマの一覧は `core.json` の `$extensions.aero-tui.themes` にあり、Figma のコレクション `theme` のモードと名前・順序が一致していなければならない(一致しない書き出しは取り込み時に拒否される)。

1. Figma でコレクション `theme` のモードを追加・削除・名前変更する。
2. `core.json` の一覧を、同じ名前・同じ順序に修正する。追加したテーマには `prefix`(設定の接頭辞。英小文字・数字・ハイフン)と `extends`(継承先。一覧で自身より前にあるテーマ)を記述し、空のファイル `<接頭辞>.json`(内容は `{"theme": {}}`)を配置する。
3. 上記の「値を変える」の手順 2 に従って書き出す。

名前と説明には用途を表す語を入れない(`../DESIGN.md` の 「層とテーマ」)。

## 役割を足す

役割(`color/…`・`radius/…` など)は、Figma のコレクション `theme` に変数を追加すると 6 テーマすべてが値を持つ。書き出すと `core.json` に反映される。派生テーマのファイルに、中心に存在しない役割を記述することはできない(読み込み時に拒否される)。

設定の鍵になるのは、次の群だけである: `color/*`、`radius/*`、`spacing/*`、`font/*` と `font-fallback/*`、`type/<名前>/{size,line-height,letter-spacing,weight}`、原始値の `motion/{duration,delay,easing}/*`。ほかの群を追加するときは、`crates/aero-themes/src/lib.rs` の `render_config` に出力処理を追加する。

## 検査

`cargo test -p aero-themes` が次を検証する(CI の `cargo test --workspace` が実行する)。

- コミットした `aero.tailwind.config.cjs` が、トークンから再生成したものと 1 バイトも違わない。
- コミットしたトークンのファイルが、書き出し形式のままである。
- どのテーマも、中心と同じ役割の集合を持つ。
