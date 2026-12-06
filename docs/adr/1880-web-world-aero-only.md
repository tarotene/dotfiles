# ADR-1880 — 見た目の世界を Aero TUI の 1 つにし、「機体のマーキング」を撤去する

- Status: Accepted(ADR-1873 D2 と ADR-1723 を改める)
- Date: 2026-12-06
- Issue: No-Issue(依頼セッションの中で生じた作業。本人の依頼: 「私が持っている全ての Web ページ生成の面を(Aero の)テーマと完全に類似もしくは使い回しにする格好で統一したい」「機械のマーカーみたいなやつは撤去で」)

## Context

ADR-1723 は、すべての面に通す見た目の世界を「機体のマーキング」(鋼色の灰色、安全黄の印、検査札)に決めた。ADR-1873 は、外部のデザインツールで作った Aero TUI を 2 つ目の世界として足し、機体のマーキングは捨てずに残した(D2)。差し替えは「面が Aero に移る波に合わせて、別に裁定する」としていた。

2026-12-06 に、本人がその裁定をした。すべての面を Aero に統一し、現在の裁定ページのデザイン(機体のマーキング)は撤去する。構造は面ごとに設計し、面をまたぐ部品の共有は今回は行わない。

Aero の正本は Tailwind の設定(`config/web/aero.tailwind.config.cjs`)である。サイトの build を持つ面は、その build で Tailwind を実行すればよい。しかし、このリポジトリが持つ面(裁定ページ、プランの表示、見本ページ)は、1 枚だけの HTML で、build を持たない。手元のウィンドウにページを配信する部品(`loopback-page`)の CSP は `style-src 'unsafe-inline'; font-src data:` で、ファイルを配信する経路がない(`crates/loopback-page/src/lib.rs` の `PAGE_CSP`)。

## Decision

### D1: 世界は Aero TUI の 1 つにする。機体のマーキングの値・部品・検査は撤去する

ADR-1873 D2(機体のマーキングは捨てない。世界は面が選ぶ)を改める。面が選べる世界は Aero だけにする。`variables.css`・`components.css`・`judgment.css` と、役割の名前の骨格を前提にした検査(`repo-structure-check` の `web_variables`・`web_components`・`web_judgment`・`web_specimen`)は撤去する。撤去は、これらを使う面(裁定ページ、プランの表示、見本ページ)が Aero に移行した後に行う(この ADR の PR に続く段階)。

次は変えない。振る舞いの共有部品(`behavior.js`。見た目を持たない)、ページの型の要件のうち見た目に依存しないもの(コントラスト、操作領域、幅 390px、キー操作)、通信についての規則(第三者の配信元からフォント・スタイル・スクリプトを読み込まない。ADR-1677 D6)。

先行例: docs/adr/1873-web-world-aero-tui.md の D2 と Alternatives considered(取得 2026-12-06)
差分: 異なる — 先行例は 2 つの世界を並べた。今回は、本人がすべての面の統一と撤去を裁定したため 1 つにする。
軸: 表現不可能 — 世界が 1 つなら、面が古い世界を選ぶ状態を書けない(単一正本 > 複写+同期)。

### D2: 1 枚だけの HTML の面は、設定から生成した CSS をコミットして埋め込む。生成物と設定の一致を検査する

`nix/aero-css.nix` が、面ごとの入力 CSS(`@config` で正本の設定を読み、`@source` でその面のマークアップを指す)から、Tailwind の CLI で CSS を生成する。面の一覧は `config/web/aero/surfaces.toml` に置く。生成物はコミットし、設定から作り直したものと一致することを、flake の検査(`checks.x86_64-linux.aero-css`)と CI の `Aero CSS` ジョブで検証する。面の中で繰り返す組み合わせ(ガラスのカード、端末風のペイン、キーの札)は、その面の入力に置き、面をまたいで共有しない。

本命: なし — 調査の前に決めていた手段はない。
対抗馬: Aero の値を CSS 変数に手動で書き起こした版を作り、面がそれを読む(同じ軸: 正本が 1 つに保たれるか)。手で起こした版は設定の 2 つ目の写しになり、ずれを検査で追う形になる。
外した候補: Tailwind の CDN をページから読み込む — 通信の床に反するため、感触ではなく規則で除外した。
既存手段: nix/aero-css.nix — 採用: Tailwind CSS の CLI(nixpkgs の `tailwindcss_4`。単体のバイナリで、Node.js を必要としない。https://tailwindcss.com/docs/installation/tailwind-cli)
先行例: docs/adr/1700-web-design-system-formalization.md の D2(生成物をコミットして、正本との一致を検査する型。取得 2026-12-06)
差分: 異なる — 先行例は CSS から JSON を導出した。今回は Tailwind の設定から CSS を生成する。
実測(2026-12-06): flake が固定した nixpkgs の `tailwindcss_4`(4.3.1)が、`@config` で CJS の設定を読み、`darkMode: 'class'` の `dark:` を出力した。同じ入力から 2 回生成して、出力が一致した。
軸: 表現不可能 — 面の CSS が設定から機械的に作られ、手書きの色の値が入り込まない(単一正本 > 複写+同期)。

### D3: 書体は、欧文の 2 種を CSS に埋め込み、和文は端末の書体へ落とす

Space Grotesk と IBM Plex Mono の Latin の woff2 を `config/web/aero/fonts/` に置き、生成時に base64 に変換して CSS に含める。和文(Noto Sans JP)はファイルを配信せず、`@font-face` の `local()` で端末内の和文書体を同じ名前で参照する。設定の書体名は変更しない。手元のウィンドウと Artifact で同じ HTML になる。

本命: なし — 調査の前に決めていた手段はない。
対抗馬: 書体ファイルを持たず、すべての面を端末の書体にする(同じ軸: 第三者へ要求が送信されないか)。どちらも要求は送信されないが、見出しと等幅の字形が Aero と別物になる。
外した候補: Google Fonts から読み込む — 通信の床に反するため、感触ではなく規則で除外した。手元のウィンドウのコンポーネントがファイルを配信する経路を追加する案 — 埋め込みなら CSP も経路も変更せずに済み、Artifact と同じ HTML になるため、還元の軸で除外した。
既存手段: config/web/aero/fonts/README.md — 採用: Fontsource の配布物(https://fontsource.org/)の woff2
先行例: docs/adr/1677-web-design-baseline.md の D6(第三者からの書体・スタイルの読み込みは全画面で禁止する。自身のサイトから配信する Web フォントは、その面の選択として許容する。取得 2026-12-06)
差分: 異なる — 先行例はサイトからファイルとして配信する形態を想定した。1 枚のみの HTML にはファイルを添付できないため、欧文は埋め込み(2 種 3 ファイルで約 52 KB)、和文(可変フォントは数 MB)は端末の書体へ代替させる。
実測(2026-12-06): Linux の Chromium で、見出しが Space Grotesk、等幅が IBM Plex Mono、和文が端末の Noto Sans CJK JP で描画された。未実測: Artifact の CSP が埋め込んだ書体(`data:`)を許可するか。許可しないと判明した場合は、Artifact に出力する回のみ欧文も端末の書体にフォールバックする。
軸: 表現不可能 — 書体の取得先が HTML の内部または端末のみとなり、開くたびに第三者へ要求が送信される状態を排除できる。

## Alternatives considered

- **機体のマーキングを、手元に出す面にだけ残す**: 本人が撤去を裁定した。見た目の世界が 2 つ存在すると、面が古い方の世界を選び続ける状態が残る。
- **Aero の部品を共通のライブラリにして配る**: 本人が、共通化は後で検討すると判断した。面ごとの構造が出そろう前に部品を定義すると、面の目的より部品側の都合が優先される。

## Consequences

- 1 枚のみの HTML の面は、Tailwind のバージョン(flake の更新)によって生成物が変わり得る。flake 更新の PR で `Aero CSS` が失敗した場合は、その PR で再生成する。
- 生成物には書体(base64 で約 70 KB)が含まれるため、面の HTML のサイズが大きくなる。
- 機体のマーキングを複製して固定している当リポジトリ外の面は、複製であるため撤去によって破損することはない。各面が Aero に移行する際に、固定設定を Aero の設定へ置き換える。

## 執行点

- `nix/aero-css.nix`
- `config/web/aero/surfaces.toml`
- `.github/workflows/ci.yml`
- `crates/repo-structure-check/src/lib.rs`
- `config/web/page-types.toml`

## Verification

- `nix build .#checks.x86_64-linux.aero-css` が成功する。
- 生成物を 1 バイト変えると、同じ検査が失敗する。
