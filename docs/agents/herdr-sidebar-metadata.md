# herdr-sidebar-metadata — エージェント毎のモード/モデルを Herdr サイドバーに常時表示する

複数の Claude Code エージェントを Herdr で並走させると、「どのペインが plan モードで
止まっているのか」「どれが bypass で走っているのか」がサイドバーから読めない。
Herdr が自前で検出するのは agent_status(working/blocked/…)とターミナルタイトル
だけで、Claude Code 側の permission mode・モデル・context 使用率は Herdr のデータ
モデルに存在しないからだ。

これを Herdr の **pane metadata**(`pane.report_metadata` API + サイドバー行の
`$name` トークン)で埋める。表示側の行定義は `config/herdr/config.toml`、報告側は
Claude Code の hook(`crates/herdr-agent-metadata`)と
statusline スクリプト(`crates/claude-statusline`)の 2 本。

## なぜ 2 チャネルか

Claude Code は必要な情報を 1 か所で公開していない:

| 情報 | hook input JSON | statusline JSON |
|------|-----------------|-----------------|
| `permission_mode` | ✅ あり | ❌ ない(mode 変更時に再実行はされる) |
| model / context% / cost / effort | ❌ ない | ✅ あり(プリ計算済み) |

そのため `herdr-agent-metadata`(hook、source=`claude-hook`)が mode を、
`claude-statusline`(statusline、source=`claude-statusline`)がモデルとメトリクス
を、それぞれ独立に報告する。トークン名は source 間で完全に分離してあり
(`mode_*` vs `model`/`ctx`/`cost`/`effort`)、Herdr 側のマージ仕様がどちらでも
壊れない。実測では source を跨いでトークン名単位でマージされる(0.7.5、未再検証)。

`herdr-agent-metadata` はもう一つ、hook input JSON の `.cwd` から
`git branch --show-current` を取った `branch` トークンも同じ source で報告する
(`worktree/` プレフィクスは表示幅節約のため落とす)。git 失敗時・非 git cwd では
空 = `null` を送るだけで、herdr 外でも無害。mode の変更検知でスキップする経路
では git を呼ばないので、頻発イベント(PreToolUse)でのコストは増えない。

## モードの色分けは「モード毎に別トークン」で表現する

Herdr のサイドバートークンは `{ token = "$mode", fg = "#..." }` の**静的**スタイル
しか持てず、値によって色を変える手段がない。そこで mode は 1 トークンではなく
4 トークン(`mode_plan` / `mode_default` / `mode_accept` / `mode_bypass`)にし、
hook がアクティブな 1 つにだけ値を入れ、残りを `null` でクリアする。config.toml
側は 4 トークンを同じ行に並べて別々の fg を割り当てる — 値を持つのは常に 1 つ
なので、行には 1 色のモードだけが現れる。0.8.2 のバイナリを逆アセンブルして
確認した制約: サイドバー行トークンのスタイルは `fg`(`#RGB`/`#RRGGBB` 厳格。
named color は不可)+ `bold`/`dim` のみで、`bg` は指定できない。

さらに色だけに頼らないよう、ラベルの記号も形で差別化する(色覚多様性対策。
状態は色 + 形の冗長エンコードが定石):

- `◇ plan` — 輪郭のみ(低リスク)
- `◆ default` — 塗り(基準)
- `✓ accept` — チェック(承認済み)
- `▲ bypass` — 三角(警戒)

未知のモード(`auto` / `dontAsk` など)は `mode_default` トークンに `◆ <実名>`
で流す。古い表示を残すより実名表示のほうが正直。

## 配色: Catppuccin Mocha の役割トークン

Dracula から Catppuccin Mocha への着せ替え(2026-09)で、`config/herdr/config.toml`
/ `claude-statusline` / `config/alacritty/alacritty.toml` の 3 ファイルが共有する
role→color 対応表。hex は ADR-0002 に従い各ファイルにリテラルで置く(共通定義
ファイルは持たない)ので、色を変える際は 3 箇所とも手で揃えること。

| 役割 | Mocha トークン | hex | 使用箇所 |
|---|---|---|---|
| mode: plan | blue | `#89B4FA` | sidebar `$mode_plan` |
| mode: default | mauve | `#CBA6F7` | sidebar `$mode_default`(未知モードもここ) |
| mode: acceptEdits | green | `#A6E3A1` | sidebar `$mode_accept` |
| mode: bypass | red | `#F38BA8` | sidebar `$mode_bypass` |
| model 名 | pink | `#F5C2E7` | sidebar `$model` / statusline model |
| リポ名 | peach | `#FAB387` | statusline 先頭(セッション識別子、狭幅でも残す) |
| ctx OK(<60%) | green | `#A6E3A1` | statusline |
| ctx 注意(60–79%)/ fast | yellow | `#F9E2AF` | statusline |
| ctx 危険(>=80%) | red | `#F38BA8` | statusline |
| cost | teal | `#94E2D5` | statusline |
| effort | lavender | `#B4BEFE` | statusline |
| 控えめ情報(branch, metrics 行, Issue 数) | subtext0 | `#A6ADC8` | sidebar `$branch`/`$ctx`/`$cost`/`$effort`/`$issues` |
| 区切り | overlay0 | `#6C7086` | statusline `·` |
| sidebar 背景(端末透過に委ねる、明示) | reset(端末既定背景) | `"reset"` | `config/herdr/config.toml` `[theme.custom].sidebar_bg` |
| sidebar active row 背景(非純正ブレンド) | lavender タイント | `#52567A` | `config/herdr/config.toml` `[theme.custom].active_row_bg` |
| sidebar navigate カーソル行背景 | surface1(手動上書き) | `#45475A` | `config/herdr/config.toml` `[theme.custom].selection_bg` |
| ui accent(ハイライト/ナビ) | lavender(手動上書き) | `#B4BEFE` | `config/herdr/config.toml` `[theme.custom].accent` |

green=「許可/OK」、red=「危険」、yellow=「注意」で全ファイル一貫させ、
サイドバーと statusline で色→意味が食い違わないようにしている(旧 Dracula 版は
cyan がサイドバーでは plan・statusline では cost という食い違いがあった)。

## イベント選定(hook)

同一 command を 5 イベントに登録する(スクリプトが `hook_event_name` で分岐):

- **SessionStart** — 初期値の報告と、前セッションの残留トークンの上書き。
- **UserPromptSubmit** — 最頻の遷移「アイドル中に Shift+Tab → プロンプト送信」を
  1 プロンプト 1 回のコストで拾う。
- **PreToolUse**(全ツール)— ターン中の遷移(plan 承認 → acceptEdits)を最小
  遅延で拾う。全ツール呼び出しで発火するので、前回報告したモードを
  `$XDG_RUNTIME_DIR/herdr-claude-mode.<pane>` にキャッシュし、同じなら jq 1 回で
  即抜ける(python3 の起動コストを毎回払わない)。
- **Stop** — ttl のリフレッシュ。
- **SessionEnd** — 自 source の全トークンを null クリア(残留表示の即時解消)。

PostToolUse は登録しない — PreToolUse と同じ情報で遅延だけ悪い。

## 間引き(statusline)

statusline はストリーミング中 ~300ms 毎に再実行され得る。ソケット書き込みは
(1) 表示を先に stdout へ出してから detach したサブシェルで行い、
(2) 丸め後の値のフィンガープリントが前回と同じなら送らず、
(3) 前回送信から 2 秒未満も送らない。丸め(ctx は整数%、cost は 2 桁 USD)に
よって、実際の書き込みはターンあたり数回に落ちる。

## 消し忘れ対策

主経路は SessionEnd での null クリア(チャネル A)。チャネル B(statusline)には
終了イベントがないので、両チャネルとも `ttl_ms = 4h` を保険にする — クラッシュや
kill でも残骸は 4 時間で消える。SessionEnd がチャネル B を `applies_to_source` で
横断クリアできるかは未検証のため、初版では ttl 任せにしている。

## `$oshi` — worktree 名(hololive タレント名)のファンマーク

`patches/herdr-worktree-names.patch`(herdr 本体の worktree 名生成を hololive
タレント名の単語リストに差し替えるパッチ、83 名)により、worktree は
`worktree-<name>-<hex4>` という名前を持つ。サイドバーの `workspace` トークンは
この名前をそのまま表示するので、その横にタレント対応のファンマーク(推しマーク)
絵文字を添えると視認性が上がる。herdr 本体・パッチは変更せず、既存の
`pane.report_metadata` チャネルにカスタムトークン `$oshi` を追加するだけで足りる。

- **データ**: `config/herdr/oshi-marks.tsv`(`name<TAB>mark`、非コメント行は
  タレント名 1 行 1 件)。`xdg.configFile` で `~/.config/herdr/oshi-marks.tsv`
  に verbatim 配布(ADR-0002)。マークは各タレントの公式表記をそのまま使い
  (複数絵文字の組・ZWJ シーケンスも切り詰めない)、確証が取れないタレントは
  mark 列を空にする(= サイドバーに非表示。存在しないと決めつけない)。出典
  (各タレントの X プロフィール / hololive 公式)と取得日は TSV ヘッダに記載。
- **抽出元は worktree ディレクトリ名**(`git rev-parse --show-toplevel` の
  basename)であって branch 名ではない。branch は作業中に `feat/...` 等へ
  リネームされることがあり(実例あり)、`$branch` トークンと違って本トークンは
  worktree 生成時の値を指し続ける必要があるため。
- **3 reporter すべてが同じ lookup を行う**: `herdr-agent-metadata` /
  `herdr-agent-metadata --agent codex` / `herdr-agent-metadata --agent copilot` /
  `herdr-agent-metadata --agent antigravity` が、それぞれの
  branch 取得ロジックの直後で `worktree-*-*` パターンに一致したときだけ
  `awk` で TSV を引き、`tokens.oshi` として同じ `pane.report_metadata` 送信に
  含める(SessionEnd/clear では他トークンと同様に null)。
- **`config.toml`**: `rows_by_agent` の 3 節すべて、1 行目の `workspace` の
  直後に `{ token = "$oshi", fg = "#CDD6F4" }` を追加。`fg` はカラー字形が
  引けなかった場合の保険(次節)。
- **整合性**: 名前リストの正本は patch 内の Rust 配列。CI(`ci.yml`
  `oshi-marks.tsv matches herdr-worktree-names.patch talent list`)が patch の
  名前集合と TSV のキー集合を双方向突合し、片方にしかない名前があれば fail
  する(mark 列が空なのは許容 — 行の有無だけを検査)。

## `$issues` — workspace 行の open Issue 数

ここまでのトークンはすべて **pane** 単位(`pane.report_metadata`、エージェント
行)だが、リポジトリの open Issue 数はリポジトリ = workspace の worktree に
紐づく値なので、herdr のもう一つのチャネル **workspace metadata**
(`workspace.report_metadata` / `herdr workspace report-metadata`)で報告し、
`[ui.sidebar.spaces].rows` の `$issues` トークンで表示する。pane 版に乗せると
同じリポジトリの値が pane の数だけ重複し、エージェントの居ない workspace には
出ないため採らなかった。

- **表示**: `config/herdr/config.toml` の `[ui.sidebar.spaces]`。`rows` を
  明示すると herdr 既定の行定義を丸ごと置き換えるので、既定 2 行
  (`["state_icon", "workspace"]` / `["branch", "git_status"]`、
  `herdr --default-config` 0.8.2)を再現したうえで 1 行目末尾に追加している。
  値は `` + 件数(nf-oct-issue_opened、U+F41B。FiraCode Nerd Font に収録済みで
  モノクロ字形なので `fg` が効く)。0 件も ` 0` と出す — 「取得済みで 0 件」と
  「未取得」を見分けるため。
- **報告**: `crates/herdr-issue-counts`(Rust、ADR-0024)を `~/.local/bin` に
  配備し、`home/modules/herdr.nix` の systemd --user / launchd タイマーが 5 分毎に
  呼ぶ。1 回の実行は `herdr workspace list` → `repo_root` ごとに `git remote -v`
  → `gh api graphql` 1 リクエスト(リポジトリごとに alias `r0..rn`、
  `issues(states: OPEN) { totalCount }`) → workspace ごとに report-metadata。
  REST の `open_issues_count` は PR を含むので使わない。認証は gh の keyring に
  委ねる(トークンを自前で持たない)。
- **エージェント hook に同乗させない理由**: エージェントの居ない workspace が
  更新されず、PreToolUse のような頻発経路にネットワーク往復が入る。tab bar の
  `command` エントリはグローバルに 1 枠しかなく、リポジトリ単位にならない。
- **古い値の消え方**: ローカルキャッシュは持たず、`ttl_ms` = 15 分(タイマー
  間隔の 3 周期)だけに任せる。タイマーが止まれば herdr 自身が値を消す。
  tab bar の `claude-usage` が stale-if-error キャッシュを持つのは「command
  の失敗 = 即表示クリア」という tab bar の仕様のためであり、workspace metadata は
  ttl まで値を保持するので二重の状態管理は不要。
- **exit code**: 配信の成否だけを表す(detect-drift と同じ考え方、#442)。
  herdr 未起動・gh 未認証・GitHub remote のある workspace がゼロ、は恒久状態に
  なり得るので stderr に 1 行出して 0。GraphQL のレート制限超過(時間あたりの
  上限に達すると約 1 時間続く。`gh` の stderr か応答の `RATE_LIMITED` で見分ける)
  も同じく skip して 0 — 上限が戻れば次の周期で自然に再開し、user systemd を
  degraded にしない(#931)。それ以外の GraphQL の失敗(認証エラー・ネットワーク
  障害)と報告の失敗は 1。一部の
  リポジトリだけ解決できない(削除済み・権限なし)場合は、そのリポジトリだけ
  skip して他は報告する — このとき `gh api graphql` は非 0 で終わるが stdout に
  `data` が入るので、成否は終了コードでなく応答の中身で判断している。
- **対象外**: herdr が `worktree` 情報を付けない workspace(git 外で開いた
  もの)と、GitHub remote のないリポジトリ。remote は `origin` を優先し、
  なければ最初の github.com remote を使う(`issue-index` の `owner_repo()`
  と同じ判定だが、リポジトリ名の `.` を許す点だけ異なる)。
- **CLI の引数順**: herdr 0.8.2 の `workspace report-metadata` は workspace ID を
  先に置かないと `--source <ID>` の値を未知のオプションとして弾く(2026-09-24
  実測)。

切り分け:

```
herdr-issue-counts --dry-run                 # workspace_id / owner/repo / 件数の表(報告しない)
systemctl --user start herdr-issue-counts    # 1 回報告
journalctl --user -u herdr-issue-counts      # skip / 失敗の理由
herdr api snapshot | jq '.result.snapshot.workspaces[] | {workspace_id, tokens}'
```

下の「2 系統」は `$issues` にも当てはまる: snapshot に値があって画面になければ
表示層(フォント・色・再描画)を疑う。

## トークンが出ないときの 2 系統(#305)

`$oshi` を入れた直後は出ていたのに、あるとき全ペインから消えた。原因は
**独立した 2 系統の合成**で、片方だけ直しても見えるようにはならなかった。
「実機で見えた」は「動いている」の証明にならない — 見えなくなり方が
2 通りあるため、切り分けは必ず `herdr api snapshot`(値が来ているか)と
画面(値が見えているか)の両方で行う。

### 系統 A — 値が届いていない(データ層)

hook は payload を jq で読むが、かつては `@tsv` の 1 行を単一の `read` で
分解していた。**タブは POSIX の IFS whitespace** なので連続タブが 1 個の
区切りに潰れ、optional フィールドが空だと以降が 1 個ずつシフトして、
末尾の `cwd` が空になる。`cwd` が空なら `branch` も `oshi` も引けない。

```
$ printf 'SessionStart\t\t0\t/tmp/x' | { IFS="$(printf '\t')" read -r a b c d; echo "[$a][$b][$c][$d]"; }
[SessionStart][0][/tmp/x][]
```

bash 版は 3 本とも `parse_payload()`(jq が 1 フィールド 1 行を出し、逐次
`read` する)に統一し、`--selftest` を CI に接続していた。#413 で 3 本を
`crates/herdr-agent-metadata` の 1 バイナリ(`--agent`)へ移し、payload は
serde で読むようになった。`--selftest` の全ケースは統合テストに移してある。
`mode` / `model` が空でも `branch` / `oshi` は送り、モード表示トークンだけを
落とす。

- `nix develop --command cargo test -p herdr-agent-metadata`
- `nix develop --command cargo test -p claude-statusline`

Copilot 版(bash 時代の `herdr-copilot-metadata.sh`、現 `--agent copilot`)は最初からフィールド毎に
`jq` を呼んでいたため無傷だった — 切り分けでは「copilot ペインだけ `oshi` が
入っている」が最初の手がかりになった。こちらは payload に event/model を
持たないため `parse_payload()` 型ではなく、action 判定・cwd 抽出・
`settings.json` の model 読み取り・推しマーク照合を関数に切り出して
`--selftest` で検査し、同じく CI に接続している(#390)。

- `nix develop --command cargo test -p herdr-agent-metadata`

### 系統 B — 値はあるが見えない(表示層)

1. **選択行のコントラスト**: アクティブ行の背景は当時 `#45475A`(surface1、
   `[theme.custom].active_row_bg` の旧値)。`fg` 未指定のトークンは既定の控えめ色
   で描かれ、背景とほぼ同化する(画素サンプリングで `(70,73,88)` vs
   `(69,71,90)`)。同じ行でも `$model`(`#F5C2E7`)は読めるが
   `$branch`(`#7F849C`)はほぼ見えない。現在の `active_row_bg` は accent 系の
   青紫タイント `#52567A` に変わっている(下記「アクティブ行の視認性」節)が、
   この節の結論(fg 未指定は背景に同化し得る)自体は変わらない。
2. **絵文字がモノクロ字形**: fontconfig の既定解決順は
   `Noto Sans Symbols2` → `Unifont Upper` → `DejaVu Sans` / `FreeSerif`
   → `Noto Color Emoji` で、カラー絵文字フォントが最後尾に回る。モノクロ
   字形は前景色を継承するので 1 と合成して完全に消える。

対策は `config/fontconfig/conf.d/75-color-emoji-fallback.conf`
(`home/modules/desktop.nix` が配布)。fontconfig の照合順位は
**FAMILY_STRONG > LANG > FAMILY_WEAK** なので、weak な family 追加では
lang カバレッジの広い `DejaVu Sans` などに負ける(実測で推しマーク 94
コードポイント中 18 個がモノクロのまま)。strong binding で追加すると
90/94 がカラー化する。ただし strong を全パターンに効かせると generic
family の弱いエイリアスにも勝ってしまい `fc-match monospace` が
`Noto Color Emoji` を返すため、**端末のフォント(`FiraCode Nerd Font`)を
明示要求したパターンに限定**する。影響範囲は端末だけで、Chrome や COSMIC の
文字送りは変わらない。

残り 4 つ(☠ ☺ ♀ ⚡)は `FiraCode Nerd Font` 自身がモノクロ字形を持つため
`append` では勝てない。`$oshi` に `fg = "#CDD6F4"` を明示しているのはこの
4 つのための二重防御であって、冗長ではない(カラー字形は `fg` を無視する)。

運用上の注意:

- **fontconfig は端末の起動時に読まれる**。`hms` 後に既存の Alacritty
  ウィンドウは変わらない — 目視検証は新しいウィンドウで行う。
- **サイドバーの再描画はイベント駆動**。`herdr api snapshot` に値があっても
  即座に描かれないことがあるので、目視検証は再描画を誘発してから行う。
- Alacritty は ZWJ シーケンスを合成しない(👯‍♀️ は 👯 と ♀ に分かれて出る)。
  TSV の公式表記は切り詰めないので、これは受容する既知の制約。
- 検証は**選択行・非選択行の両方**で行う。片方だけ見て「出ている」と
  判断したのが #301 の見落としだった。

## Codex / Copilot ペイン

Claude 以外のエージェントペインも同じ `pane.report_metadata` API で埋められる。
Codex は Claude と同じ 4 行構成(`$branch` / `$mode_bypass`+`$model` /
`terminal_title_stripped`)、Copilot は `$branch` + `$model` だけ。

### 取得経路の調査(Codex 0.160.0、取得 2026-10-20)

2026-09 の調査(Codex 0.153.2)は「hook から確実に取れない」として mode・ctx・effort・
rate limit を見送った。0.160.0 で openai/codex の `rust-v0.153.2` と `rust-v0.160.0` を
読み比べて調べ直した。hook の入力スキーマ(`codex-rs/hooks/schema/generated/*.command.input.schema.json`、
6 イベント)は 2 版でキー集合・required とも同じで、差は SessionStart の `source` に
`"fork"` が増えたことだけ。

| データ | hook(documented) | rollout JSONL | Codex の端末タイトル(`tui.terminal_title`) |
|---|---|---|---|
| mode | `permission_mode` が取れるが **粗い**(下記) | 取れる(undocumented) | 出せない |
| sandbox | 取れない | 取れる(undocumented) | 出せない |
| reasoning effort | 取れない | 取れる(undocumented) | `reasoning` で出せる |
| context 使用率 | 取れない | 取れる(undocumented) | `context-used` で出せる |
| 5h / 週の rate limit | 取れない | 取れる(undocumented) | `five-hour-limit` / `weekly-limit` で出せる |
| cost | 取れない | 取れない | Enterprise のみ(`estimated-thread-cost`) |

- **hook の `permission_mode` が粗い理由**: スキーマ上の enum は 5 値だが、値を作る
  `codex-rs/core/src/hook_runtime.rs:1032-1040`(v0.160.0)は承認方針が `never` のときだけ
  `bypassPermissions` にし、それ以外(on-request も untrusted も)をすべて `default` にする。
  SessionEnd の payload にはない。
- **rollout JSONL を使わない理由**: 公式の hooks ページが「transcript の形式は hook の
  stable な interface ではない」と明言している(https://learn.chatgpt.com/docs/hooks、
  取得 2026-10-20)。形式が変わると誤った値を出す可能性がある。
- **端末タイトルを採った理由**: 設定キー `tui.terminal_title` は documented
  (https://learn.chatgpt.com/docs/config-file/config-reference)で、項目 ID は上流が
  「改名・削除は設定ファイルの破壊的変更」と扱う
  (`codex-rs/tui/src/bottom_pane/title_setup.rs`、v0.160.0)。Codex が組み立てた文字列を
  herdr が `terminal_title_stripped` として受け取り、そのまま表示するので、こちらは
  文字列を解釈しない。書式が変わっても見た目が変わるだけで、誤った値は出ない。
- **Claude の statusLine に相当する仕組み**(JSON を stdin に渡して外部コマンドを周期実行)は
  Codex にない(`tui.status_line` / `tui.terminal_title` はどちらも組み込みの項目 ID を並べる
  だけ、`codex-rs/config/src/types.rs`、v0.160.0)。

### 表示の決め方

- **mode は bypass のときだけ**赤で出す(`$mode_bypass`、Claude と同じ `▲ bypass`)。
  `default` は on-request も untrusted も含む粗い値で、出すと実際より多くを知っている
  ように見えるので出さない。bypass でない payload でも `mode_bypass` を null で送り、
  bypass から戻ったペインに前の値が残らないようにする。
- **端末タイトルの項目**は `home/modules/herdr.nix` の `codexConfigSpec` が宣言する
  (`activity` / `context-used` / `five-hour-limit`)。サイドバーに見えるのは約 36 桁
  (`Context 0% used | medium | 5h ...` で切れた実機の表示からの推定。幅そのものは
  herdr の API から取れていない)。最初は `reasoning` と `weekly-limit` も入れていたが、
  58 文字(`Context 0% used | medium | 5h 100% left | weekly 100% left`)になって 5h・
  週の値が切れた(2026-10-20)ため、context と 5h の 2 項目(31 文字)に絞った。上流の
  言い回しは短くできないので項目の数で収める。`reasoning` と `weekly-limit` は
  上の表のとおり出せる項目で、幅に余裕ができれば追加できる。`project-name` は workspace 列と
  重なるので除外している。`~/.codex/config.toml` への反映は
  `agent-settings-reconcile codex-config`(宣言したキーだけを書式を保って合わせる。
  ADR-457 Amendment 2026-10-20)。
- **rate limit は tab-bar ではなくペインのタイトル**に出す。Codex のペインが開いて
  いる間だけ見える(ペイン非依存の常時表示ではない)。常時表示が必要なら
  #117 のとおり `codex app-server` の `account/rateLimits/read` を叩く command が必要だが、
  そのコマンド自体が experimental のままなので採っていない(メソッド単体は
  `#[experimental]` が付かず documented、`codex-rs/app-server-protocol/src/protocol/common.rs:1309`、
  https://learn.chatgpt.com/docs/app-server)。

### Copilot の取得経路

| データ | Copilot CLI |
|---|---|
| model | payload にない(`~/.copilot/settings.json` の `.model` から読む) |
| cwd(→branch) | hook payload に documented |
| permission/approval | 無し |
| reasoning effort | n/a |

### Codex: `crates/herdr-agent-metadata`(`--agent codex`)

`~/.codex/hooks.json` の SessionStart / UserPromptSubmit / Stop / SessionEnd に
登録(PreToolUse には登録しない — model が変わる頻度は低く、他 3 イベントで
十分足りるため、Claude 版のような debounce キャッシュも持たない)。model は
hook payload の `.model` から、mode は `.permission_mode`(`bypassPermissions` のときだけ)
から、branch は `.cwd` から git 呼び出しで取る。
`agent_id` が付くサブアージェントイベントは親ペイン共有のため無視する。

登録は `agent-settings-reconcile codex-hooks-spec`(`crates/agent-settings-reconcile`、#414)。5 行
(`SessionStart`・`UserPromptSubmit`・`PreToolUse`・`Stop`・`SessionEnd`)は、`home/modules/agents.nix` の
`codexHerdrMetadataHooks` が持ち、Claude の宣言から導く共通の行と同じ spec・同じ activation
(`registerCodexSharedHooks`)・同じ所有の記録(`managed-hooks-codex.json`)で登録される。かつては
`home/modules/herdr.nix` が `codex-hooks`(argv 形。いまは削除した)で別に登録し、`worktree.nix` の activation の後ろに
`entryAfter` で順序付けて lost-update(#61 と同種)を避けていたが、書き手が 1 つになったので
その順序付けは不要。旧 `scripts/register-codex-hooks`(さらに旧 `register-codex-worktree-hooks`)の
後継。

**Codex の hook trust**: `~/.codex/config.toml` の `hooks.state.*.trusted_hash`
はエントリ単位で、command・matcher・timeout の変更や並び替えは trust を無効化
するが、**末尾への追記は既存エントリの trust を壊さない**(確認済み)。ただし
新しいエントリ自体は初回、Codex 側で `/hooks` から対話的に trust するまで
無音で発火しない — 各ホストで switch 後に一度だけ手作業が必要。

### Copilot: `crates/herdr-agent-metadata`(`--agent copilot`)

Copilot CLI の hook payload には event 名も model も乗らない(公式リファレンス
確認済み: 全イベント共通で `sessionId`/`timestamp`/`cwd` のみ)。そのため:

- イベントは **argv** で渡す(herdr 自身の `herdr-agent-state.sh session` と
  同じパターン)。`sessionStart`/`userPromptSubmitted`/`agentStop` に
  `… report` を、`sessionEnd` に `… clear` を登録する。
- model は payload からではなく **`~/.copilot/settings.json` の `.model`**
  (Copilot CLI 自身が永続化する現在のモデル設定)から読む。`/model` 直後は
  Copilot 側の書き込みタイミング次第で遅延する可能性があるが、表示専用なので許容する。

登録は `agent-settings-reconcile copilot-hooks-spec`(`home/modules/agents.nix` の `copilotHookDeclarations`、
旧 `scripts/register-copilot-hooks`)。Copilot の native hook 形は
Claude/Codex の `{matcher?, hooks:[...]}` ネストと違い `{type, bash,
timeoutSec}` を camelCase イベント配列に直置きする形なので(herdr 自身が
`~/.copilot/settings.json` の `.hooks.SessionStart` に入れている既存エントリと
同じ形)、専用のマージャーにした。イベント名は camelCase の native 形を使う
(Claude 形式の PascalCase も公式に受理されるので、herdr の `SessionStart` と
共存する)。`~/.copilot/settings.json` を activation で書くのはこれだけなので
`entryAfter [ "writeBoundary" ]` で足りる。

### 見送った表示: Copilot の tab-bar usage

Copilot の premium request quota には安定した取得手段がない(2026-06 の billing 移行で
legacy 化予定の REST エンドポイントのみ)。tab-bar 拡張は実装していない。調査メモは
別 Issue(#117)にある。Codex の rate limit は上の「表示の決め方」のとおり、ペインの
端末タイトル経由で出している。

## Antigravity CLI (agy) ペイン

Antigravity CLI (`agy`) のペインも `config/herdr/config.toml` の
`[ui.sidebar.agents.rows_by_agent].agy` で Claude と同じ 4 行構成
(`$oshi` / `$branch` + `terminal_title_stripped` / `$mode_*` + `$model` / `$ctx` + `$cost` + `$effort`)
を持つ。

### 単一チャネル(`settings.json` の `title`)を採った理由

Claude は `permission_mode` とメトリクスが hook と `statusLine` の 2 チャネルに分かれているが、
`agy` では `~/.gemini/antigravity-cli/settings.json` の `title` コマンドと `statusLine` コマンドが
**同一のセッション状態 JSON** を標準入力で受け取る(Google, Antigravity CLI "Terminal title customization"
https://antigravity.google/docs/cli/title.md および "Status line customization"
https://antigravity.google/docs/cli/statusline.md、取得 2026-12-07)。

- `hooks.json` には `cycle_mode`・`context_window`・`cost`・`conversation_title` が含まれず、
  `Shift+Tab` のモード切替時にも実行されないため使わない。
- `statusLine` ではなく `title` コマンドに `herdr-agent-metadata --agent antigravity` を登録する
  (`home/modules/antigravity.nix` が `agent-settings-reconcile antigravity-title` で設定する)。
  これにより、`agy` 組み込みのペイン内ステータスライン(subagents / tasks / sandbox などの表示)を
  損なわず、余計な行も消費せずに、1 チャネルで端末タイトル(`conversation_title`)とサイドバーの全トークンを
  同時に供給できる。

### トークン対応と間引き

| 項目 | 取得元 (`title` JSON) | 変換・表示 |
|---|---|---|
| `terminal_title_stripped` | `.conversation_title` | 改行を空白化して stdout に出力し、端末タイトル経由で渡す |
| `$mode_plan` / `$mode_accept` / `$mode_default` | `.cycle_mode` | `plan` → `◇ plan`、`accept-edits` → `✓ accept`、`auto` → `◆ auto`、空 → `◆ default`、未知 → `◆ <実名>`(`$mode_bypass` は公開フィールドがないため常に `null`) |
| `$model` | `.model.display_name` (欠落時は `.model.id`) | 末尾の ` (<effort>)` が `.model.effort` と大文字小文字無視で一致するときだけ除去し、4 行目の `$effort` との重複を防ぐ |
| `$effort` | `.model.effort` | そのまま表示 |
| `$ctx` | `.context_window.used_percentage` | 有限数値なら整数丸め + `%` |
| `$cost` | `.cost.total_usd` | 有限数値なら `$` + 小数 2 桁 |
| `$branch` / `$oshi` | `.workspace.current_dir` → `.cwd` → `.workspace.project_dir` | `branch_for` / `oshi_for` で解決 |

`agy` には `SessionEnd` hook がないため、`ttl_ms = 4h` を設定する。状態ファイル
(`$XDG_RUNTIME_DIR/herdr-antigravity-meta.<pane>`)にトークン列のフィンガープリントを保存し、
変化があれば待機せずに即座に送信し、同一内容が続く間は 30 分経過するまで送信を間引いて負荷を抑えつつ
TTL を維持する。

`tab_bar_right` への `agy` クォータ追加は、幅が狭いときに右領域全体が一括非表示になる制約
(`docs/claude/claude-usage.md`)を踏まえ、今回は見送った。

## アクティブ行の視認性(`[theme.custom]`)

catppuccin テーマ既定の `active_row_bg` は base(`#1E1E2E`)とほぼ同系の暗色で、
~17 workspace を並走させるとサイドバーのどの行がフォーカス中かが判別しづらい。

### 最初の 2 回の対策と、それぞれの見落とし

1. **surface1 案**(`active_row_bg = "#45475A"` への引き上げのみ)— WCAG 相対
   輝度で矩形 vs 地が **1.9:1**(非テキスト UI 基準 SC 1.4.11 の 3:1 未達)に
   とどまった(WCAG 2.1: https://www.w3.org/TR/WCAG21/)。
2. **地の暗色化案**(`sidebar_bg = "#11111B"` Mocha crust への明示塗り)—
   矩形 vs 地は 2.6:1 まで改善したが、herdr サイドバーだけが周囲の Alacritty
   ペインと違う不透明な黒い板になった。原因は Alacritty の `window.opacity`
   の仕様: **既定背景色のセルにしか適用されない**(man alacritty.toml(5)、
   0.15.1 で確認、2026-09-21 取得; alacritty/alacritty PR #847
   "Fix solid background color opacity",
   https://github.com/alacritty/alacritty/pull/847、2026-09-21 取得)。herdr
   0.8.2 の catppuccin テーマは `sidebar_bg` の既定値が `Color::Reset`(端末
   既定背景 = 透過対象)なので(v0.8.2 `src/app/state.rs`、2026-09-21 取得
   https://github.com/herdrdev/herdr/blob/v0.8.2/src/app/state.rs)、素の
   テーマのままサイドバーは既に端末の透過(当時 opacity 0.75)を継承していた
   — 1. の計測値は純 hex 前提で、実際の半透明表示を反映していなかった。
   `sidebar_bg` を明示 RGB で上書きした時点でそのセルは不透明になり、
   透過している周囲のペインとの断絶が生まれた。

### 現在の対策: 主戦場を端末側に移す

透過が高すぎて地(既定背景セル)が周囲の壁紙・背後ウィンドウと過剰に混ざり
matrix 全体が washed out していたことが、「ハイライトが薄い」と感じる主因
だった。TUI 側の塗り足しでなく、**`config/alacritty/alacritty.toml` の
`window.opacity` を 0.75 → 0.95 に引き上げる**ことで地をほぼ純色に戻す。
`[theme.custom]` 側は次の 2 点だけを担当する:

1. **`sidebar_bg = "reset"` を明示する** — テーマ既定と同値(暗黙の
   `Color::Reset` を上書きしない)だが、herdr 0.9.x で導入された透過継承の
   regression(既定省略時の透過が壊れる、herdrdev/herdr#3773、
   https://github.com/herdrdev/herdr/issues/3773、2026-09-21 取得)の
   workaround が「`sidebar_bg`/`panel_bg` に `"reset"` を明示すること」なので、
   将来の herdr バンプへの前方互換保険として書いておく。`panel_bg = "reset"`
   も #314 で同じ理由から明示済み(chrome 側限定)。ただし #3773 は
   2026-09-23 時点も OPEN で、コメントによれば **pane 内で動くプログラム
   (vt ランタイムのセル)の透過は config でも回避不能**(reattach 時に
   ホスト端末の OSC 11 背景で上書きされる。stock default config でも再現)。
   0.9.1 で解消するかは未確認 — 次の herdr バンプ時に upstream の状況と
   実機表示の両方を確認すること(#314)。
2. **矩形(`active_row_bg`)をグレー階調でなく accent 系タイントにする** —
   `active_row_bg = "#52567A"` は lavender `#B4BEFE` を base に ~35% ブレンド
   した非純正 hex(Catppuccin Mocha の役割トークンには存在しない値)。同輝度
   でもグレーとの色相差で知覚的に見つけやすくなる。この発想は VS Code 標準
   dark テーマの `list.activeSelectionBackground`(`#04395E`、青系タイント)に
   倣った(https://github.com/microsoft/vscode/blob/main/src/vs/platform/theme/common/colors/listColors.ts、
   2026-09-21 取得)。矩形自体は明示 bg セルなので opacity 0.95 の影響を受けず、
   常に不透明に近い状態で描かれる。

計測値(純 hex 前提、opacity 1.0 相当): 矩形 vs 地 2.6:1(+ 色相差)、矩形上の
text `#CDD6F4` は 4.9:1。3:1 には届いていないが、この上ではテキストの可読性を
壊す明度が必要になるトレードオフを確認済みで、色相差での補完を優先した。
opacity 0.95 の下では地がほぼ純色 base に近づくため、この計測値がおおむね
実表示に一致する(0.75 時代は地が壁紙と 25% 合成されており、この前提が
崩れていた)。

navigate モードのカーソル行(`selection_bg`)もテーマ既定の surface0 だと
薄いため、旧 `active_row_bg` だった `#45475A`(surface1)に引き上げている。

行内の控えめ情報(`$branch`/`$ctx`/`$cost`/`$effort`/`terminal_title_stripped`)
も overlay1(矩形上 2.5:1)から subtext0 `#A6ADC8`(矩形上 3.2:1)に引き上げて
いる。herdr の theme.custom 語彙(`herdr --default-config` 0.8.2 で確認、一次
情報は https://raw.githubusercontent.com/herdrdev/herdr/v0.8.2/docs/next/website/src/data/config-reference.json )
に `active_row_fg` は存在せず、行の文字色はトークンの静的 `fg` 指定のみ —
「アクティブ時だけ文字を明るくする」動的表現はできないため、常時 subtext0 に
底上げする形で代替した。同じ理由で `dim = true` 修飾も使っていない: dim の
実効輝度は端末レンダラ依存で不定なため、暗さは fg の明示色だけで表現する。

`herdr --default-config`(0.8.2)で確認した通り `[theme.custom]` はテーマ本体を
書き換えずに個別トークンだけ差し替えられるので、テーマ更新に追従したまま
維持できる。

### 学び: TUI の色計測は端末の透過設定込みで行う

WCAG 相対輝度は「実際に画面に出る RGB 値」を前提にした指標であり、config に
書いた純 hex 値ではない。半透明端末(`window.opacity < 1.0`)上では、TUI 側の
セルが明示 bg を持つか既定背景のままかで実効色が変わる(Alacritty は前者を
不透明、後者を透過合成で描く)。今回のように「TUI 側の色を変えたのに実機の
見え方が計算と合わない」ときは、まず端末の透過設定とその適用範囲仕様を疑う
— TUI のテーマ機構だけを見ていては原因に辿り着けない。

## 既知の制約・運用ノート

- **statusline の巻き戻り**: `~/.claude/settings.json` の `statusLine` は activation
  (`registerClaudeStatusLine` → `agent-settings-reconcile claude-statusline`)が宣言値に合わせるので、
  `/statusline` で手動変更しても次の `home-manager switch` で戻る。変更はこの
  リポジトリの `crates/claude-statusline` を編集すること。
- **hook / statusLine の撤回は forward switch でのみ効く**: `agent-settings-reconcile` の
  `claude-hooks` / `claude-statusline` は `retiredHookEntries` / `retiredStatusLineCommands`
  (`home/modules/agents.nix`)に載っている command を完全一致で settings.json から
  削除する。これが効くのは新しい generation への **forward** switch だけで、
  home-manager generation の `--rollback` では効かない — rollback 先の世代の
  activation は当時のコードをそのまま実行するため、撤回機構自体がまだない世代に
  戻れば孤児が再発し得る(`retiredPermissionRules` も同じ限界を持つ、
  home-manager の generation モデル一般の制約)。緊急 rollback 後は
  `docs/operations.md` の孤児チェックを走らせること。
- **herdr 統合 hook との共存**: herdr は自分の `herdr-agent-state.sh`(編集禁止、
  integration 更新で上書き)を settings.json に登録する。agent-settings-reconcile は command
  文字列が異なるエントリに触れず、herdr も自ファイル以外に触れないので衝突しない
  (herdr の書き込みは `.hooks.SessionStart` の自ファイルと `~/.claude/hooks/`,
  `~/.codex/`, `~/.copilot/hooks/`, `~/.config/devin/` への統合ファイル配備だけで、
  `statusLine` には一切触れない — 実行バイナリの静的解析で確認済み)。この
  integration hook は herdr のネイティブ agent セッション復元
  (`[session] resume_agents_on_restore`、既定 on) が動く前提条件でもある
  — ないと `herdr server` 再起動後の復元は layout だけになり、claude ペインは
  素のシェルとして戻る。初回設定フローでしか入らず、本リポジトリは
  `config/herdr/config.toml` で初回設定を無効にしているため、
  `home/modules/herdr.nix` の `home.activation.installHerdrClaudeIntegration`
  が `herdr integration install claude` を代わりに(未導入時のみ)実行する。
  同じ理由・同じ仕組みで codex/copilot にも `installHerdrCodexIntegration` /
  `installHerdrCopilotIntegration` を用意している(#168)。
- **Herdr 外では無害**: どちらのスクリプトも `HERDR_ENV=1` と socket/pane 環境変数を
  ガードにしており、素のターミナルでは statusline の表示だけが動く(ADR-0005 の
  binary-existence gating に倣い、欠如時は黙って no-op)。
- **herdr バイナリは nix 管理**(`home/modules/herdr.nix`)。nixos-26.05 に herdr が
  ないため flake の `nixpkgs-unstable` input から overlay で取っている — 安定
  チャネルに入ったら input ごと畳むこと(Issue #42)。旧 self-installed
  `~/.local/bin/herdr` は `home.activation.quarantineSelfInstalledHerdr` が
  `.pre-nix` へ自動的に退避する(手動削除の手順は置かない — ADR-0001 のゼロ手
  作業の原則)。
- **config.toml は store symlink**。herdr の実行時書き込み(in-TUI の theme /
  sound / toast / status indicators / agent border labels トグル、初回設定、
  channel set)はすべて失敗する。CLI 経路(`herdr channel set`)は
  `Permission denied` を返して停止することを実機で確認済み。in-TUI 経路は
  `logging::config_write_failed` に記録されて飲み込まれ、UI のトグルが黙って
  元に戻るだけ(見える失敗ではない)。設定変更はこのリポジトリの
  `config/herdr/config.toml` を編集して `home-manager switch` + 反映は
  `herdr server reload-config`。
