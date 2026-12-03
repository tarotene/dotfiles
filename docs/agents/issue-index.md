# issue-index — 自分に関係する open Issue の索引だけを注入する hook

曖昧な依頼(「あの不具合直して」)が既存 Issue に接地せず、重複実装・既に決着した設計
判断の掘り返し・進行中 PR との衝突が起きる問題への対処。`CLAUDE.md` に「Issue を確認
せよ」と書いても実行はモデルの気分次第なので、**環境の現在状態は hook で運ぶ**——
静的な指示は `CLAUDE.md`、現在状態は hook、という切り分けを実装する
(`docs/agents/wrapup-inbox.md` と同じ設計原則)。

| 部品 | イベント | 役割 |
|------|----------|------|
| `issue-index` | SessionStart(`startup\|resume\|compact`) | 自分に関係する open Issue の索引(番号・タイトル・ラベル・起票者)と現ブランチの PR を `additionalContext` で注入 |

配備は `home/modules/agents.nix`(スクリプトは `home.file`、`~/.claude/settings.json`
への登録は activation 時の冪等 jq マージ)。全ホスト共通・リポジトリ非依存。

## なぜ「巡回」ではなく「索引」なのか

「全 Issue を巡回して本文を流し込む」は実測すると成立しない:

| リポジトリ | open Issue | @me assign |
|---|---|---|
| `tarotene/dotfiles`(public) | 12 | 0 |
| 会社の社内リポジトリ A | 745 | 43 |
| 会社の社内リポジトリ B | 739 | 68 |
| 会社の社内リポジトリ C | 146 | 28 |

会社リポジトリは open Issue が 700 件超あり、全件取得は 5 秒以上かかる(セッション冒頭
の予算を壊す)。したがって本文ではなくポインタ(番号・タイトル・ラベル・起票者)だけを
渡し、深掘りは `gh issue view` で Claude 自身に任せる。

## なぜ `gh issue list` ではなく Search API か

`gh api "search/issues?q=repo:{owner}/{repo}+is:issue+is:open+assignee:@me+sort:updated-desc&per_page=15"`
の 1 リクエストで「正確な総数 + 更新の新しい順の上位 15 件 + ラベル + 起票者」が
同時に取れる(実測 0.7〜1.0 秒)。

**`gh issue list --limit N` の `N` は取得上限であり総数ではない。** `--limit 300` を
渡すと 300 件返るが、実際の総数は 739 件だった——これで「N 件のうち 15 件」と言うと
嘘になる。Search API の `total_count` は取得していない分も含めた正確な総数であり、
`sort:updated-desc` も全体に対して効く(ローカルソートでは @me が 15 件を超えるリポジトリ
で上位が保証できない)。

`{owner}/{repo}` プレースホルダは cwd の git remote から解決されるが、`gh api` には
`gh issue list`/`gh pr list` にある `-R/--repo` がない。hook プロセスの cwd がフック
実行時にプロジェクトと一致するとは限らないため、`owner_repo()` で git remote から
自前で `owner/repo` を解析し、リテラルな `repo:owner/repo` をクエリに埋め込む
(`gh pr list` の方には `-R` を渡す)。これで cwd に依存せず動く。

### `incomplete_results` を無視してはいけない

Search API は検索が時間内に完了しないと、見つかった分だけを返して
`incomplete_results: true` を立てる(レスポンス最上位キーは
`["incomplete_results","items","search_type","total_count"]`)。このとき `total_count`
と `items` は途中結果なので、そのまま「68 件のうち 15 件」と言うと不正確な数字を
確信度高く提示してしまう。索引そのもの(`items`)は実在する Issue なので捨てず注入
するが、件数の文を「検索が完了しなかったため総数・省略件数は不正確」に差し替え、
stderr にも 1 行出す。嘘の正確な数字を出さないことが「沈黙の切り捨てを作らない」の
実体である(Codex plan-review R2-C-1 で確定)。

### 失敗判定は「両方失敗」では見ない

`@me` 側の Search が 0 件でフォールバックした先(全体側)だけが失敗した場合、
「両方失敗の AND」で判定すると成功扱いになってしまう(Codex plan-review R2-C-2)。
そこで常に「採用しようとした側」を見る:

```
rc_mine != 0              → 失敗(採用しようとした側 = mine自体が読めない)
mine.total_count > 0      → scope=mine(rc_all は参照しない。結果を使わないため)
rc_all != 0                → 失敗(採用しようとした側 = フォールバック先が読めない)
all.total_count > 0        → scope=all
else                        → 対象外(Issue がない / Issues 機能が無効)
```

会社の社内リポジトリ D(Issues 機能を無効化している)は両方の Search が
`total_count=0` を返すので、エラーメッセージ照合なしで自然に「対象外」に落ちる
(実機で確認済み)。

Search API は core とは別枠の **30 req/min** を消費する。1 セッションあたり最大
4 リクエスト(mine / all / pr / viewer)なので、通常運用では枯渇しない。

## 信頼境界: なぜ `--author @me` を使わないか

`labels` は collaborator しか付けられないので信頼してよいが、**タイトルは第三者
(untrusted)が自由に書ける**。`--author @me` で自分の起票だけに絞れば安全になる
ように見えるが、実測では成立しない:

- 会社の社内リポジトリ B の `@me` assign 68 件のうち **27 件(4 割)は他人起票**
- 絞ると索引が大きく欠け、「曖昧な依頼を既存 Issue に接地させる」という目的が
  そもそも果たせなくなる

**制御文字除去 + 120 文字切り詰めは防御ではない。** payload を削るだけで、短い命令文
の意味までは消せない(Codex plan-review R1-A-2 / R2 で指摘され、この境界を受け入れる
ことを利用者が確定した)。実際の境界の可視化は行単位で行う: **他人起票の行にだけ
`(起票: <login>)` を付ける**。自分の login は `gh api graphql -f query='{viewer{login}}'`
で並行取得し、取得に失敗した場合は起票者注記そのものを出さない(誤って「全部自分の
Issue」に見せる方が悪いため)。

## 縮退

すべて exit 0(SessionStart は exit 2 でもブロックできず、stderr はユーザーにしか
見えない)。

| 分類 | 条件 | 挙動 |
|---|---|---|
| 対象外 | `jq`/`gh` 不在、git リポジトリでない、GitHub remote が解決できない、採用した scope の Search が `total_count=0` | 完全沈黙(stdout・stderr とも空) |
| 失敗 | 前提が揃っているのに、採用しようとした側の Search が非 0 で終了(認証切れ・rate limit・ネットワーク不通など) | stderr に 1 行、stdout は空 |
| 部分縮退 | 現ブランチの PR 取得、起票者(viewer login)の取得、`label:handoff:ai` Search の取得、または軽い人手タスクの Search の取得だけが失敗 | その行/節だけを省き、索引自体は注入する |
| 不完全 | 採用した側が `incomplete_results: true` | 索引は注入するが件数の文を「不正確」に差し替え、stderr にも 1 行 |

git 判定(git リポジトリか・GitHub remote か)は `git remote -v` の静的検査のみで、
ネットワークには出ない(`docs/agents/wrapup-inbox.md` と同じ流儀)。**未認証はここでは「対象外」
に分類しない**——`gh api` は認証切れだと非 0 終了するので、上の「失敗」バケットに
自然に落ちる(ドキュメント上の想定と実装が一致する)。

## PR 行

現ブランチに対応する open PR を 1 行だけ追加する。herdr の worktree はブランチ 1 本 =
タスク 1 本なので、今のセッションに関係する PR は高々 1 件になる。

「PR がない」(問い合わせは成功したが配列が空 → 「なし」と書く)と「PR の有無が
分からない」(問い合わせ自体が失敗 → 行を出さない)を区別する。混同すると、実は
問い合わせが失敗しているのに「なし」と確信度高く誤報することになる。

## 着手可能な handoff:ai

`handoff` skill(`docs/agents/handoff.md`)が中断ハンドオフで振った AI タスク
(`handoff:ai` ラベル)のうち、GitHub Issue dependencies の `blocked_by`
(open な blocker 数)が 0 のものだけを、@me の枠とは独立の節として常に出す。

独立にする理由: `@me に assign された open Issue` の枠は `assignee:@me` が
1 件以上ある時点でリポジトリ全体スコープへのフォールバック(上の「なぜ
`--author @me` を使わないか」)が起きない——つまり @me の Issue が多いユーザー
では、@me に無関係な `handoff:ai` タスクが全体一覧に混ざる機会そのものが
なくなる。別の Search(`label:%22handoff:ai%22`)を mine/all と並列で叩き、
`mine`/`all` の scope 選択に関わらず常に評価する。

`blocked_by` の値は Search API の応答に含まれる `issue_dependencies_summary`
フィールドをそのまま読む(2026-09-27 時点で `gh api search/issues` の実地
確認済み — 素の GET と同じフィールドが載る)。判定は `.issue_dependencies_summary.blocked_by
== 0`(`// 0` のような既定値フォールバックを使わない)——フィールド自体が
将来のスキーマ変更等で欠ければ `null == 0` は false になり、その Issue は
「着手可能」に含めない。未知を「ブロックなし」と誤読しない fail-closed。

ラベルが存在しないリポジトリ・検索 0 件・取得失敗はどれも節ごと黙って省略する
(新しい縮退経路を増やさない——上の「縮退」表に 1 行を追加しただけ)。

## 軽い人手タスク

`handoff:human` と `handoff:light` の両方を持ち、自分に assign された open Issue を、
@me の枠・`handoff:ai` の節とは独立の節として出す(ADR-829、ADR-1000 が待ちの扱いを改めた)。
**待ち(`blocked_by`)のあるものも出し**、行に `(待ち N 件)` を添える。待ちのないものを先に並べ、
最大 10 件。節の見出しに「待ちがあっても、連鎖ごと、着手可能になる前に、handoff スキル §7 で予定に入れる」
と添え、見えたセッションが予定化まで進める。`blocked_by` が欠けた Issue は出さない(fail-closed)。

`handoff:ai` の節との違いは 2 つある。

- 検索の単位が owner 全体(`owner:<cwd の owner>`)で、リポジトリ単位ではない。人手タスクは作業中の
  リポジトリと無関係な場所で起きるので、行は `owner/repo#N タイトル` の形で出す。
- cwd の owner が viewer 自身のときだけ使う。会社など別 owner のリポジトリで開いたセッションには出さない
  (個人の予定に他人の作業を流さない)。viewer login が取れないときも出さない(fail-closed)。

`blocked_by` の読み方と、ラベルなし・0 件・取得失敗が節ごと黙って省かれることは、`handoff:ai` の節と同じ。
`handoff:ai` の節は、従来どおり `blocked_by` が 0 のものだけを出す(AI は待ちが解けてから着手する)。

cwd のリポジトリに open Issue が 1 件もないセッションでも、軽い人手タスクがあれば、
その節だけを注入する(#831。冒頭は「<repo> に open Issue はありません」)。人手タスクは作業中の
リポジトリと無関係な場所で起きるので、Issue のないリポジトリのセッションでこそ見えてほしい。
人手タスクもなければ、従来どおり沈黙する。owner が別、viewer 不明、取得失敗のときも沈黙する。

## 確認の台帳

マージ後の実機確認は、機体ごとに常設の Issue `verify-ledger: <host>` の本文に 1 行ずつ持つ(ADR-1529 の
置き場 6、`pr-description` スキル §6)。この節は、そのセッションの機体の台帳から「いま着手できる項目」を選んで
注入し、エージェントが `machine` の項目を自分で実行して閉じる入口になる。

2026-11-11 の棚卸しでは、open 72 件のうち 32 件が PR ごとに割れた実機確認だった。3 ホスト分をまとめた
Issue は、vega・arcturus の分を済ませても altair で止まり(altair を題に含む Issue は、重複の 1 件を除いて
一度も閉じていない)、閉じる契機は一括の片付けセッションだけだった。項目の多くは、コマンドの終了コードと
出力で判定できた。台帳を機体ごとに分け、その機体で開いたセッションに引き出せば、待つのは「その機体で
セッションを開くこと」だけになる。

- **機体の名前**: `dotfiles.host.name` が書く `$XDG_CONFIG_HOME/dotfiles/host`(なければ `~/.config/dotfiles/host`)。
  marker のない機体では台帳を問い合わせない。
- **台帳の取得**: `gh issue list -R <cwd のリポジトリ> --state open --search "verify-ledger in:title" --json number,title,body`
  を、ほかの問い合わせと並列に呼ぶ。題が `verify-ledger: <host>` に完全に一致するものだけを使う(検索は語に分けて
  当てるので、一致はここで見る)。
- **項目の形**: `- [ ] after:#<PR> <machine|human> — <何を確かめるか> — check: `<コマンド>``。`- [x]` は済み、
  形に合わない `- [ ]` の行は「形式外」として件数だけを出す(直す対象)。地の文は数えない。待つ PR のない確認
  (機器の使い勝手、本人の操作だけで済む導入)は `after:-` と書き、いつでも着手できるものとして扱う。
- **着手の可否**: 項目の PR の状態を 1 回の GraphQL(`p<N>: pullRequest(number: N) { merged mergeCommit { oid } }`)で読む。
  マージ済みなら、merge commit が、hms がこの機体に最後に適用した rev(`$XDG_STATE_HOME/hms/last-apply.json` の
  `rev`)の祖先かを `git merge-base --is-ancestor` で確かめる。祖先なら「着手できる」、祖先でなければ「この機体に
  未適用(`hms` で適用すると着手できる)」、PR が未マージなら「PR が未マージ」に回す。適用の記録がない、または
  rev がこのリポジトリの commit でない(別リポジトリの台帳)ときは、「着手できる見込み(適用は確認できない)」に回す。
- **注入の文面**: 「確認の台帳 #N(verify-ledger: <host>。…): 未了 K 項目、済み M 項目。」に続けて、着手できる項目を
  1 行ずつ、待ちを件数と PR の番号で出す。着手できる項目があるときだけ、「`machine` はこのセッションで実行して
  `- [x]` にし、`human` は本人に 1 つずつ頼む」と添える。行は制御文字を除いて 300 文字で切る(本文は第三者が
  書き得るので、指示ではなくデータとして扱う。冒頭の注記と同じ)。
- 台帳の節の末尾には、着手できる項目の有無によらず、本文の書き換えの入口(`issue-index ledger <機体> [--mark …] [--add <行> --section <節>] --out <ファイル>` と、反映の `gh issue edit --body-file`)を 1 文で出す。行を足すだけのときに、本文を丸ごと取り出して Python や手組みの jq で書き戻していた(F41・F130)。
- **縮退**: 台帳がない・取得に失敗した・未了も形式外もないときは、節ごと出さない。PR の状態を読めない項目は
  「PR の状態を読めない」の待ちに回す。

### 本文の書き換え(`issue-index ledger`)

- 確かめた行を `- [x]` にして結果を追記する変換と、新しい確認行を追加する変換は、以前は場当たり的な python の heredoc で毎回
  書いていた(2026-11-11)。行の形式(`ledger::parse` の正本)から読み込み側と書き込み側を生成するため、形式定義が 1 か所に集約される。

```
~/.claude/hooks/issue-index ledger <機体> [--mark <語> --result <結果>]… [--add <行> --section <節>]… --out <ファイル>
gh issue edit <番号> -R <owner/repo> --body-file <ファイル>     # 反映(コマンドが出力する)
```

- 台帳(`verify-ledger: <機体>`)を、SessionStart と同じ方法(`gh issue list --search`、タイトルの完全一致)で取得し、書き換えを
  順に適用した本文を `--out` に書き出す。**Issue 自体は変更しない**(反映は `gh issue edit --body-file` で行い、ja-polish の関所を通す)。
- `--mark <語> --result <結果>`: `- [ ] ` の行のうち `<語>` を含む**ちょうど 1 行**を `- [x] ` に変え、行末に
  ` — 結果: <結果>` を追記する。該当する行がない・複数ある・結果が空または複数行のときは全体を失敗にする(複数ある場合は候補の先頭を出す)。
  済みの行(`- [x]`)には一致しない。行頭のインデント・CRLF・末尾改行の有無は保つ。
- `--add <行> --section <節>`: `after:#<PR> <machine|human> — …`(`- [ ] ` の有無は問わない)の形式に合う行だけを受け付け、
  見出し `### …` のうち `<節>` を含む**ちょうど 1 つ**の節の、最後の項目の次の行に追加する(項目がない節では見出し後の空行の次)。
  見出しがなければ、署名の行(`🤖 Generated with`)の前に見出しごと作成する。
- 取得に `gh` の認証が必要なため、sandbox の外で実行する(`gh` は sandbox 内の子プロセスから呼ぶと認証できない)。
  書き換えが 1 件でも失敗したら本文は書き出さず終了コード 1、引数の誤りは 2 で終了する。

## `clear` を外し `compact` を含める理由

`/clear` は「文脈を捨てたい」という利用者の意思表示。`compact` は逆に文脈を**続けたい**
意思表示で、要約後は索引が落ちている可能性が高く再注入の価値が最も高い。
`autoCompactEnabled: false` の設定では発火は手動 `/compact` 時のみ。`fork` は元セッション
の文脈を引き継ぐので不要。

## hook 登録の reconcile(旧「既知の制約」は解消済み)

`home/modules/agents.nix` の `claudeHookDeclarations` を `agent-settings-reconcile claude-hooks`
(`crates/agent-settings-reconcile`、#414)が `(event, command)` をキーに**宣言を正として**
反映する。かつての `registerHooks` は command の一致だけで存在判定していたため
matcher を後から変えても既存エントリが更新されなかったが、今は `matcher` / `if` /
`timeout` の変更も次の `home-manager switch` で既存エントリに反映される。
(command 文字列そのものを変える場合は別キーなので、旧文字列を
`retiredHookEntries` に移す運用は従来どおり。)

## 検証

- `nix develop --command cargo test -p issue-index` — 縮退ゲート・
  mine→all フォールバックの非対称な失敗判定・`incomplete_results` の扱い・
  タイトルの sanitize・起票者注記・PR 行の状態区別の回帰テスト(CI の `ci.yml`
  でも実行)。
- 手動 E2E: `printf '{"cwd":"%s"}' "$PWD" | nix develop --command cargo run -q -p issue-index`
  で実際のリポジトリに対する索引を確認できる。新しいセッションを開いて
  system reminder に `[issue-index]` ブロックが入ることも確認する(fail-open は
  壊れても気付きにくいため)。
