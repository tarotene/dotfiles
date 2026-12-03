# wrap-up inbox — スコープ外の気づきを、vault のノートに溜めて、あとでまとめて裁定する

現行の正準入口は `session-wrapup start|stop`。保存と裁定の入口は `issue-inbox`、振り返りは
`session-retrospective`、期限付き試行は `feedback-trial` が担当する。
以下の旧 `wrapup-stop-gate` / `wrapup-session-start` による説明は、引き続き使える互換入口と移行の経緯を示す。
実装の配置と引数は[責務一覧](agent-libraries.md)を参照する。決定の記録は
`docs/adr/1136-wrapup-inbox-to-vault.md`。

作業中に出た「今回のタスクのスコープ外だが記録する価値のある気づき」が揮発する問題への
対処。**収集**(セッション中に inbox へ溜める)と**裁定**(本人が `/my-cleanup` でまとめて決める)を
分離する。**Issue にするのは裁定で選んだものだけ**で、Stop は起票を求めない。以前は Stop が毎セッション、
inbox の全行を Issue にさせていたため、些細な気づきの Issue が増えて、大事な開発タスクが埋もれた
(ADR-1136 の背景)。

inbox に流すのは、現在進行中の変更と依存関係(`stacked-pr` スキル §1 の判定条件)が
ない気づきに限る。依存があれば stacked PR の追加提案段として受ける選択肢が先に
出るため、この文書が扱うのは「stack せず inbox に落ち着いた」気づきの以降の経路
(SessionStart 注入・保存・裁定)である。振り分け自体の設計根拠は
`docs/agents/stacked-pr.md`「スコープ外発見を stack の一段として受ける入口」を
参照。

| 部品 | イベント | 役割 |
|------|----------|------|
| `wrapup-session-start` | SessionStart | 「気づきは inbox に `--add` で追記せよ。Issue にはしない」を `additionalContext` で注入。未裁定の件数も掲示し、溜まったときは `/my-cleanup` の提案も指示する |
| `wrapup-stop-gate` | Stop | jsonl に残った行を vault へ移す。更新した feedback memory に `#N` がなければ指示する。**気づきの起票は求めない** |
| `/my-cleanup` | 手動 | vault の open な気づきを集め、本人が裁定し、直せるものは PR で直す(スキルは[`my-cleanup.md`](my-cleanup.md)) |

配備は `home/modules/agents.nix`(スクリプトは `home.file`、`~/.claude/settings.json`
への登録は activation 時の冪等 jq マージ)。全ホスト共通。vault の場所の宣言は
`home/hosts/vega/obsidian.nix` が置くマーカー 1 つ(下の「行き先」)。

## 行き先: vault のノート、vault のない機体では jsonl

`--add` は、vault を宣言している機体では vault のノートに書き、宣言していない機体では従来どおり
機体の jsonl に溜める。**どちらも Issue にはしない**。機体によって Issue が増えたり増えなかったりしないよう、
規則は全機体で同じにしてある。

vault の宣言は hub-resolve の `OBSIDIAN_VAULT`(環境変数、なければ
`${XDG_CONFIG_HOME:-$HOME/.config}/dotfiles/obsidian-vault` の 1 行目。worklog と同じ単一の正本)で、
実値は `home/hosts/vega/obsidian.nix` の 1 か所だけにある(ADR-0034)。宣言があるのに読めないとき
(パスがない、`.obsidian/app.json` がない)は、理由を 1 行出して jsonl に退避する。黙って捨てない。

全機体を vault に寄せることは**未実装(意図あり)**で、いまは vault を持つ機体だけが対象である
(後続の Issue に残す)。

### ノートの形

気づき 1 件 = vault の `inbox/<題名から作った名前>.md` 1 枚。ファイル名はリンクに使えない文字
(`\ / : * ? " < > | # ^ [ ]` と制御文字)を `-` にし、150 バイトを超えるときは文字の境界で切って
末尾に ` ~<hash>` を付ける(`vault-note::note_name`)。同じ題名は同じノートになる
(同じ名前でも `title` と `repo` が違えば、別のノートにする)ので、重複が構造的に起きず、**本文の
行数がそのまま再発の回数**になる(ADR-543 が昇格の合図にしている「同じことの繰り返し」。以前は
既存 Issue へのコメントの数で数えていた)。

```
---
title: "<題名>"
repo: "owner/repo"
status: "open"        # open | fixed | issued | dropped | lapsed
issue: ""             # issued にしたときの URL
pr: ""                # fixed にしたときの URL
first_seen: "YYYY-MM-DD"
signal: "copy-drift"            # 任意。as-code 化の候補のときだけ(以下 4 欄。ADR-1276)
mechanism: "unrepresentable"    # 次から防ぐ手段(5 段)
existing: "拡張:pipeline-map"   # 採用|拡張|自前
drop_reason: ""                 # dropped にしたときの閉じた理由(下)
---
- YYYY-MM-DD <detail>
```

- `signal`・`mechanism`・`existing` は、retro の `codify` などの行(`--retro-add`)が `--add` に構造のまま渡す。
  空の欄はノートに書かない(古い気づきのノートの形は変わらない)。`signal` は語彙
  (`config/agents/codify-signals/vocabulary.json`)の id だけを受け付ける。再発しても最初の値を保つ。
- `signal` を持つノートを `dropped` にするには、閉じた理由 `--reason`(`semantic-judgment` / `unobservable` /
  `preference` / `one-off` / `existing-suffices` / `misread-signal` / `moved`)が必要。`moved` は、直す場所が別の
  リポジトリなので、そのリポジトリの inbox へ `--add` して移したときの理由で、採用でも却下でもないので、日次の較正は数えない。ノートの `drop_reason` に残り、
  再発して `open` に戻ると消える。兆候ごとの採用・却下と理由は、日次の較正が数える(段 6)。

- 再発は本文に 1 行追記する(`O_APPEND`)。同じ日に同じ内容の行は追記しない(冪等)。
- `fixed`・`dropped`・`lapsed` のノートに再発の行が付くと、`status` を `open` に戻す(直したはずのものが
  再発した合図)。`issued` は動かさない(Issue 側で扱う)。書き直しは、状態が変わるときだけで、
  一時ファイル + rename(`vault-note::Locked::replace`)。内容が同じなら書かない。
- 値は JSON の二重引用符文字列で書く(YAML としても正しい)。Obsidian の Properties で引用符なしに
  書き直されても読める。キーの順と、未知のキーは保つ。
- 排他ロックは vault の**外**(`<state>/vault.lock`)に置く。rename でノートの inode が変わるので、
  ノート自体にかけた flock では排他にならない。

Obsidian の Bases(core plugin、https://obsidian.md/help/bases 、取得 2026-10-27)で、
`status` ごとの一覧を作れる。

## なぜ SessionEnd ではないのか

SessionEnd で何かを起票させる案は、ドキュメント上の制約で成立しない:

- `SessionEnd` は decision control を持たない。副作用専用で、exit 2 でも何もブロック
  できず、stderr はユーザーにしか見えない。
- `SessionEnd` の hook は短い時間予算を共有する(設定で引き上げても上限 60 秒)。

(この制約は、気づきを Issue にしなくなった今も、jsonl の行を vault へ移す処理を SessionEnd に
置かない理由になる。移す処理は SessionStart・Stop・`--migrate` で走り、冪等である。)

## 設計判断

| 論点 | 決定 | 根拠 |
|------|------|------|
| スコープ | user グローバル(`~/.claude/settings.json`) | 気づきの記録はプロジェクト非依存。home-manager 配備で全ホストに自動展開 |
| 粒度 | ターン単位・session_id フィルタなし | 気づいた直後の記録が最も文脈が濃い。残骸はどのセッションでも自己修復的に回収される |
| 収集指示の経路 | SessionStart `additionalContext` 注入 | グローバル CLAUDE.md を store symlink にすると `#` メモリ追記が壊れる。skill は受動的ルールの担い手として発火が不確実 |
| 起票 | しない(裁定は `/my-cleanup`) | 毎セッションの起票は些細な Issue を増やし、本当に大事な開発タスクを埋もれさせた。Issue にするのは、本人が選んだ大物・本人の作業が必要なものだけ |
| `go: ask` の行 | `go` は読まない | 起票前の確認を行に持たせる必要がなくなった(裁定は `/my-cleanup`) |
| 縮退 | vault なし・使えない → jsonl。gh 不在 / git repo 外 / GitHub remote 不在 → feedback の指示を出さない | ADR-0005 の binary-existence gating。記録は残り、条件が揃う環境・セッションで回収される |
| jsonl のスキーマ | 最小 JSONL `{"ts", "title", "detail"}`、任意で `repo` | vault のない機体の保存形式。題名のない行は vault に書けず jsonl に残る |
| jsonl の置き場所 | `${XDG_STATE_HOME:-~/.local/state}/claude/wrapup/<slug>.jsonl` | user グローバル機構が任意のリポジトリ(会社リポジトリ含む)の作業ツリーに未追跡ファイルを生やすのは誤コミットリスク |
| slug のキー | 原則リポジトリ単位(`remote.origin.url` の正規化)。remote なし・git repo 外はプロジェクト絶対パスの `/` `.` → `-` 置換にフォールバック | 旧・絶対パス slug は同一リポジトリでも worktree ごとに inbox が分散し、worktree 削除後は orphan 化していた。remote URL 単位に正規化すれば worktree 間で inbox を共有できる |
| repo(ノートの `repo`) | 行の `repo` → 作業中プロジェクトの `origin` の `owner/repo` → jsonl のファイル名(slug) | 同じ題名が別のリポジトリで出ても、別のノートにする |

## inbox の整合性

書き込みを LLM の自由編集に任せると、重複・失敗行の誤削除・並行セッションとの競合を検証できない。
そこでリスクのある操作をすべて `issue-inbox` の決定論的サブコマンドに寄せ、`cargo test` で回帰テストする:

- `--add <inbox> <json1行>` — JSON 検証 + 追記。vault を宣言していればノートへ追記する(上記)。書き込めなかった行は
  jsonl に退避する(`mkdir -p` + flock 追記)。初回利用時にディレクトリが存在せず沈黙する事故を防ぐ。
  **`ts` は省略できる。** `title` を持つ行に `ts` がない(存在しない・null・空文字)とき、システムが現在時刻
  (JST の ISO 8601、`YYYY-MM-DDTHH:MM:SS+09:00`)を先頭に追加する。渡された `ts` はそのまま残す。
  `{"title","detail"}` だけを渡せばよく、`$(date -Iseconds)` を手動で埋め込まない(`$(…)` は
  sandbox の除外パターンにも一致しない)。`title` のない値は、従来どおり `jq -ce .` 相当として通す。
  **余分な引数は拒絶する。** `--add` は `<inbox> <json>` の 2 つだけを受け取る。`--repo owner/repo` などを末尾に追加すると、
  終了コード 64 で終了し、何も書き込まない(以前は警告なく破棄され、cwd のリポジトリのノートに追記されていた。2026-11-16)。
  書き込み先のリポジトリは、JSON の `"repo"` に指定する(`--repo` を受け取るのは `--list-open`・`--collect`・`--set-status` など)。
  **`"repo"` のない行は、行き先(cwd のリポジトリ)と渡した受け箱のパスの食い違いを止める(F94)。** パスが標準の受け箱
  (`github-com-<owner>-<repo>.jsonl`)なのに、`"repo"` のない行の行き先(プロジェクトの `origin`)の slug がそれと異なると、
  終了コード 64 で止まり、何も書き込まない。`"repo"` のない行は cwd のリポジトリに追記され、パスは見ない(以前は、別のリポジトリのパスを渡して
  移管したつもりになっても、cwd のリポジトリのノートに追記され、読み戻して初めて気づいた)。**別のリポジトリへ移すときは、JSON に
  `"repo": "owner/repo"` を書く**(`"repo"` を書いた行は、行き先がその値で決まる設計であるため、パスは何でもよく、検査しない。
  `verdict-escalate` は、セッションの受け箱のパスに、別のリポジトリの行を追加する)。標準の形式でないパスも検査しない。
- `--list-open [--repo R] [--json]` — 状態が open の気づきを、再発の行数の多い順に出す。vault がない
  機体では jsonl の行を同じ形で出す。vault の絶対パスは出さない。`/my-cleanup` の唯一の収集口。
  `--json` には `signal`・`mechanism`・`existing`(なければ空文字)も出る。
- `--collect <dir> [--repo R]` — `/my-cleanup` の収集(#1421)。除外ラベル(`blocked-by-upstream`)を除いた open な Issue
  (番号・題・更新日時)を `<dir>/population.json` に、open な気づき(`--list-open --json` と同じ形)を `<dir>/findings.json` に
  保存する。open な PR(番号・題・head・更新日時・変えるファイル)も `<dir>/prs.json` に保存する(#1561)。`gh issue list` が
  `--limit` と同数を返したら、limit を倍にして取り直す(`gh pr list` も同じ)。
  `--collect-diff <dir> [--repo R] [--touches PATH]…` は、取り直して、保存した結果との差分だけを出す(`+` 増えた、`-` 消えた、
  `~` 更新日時が変わった、気づきは再発の回数の変化。open な PR は `PR #N` つきで、増減と、更新日時か変えるファイルの変化)。
  `--touches` は、計画が触るファイルかディレクトリ(`docs/agents/` のように、その下のすべてに当たる。繰り返せる)で、それを変える
  open な PR を `! PR #N …が、計画の触るファイルを変える: <ファイル>` の行で出す。別のセッションが、計画の根拠にした文書を書き換える
  PR を出していても、Issue の更新日時にも default branch の先頭にも現れない(まだ入っていない)ため、その見落としを防ぐ。差分がなければ
  `no changes`(終了コード 0)、あれば差分の行(1)、取得の失敗や `--touches` の値がない場合は 2。保存した結果は書き換えない
  (`prs.json` がない保存では、PR の増減は出さず、重なりだけを見る)。`--adjudication-items <dir> [--classify <file>] [--rec <file>] [--label L]` は、保存した 2 つの JSON から、
  裁定ページの入力(`<dir>/items.json`。`verdict-view <dir>/items.json` を背景で単体起動して、手元の専用ウィンドウに出す。
  Artifact に出す回は、`reference/verdict-page/` の `build.sh --data` に渡す。ADR-1818)を作る。推奨・根拠は、
  `--classify`(在庫の分類。項目の id → `{disposition, automatable?, bundle?, why?, when?}`)か、`--rec`(項目の id →
  `{rec_option, rec, why, when}` を直接)で渡す。`--classify` の処分は閉じた語彙で、`implement`(`automatable: true` は
  `do-agent`、`false` は `do-me`)・`drop`・`later`・`other` が、裁定ページの `task` の選択肢(`options.json`)の id に
  写る(`crates/issue-inbox/src/collect.rs` の `recs_from_classification`)。語彙の外の処分と、`automatable` のない
  `implement` は、`other` に黙って落とさずエラーにする(終了コード 1、`items.json` は書かない)。両方を渡すと、同じ id では
  `--rec` が勝つ(分類から作った推奨を、項目ごとに手動で直せる)。
- `--inventory <dir> --map <file> [--title-chars N]` — 計画の `## 要求インベントリ` の行(`- Rn: F1 題… / #12 題… — 段1 で実装`)を、
  保存済みの母集団(`population.json`・`findings.json`)と、処分の対応表(項目 → 処分の文。気づきは `F<番号>`(`findings.json` の並びの
  1 始まり)、Issue は `#<番号>`)から標準出力に出力する。同じ処分の項目は 1 行にまとめ、題は先頭 `N` 文字(既定 40)で切り詰める。
  **母集団の全件が対応表に過不足なく 1 回ずつ存在することを検査**し、欠落・母集団にない項目・空の処分がある場合は、理由を列挙して終了コード 1
  で終了する(何も出力しない)。計画の起草時に母集団と対応表を手動で突き合わせた際、欠落や重複が生じていた(F9)。
- `--list-lapsed [--repo R] [--json]` — 状態が `lapsed`(`open` の放置が失効した)の気づきを、`--list-open` と同じ形・同じ並びで
  出す。`/my-cleanup` は `--list-open` だけを集めるので、失効したものは、ここで見て、`--set-status` で `fixed`・`dropped` に進める
  (再発すれば `--add` が `open` に戻す)。`lapsed` は vault にだけある状態で、jsonl の機体では何も出ない。
- `--sweep [--dry-run] [--as-of YYYY-MM-DD]` — `open` のまま最後の行から 14 日以上たった気づきを、全リポジトリについて
  `lapsed` にする(ADR-1381)。日次の `promotion-detect` が同じ関数を呼ぶ。`--dry-run` は書かずに対象を数える。
  `--as-of` は見積り用で `--dry-run` とだけ使える。冪等(`lapsed` は `open` でないので二重に書かない)。
  vault を宣言していない機体では何もしない。
- `--set-status <title|note> <fixed|issued|dropped> [url] [--repo R] [--reason R]` — ノートの frontmatter だけを
  書き換える(本文はバイト単位でそのまま残す)。第 1 引数は、題名の完全一致か、`--list-open --json` の `note`
  (vault では `inbox/<名前>.md`、jsonl の機体では `jsonl:<repo と題名から決まる 8 桁のハッシュ>`)、または vault のノート名の末尾の
  ハッシュ `~<8 桁の 16 進(小文字)>`(長い題名のノートの名前の ` ~<hash>.md`。`note` を `jq` で写さずに指せる。F67)。ノート名は題名と
  衝突時のハッシュで一意になるので、`note` で指せば 1 枚に決まり、長い題名を打ち間違えず、先頭一致の補助も不要。
  jsonl の機体では、その行を取り除く(`<inbox>.filed.jsonl` に退避)。`--reason` は `dropped` のときだけで、`signal` を持つノート(as-code 化の候補)では必須。jsonl の
  機体では行を取り除くので、理由の記録先がない(較正は vault の機体だけで効く)。
- `--check-dup "<title>" [repo]` — `gh issue list --search` で同名 open Issue を検査する。
  exit 1 = 重複(一致した Issue 番号を stdout に 1 行出す)、exit 3 = 判定不能。Issue を作る前に、
  `/my-cleanup` と promotion-detect が使う。gh は 10 秒でタイムアウトし、プロセスグループごと打ち切る
  (exit 3。#1129)。Stop で起票を求めていたころの「失敗した照会のあと、変化のない行を保留する」台帳
  (`--check-dup --inbox --session-id`、`lookup_failure`)は、保留する相手の指示がなくなったので削除した。
- `--mark-filed <inbox> <json1行>` — jsonl の**行全体の完全一致で先頭 1 行だけ**削除
  (`ts` は一意性を保証しないため削除キーにしない)。flock + tmp+mv。削除した行は
  `<inbox>.filed.jsonl` に tombstone として追記してから mv する(#297)。vault のない機体の消化手段。
- `--migrate <project-dir>` — 旧 slug の inbox の回収(下の節)と、jsonl に残った行の vault への移行。

jsonl の flock は `--add` と `--mark-filed` の両方が取る。vault 側は `vault-note` の
`<state>/vault.lock` が排他する。どちらの経路も、jsonl のロックを取ってから vault のロックを取る順に
固定してあり、逆順で取る経路がないのでデッドロックしない。

削除したサブコマンド: `--procedure`(起票の手順書)、`--chores-begin` / `--chores-end`
(`/my-cleanup` の実行中に Stop の起票指示を黙らせる印。#820)。Stop が気づきの起票を
求めなくなったので、黙らせる対象がない。呼ぶと「削除された」と断って exit 1 する。

## slug のリポジトリ単位化と自己修復マージ

worktree ごとに絶対パスが変わる旧 slug 方式では、同一リポジトリでも inbox が
worktree の数だけ分散し、worktree 削除後は誰も読まない orphan として残り続けた。
`repo_slug()` は `git config --get remote.origin.url` を正規化して
`<host>-<owner>-<repo>` 形式の slug を作る(scheme・認証情報・`.git` suffix・
大文字小文字・https/ssh/scp 表記の差を吸収)。remote がない、または git repo 外
なら従来の絶対パス slug にフォールバックする。

過去に書かれた旧 slug の inbox を回収するため、`--migrate <project-dir>`
サブコマンド(Stop hook 本体と `wrapup-session-start` の双方が毎回呼ぶ)が
自己修復マージを行う。安全性はこのリポジトリの inbox 整合性モデル(上記)を壊さないことを
最優先に設計している:

- 使用中になり得る `<inbox>.lock` は削除・再作成しない(#297)。unlink すると、既にその lock を
  open/flock 待ちしている別プロセスとの相互排他が壊れる。orphan のまま残る lock ファイルは空なので
  実害はない。新旧両方の lock を取るのはこのマージだけで、全呼び出し箇所が「新 → 旧」の同一順序で
  取得するためデッドロックしない。
- 空ファイル判定もロック取得後に行う(空判定直後に並行 `--add` が書いた行を消さないため)。
- 新ファイルへは append のみ(truncate/rewrite する経路を持たない)。dedup は
  行全体の完全一致。
- 旧の全行が新に存在することを確認できたときだけ旧本体を削除する。1 行でも欠ければ残して次回
  呼び出し(次セッション)に再試行を委ねる(冪等)。

移行後も、旧パスを埋め込んだ SessionStart 注入を持つ長命セッションが
リテラル旧パスへ `--add` して旧ファイルを再作成することがあり得るが、
次にどのセッションの hook が起動しても `--migrate` が毎回走るため自己修復される。

jsonl から vault への移行(`drain_to_vault`)も同じ契機で走る。**そのプロジェクトの** jsonl の行だけを
移す(別のリポジトリの jsonl は、そのリポジトリでセッションが始まったときに移る。jsonl の
ファイル名から owner/repo を逆算できないため)。読めない行と vault に書けなかった行は jsonl に残し、
移した行は `<inbox>.filed.jsonl` に退避する。

## 検証

- `cargo test -p wrapup-stop-gate -p issue-inbox -p vault-note -p session-wrapup` — vault のノート
  (`vault_inbox.rs`)・縮退・`--add`/`--mark-filed`/`--check-dup`・SessionStart 注入の回帰テスト
  (CI の `ci.yml` でも実行)。テストは `OBSIDIAN_VAULT` と `XDG_CONFIG_HOME` を消した一時環境で走り、
  実機の vault に書かない。
- 手動 E2E は vault を宣言した機体で `issue-inbox --add` して `inbox/` にノートができること、新しい
  セッションの SessionStart 注入に未裁定の件数が出て、ターン終了時に Stop が起票を求めないことを読む。

## feedback 型 auto memory の経路(#328)

wrap-up inbox は「今回のタスクのスコープ外だが記録する価値がある気づき」だけを対象にしており、
ユーザーから受けた作業方針上のフィードバックを Claude Code の auto memory
(`~/.claude/projects/*/memory/*.md`、frontmatter `metadata.type: feedback`)に保存するケースは
対象外だった。実測(2026-09-23)では、ローカル auto memory の `type: feedback` ファイル 17 件中
14 件が Issue 化されずローカルに閉じたままだった。

`wrapup-stop-gate` の同じ Stop 本体に、inbox とは独立した検査を追加してある: 今セッション中に更新された
`type: feedback` メモリで `#N`(Issue 番号)参照がないものを検出して、Issue 化を促す。**今は Stop が出す
指示は、この 1 つだけ**である(気づきの inbox は指示を出さない)。「今セッション」の境界は
`wrapup-session-start` が touch する stamp ファイル
(`~/.claude/wrapup-stop-gate/feedback-session/<session_id>.stamp`)の mtime を基準に `find -newer` で
判定する。stamp がない(SessionStart 未実行など)場合は判定不能として何もしない側に倒す(ADR-0005 と
同じ fail-open)。

更新時刻だけでは、同じ時間帯に走る別セッションが書いたメモリも「今セッションが更新した」と数える。
auto memory は frontmatter の `metadata.originSessionId` に書いたセッションの id を持つので、**この欄が
あって今のセッションの id と違うメモリは除く**(`crates/issue-inbox` の `feedback_memories`。欄は frontmatter
の中だけを読み、本文中の同じ語は読まない)。欄がない古いメモリは、従来どおり更新時刻だけで帰属させる。
限界: セッションを引き継いで id が変わると、前の id で書かれたメモリは「別セッション」になって指示の
対象から外れる(指示が出ない側に倒れる)。

原則そのもの(不可視なローカルメモに閉じ込めない)は共有 AGENTS.md、
auto memory 固有の配線は `config/claude/CLAUDE.md` に持つ。

## 判定レッジャーからの自動集約行(ADR-478)

`verdict-escalate`(`crates/verdict-escalate`)が、`bleep` のような自作
ガードレールの判定レッジャー(`agent-verdicts/*.jsonl`)をセッション単位で
集約し、同一 fingerprint(ツール・reason_id・match_class・マッチ語の
ハッシュ)で閾値(既定 3 回)以上 deny/ask された場合に inbox へ 1 行を
追記する。詳細は[ADR-478](../adr/478-agent-verdict-ledger.md)と
[`verdict-escalate.md`](verdict-escalate.md)を参照。

この経路が書く行は、最小スキーマに `repo`(任意、`"owner/repo"`: ノートの `repo`)と
`go`(任意、`"ask"` 固定)を追加する。`go` は、以前は「起票前に人間の明示的な GO が必要」という印で、Stop の
指示が AskUserQuestion で確認させていた(ADR-478 D6)。気づきが起票されなくなったので、
`go` は読まない — 裁定は `/my-cleanup` で行い、「収集・集約は自動、Issue にするのは人間が
選んだもののみ」は同じ形で保たれる。

## 消化経路

溜まった気づきは、[`my-cleanup` スキル](my-cleanup.md)が `--list-open` で集め、再発の
回数の多い順に本人が裁定する。直せるものは Issue を経ずに stacked PR で直し(`--set-status fixed`)、
大物と本人の作業が必要なものだけが Issue になる(`--set-status issued`)。捨てるものは `dropped`。
**ノートは直接編集しない**(読み書きは `--add` / `--list-open` / `--set-status` を介する)。

## 状態と再開の規則(語彙 JSON)

気づきの状態と事象は `config/agents/wrapup-inbox/vocabulary.json`(`object: "inbox-finding"`)に書く(ADR-1297、書式は
[`state-vocabulary.md`](state-vocabulary.md))。語彙は実装の記述で、実装を駆動しない。コードの挙動は変えていない。

| 状態 | 終端 | 意味 |
|---|---|---|
| `open` | いいえ | 本人の裁定を待つ。`/my-cleanup` が再発の多い順に見せる |
| `fixed` | いいえ | 直した。**再発すると `open` に戻る**(閉じているが、再発を待つ) |
| `dropped` | いいえ | 捨てた。**再発すると `open` に戻る**(`drop_reason` は消える) |
| `lapsed` | いいえ | `open` のまま最後の行から 14 日以上たった。**再発すると `open` に戻り**(時計は再発の行から数え直す)、`--set-status` で `fixed`・`dropped` にも進める。`--list-open` と件数通知には出ない |
| `issued` | はい | Issue にした。以後は Issue が追い、**再発しても `open` に戻らない** |

- 再開: `fixed`・`dropped`・`lapsed` に再発の行が付くと `open` に戻る(事象 `reopen`、機械が行う)。再発を別の項目にはしない
  (同じ題名は同じノートで、本文の行数が再発の回数)。`issued` は、行は追記するが状態を動かさない。
- 失効(ADR-1381。ADR-1297 の「失効の状態は設けない」を改めた): `open` のまま最後の行(初出か再発)から 14 日以上たった気づきは、
  日次の `promotion-detect`(`node:promotion-detect`)が `issue-inbox --sweep` と同じ掃除で `lapsed` にする(事象 `lapse`、機械が行う)。
  全リポジトリのノートが対象で、セッションを始めたかどうかに依らない。これが、裁定待ちの項目の性質 P1 を満たす手段
  (対応表 `config/agents/vocabulary/refinements/inbox-finding.json`。`lapsed` は抽象の `settled` に写る)。
  セッション開始時の hook(`session-wrapup start`、`node:session-wrapup-start`)の「未裁定の気づきが N 件ある」(事象 `remind`)は、
  失効の前の通知として残る。数えるのは作業中のプロジェクトの `open` だけである。
- 片付けの提案: この通知は、未裁定が 10 件以上、または最後の行から 7 日以上(失効の 14 日の半分)たった `open` があるとき、
  エージェントに「本人に一言で `/my-cleanup` を提案し、望むときだけ実行する」ことも指示する(`crates/session-wrapup` の
  `should_suggest_cleanup`、しきい値は `CLEANUP_PENDING_THRESHOLD` と `CLEANUP_STALE_DAYS`)。経過日数は
  `issue_inbox::vault::oldest_open_age_days` が、失効(`sweep`)と同じ「最後の行の日付」の時計で求める。前回いつ片付けたかの
  記録は追加しない(書き忘れで壊れる記録を作らず、既存の inbox の記録から導く)。vault のない機体の jsonl は時計を持たないので、
  件数の条件だけで判定する。朝の机の通知役(`daily-desk-reminder`)の「未実施なら提案する」と同じ型である。
- `lapsed` は `--set-status` で書けない(掃除だけが書く)。`lapsed` から `issued` へは語彙の遷移に含めない(Issue にするには、再発して
  `open` に戻ってから)。
- `--set-status` は現在の状態を見ずに状態を書く(`issued` から `open` へも書ける)。語彙の `fix`・`file`・`drop` は
  `open` からの遷移として書いてあり、これが想定する使い方である。

### 語彙と実装の照合の方法

`cargo test -p issue-inbox`(`vault.rs` の `vocabulary_matches_vault_rules`)が、語彙を `include_str!` で読み、実装の
実際の動きから導いた集合と突き合わせる: 状態は `STATUSES`、`--set-status` の行き先(`lapsed` を除く)は `fix`・`file`・`drop` の `to`、
`sweep` を実際に動かして得た `lapse` の `from`・`to`(と、時計の日数 `timers.lapse_after_days`)、
再発で `open` に戻る状態は `add_item` を実際に動かして得て `reopen` の `from`、終端は戻らない状態(`issued`)だけ。
語彙だけ、または実装だけを変えるとテストが落ちる。

## 待ちターンでは出さない(#854)

バックグラウンド処理の完了を待つターンでは、retro の指示も feedback の指示も出さない。仕組みと限界は
[`retro.md`](retro.md) の「待ちターンでは出さない」に書いた。

## 再発の記録(重複を捨てない)

同じ気づきが何度出ても再発回数がどこにも残らないと、ADR-543 が散文 → script → gate への昇格の合図に
している「同じ規範違反が繰り返し起きる」が見えなくなる(以前の手順書は、重複を黙って捨てていた)。
ノートの本文の行数が再発の回数である。`--list-open` が回数の多い順に返すので、`/my-cleanup` は
繰り返されているものから裁定する。日次 timer で自動検出する仕組みは持たない(繰り返し見落としが
起きたときに、ADR-543 の昇格型に従って検討する)。先行例は Google SRE Workbook ch.10
"Postmortem Culture"(https://sre.google/workbook/postmortem-culture/、取得 2026-10-02)で、
action item に追跡番号を持たせ、繰り返しを傾向として見る。
