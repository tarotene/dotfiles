# ADR-1916 — Aero TUI を中心とし、テーマを差分として宣言する。名前に用途を入れない

- Status: Accepted(ADR-1880 D1 の「世界は 1 つ」を「システムは 1 つ、テーマは閉じた一覧」に改める)
- Date: 2026-12-11
- Issue: No-Issue(依頼セッションの中で生じた作業。本人の依頼: 「私がメンテしている青系のデザインシステム全てに対し何らかの整合性を取り、ある中心的なデザインシステムがあり、全てはそこから派生したものであるという扱いにしたい」「妥当な名称を付け直すこと、全体の立ち位置を整理して、個別のデザインそのものを見直す、オリジナルデザインシステムとしてユースケース中立に保全できるような感じにしたい」)

## Context

青系の外観が、用途名(SORA Hub、Desk Result OS、Aqua-Terminal OS、Technical Blueprint、Executive Advisory Deck)ごとに別々に存在し、同じ値が複数の箇所へ手動で複製されていた。ADR-1880 D1 は「世界は Aero の 1 つ」と定めたが、実態は次のとおりであった(2026-12-11 時点の確認範囲)。

- 値の正本 `config/web/aero.tailwind.config.cjs` は、`light-*`・`dark-*`・`ps2-*` の接頭辞でテーマをフラットに保持していた。`ps2-*` は 19 個であり、役割の集合が明暗(各 34 個)と揃っていなかった。
- 別のリポジトリの Surface が同形式の別設定(Technical Blueprint)を保持し、Core との差分 81 件を、2 つの完全な設定の事後比較によって台帳化していた。
- Figma には Stitch から取り込んだ画面ファイルが存在したが、変数は 0 個で、色はレイヤーに直接指定されていた(ADR-1907 D3 は、外観の正本を Figma と定めている)。

対象の分類と命名は、2026-12-11 に本人が裁定した。Core は Aero TUI。Theme は、深い紺のテーマ、Technical Blueprint、Executive Advisory Deck。個別の値の見直し 14 件も、同日に裁定ページで 1 件ずつ裁定した(すべて推奨案を採用)。

## Decision

### D1: 層を 3 つにする。テーマは、中心が決めた役割の集合に入れる値の組である

| 層 | 中身 | 変えてよい人 |
|---|---|---|
| Core(中心) | 役割の名前の集合、尺度の原始値(角丸・余白・書体)、動き、部品の見本。既定のテーマ Daylight を含む | 中心だけ |
| Theme(派生) | Core の役割に入れる値の組。Daylight / Night / Abyss / Blueprint / Blueprint Night / Editorial | テーマごと。役割の追加・削除はできない |
| Surface(面) | 構造・書体の使い分け・表現の濃淡。値は書かず、テーマを 1 つ選ぶ | 各リポジトリ |

テーマで変更可能な軸は 5 つに限定する: 色、形状(角丸のスケール)、密度(余白のスケール)、タイポグラフィのトーン(書体とフォントスケール)、マテリアル表現(グラスモーフィズムとターミナル調の濃さ)。モーション(時間とイージング)は Core の値とし、テーマでは変更しない。マテリアル表現は今回は変数化せず、Figma のシャドウ効果スタイル 2 種(`glass/soft`・`glass/glow`)と `config/web/DESIGN.md` の記述で保持する。

Figma では、ファイル「Aero TUI — Core」(https://www.figma.com/design/PZoFj4lGl2DuyLKl5LfIOb)の変数コレクション `theme` の 6 モードがテーマであり、コレクション `primitive`(1 モード)がプリミティブ値とモーションである。

先行例: Figma, "Modes for variables" https://help.figma.com/hc/en-us/articles/15343816063383-Modes-for-variables と "Extend a variable collection" https://help.figma.com/hc/en-us/articles/36346281624471-Extend-a-variable-collection(取得 2026-12-11)
差分: 異なる — Figma が複数ブランド向けに案内するのは、親を継承する extended collection だが、Enterprise などに限られ、Professional では使えない。同じコレクションのモードにすることで、役割の集合の一致を構造として保つ。
実測(2026-12-11): Professional のファイルで、1 つのコレクションに 6 モードを作成できた。
軸: 表現不可能 — 同じコレクションのモードであるため、テーマごとに役割が欠ける・増える状態を作れない(単一正本)。

### D2: 名前は「システム名 1 つ + 性格で呼ぶテーマ名」にし、用途の語を入れない

システム名は Aero TUI。テーマ名と設定の接頭辞は次のとおり。用途との対応(どの面がどのテーマを選ぶか)は、面の台帳だけが持つ。

| 旧名 | 新名 | 設定の接頭辞 |
|---|---|---|
| SORA Hub — … / Aero Terminal Modern Web(システムの呼び名) | Aero TUI | — |
| `light-*` | Daylight | `daylight-` |
| `dark-*` | Night | `night-` |
| PS2 深海ガラス / Aqua-Terminal OS / Desk Result OS — Aero PS2 TUI(`ps2-*`) | Abyss | `abyss-` |
| Technical Blueprint(明) | Blueprint | `blueprint-` |
| Technical Blueprint(暗) | Blueprint Night | `blueprint-night-` |
| Executive Advisory Deck | Editorial | `editorial-` |

接頭辞のなかった 3 色(`accent`・`sky-glow`・`mint-glow`)は、テーマごとの役割にした(`daylight-accent` など)。Blueprint が違う値を持ち、接頭辞なしでは 1 つの設定に同居できないためである。裁定ページのテーマ名(`verdict-theme`)も、`ps2` から `abyss` に改めた。

先行例: docs/adr/1880-web-world-aero-only.md の D1(世界は Aero の 1 つ。取得 2026-12-11)
差分: 異なる — 「世界は 1 つ、例外あり」を、「システムは 1 つ、テーマは閉じた一覧」に置き換える。例外だった深い紺の面を、一覧の 1 項目として宣言できる。
軸: 表現不可能 — テーマの一覧は `core.json` の 1 か所にあり、一覧にないモードを持つ書き出しは取り込みを拒否する(閉語彙)。

### D3: Figma からの再抽出は、変数を正規形の行にして、ハッシュで照合する

Figma の変数は、MCP の `use_figma`(Plugin API)で読む。スクリプト `config/web/themes/figma-export.js` が、全変数を「1 変数 1 行」の正規形にして行数・長さ・ハッシュ(FNV-1a)を返す。手元では `aero-themes canon` が、コミットしたトークンから同じ正規形とハッシュを作る。ハッシュが同じなら、Figma と手元の値は一致する。異なるときは、手元の行ごとのハッシュを渡して差分のある行だけを Figma から受け取り、`aero-themes import --patch` が、組み直した全体のハッシュを Figma の値と照合してから書き出す。

本命: なし — 契約で使える経路が絞られ、先に決めた候補はない
対抗馬: Figma の画面の「Export modes」(同じ変数を、人が JSON で書き出す。自動か人手かの軸で比べた)
外した候補: 変数の REST API — 感触で外したのではなく、Enterprise 限定で契約上使えない(Figma, "Variables endpoints" https://developers.figma.com/docs/rest-api/variables-endpoints/ 取得 2026-12-11)
既存手段: config/web/themes/figma-export.js — 採用: Figma の公式リモート MCP の `use_figma`(`home/identities/personal/figma.nix` で宣言済み)
先行例: docs/adr/1907-figma-mcp-oauth-design-source.md(同じ MCP で、画面を Figma へ取り込んだ。取得 2026-12-11)
差分: 異なる — 先行例は書き込みの向き。ここは読み出しの向きで、結果をハッシュで照合する。
実測(2026-12-11): `use_figma` は、158 個の変数の値・別名・6 モードを欠けなく返した(手元の種データと、行数・長さ・ハッシュが一致)。2 回読んで同じハッシュだった。一方、全変数の JSON は 109 KB あり、`figma.io.write` はファイルを返さなかった(戻り値は undefined)。そのため、値そのものをエージェントの文脈で運ぶ形はやめ、ハッシュと差分のある行だけを運ぶ。
軸: 検出のみ — 書き出しの運び手がエージェントなので、運ぶ途中の欠けと変化は全体のハッシュ照合で検出する。Professional には変数を外から決定的に読む口がないためである。

### D4: トークンから設定を作る生成器は、workspace の crate にする

`crates/aero-themes` が、`config/web/themes/*.json` から `config/web/aero.tailwind.config.cjs` を生成する。コミットした設定が作り直したものと 1 バイトでも違えば、crate のテスト(`crates/aero-themes/tests/committed.rs`。CI の `cargo test --workspace`)が失敗する。設定を面へ配る型(複写と pin。ADR-1685)は変えない。

設定の鍵は、色が `<テーマ>-<役割>`。形・余白・書体・文字は、接頭辞なしが既定のテーマ(Daylight)で、ほかのテーマは `<テーマ>-<役割>`(どのテーマも全役割を持つ)。動きは接頭辞なしの 1 組だけ。

本命: Style Dictionary(計画時点の本命。トークン合成の既製規則を持つ)
対抗馬: workspace の Rust crate(上書き規則を自前で実装する。既製の合成規則が必要かの軸で比較した)
既存手段: crates/aero-themes/Cargo.toml — 自前 — 却下: Style Dictionary(固定した nixpkgs に無く、npm の依存 82 個を lockfile で持ち込むことになる。Figma は変数をファイルへ書き出せず、読み取り対象の JSON が存在しない。上書きの合成は写像の重ね合わせで足りる)
先行例: docs/adr/872-pipeline-map.md(manifest から図を生成し、コミット済みの生成物との差分を CI で検査する型。取得 2026-12-11)
差分: 一致
実測(2026-12-11): `nix eval` で、flake が固定した nixpkgs に `style-dictionary` の属性がないことを確かめた。`npm install style-dictionary` は 82 個のパッケージを導入した。
軸: 還元 — 合成は「継ぐ先の値に、変える値を重ねる」だけで行い、既製の変換・書式の仕組みは使わない。依存ツリーを増やさない。

### D5: 派生テーマの定義は、継ぐ先からの差分そのものにする

`<接頭辞>.json` は、継承元(`core.json` の一覧の `extends`)から変更する値のみを持つ。Night・Blueprint・Editorial は Daylight を、Abyss は Night を、Blueprint Night は Blueprint を継承する。継承元と同じ値を記述したファイルや、中心にない役割を追加したファイルは、読み込み時に拒否される。

先行例: 別のリポジトリの差分台帳(Aero と Technical Blueprint の差分 81 件を、2 つの完全な設定から事後に機械比較したもの。2026-12-11 に確認)
差分: 異なる — 事後に差分を計算して台帳化するのではなく、差分を入力として完全な設定を生成する。差分台帳と設定の食い違いを防ぐ。
軸: 表現不可能 — 差分が唯一の入力であり、完全な設定は生成物である(単一正本 > 複写+同期)。

## 個別の値の裁定(2026-12-11)

| 項目 | 裁定 |
|---|---|
| 役割 `background-deep`(Abyss だけが持っていた) | 中心の役割に入れる。ほかのテーマの値は `background` と同じ |
| 動き | 中心の値にそろえる(Blueprint の 200ms を 220ms に) |
| Abyss の未定義だった色 16 個 | 9 個を元の設計(Stitch の設計系)の値で埋め、7 個は Night と同じ値。コントラスト不足だった `on-primary-container`(1.68:1)は 4.58:1 になった |
| Abyss が変える軸 | 色と表現だけ |
| Blueprint(明・暗) | 色・形・書体・文字の階段を、派生として保つ |
| Editorial の色 | 中心(Daylight)へ寄せる。変えるのは形・密度・書体 |
| Editorial の未定義だった値 | 角丸 2/4/6/8/12、`section` 48、`title` は Noto Sans、和文の予備に Noto Sans JP、`title-lg` の行間 28 |
| Editorial の暗い対 | 作らない |
| 元の設計にあって役割にない値 | 捨てる |

文字と背景の組み合わせのコントラスト比(6 テーマ × 37 組)は、反映後、4.5:1 未満が 0 組となった。

## Alternatives considered

- **JSON を正本にして、Figma へ取り込む(逆向き)**: 再抽出が成立しなかったときの代替案として用意した。D3 の実測で読み出しが成立したため採用しない。見た目の正本は Figma のままとする(ADR-1907 D3)。
- **一致検査を nix の derivation にする**(計画時点の案): crate のテストは、すでに CI の Rust ジョブがリポジトリのツリーを巡回して実行している。derivation にすると、release パッケージを別のジョブが再度作成することになる(`.github/workflows/ci.yml` の Rust ジョブの注記)。
- **色の原始値(階調)を作る**: 現行の値は階調に基づいておらず(Material の役割ごとの値)、階調を新設すると値を独自に作ることになる。原始値は、尺度(角丸・余白・書体・時間)に限定した。

## Consequences

- 設定のキーが変わる(`light-` → `daylight-`、`dark-` → `night-`、`ps2-` → `abyss-`、接頭辞なしの 3 色の廃止)。設定を複製してバージョンを固定している箇所は、バージョン更新時に書き換える。
- Figma の太さ(600)は、Space Grotesk と Noto Sans JP に SemiBold の静的フォントがなく、テキストスタイルでは Bold で代用している。値は変数(`type/*/weight`)が持つ。
- テーマの追加・削除・名前変更を行うときは、先に `core.json` の一覧を修正する(一覧と Figma のモードが一致しないエクスポートは、取り込み時に拒否される)。
- Figma のファイル名変更とライブラリの公開は、MCP に対応するインターフェースがなく(Plugin API に `publishLibraryAsync` はなく、ファイル名は `figma.root.name` から取得できない)、GUI 上での操作となる。

## 執行点

- `crates/aero-themes/src/lib.rs`
- `crates/aero-themes/src/main.rs`
- `crates/aero-themes/tests/committed.rs`
- `config/web/themes/core.json`
- `config/web/themes/night.json`
- `config/web/themes/abyss.json`
- `config/web/themes/blueprint.json`
- `config/web/themes/blueprint-night.json`
- `config/web/themes/editorial.json`
- `config/web/themes/figma-export.js`
- `config/web/aero.tailwind.config.cjs`

## Verification

- `cargo test -p aero-themes` が通る(コミット済みの設定が、トークンから再生成したものと一致する)。
- `cargo run -p aero-themes -- canon` の出力が、Figma で `figma-export.js` を実行した結果と一致する(2026-12-11: `lines=159 length=12579 fnv1a=3660976798`)。
- `nix build .#checks.x86_64-linux.aero-css` が通る(面の CSS が、新しい設定から再生成したものと一致する)。
