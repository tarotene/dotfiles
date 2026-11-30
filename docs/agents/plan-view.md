# plan-view — プランを HTML にして Chrome の専用ウィンドウへ送る

Plan モードから抜けるとき、プランは端末内のプレーンテキストとして読まされる。この
リポジトリのプランは 1 万字前後(`~/.claude/plans/` の実測で 161 本、最大 3 万字)あり、
`copilot-plan-review` gate が deny するたび書き直された版を読み直すことになる。長文を
未レンダリングのまま端末で読むのが苦痛だという、体験そのものの問題への対処である。

| 部品 | 役割 |
|------|------|
| `crates/plan-view` | hook / CLI を兼ねる 1 本(旧 `--selftest` のケースは `tests/cli.rs`) |
| `config/claude/assets/plan-view.css` | plan-view 固有の見た目(共通基準の役割を参照する)。pandoc の `--include-in-header` に `<style>` で包んで渡される |
| `config/web/variables.css`・`components.css` | 共通基準の原色・役割・部品。**バイナリが `include_str!` で埋め込む**(複写しない。下の「共通基準と印刷」) |
| `config/web/behavior.js` | 共通基準の振る舞い(ショートカットのキーは `pageBehavior.keyguard`)。バイナリが `include_str!` で埋め込む |
| `crates/plan-view/assets/plan-view.js` | ページ内の振る舞い(印刷・コピー・目次・キー)。バイナリが `include_str!` で埋め込む |
| `crates/plan-view/src/summary.rs` | 冒頭の要約・本人の番・対応表・設計判断のカード(下の「構造化」) |
| `crates/plan-view/src/versions.rs`・`diff.rs` | 版の記録と、前の版との差分(下の「版の記録と、前の版との差分」) |
| `crates/plan-view/src/figures.rs` | 図(d2)・画面のモック・ローカルの画像の置き換えと、段の連鎖図(下の「図・画面のモック・画像」) |
| `crates/plan-view/src/serve.rs`・`decide.rs` | ブラウザでの承認: 手元の待受け(`--serve`)と、`PermissionRequest` の hook(`--decide`)(下の「ブラウザでの承認」) |
| `config/claude/commands/plan-view.md` | `/plan-view`(執筆中のプランを手動で開く) |
| `~/.local/bin/plan-view` | hook を持たないエージェント・素のシェルからの入口 |

配備は `home/modules/agents.nix`(スクリプトと CSS は `home.file`、`settings.json` への
登録は activation 時の冪等 jq マージ)。変換器は `home/modules/packages.nix` の
`pandoc`。全ホスト共通。

## LLM を呼ばない

**構造の再解釈はしない。** 入力の Markdown を 1:1 で HTML に変換するだけである。フェーズや
依存関係を図やカードに再構成する案(プラン本文を LLM に読ませて毎回 HTML を生成する)
は採らなかった。痛みの本体は「未レンダリングであること」であって「構造が見えない
こと」ではなく、毎回のトークンコストと待ち時間に見合わない。

結果として、この hook は決定論的で、ゼロトークンで、ExitPlanMode のたび必ず動く。

## なぜ plan-review gate と独立なのか

`copilot-plan-review` gate と同じ `PreToolUse` / `ExitPlanMode` matcher に、**別エントリ
として**登録する。Claude Code は同一 matcher の hook を並列に走らせるので、plan-view は
review(最大 300 秒、deny あり)の結果を待たずにウィンドウを開く。

つまり **deny されて書き直されるプランも描画される**。それを承知で独立を選んだ:

- gate の pass 経路の末尾から呼ぶ案は、既存 hook に責務が増え、fail-open 経路(copilot
  不在・skip・タイムアウト・上限到達・スキーマ不適合)の各々に呼び出しを入れ忘れる
  リスクを背負う。表示という無害な機能のために、gate の縮退経路を全部見直すのは筋が
  悪い。
- 独立していれば、review が壊れていても skip されていても必ず描画される。
- 承認の待受けを使えるとき(既定)は、deny されて出し直された版も、**同じ窓が更新される**(窓は増えない。下の「ブラウザでの承認」の
  「窓を増やさない」)。待受けを使わないとき(`PLAN_VIEW_SERVE=0`・起動失敗時)は、毎回新しい窓が開き、途中の版を見てしまった場合は閉じるだけで済む。

## 承認フローに干渉しない

**`PreToolUse` の plan-view(表示)は、成否に関わらず stdout に何も出さず `exit 0`** する。これが
不変条件であり、`tests/cli.rs` が全経路で守っている。

`PreToolUse` hook が stdout に JSON を出すと `permissionDecision` として解釈される。
表示するだけの plan-view は、承認を許可も拒否もしてはならない。プラン本文が
取得できない / pandoc がない / 画面がない、いずれの場合も黙って何もしない。

承認の判断を返すのは、別のイベント(`PermissionRequest`)の別の入口(`plan-view --decide`)だけである。
そこでも、**出力を返すのは本人がページのボタンを押したときだけ**で、待受けがない・端末で先に決めた・
時間切れ・逃げ道・入力が読めない、のどれでも何も出さずに `exit 0` し、通常の承認の確認へ落ちる
(下の「ブラウザでの承認」)。

エスケープハッチは 2 系統(ADR-0005 の binary-existence gating と同じ流儀で、認証情報
ではなく存在だけを見る):

```
touch ~/.claude/plan-views/skip     # 恒久的に止める
SKIP_PLAN_VIEW=1 claude             # このセッションだけ止める
```

`skip` は保持期限の掃除から除外する。消えると無効化が黙って解除されるため。
なお **CLI 経路(`plan-view` / `/plan-view`)はハッチを見ない** — ハッチは
ExitPlanMode の自動発火だけを止める。

## ブラウザは非同期で起動しなければならない

`PreToolUse` hook は同期実行である。ブラウザを前景で起動すると、既存 Chrome プロセスが
ないホストでは Chrome 本体が hook を掴んだまま居座り、**承認ダイアログが出ない**。

```bash
setsid "$BROWSER_BIN" --app="$url" --window-size="$WINDOW_SIZE" \
  >/dev/null 2>&1 </dev/null &
disown
```

`setsid` がない環境では `&` + `disown` にフォールバックする。検証項目 9(実際に Plan モードを抜けて
「ウィンドウが開き、かつ承認ダイアログも出る」)はこの罠の回帰テストである。

## なぜ `--app` の専用ウィンドウなのか

`--app=file://...` はタブバーも URL バーもないウィンドウを開く。通常タブにすると、この環境では
Chrome の既存ウィンドウにプランのタブが積み上がっていく(Chrome は同一 `file://` URL の既存
タブを再利用しない)。専用ウィンドウなら普段のブラウザウィンドウを汚さず、読み終わったら `Ctrl+W`
で閉じるだけで済む。

「1 セッション 1 ウィンドウに集約して `meta refresh` で追従」案は当初採用しなかった。ユーザーがその
ウィンドウを閉じたあとにマーカーが残り、再オープンされずに以降見えなくなる縮退の懸念があり、
状態を持たず毎回新規に開くほうが確実だと判断したためである。この判断は、承認の待受けを使う場合について改めた(下の「ブラウザでの承認」の
「窓を増やさない」。ADR-1794 Amendment 2)。窓が開いているかを**ページの読み取りと終了時の合図(`bye`)で待受けが把握する**ため、
閉じたあとに見えなくなる縮退は起きない。出し直しのたびに窓が増え、古い窓が行き場のないまま残る問題のほうが実際には煩わしかった。

実測(2026-11-30、Chrome の専用プロファイルとデバッグポートで計測): `--app=<URL>` は、**すでに同じ URL の窓が開いていても新しい窓を開く**
(再利用も前面化もしない)。窓を増やさないためには、開いている窓に URL を渡さず、ページ自身で更新するしかない。

`~/.nix-profile/bin/google-chrome` は既に nixGL ラップ済み(`home/modules/desktop.nix`、
ADR-0006)なので、`xdg-open` を経由せず直叩きしても GL は壊れない。

## なぜ pandoc なのか

`--standalone` 一発で、シンタックスハイライト(skylighting)・表・脚注・リストまで
JS ゼロで出力される。軽量な `cmark-gfm` はトークン単位のハイライトを出せず、ブラウザ側で
`marked.js` + `highlight.js` を同梱する案は JS アセットの同梱と `file://` での動作保証を
抱え込む。

`--embed-resources` は使っていない。CSS を `<style>` に包んで `--include-in-header` で
渡せば単一ファイルになり、pandoc のバージョン差(2.x の `--self-contained` との
フラグ名の違い)に影響されない。

## 共通基準と印刷

### 見た目の正本は `config/web`(単一正本)

色と寸法は、共通基準(ADR-1677・ADR-1685)の役割(`--bg`・`--surface`・`--text`・`--text-muted`・
`--border-subtle`・`--accent-text` など)を参照し、`plan-view.css` は独自の配色を持たない。
`variables.css`(原色と役割。明暗は `light-dark()`)と `components.css`(ボタン・状態の表示)は、
バイナリが `include_str!` で埋め込み、style 要素の中で `plan-view.css` の前に並べる。ほかの面のように
複写して pin しないのは、この面の配備物がバイナリ 1 本と CSS 1 枚で、正本をそのまま読めるため。Nix の
ビルドでも読めるよう、`flake.nix` の crane の `src` の絞り込みに例外を置いた(`calendar-handshake-reminder` と同じ型)。
`PLAN_VIEW_CSS`(CSS の差し替え)が差し替えるのは `plan-view.css` だけで、共通基準は常に入る。

pandoc の組み込み CSS との差が出る所は 1 つ: タスクリスト(`ul.task-list`)のチェック欄に、組み込みが
`margin-left: -1.6em` を付ける。この表示は箇条書きの記号を持たないので、欄が紙の余白の外へはみ出して欠けた
(段1 の実測)。`plan-view.css` が `margin: 0 0.5em 0 0` で打ち消す。

### 印刷(紙で読んで書き込む / 検証のチェックリスト)

- `@media print` は、紙を明色に固定する(ダークの設定の機体でも白地・黒字)。A4・余白 14mm、本文の幅を
  135mm に絞って、右に約 45mm の書き込みの余白を残す。ページ番号は `@page` の `@bottom-center`
  (Chrome 131 以降で効く。155 で確認)。
- `段` + 数字で始まる `h2` は、新しいページから始める(ページ内の JS が付与するクラス `h2.plan-stage`。以前は `h2[id^="段"]` の
  前方一致だったため、`段の構成` のような段以外の見出しにも改ページが入っていた)。コード・引用は、ページの途中で分割しない
  (表は、行単位で分割する)。外部リンクは、遷移先を括弧書きで添える。
- 「検証のチェックリストだけ印刷」: 見出しに `検証`・`本人の番`・`本人の作業` を含む `## ` の節の、**行頭の項目だけ**
  (`- `・`* `・`1. `。入れ子・続きの行・表・フェンスの中は取らない)を、チェック欄つきの 1 枚にする。Rust(`print_checklist_block`)が
  Markdown の末尾に `<section class="print-checklist">` として足し、画面には出さない。ボタンは、`html[data-print="checklist"]`
  を付けて `window.print()` を呼び、`afterprint` で外す。プランに該当の節がなければ、ボタンも出さない。
- **要約枠の印刷(2026-11-30 に、実 Chrome の PDF で 4 点の崩れを確認して修正)**: 構造化(下の節)の部品は、
  印刷の確認後に追加したため、紙面では次のように崩れていた。修正内容と確認方法は次のとおりである。
  | 崩れ | 直し |
  |---|---|
  | 段の連鎖の図が右端で切れ、横スクロールバーまで印刷される(画面用の `overflow-x: auto` と `max-width: none` が印刷に残る) | 紙では枠の `overflow` を外し、`img` を `max-width: 100%; height: auto` に変更する(紙幅に合わせて縮める) |
  | 「要求と段の対応」 が見出し 1 行だけになり、表が印刷されない(閉じた `details` の中身は印刷されない) | ページ内の JS が、`beforeprint` で閉じた `details` を開き、`afterprint` で戻す(ボタン操作でも Ctrl+P でも発火する)。表は行単位で分割する(`tr { break-inside: avoid }`) |
  | 枠(`.plan-matrix` など)がページ下部で分割されて大きな空白が生じる。`▸`・`▾` の記号が残る | 紙では枠線・余白・記号を外し、中身を流し込む。見出しは次の行から離さない(`break-after: avoid`) |
  | `段の構成` のような、段以外の `段` 始まりの見出しでも改ページが入る(`h2[id^="段"]` は前方一致) | JS が `段` + 数字の見出しだけにクラス `plan-stage` を付与し、`h2.plan-stage` で改ページする |
  差分の行(`+`・`-`)は、ページをまたいで流し込む(`pre` の `break-inside: avoid` により、長い差分が次ページへ送られるのを防ぐ)。
- 既知の限界: 紙の各ページの上に題名・日時を繰り返すことはできない(CSS の余白ボックスは、文書の見出しを
  `string()` で引けない)。題名と日時は 1 ページ目の h1 とメタ行にある。自動リンク(本文が URL そのもの)は、行き先が 2 回出る。

### コピー(プラン全文・節・コードブロック)

プランの Markdown は、文書の末尾の `<script type="application/json" id="plan-source">` に文字列として入れる。`<` を
`<` にするので、本文に `</script>` や `<!--` があっても script 要素は閉じない(`tests/cli.rs`)。ページ内の JS が、
(1)「Markdown をコピー」、(2) 各 `h2` の直下の「この節をコピー」(原文の `## ` の数と DOM の `h2` の数が合わないときは足さない)、
(3) コードブロックごとの「コピー」を作る。JS は、HTML を文字列で組まず、スタイルを属性で書かず、外部の URL を持たない
(`config/web/behavior.js` と同じ流儀。`embedded_assets_cannot_break_out_of_their_elements` が検査する)。末尾が閉じていない
フェンスのプランは、足す HTML がコードに取り込まれないよう、同じ記号でフェンスを閉じてから足す。

## 構造化(冒頭の要約・本人の番・対応表・設計判断のカード)

プランの定型(要求インベントリ・先行例との対比・段・本人の番)を読み取って、本文の**上**に並べ直す。元の節は、そのまま下に残る
(読み取れなかったものは、黙って出さない。本文の行は書き換えない。LLM は呼ばない)。

| 部品 | 中身 | 読む節 |
|---|---|---|
| 要約 | 段の数・要求の処分の内訳(段に割当・棄却や参照のみ・未記載)・設計判断の数・戻せないものの有無と該当の Dn・本人の番の件数 | 全部 |
| 本人の番 | 節の行頭の項目。中身は Markdown として描かれる(`code`・リンク)。節がなければ「なし(`## 本人の番` の節がありません)」と出す(「本人の番がない」とは言わない) | `## 本人の番` |
| 要求と段の対応 | `<details>`(閉)。要求ごとに、実装する段へ印(`段1〜3`・`段1・2` を展開)。段の一覧にない番号・棄却タグ・未記載は「その他」の列 | `## 要求インベントリ`、段の見出しと項目 |
| 設計判断のカード | `<details open>`(閉じられる)。軸・戻せないもののバッジ、本命と対抗馬の横並び、先行例の有無。長い文は切る(全文は本文) | `## 先行例との対比` |
| 目次・現在位置 | 幅 1280px 以上で、左に固定(`h2` の一覧)。画面の上の 3 分の 1 に入った節に、黄色の印(`aria-current="location"`) | `h2` |
| キー | `j`・`]` で次の節、`k`・`[` で前の節。共通基準の `pageBehavior.keyguard`(ボタンの Enter・Space などを奪わない) | — |

- **読み取りは `agent_session::outline`**(`crates/agent-session/src/outline.rs`)。`plan-scope-gate`・`plan-precedent-gate` も同じ節を
  読むが、gate は書式の欠けを deny するために**厳しく**読み、ここは見せるために**寛容に**読む(読めない行は飛ばす)。向きが違うので、
  この段では gate の抽出を共有に寄せていない。寄せるなら、`plan-scope-gate/tests/cmd/*.toml` のメッセージのバイト一致を守ったまま、
  gate 側が `outline` を呼ぶ形にする(別の変更)。plan-view が gate の crate に直接依存しないのは、`repo-structure-check` の依存規則
  (機能 crate は他の機能 crate に依存しない。ライブラリへ寄せる)に従うため。
- **生成する HTML に `h1`〜`h6` を使わない。** ページ内の JS が、本文の `h2` の数と原文の `## ` の数を突き合わせて、節ごとのコピーの
  ボタンを足す(合わないときは足さない)。ラベルは `<p class="plan-block-title">` で書く。
- **HTML のブロックの中に空行を入れない**(commonmark は、空行で HTML ブロックを閉じ、続きを Markdown として読む)。例外の
  `<aside class="plan-turn">` は、中の項目を Markdown として描かせるために、空行で挟む。最後のブロックの後ろには空行を 1 つ置く
  (置かないと、h1 の直後の `## ` の行が HTML ブロックの続きに飲み込まれる。`tests/cli.rs` が検査する)。
- 書き手側の規約: 本人の操作・判断が要る項目は `## 本人の番` の節に書く(`requirements-inventory` スキル §8)。書かれなければ、枠に出ない。
- 実測した見た目の不具合(2026-11-30): pandoc の組み込み CSS は `header` に `margin-bottom: 4em; text-align: center` を付ける(題名ブロック用)
  ので、カードの `header` を打ち消した。長い英字の語が、カードの本命・対抗馬の列の片方を押し広げたので、`minmax(0, 1fr)` と
  `overflow-wrap: anywhere` にした。幅 390px で、行内コード(`white-space: nowrap`)が 508px になって横スクロールが出たので、
  狭い画面では折り返す(共通基準 C4)。

## 版の記録と、前の版との差分

同じセッションで、プランは何度も出し直される(`copilot-plan-review` などの gate が deny するたび、直した版を読み直す。2026-11-30 の
実測で、生成物 216 個のうち、同じセッションで 2 回以上出したのが 28%、最大 6 版)。出し直された版は、**前の版との差分**から読む。

- **記録**: `<view_dir>/versions/<key>/<n>.md`(`n` は 1 から。ディレクトリ 0700・ファイル 0600)。hook はセッション ID、CLI は
  ファイルのパス(基本名と、パスの FNV-1a の印)を key にする(同じファイルを編集しながら `/plan-view` を繰り返す使い方でも、差分が出る)。
  標準入力(`-`)は同じものを指す印がないので、記録しない。直前の版と同じ内容なら、新しい版にしない。1 つの key に 20 版まで
  (超えたら古いほうから消す)。保持期限は HTML と同じ(`PLAN_VIEW_RETENTION_DAYS`。key ごとに、最後の更新で見る)。記録に失敗しても、
  プランは描く(差分が出ないだけ)。PreToolUse で記録するので、**gate が deny した版も記録される**(差分は「提出の順」で、承認とは関係がない)。
- **差分**: 節(`## `)の単位で、追加・削除・変更を数え、変更した節は行単位(`similar`。Myers 法。前後 1 行の文脈、1 節 120 行まで)で出す。
  節は見出しの文(飾りと空白を落とす)で突き合わせ、同じ見出しが複数あるときは出てきた順に組にする。節の末尾の空行だけの違いは、
  変更に数えない。最初の `## ` より前(題名・メタ行)は比べない。見出しを書き換えると、追加と削除になる。節の並べ替えは検出しない。
- **ページ**: 操作の行のすぐ下に、`<details open>` で「前の版との差分(vN → vM: 変更 a 節・追加 b 節・削除 c 節)」。
  「比べる版」の選択で、前の版(新しいほうから 6 つまで)との差分に切り替える。変更・追加した節の見出しには、選んだ版との差分の印
  (「変更(v1 から)」など)が付く。行頭の `+`・`-` が、色に頼らない手がかりになる(印刷では、色を灰色にする)。選択肢の保存時刻は、
  ページ内の JS が端末の時刻にする(Rust は時刻の書式を持たない)。見出しの突き合わせの規則は、Rust の `diff::norm_title` と
  JS の `normTitle` で同じにしてある(片方だけ直すと、印が付かなくなる)。
- **採用した依存**: `similar`(行の差分)。一次の確認(2026-11-30、`gh api`): アーカイブされていない・Apache-2.0・最終 push 2026-10-24・
  README に保守終了の表示は 0 件。`Cargo.lock` には、別の crate の依存として既に 3.2.0 がある(上げていない)。
  自前の行単位の LCS(依存を足さない案。プランは数百行で足りる)は、採らなかった: 行の差分は解かれた問題で、保守されている
  実装があるので、既存手段を使う(共有 AGENTS.md「道具を新設する前に既存手段を問う」)。

## 図・画面のモック・画像

プランの中の次の 3 つを、ページに描ける形に置き換える(`crates/plan-view/src/figures.rs`)。**判断の根拠になるものだけ**を書かせる
(過去 155 本のプランで、図は 0 本・画像は 2 本。書き手側の規約は `diagramming` スキル §4)。

| 書き方 | 描かれるもの |
|---|---|
| ```` ```d2 ```` のフェンス | `d2` で SVG にして、`<img src="data:image/svg+xml;base64,…">` で埋め込む。元のソースは、図の下の `<details>`(図の代替の文字) |
| ```` ```html mock ```` のフェンス | `sandbox` つきの `iframe`(スクリプトなし)。共通基準の CSS を当てる。CSP `default-src 'none'` で、外への通信を止める。**`html` だけのフェンスは、コードのまま** |
| `![alt](パス)` のローカルの画像 | `data:` の URI にして埋め込む。許した場所の下の実ファイルだけ |
| (自動)段の見出し | 段の連鎖図(左から右。2 段以上あるとき。要約の枠の次に `<details open>`) |

- **SVG を画像として読み込ませる(インラインで入れない)**: 図の中のスクリプトを動かさないため。`crates/show-image` が SVG を文書として直接開かず
  PNG にするのと同じ理由(MDN "SVG as an image")。`d2` の SVG は、`viewBox` から読んだ大きさを `img` の `width`・`height` に付ける
  (`d2` の SVG は固有の大きさを持たず、ブラウザが 300px の既定にするため。CSS の `max-width: 100%` で、狭い画面では縮む)。
- **描けなかったとき**: `d2` がない・構文の誤り(`d2` の `err:` の 1 行を出す)・時間切れのときは、`<p class="plan-figure-error">図を描けませんでした: …</p>` を
  フェンスの直前に出し、**フェンスはそのまま残す**(ページの残りは描かれる)。`d2` の呼び出しは、1 ページ全体で 8 秒の予算(hook の待ち時間を食い尽くさない)。
  `d2` は `PLAN_VIEW_D2` で替えられる(テストは、偽の `d2` を指す)。
- **画像を埋め込んでよい場所**: プランのファイルのあるディレクトリ(hook は `planFilePath` の親。`plan` だけのときはなし)・cwd・
  `/tmp/claude-<uid>`(エージェントの scratchpad)。**正規化(`canonicalize`)してから照合する**(`..` と、外を指すシンボリックリンクを通さない)。
  拡張子は png・jpg・jpeg・gif・webp・svg、5MB まで。それ以外(許した場所の外・URL・存在しない)は、そのまま残す。コードスパンと、
  フェンスの中の `![…](…)` は触らない。
- **置き換えるのは Markdown の本文だけ**: 要約・チェックリスト・差分・コピーの原文は、置き換える前のプランから作る(コピーしたものに
  `data:` の巨大な文字列が入らない)。生成する HTML には、空行と `h1`〜`h6` を入れない(構造化の節と同じ規則)。ソースの改行は `&#10;` にする。
- 実測(2026-11-30): `d2` v0.7.1 は `d2 --theme 0 --dark-theme 200 --pad 16 - -`(標準入出力)で SVG を作り(約 70ms)、構文の誤りは
  stderr に `err: -:1:1: …` と出る。`<img>` に読み込んだ SVG は、OS の明暗に追従する(`--dark-theme`)。
  モックの `iframe` は、全ページ撮影では描画前に撮れて空に見えることがある(DOM と、要素の撮影では中身がある)。

## フィードバックの文の組み立て(注釈と差し戻し。コピーするだけで、送信しない)

プランを読んだ結果を、端末の差し戻しの欄に貼る**1 つの文**にまとめる。ブラウザからは、承認も差し戻しも**送らない**(承認は端末で行う。
ブラウザで承認まで行う案は、事前確認 S0 の結果を待つ。計画の D2)。

- **設計判断ごとの裁定**: 各カードに、OK・NG・保留のラジオと、メモの欄。**初めは、どれも選ばない**(未決を OK にしない)。
- **文へのメモ**: 本文の文を選ぶと、画面の上(固定の操作の行)の「選んだ文にメモ」が有効になる。押すと、引用つきのメモの行が、
  フィードバックの枠に足される。ボタンを押すと選択が消える環境があるので、直前の選択を覚えておく(枠・操作の行・目次・カードの中の選択は、
  数えない)。
- **全体のメモ**: 枠の中の入力欄。
- **組み立て**: 「文を組み立ててコピー」で、次の形の文を作り、クリップボードに書き、枠の中にも出す(見て、直してから貼れるように)。
  何も入力がなければ、組み立てずに、その旨を出す。

```
プランへのフィードバック: <プランの題>

設計判断
- OK: D1・D3                ← メモのない OK は、1 行にまとめる
- D2: NG — <メモ>
- D5: 保留 — <メモ>

文へのメモ
- 「<引用(80 文字まで)>」 — <メモ>

全体
<全体のメモ>
```

- **保存**: 入力のたびに、`localStorage`(キーは `plan-view-review:<ページのパス>`)へ保存し、同じページを開き直すと戻る。読み書きできない環境
  (プライベートウィンドウなど)では、黙って保存なしで動く。保存した値は信用せず、設計判断の ID は `D` と数字だけを受ける(セレクタに入れるため)。
  新しい版のプランは別のファイルなので、前の版の入力は引き継がない(引き継ぐと、直した後の版に、古い裁定が残る)。
- **操作の行は固定**(`position: sticky`)。長いプランの途中でも、印刷・コピー・メモ・フィードバックの枠へ、手が届く。
- 生成元は、`summary.rs` の `review_fieldset`(カードの入力欄)と `review_panel`(枠)。組み立ては、ページ内の JS(`buildFeedback`)。
  共通基準の要件に合わせた: 入力欄の文字は 16px 以上(C17)、操作部は 24px 以上(C3)、確認のダイアログを使わない(F4)。

## ブラウザでの承認(段6)

プランのページに「承認する」「差し戻す」のボタンを置き、端末の承認の確認を、ブラウザで済ませられるようにした
(ADR「ブラウザでの承認」。以前の「スコープ外: ブラウザ側での承認 — hook は人間の入力を待てない」を、実測で覆した)。
端末の承認の確認は、そのまま使える(どちらで決めてもよい)。

```
PreToolUse(ExitPlanMode)         plan-view          版を記録 → 同じセッションの待受けに新しい版を渡す(なければ plan-view --serve を切り離して起動)→ 窓がなければ開く(stdout は空)
PreToolUse(ExitPlanMode)         各 gate            並列。deny があれば差し戻し(直した版が出ると、同じ待受け・同じ窓が、新しい版に更新される)
PermissionRequest(ExitPlanMode)  plan-view --decide  gate を全部通ったあとだけ発火。待受けに「待っている」と伝え、本人の決定を待つ
```

### 経路を `PermissionRequest` にした理由と、S0 の実測

`PreToolUse` が `allow` を返す案は採らない: 同じイベントの hook は並列で、全部が終わるまで結果が返らない
(公式文書「matching hooks run in parallel」「deny > defer > ask > allow」)ので、本人の判断を待つ間、gate の deny が止まる。
`PermissionRequest` は gate を通ったあとにしか発火しない。公式文書が書いていない点は、使い捨ての settings で
**実際に Plan モードを抜けて**確かめた(Claude Code 2.1.322、2026-11-30、5 つの試行):

| 問い | 結果 |
|---|---|
| `allow` + `updatedInput`(`tool_input` をそのまま)で承認になるか | **承認になり、確認は出ない**。`updatedInput` は ExitPlanMode では必須 |
| 承認後のモードは選べるか | `updatedPermissions` の `setMode`(`destination: session`)で、`default`・`acceptEdits` が効く。開始が default の session では、`default` は `setMode` なしと同じ結果(**開始が auto の session では違う。下の追加の実測**) |
| `deny` + `message` | **Claude に message が届き、plan mode に残って**、直して出し直す |
| hook が待っている間、端末の確認は | **並行して出ている**。端末で先に決めると、hook は止められる(出力は読まれない)。確認が出ているところへ `allow` を返すと、確認は消えて承認される |
| 切り離した待受けは、hook の終了のあとも生きるか | 通常終了では生きる。**止められた hook の子は残らない**(だから、待受けは hook の子にせず、PreToolUse が切り離して起動する) |

#### 追加の実測: `auto`(2026-11-30、Claude Code 2.1.322、対話の TUI を疑似端末で動かした 4 回)

方法: 使い捨ての settings(`--setting-sources local --settings <使い捨て>`、MCP と skill は無効)に、`PermissionRequest`(ExitPlanMode)で
`allow` + `updatedInput` + `setMode` を返す hook と、`PreToolUse` でそのときの `permission_mode` を記録する hook を置き、承認の直後に
Bash を 1 回呼び出させて、記録された `permission_mode` を読んだ。`claude -p` では ExitPlanMode が提供されないため(承認を受ける側が存在しない。
公式文書の「Tools that require user interaction」どおり)、対話の TUI を使った。

| 開始のモード・モデル | hook が返した `setMode` | 承認の直後の `permission_mode` |
|---|---|---|
| plan・Haiku 5.5(auto 対応) | `auto` | **`auto`**(効く) |
| auto から Plan に入る・Haiku 5.5 | なし | **`auto`**(Plan に入る前のモードに戻る) |
| auto から Plan に入る・Haiku 5.5 | `default` | **`default`**(開始のモードを上書きできる) |
| plan・Sonnet 4.5(**auto 非対応**。画面に「auto mode unavailable for this model」) | `auto` | **`auto`**(非対応でも効いてしまう。状態表示も「auto mode on」) |

読み取れること:

- `auto` は hook から選べる。ページに「自動モード(auto)で進める」を追加した。
- **`setMode` を返さないのは、「確認しながら進める」ではなく「Plan に入る前のモードに戻る」**。以前のページは、前者のラベルを`setMode`
  なしの選択肢に付けていた(開始が default の session では同じ結果だったため、気づかなかった)。開始が auto の session でそのボタンを
  押すと、auto のまま進む。ページでは、「Plan に入る前のモードで進める」(初期選択。`setMode` なし)と「確認しながら進める」(`setMode: default`)を分けた。
- **auto に対応しないモデルでも、hook の `setMode: auto` は効いてしまう**(端末の承認の確認は、その場合、この選択肢を出さない)。ページは、
  注意書きで、対応するモデルで選ぶよう添える。hook はモデルを知らない(`PermissionRequest` の入力にない。確認していない)ので、
  選択肢を隠せない。非対応のモデルで auto になったときに、分類器(auto の安全装置)が動くかは、確かめていない(未確認)。
- 管理設定の `permissions.disableAutoMode` が hook の `setMode: auto` を抑止するかは未確認である(この機体にその設定がない)。

### 設計

- **待受け(`--serve`)は、セッションごとに 1 つ、PreToolUse の plan-view が切り離して起動する**。同じセッションで出し直されたときは、
  新しい待受けを立てず、生存中の待受けに新しい版を渡す(`POST /replace`。下の「窓を増やさない」)。決定後も窓が開いている間は常駐し、
  窓が閉じて猶予(8 秒)が過ぎるか、30 分の無操作・20 時間の寿命上限に達した時点で自動終了する。
- ページは `http://127.0.0.1:<port>/<合言葉>/` で配信する。ページの JS が 1 秒ごと(決定後は 3 秒ごと)に `/state` を読み込み、段階に応じた文を表示する:
  `checking`(gate の結果待ち。ボタンは無効)→ `awaiting`(hook が待機中。承認可能)→ `decided`(ブラウザで決定済み)。
  他の終了状態として `terminal`(端末で先行決定または時間切れ)と `superseded`(`supersede` で終了)がある。
- **hook の不在は、長い待ち(`/wait`)の途切れで見張る**: hook は 3 秒ごとに `/wait` を呼び直し、8 秒呼ばれなければ `terminal` にする。
- 承認後のモードは、ページのラジオボタン(「Plan に入る前のモードで進める」(初期設定。`setMode` なし)・「確認しながら進める」(`default`)・
  「編集を自動で許可する」(`acceptEdits`)・「自動モード(auto)で進める」(`auto`))で選ぶ。差し戻しの message には、
  「フィードバックの文の組み立て」の文をそのまま使う。**差し戻しで文が空のときは `deny` を返さず、ページが「差し戻す理由を書いて」と案内する**
  (理由のない差し戻しでは Claude に何も伝わらない)。
- `file://` で開いたページ(逃げ道・待受けの起動に失敗したとき)には、承認の枠は出ない。

### 窓を増やさない(出し直しても、同じ窓が更新される)

出し直しのたびに新しい窓を開くと、前の窓が行き先のない古い窓として残り、窓がいくつも増えていた(特にブラウザで差し戻したあとは、前の待受けが
8 秒で終了するため、修正版が出るまで古い窓だけが残った)。現在は次のように動作する(ADR-1794 Amendment 2)。

- **窓の有無は、待受けが知る**: ページが `/state` を最後に読んだ時刻(75 秒以内なら「開いている」。見えない窓のタイマーは、ブラウザに間隔を
  延ばされる(最大で 1 分ごと)ので、余裕を持たせた)と、ページが閉じられるときの `bye`(`pagehide` の `sendBeacon`)で決める。閉じたら、読み取りの
  途切れを待たずに、すぐ「窓はない」と分かる。
- **出し直し**: 同じセッションの待受け(状態ファイルが指す)に `POST /replace`(本文 `{"html": "<絶対パス>"}`)を送る。待受けは、最初のページと
  同じディレクトリにある実在ファイルだけを受け付け(正規化して照合する。`..` や外を指すシンボリックリンクは 403)、ページを差し替え、**版**を 1 つ上げ、
  段階を `checking` に戻して前の決定を破棄する。返事の `alive` が真なら窓は開かない(ページが次の `/state` で版の違いを検知し、
  保存していた裁定・メモを消してから再読み込みする)。偽(窓が閉じている、または待受けがない)なら、同じ URL で窓を開く(待受けがなければ起動してから開く)。
- **版を決定に結びつける**: 配信するページには待受けが `<meta name="plan-view-version" content="N">` を差し込み(ページが表示している版そのもの)、
  ページは `/decide` の本文に `version` を付与する。待受けは、現在の版と異なる要求や版のない要求を `409` で拒否する(旧版のページから送った承認が、
  未読の新版の承認にならない。プランレビュー R1-A-1)。hook は `/awaiting` が返した版を `/wait?v=N` に付与し、版が変わっていたら
  `superseded` が返されて何も出力せずに終了する。
- **決まったあとも残る**: 承認・差し戻し・端末での決定後も、窓が開いている間は待受けを終了しない(次の版を受け付ける)。窓が閉じて猶予(8 秒)が
  経過するか、30 分間の無操作(窓が `/state` を読み出している間は無操作とみなさない)、または 20 時間の寿命上限(状態ファイルの 1 日ごとのクリーンアップより前)で終了する。
- **既知の限界**: 開いている窓は、更新されても**前面に出ない**(`--app` に URL を渡す以外に、Chrome の起動引数で既存の窓を前面に出す手段がない。
  上記の実測より)。別のワークスペースや背面に隠れた窓は更新に気づきにくい。視認性を上げる手段としてページタイトルの変更などが考えられるが、
  未実装である(必要に応じた検討事項)。
- 実測(2026-11-30、実際の hook と使い捨てプロファイルの Chrome、デバッグ用ポートを用いて窓の数と内容を確認): 1 回目で窓が 1 つ開き、同じセッションで
  出し直すと**窓は 1 つのまま**、同じ URL で内容が第 2 版に更新された。窓を閉じてから出し直すと、同じ待受け・同じ URL で窓が 1 つ再度開き、第 3 版が表示された。

### 安全

- 待受けは `127.0.0.1` のみ。合言葉(128 ビット)をパスに含め、`Host` が `127.0.0.1:<port>` と一致し、`/decide` は
  `Origin` が同一オリジンかつ `Content-Type` が JSON の場合のみ受け付ける。別のページからのリクエスト送信や DNS リバインディングは遮断する。
  さらに `/decide` は、ページが表示している版(`version`)が現在の版と一致するときのみ受け付ける(前述の「窓を増やさない」)。`/replace` は、
  合言葉を含むリクエストにおいて、最初のページと同じディレクトリのファイルのみを読み出す(任意のファイルをページとして配信させない)。
- 配るページの CSP は `default-src 'none'; …; connect-src 'self'`。ページの外へは、何も送らない(Playwright で、外への要求が 0 件であることを確かめた)。
- **合言葉は、Chrome の起動引数(`ps` で見える)と状態ファイル(`~/.claude/plan-views/serve/<キー>.json`、0600)に現れる。**
  単一利用者の機体では許容する(同じ利用者のプロセスは、もともとプランのファイルを読める)。状態ファイルは 1 日で掃除する。
- 失敗は、全部「何も出さずに通常の承認の確認へ」に落ちる(上の「承認フローに干渉しない」)。

### 環境変数

| 変数 | 意味 |
|---|---|
| `PLAN_VIEW_SERVE=0` | 待受けを起動しない(窓は `file://` で開く。承認の枠は出ない) |
| `PLAN_VIEW_WAIT_SLICE_MS`・`PLAN_VIEW_WAIT_GRACE_MS`・`PLAN_VIEW_FINAL_GRACE_MS` | `/wait` の 1 回の長さ(3000)・hook の不在とみなすまで(8000)・窓が閉じたあとに待受けが残る時間(8000)。テスト用 |
| `PLAN_VIEW_PAGE_ALIVE_MS` | ページが `/state` を最後に読んでから、窓が開いているとみなす時間(75000)。テスト用 |

hook の `timeout` は 900 秒(`home/modules/agents.nix`)。コード側の待ちの上限は 870 秒で、先に自分で手を引く。

## CSS の順序依存とライトテーマ

**skylighting のハイライト色は pandoc が固定で出力する。** `--highlight-style` は 1 つしか
選べず、メディアクエリでは切り替わらない。そこで:

- 基底 = `breezeDark` を前提にしたダーク配色(hook は `--highlight-style=breezeDark`)
- `@media (prefers-color-scheme: light), print` で **ハイライト色** を上書き(背景・本文は、共通基準の役割が自分で切り替わる)

ライト側で `code span.*` を上書きしないと、breezeDark の keyword / operator
(`#cfcfc2` = ほぼ白)が白背景で完全に読めなくなる。実測した既知の欠陥であり、
`plan-view.css` のライト節を削るとそこに戻る。印刷は、ダークの設定の機体でも紙が白いので、同じ節に入れる。

**上書きはクラスごとの色だけでは足りない。** skylighting は個別クラスのほかに 2 つの
基底色を置く:

```
code span { color: #cfcfc2; }        /* Normal — クラスの付かない span */
div.sourceCode { color: #cfcfc2; }   /* span の付かない素のテキスト */
```

この 2 つを外すと、`--arg c` の `c` や nix の `{ pkgs, ... }` のような素のトークンだけ
が白背景で消える(クラス付きのキーワードや文字列は読めるので、パッと見では気づき
にくい)。ライト節の先頭でまとめて `var(--fg)` に落としている。個別クラスはクラス
セレクタの分だけ詳細度が高いので、この基底規則には潰されない。

### CSS に HTML の終了タグを書いてはいけない

CSS は style 要素の中に埋め込まれる。ブラウザは style 要素の中では CSS のコメント構文
を解釈せず、`</style` の並びを見た時点で要素を閉じる。**コメント内に書いただけでも、
そこから下の CSS 全部が本文に漏れて文字として表示される。** 実際にこのファイルの
解説コメントに終了タグを書いて一度壊した。

このバグは grep ベースの検査では捕まらない(文字列は「存在する」ので全部通る)。
テストは 2 段で守っている:

- `plan-view.css` と、埋め込む共通基準(`variables.css`・`components.css`)に `</style` の並びがないこと
- 生成 HTML の最後の `</style>` が `<body` より前に来ること(原因が何であれ漏れを検出)

上書きが成立するのは pandoc の `default.html5` の出力順に依存している(pandoc 3.1.3 で
実測: 組み込み CSS + skylighting がドキュメント 8 行目、`header-includes` が 233 行目):

```
<style> 組み込み CSS + skylighting の色 </style>   ← 先
$for(header-includes)$ … $endfor$                  ← 後(共通基準 → plan-view.css → JS はここ)
```

テストはこの順序を、固有のマーカーの行番号比較で守っている: skylighting が付ける `/* Keyword */` <
共通基準の `--ref-white:` < 共通基準の `.btn-main {` < 自前 CSS だけが定義する `--plan-measure:`(共通基準にも
`--measure:` があるので、それは目印にならない)。`code span.kw` を
目印にすると自前 CSS 側の上書き規則にも当たって空振りするので、そこは戻さないこと。
順序テストのフィクスチャにはコードブロックを必ず含める — 本文にハイライト対象がないと
pandoc は skylighting の CSS を一切出さず、テストが空振りする。

## プラン本文とタイトル

本文の取得は既存 `copilot-plan-review` と同じ 3 段:

1. `tool_input.plan`
2. `tool_input.planFilePath`
3. `~/.claude/plans/*.md` の最新

実測では ExitPlanMode で 1 と 2 の**両方**が来る(`plan_chars: 7245`,
`has_plan_file_path: true`)が、片方だけのケースに備えて 3 段でフォールバックする。

タイトルは本文の最初の h1、なければファイル名(プラン 161 本のうち 160 本が h1 を
持つ)。**フェンスの内側は見ない** — プランは bash ブロックを多用し、その中の
`# コメント` が h1 と同じ形をしているため、素朴な `grep` だとコードのコメントが
タイトルになる。`#!/usr/bin/env bash` は `#` の直後に空白がないので誤認しない。

`<title>` は `--metadata pagetitle=` で設定する。`--metadata title=` にすると pandoc が
`title-block-header` を描き、本文の h1 と二重になる。

メタ行(リポジトリ名 · 時刻)は h1 の直下に raw HTML の `<p class="plan-view-meta">`
として差し込む。**h1 との間の空行は必須** で、詰めると gfm リーダが raw HTML を独立
ブロックとして扱わず h1 の続きに飲み込む。

## 生成物の衛生

生成物はプラン本文そのものを含むため、既定 umask に任せない: `umask 077`、
`~/.claude/plan-views/` を 0700、ファイルを 0600。保持期限は既定 30 日
(`PLAN_VIEW_RETENTION_DAYS`)。

## 自動発火が Claude Code だけである理由

| エージェント | 介入点 | 結論 |
|---|---|---|
| Claude Code | `PreToolUse` / `ExitPlanMode` に `tool_input.plan` が来る | 自動発火 |
| Codex CLI | hooks はあるが **plan モードの概念自体がない**(`--plan` なし、exit-plan イベントなし)。`hooks.json` は `config.toml` の `hooks.state.trusted_hash` で trust 管理され、書き換えるたび再 trust が必要 | 手動 CLI のみ |
| Devin CLI | plan 機能が存在しない(ACP サーバモードのみ) | 手動 CLI のみ |

そのため汎用の `plan-view` CLI を下層に置き、自動発火は Claude Code にだけ配線した。

## スコープ外

- **「コンテキストを消して承認」の選択肢** — hook で承認すると使えない可能性がある(二次情報。未確認)。必要なときは端末で決める
- **承認後のモードのうち、`default`・`acceptEdits`・`auto` 以外**(`plan`・`dontAsk`・`bypassPermissions` など) — 実測で確認したのは 3 つのみ
- **mermaid 等の図のレンダリング** — 機械変換に限定した(上記「LLM を呼ばない」)
- **`path:line` のエディタジャンプ** — この環境に GUI エディタがなく(`vim`/`nvim`
  のみ)、`vscode://` 的なスキームが成立しない
- **ファイルの変更を監視するライブリロード** — 出し直し(ExitPlanMode)のときだけ更新する。承認の待受けを使わない場合(`file://`)は、
  毎回新規ウィンドウを開く(上記「なぜ `--app`」)。1 ウィンドウへの集約は、待受けを使う場合について実装した(「窓を増やさない」)

## darwin 対応(#230)

表示可能判定を `DISPLAY`/`WAYLAND_DISPLAY` の存在チェックだけで行っていたため、
どちらの変数も持たない macOS ネイティブ GUI セッションでは常に「表示不可」と
誤判定され、Chrome cask(`packages/declarative/Brewfile`)を入れていても
`/plan-view` が無言のまま発火しなかった(PR #213 のレビュー、スレッド
[discussion_r4052556531](https://github.com/tarotene/dotfiles/pull/213#discussion_r4052556531))。

- `has_display()`: `uname -s` が `Darwin` なら常に真を返す(X11/Wayland の
  概念自体がないネイティブ GUI セッションなので、Linux 版の判定はそもそも
  当てはまらない)。
- `browser_available()`(新設): Linux は従来どおり `$BROWSER_BIN` を PATH で
  探す。darwin は Homebrew cask `google-chrome` が置く `.app` バンドル
  (既定 `/Applications/Google Chrome.app`、`PLAN_VIEW_DARWIN_CHROME_APP` で
  上書き可)の存在を見る — cask は PATH 上の CLI バイナリを提供しないため、
  `command -v google-chrome` は darwin では常に失敗する(ADR-0005 の
  バイナリ存在ゲートを `.app` バンドルの存在に読み替えた形)。
- `open_window()`: darwin では `open -a "<Chrome.app>" --args --app=<url>
  --window-size=<size>` で起動する。macOS の `open` は LaunchServices に
  処理を渡してすぐ戻る(`crates/detach-open` が同じ事実を記録している)
  ため、Linux 版のような `setsid` での明示的な切り離しは不要。

selftest は `PLAN_VIEW_UNAME_OVERRIDE=Darwin` で実機非依存に darwin 分岐を
検査する(偽 `open(1)` + `.app` ディレクトリの有無で 2 ケース)。altair
(darwin ホスト)実機での動作確認は未実施 — `docs/setup-macos.md` の
検証節に追記する候補。

## 検証

```bash
nix develop --command cargo test -p plan-view
nix flake check
nix build .#homeConfigurations."$(hostname)".activationPackage --no-link
home-manager switch --flake .#"$(hostname)" -b backup
```

適用後:

```bash
# ExitPlanMode のエントリが 2 本並び、既存の copilot エントリが無傷であること
jq '.hooks.PreToolUse' ~/.claude/settings.json

# 手動経路
plan-view ~/.claude/plans/<slug>.md
plan-view --no-open --out /tmp/p.html ~/.claude/plans/<slug>.md

# 印刷の確認(紙の体裁は画面では見えない。実 Chrome でヘッドレスに PDF にして、ページを画像で読む)
# - `PLAN_VIEW_DIR` を書き込める場所に向ける(sandbox の中では、既定の ~/.claude/plan-views に書けない)。`PLAN_VIEW_CSS` は
#   リポジトリの config/claude/assets/plan-view.css に向ける(配備済みの版は古いことがある)
# - **Chrome は sandbox の外で動かす**(sandbox の中は、ソケットの作成が `Operation not permitted` で、Chrome が落ちる)。
#   使い捨てのプロファイルで、出力は scratchpad に置く:
#     google-chrome --headless=new --disable-gpu --user-data-dir=<使い捨て> --no-pdf-header-footer \
#       --print-to-pdf=<出力>.pdf file://<HTML のパス>
#   `pdfinfo` で `Page size: 594.96 x 841.92 pts (A4)` を確かめ、`pdftoppm -r 80 -png` で画像にして読む
# - **Playwright の `page.pdf` は検証に使えない**(2026-11-30 に実測: 紙のサイズが A4 にならず 241×312pt になり、本文が右で切れる。
#   `emulate_media(print)` も効かない環境があった)。崩れの有無を、これで判断しない
# - 見る点: 白地・右の余白・ページ番号・`段` + 数字の見出しで改ページ・チェック欄(□)と 1 文字目が欠けていないこと・
#   段の連鎖の図が紙の幅に収まること・閉じていた「要求と段の対応」の表が刷られること・枠の下に大きな空白が残らないこと。
#   差分は、同じファイルを書き換えて 2 回描いた版(`versions` に 2 つ記録される)で、差分の行が刷られることも見る

# 無効化
SKIP_PLAN_VIEW=1 claude
```

`home-manager switch` を 2 回連続で走らせても `settings.json` のエントリが増殖しない
こと(冪等マージ)も確認する。
