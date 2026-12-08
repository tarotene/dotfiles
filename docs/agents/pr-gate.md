# PR completion barrier — Stop の 1 点だけで CI 待ち・push 忘れを弾く

herdr の並行 worktree セッションで起きる事故のうち、ローカル hook で扱える 6 つ
(CI 待ちのまま完了を宣言する／push し忘れたまま完了する／push 済みなのに PR を
作らないまま終わる／PR を Issue に繋がないまま終わる／見た目の変更なのに視覚証跡が
ないまま終わる／stacked PR チェーンを GitHub 上の stack にリンクしないまま終わる)を
Stop hook で hard gate する仕組みの設計記録。実装は
`crates/pr-gate`(Rust。旧 `config/claude/hooks/pr-gate.sh` を #415 /
ADR-0024 Stage 4a で移植)、デプロイは
`home/modules/agents.nix`。main ブランチが進んだことに気づかない点と未コミット変更は
advisory に留める。

「push し忘れたまま完了する」は PR が既にある前提の判定(`G_push`)だけでは、
**PR を作る前**という最も起きやすい場面を素通ししていた。`G_unpushed` がその領域を
塞ぐ。同様に base 鮮度・`[gone]` ブランチ・残骸 worktree の advisory は、以前は
「open PR がなければ SessionStart も完全沈黙」だったため、PR 作成前のセッションでは
一切表示されなかった。詳細は下の各節。

## 強制力はどこに置くか

Hooks を PR の SDLC に絡めるとき、選択肢は次の 3 段階ある。

```
PreToolUse(git push)  … push という「行為」を弾く
PostToolUse            … push の「後」に何かする
Stop                    … 「完了しよう」とした瞬間に弾く
```

このリポジトリでは **Stop の 1 点だけ**に強制力を置いた。

### `PreToolUse(git push)` を採らない理由

この choke point には既に `config/git/hooks/pre-push`(home-manager がグローバル配備、
`core.hooksPath` で全リポジトリに適用)があり、worktree からの push を全面ブロックしている。
除外を試みた PR #21 は CLOSED で終わっており、運用は「`--no-verify` で通す・都度ユーザーに
確認する」に定着している。ここに 3 枚目の push ガードを重ねると、`--no-verify` の判断が
「pre-push 用」「pr-gate 用」のどちらへの回答か曖昧になる。

stale base や `--force` を弾く発想自体も採らない。理由は次の「G_base を弾かない理由」と同じ
——履歴改変の安全境界は既存のツール(会社側の別リポジトリで運用している専用の
rebase ツール)に委譲する。

### `PostToolUse` の async CI watcher を採らない理由

Claude Code の command hook の `async: true` と、「後から Claude の context に結果を注入する
非同期機構」は文書上どちらも存在しない。仕様として成立しないため検討の対象外とした。

### Stop を選ぶ理由

Claude が「完了しました」と言おうとする瞬間は、CI・push・base の状態がすべて確定している
唯一のタイミングである。push の可否は既存の `pre-push` に任せ、pr-gate は「終わろうとした
時点で本当に終わっていいか」だけを見る。

## G_base / G_worktree を block にしない理由

会社側で運用している別のリポジトリの Issue は、まったく同じ「base 追従の
stale をどう扱うか」をすでに決着させている:

> 検出は決定的な shell script、Hook は adapter。script がやるのは inspect と `git fetch`
> まで。ローカル履歴の改変(rebase)・リモートへの force-push は人間が明示起動する
> `/aocs-rebase` に委譲する。

`G_base`(origin/base に対する ahead/behind)を block にすると、Claude は rebase →
force-push という履歴改変に入る。この環境では `pre-push` + `--no-verify` の判断が絡む上、
squash merge のみで linear history は自動的に保たれるため、merge-time の実害は限定的
(並行 PR がぶつかるのは base の差分をレビューで見落とすリスクだけで、GitHub 側が
conflict を検出したらそもそも merge できない)。同じ理由で `G_worktree`(未コミット変更)も
block にしない —— PR があるブランチで WIP を残して終わるセッションを全部止める価値はない。

どちらも **advisory**(block するときだけ相乗りで伝える。単独では終了を止めない)に留めた。
この決定そのものは変えていない —— 下の「SessionStart は PR の有無を問わず advisory を出す」
は Stop の block 判定には一切影響しない、別の話である。

## SessionStart は PR の有無を問わず advisory を出す

`cmd_session_start` は当初「open PR がなければ完全沈黙」だった。この判断は
`cmd_stop` の「advisory は他の block への相乗りに限る」という設計とは別物のはずが、
実装上は同じ形の早期 `exit 0` になっていた。結果、**PR をまだ作っていないセッションは
base がどれだけ遅れていても、`[gone]` ブランチが何本溜まっていても一切知らされない**。

実測でこれが起きた: このリポジトリの worktree(`worktree/lucky-field-2794`)は
origin/main から 4 コミット遅れ、ローカルブランチ 30 本中 21 本が `[gone]` の状態で
新しいセッションを開いたが、pr-gate は無言だった —— PR がないという理由だけで。

Stop の advisory が「他の block への相乗り」に留まるのは正しい判断のままにした
(`G_base` / `G_wt` を単独 block にしない理由は上のとおり、履歴改変を自動化しない)。
だが SessionStart には元々 block/pass の概念がなく、「単独発火のコストがない」——
Stop と違って「単独では終了を止めない」という制約自体が意味を持たない場所だった。
そこで SessionStart だけ、PR の有無を問わず 3 つの hygiene advisory を計算し、
材料があれば単独で出すようにした:

- **stale base**(`stale_base_line`): PR があれば `baseRefName`、なければ
  `refs/remotes/origin/HEAD` の default branch に対する behind 数
- **`[gone]` ブランチ本数**(`gone_branches_line`): `git prune-branches`(後述)が
  対応できる残骸の量
- **残骸 worktree 数**(`stale_worktrees_line`): `[gone]` かつ未変更の worktree。
  dirty な worktree は本物の作業中の可能性があるので数えない(false positive を
  出さない側に倒す)

いずれも API を叩かず git だけで求まるので、縮退表・allowlist・fetch TTL には影響しない。
材料がなければ(以前と同じく)完全沈黙する。

## G_unpushed — G_push が届かない領域

`G_push` は open PR の `headRefOid` とローカル `HEAD` を比較するので、**PR がまだない
セッションでは比較対象がなく、判定できずに完全沈黙していた**。これは「push し忘れたまま
完了する」という当初からの対象事故そのものが、PR 作成前という最も起きやすい場面では
素通しになっていたことを意味する。

`G_unpushed` はこの領域だけを塞ぐ。PR を作るべきかには踏み込まず、「積んだコミットが
1 個もリモートにない」という事実だけを見る(upstream → `origin/<branch>` →
`origin/<default_branch>` の順で比較対象を探し、どれもなければ判定を諦めて何もしない
——判定できないことを断定に変えない、という他の advisory と同じ姿勢)。0 件なら通す。
1 件以上なら block し、解消は `git push` 1 回で済む(`home/modules/git.nix` の
`push.autoSetupRemote` が upstream を自動で張るので `--set-upstream` の指定は不要
——履歴改変は一切伴わない)。

PR がある場合は既存の `G_push` がより正確に見るので、`G_unpushed` は
`pr_num` が空のときだけ動く。二重に block することはない。

**squash マージのあとの誤検知を避ける。** PR を squash マージすると、default branch には別の SHA の
commit が入り、ローカルには元の commit が残る。upstream が `origin/<default>` のブランチでは、
その commit が差として数えられ、「未 push・PR なし」と block していた(2026-11-15 に同じセッションで
3 回。そのたびに `git rebase origin/main` で重複を外す往復が必要だった)。そこで、いまの `HEAD` が、
同じ head ブランチでマージ済みの PR の `headRefOid`(`gh pr list --state merged`、新しい順に最大
10 件)のどれかと同じなら、push するものはないので数えない。`gh` が失敗したときは、判定できないので
従来どおり数える。以前の PR の head と今の `HEAD` が違えば(同じ名前のブランチに新しい commit を
積んだとき)、従来どおり block する。

この「PR を作るべきかには踏み込まない」という判断は、`G_pr`(次節)の導入で
上書きした。`G_unpushed` はそのまま残し、push の事実だけを見る役割に留める。

## G_pr — なぜ「PR を作るべきか」に踏み込むことにしたか

### 直そうとしている事故

`G_unpushed` を入れてもなお塞がらない領域があった: **push はしたが、そこで
「PR を作成しますか?」と確認待ちに入る/報告して終わる/PR という選択肢自体が
検討から落ちる**、という 3 態様の停止である。`G_unpushed` は「push したか」
しか見ないので、push 済みなら無条件で完全沈黙し続けていた(実測: push だけ
して PR を作らずに終えても pr-gate は無言だった)。

この事故の性質は `G_link` と同じ——**その場では何も壊れない**。壊れるのは
後日、レビューに乗らない作業が放置されてから。advisory はエージェントが
読んで無視できるので、`G_link` の節で述べた論法(「今は何も壊れないという
警告」は遅延コストの構造をそのまま再生産する)がそのまま適用できる。よって
block する。

### 判定できる場合だけ踏み込む

「PR を作るべきか」への判定は、判定できない場合に断定へ倒れやすい。次のいずれかに
該当すれば **block しない**(判定できないことを断定に変えない、という他の
advisory と同じ姿勢):

- `unpushed` が `?`(upstream が特定できない)
- `default_br` が空(`origin/HEAD` が未設定)
- ローカルブランチが default branch そのもの(PR フロー外の直接作業)
- `origin/<default_br>` に対する ahead が非数値(比較対象が手元にない)か `0`
  (PR に値する commit がない)
- 同じ head ブランチの PR が既に **merged/closed** で存在する(`gh pr list
  --state all` で 1 本だけ追加確認する。squash merge 後もローカルブランチは
  ahead>0 のまま残るため、この検査がないと merge 済みブランチを block して
  しまう。この追加 API 呼び出しが失敗した場合は fail-open——空応答と
  API 失敗を区別せず、どちらも「分からないので止めない」に倒す)

どれにも該当しなければ block し、`gh pr create` まで実行し本文を
pr-description スキルの 5 節スケルトンに従わせるよう案内する(`G_link` /
`G_visual` はその後の Stop 呼び出しで通常どおり検査する)。

### 指示レイヤ(CLAUDE.md)との分担

`config/claude/CLAUDE.md` に「実装タスクの完了定義 = PR 作成まで」を明文化
しても、それだけでは `G_link` を block にした理由と同じ弱点を持つ——指示は
読んで無視できる。強制レイヤを重ねるのは、G_link/G_visual で既に採用した
「指示と機械判定を両輪にする」設計をそのまま踏襲したもの。

### `MAX_BLOCKS` の引き上げ(4 → 5)

`G_pr` を挟むぶん、最悪の正当チェーン(push → `G_pr` → 本文修正 → CI 待ち)が
4 回まで block する可能性がある。4 のままだと最後の 1 回が escalate に化ける——`G_link`
追加時に 3 から 4 に上げたのと同じ論法(「上限は最悪ケースで決める」)。
`G_unpushed` の block メッセージ自体を「push し、そのまま `gh pr create` まで」
に改めて 1 往復へ圧縮したため、この最悪連鎖は実際には起きにくい。

## G_link — なぜ「PR 本文が Issue を閉じるか」を block するのか

### 直そうとしている事故

2026-08-31 に open Issue 17 件を棚卸ししたところ、**実質解決済みなのに open のまま
残っていたものが 2 件**あった(#28 jq、#29 pandoc)。どちらも `home/modules/packages.nix`
が既に宣言していて、`command -v` は nix 側を返す。作業は終わっていた。閉じていなかっただけ。

原因は単純で、解決した PR の本文に closing keyword がなく、マージが Issue に伝播しなかった。
merged PR 21 本のうち `Closes #N` を持つのは 4 本(**19%**)。

この事故の性質は、`G_push` や `G_CI` が扱うものと違う。CI 待ちや push 忘れは
**その場で**壊れる。リンク忘れは**その場では何も壊れない** —— PR はマージされ、コードは
正しく入る。コストが出るのは数か月後、誰かが Issue 一覧を見て「これは終わっているのか?」と
一件ずつ実測して回る時。遅延して現れる沈黙だ。

### なぜ Stop hook なのか(PR テンプレートでも CI でもなく)

**`.github/pull_request_template.md` は効かない。** このリポジトリの PR は全て
`gh pr create --body …` で作られており、`--body` を渡した時点でテンプレートは読まれない。
テンプレートが効くのは「本文を空で作った人間」だけで、実際の発生源(エージェント)に
一切当たらない。置いた瞬間から死に設定になる —— #33 で削った `enableSshSupport` と
同じ種類の負債を新設することになる。

**CI job にすると粒度が合わない。** `G_CI` は CI 全体の緑を完了条件にしているので、
本文チェックの job もその期待集合に入る。すると「本文に 1 行追加する」で直る話に、
push → check 出現待ち → 再判定という CI ラウンドトリップを丸ごと 1 回払わせることになる。

Stop hook なら `gh pr edit --body` で即座に直り、`pr-gate` が既に持っている
allowlist・縮退・block 上限・selftest の枠組みにそのまま乗る。settings.json も
CLAUDE.md も膨らまない。

### なぜ advisory ではなく block なのか

`G_base` / `G_wt` を advisory にした理由は「それ単独では事故にならない」だった。
`G_link` は違う。advisory はエージェントが読んで無視できるので、**遅延コストの構造を
そのまま再生産する** —— まさに「今は何も壊れないから後回し」が原因の事故に対して、
「今は何も壊れないという警告」を出すことになる。

### `No-Issue:` という逃がし方

対応 Issue が本当にない PR は多い。実際、merged PR の大半はセッション中に生まれた
feature 作業で、閉じるべき Issue が存在しない。ここで「毎回 Issue を先に立てろ」に
すると、このリポジトリの実際の流れ(wrap-up inbox が**事後に** Issue を生む)と逆走し、
「PR を出すために形式的な Issue を 1 枚立てる」が常態化してトラッカーの信号が薄まる。

そこで本文に `No-Issue: <理由>` があれば通す。狙いは**沈黙を決定に変えること**で、
書く手間はほぼゼロだが、書く瞬間に「本当に対応 Issue はないか」を一度だけ考えることになる。
#28/#29 は、その一考があれば残らなかった。

副次的だが重要な性質として、`No-Issue:` は **grep 可能な監査可能痕跡**を残す。advisory の
警告は流れて消えるが、これは後から「Issue なしと宣言した PR」を数えられる。

理由のない裸の `No-Issue:` は受理しない。それを通すと、ただのおまじないになって狙いが消える。

### keyword の後ろに番号を並べた本文も block する(#722)

`Closes #1 #2 #3` や `Closes #4, #5` のように 1 つの keyword の後ろへ番号を並べても、
GitHub が閉じるのは keyword 直後の 1 件だけで、残りは黙って open のまま残る
(1 keyword 1 Issue が規則。出典: GitHub Docs「Linking a pull request to an issue」、
取得 2026-10-08)。keyword があるので「keyword なし」とは別の事故で、`G_link` と同じ
性質(その場では何も壊れず、後から取りこぼしが見つかる)を持つ。

`body::unclosed_listed_refs` が、コード外の本文から「並べられた 2 件目以降」の参照を
挙げ、`G_link` の block メッセージに載せる。マージ後の保険として、
`close-linked-issues.yml` も閉じられなかった番号を警告とステップサマリに出す
(こちらは検出のみ。ワークフローは GitHub の規則に合わせて、並んだ番号を閉じる
側には広げない)。

### 「言及はあるが keyword がない」だけを見ない理由

一見すると「本文が `#N` に言及しているのに closing keyword がない」ケースだけを弾くのが
穏当に見える。採らなかった。**#28/#29 を実質解決した PR は Issue に一切言及していない。**
その形の判定は、観測された失敗そのものを通してしまう。設計として、実際に起きた事例を
素通しするゲートを入れる意味はない。

### 判定基準は「GitHub がどう読むか」

GitHub は **コード内の closing keyword を解釈しない**。fenced code block の中も、
`` `Closes #30` `` のようなインラインのコードスパンの中も無視される。判定前に両方
取り除いておかないと、ゲートが「閉じないのに LINKED」と読む —— つまり `G_link` が防ごうと
しているまさにその事故(マージしても Issue が open のまま)を、**ゲート自身が見逃す側に
倒れる**。

これは机上の懸念ではない。`G_link` を入れた PR #46 の本文が「本文に
`` `Closes #30 / #33 / …` `` を明記し」と実例をコードスパンで引用しており、初回の実地検証で
`gh pr view --json closingIssuesReferences` が空を返して発覚した。規約や設計を説明する PR
ほど keyword を引用するので、踏む確率は低くない。

判定基準は「GitHub がどう読むか」であって「人がどう書いたつもりか」ではない。ゲートが
GitHub より緩くても厳しくても、どちらも嘘になる。

実 PR 6 本を ground truth(`gh pr view --json closingIssuesReferences`)と突き合わせて
一致を確認している:

| PR | `judge_link` | GitHub の実リンク |
|---|---|---|
| #45 | `LINKED` | `10, 11, 30, 33, 34` |
| #46 | `NO_ISSUE` | (なし) |
| #40 / #32 / #37 / #27 | `MISSING` | (なし) |

なお HTML コメント(`<!-- … -->`)は取り除いていない。GitHub はそこも解釈しないが、この
リポジトリは PR テンプレートを使わない(使えない — 上記のとおり `--body` がテンプレートを
読まない)ので、コメントに keyword が紛れ込む経路がない。見つかったら追加する。

### required job が job-level `if:` で skipped になる場合

ADR-591(docs/adr/591-ci-workflow-naming.md)以降、required なのは集約
job `CI passed`(`.github/workflows/ci.yml`)と `PR title` の2本だけで、
`Rust workspace`/`Build vega`/`Build arcturus` のような個別 job 名は
required ではない(`Build altair` は `darwin-build.yml` に分離した
advisory)。`CI passed` は `needs:` で束ねた個別 job のいずれかが job-level
`if:` で skip されても(中間段は ADR-468、変更 path が build/rust の
入力に触れない PR は Amendment 2026-09-26、`docs/adr/468-stack-aware-
heavy-ci.md`、判定は共有 composite action `.github/actions/
stack-position`)、GitHub の required check 意味論どおり skipped=success
として `CI passed` 自身を green にする。matrix job(`Build vega`/`Build
arcturus`)が skip 時に per-host 名を展開しない問題(ADR-468 Amendment
2026-09-27)は、個別 job 名がそもそも required でなくなったことで
構造的に解消した。

`reported_checks()` が読む `bucket` の判定は `pass`/`skipping`/
`fail`/`cancel`/`pending` の 5 種(`cli/cli` の
`pkg/cmd/pr/checks/aggregate.go`)で、`pr-gate` が `PENDING`/`失敗` に
数えるのは `fail`・`cancel`・`pending` の 3 種だけ(本文書「G_CI_STATUS」
節の判定)。つまり `skipping` は「未報告」ではなく「報告済みで
pending/failed のどちらでもない」扱いになり、gate はこれを待たない。
GitHub 側も同じ理由(job-level skip は `success`/`skipped`/`neutral` の
いずれかとして required check を満たす、GitHub Docs
"Troubleshooting required status checks")で merge box を block しない。

判定できないから advisory にした `G_base` とは違い、これは判定できる
(skip されたことが `bucket` から読める)ので gate の縮退表には載らない
——「skip されている」は異常ではなく設計どおりの状態だからである。

### base が default branch でない場合を advisory にする理由

GitHub の仕様上、closing keyword は **default branch を狙う PR でのみ**解釈される
([公式ドキュメント](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/linking-a-pull-request-to-an-issue)
は "If the pull request targets any other branch, then these keywords are ignored" と明記)。
つまり stacked PR では、本文に `Closes #N` と書いてマージしても Issue は閉じない ——
**この設計が直そうとしている事故と同型の沈黙**が、書いたつもりの側で起きる。

一方 stacked PR 自体は正当な運用なので、ゲートが「それは間違い」と断ずるべき場面ではない。
よって `G_base` / `G_wt` と同じ advisory の列に置く。

default branch は `refs/remotes/origin/HEAD` から読む。`gh repo view` を叩けば確実だが、
API 呼び出しが 1 本増えると下の縮退表がその分太る。`origin/HEAD` が未設定のクローンでは
この advisory を出さない —— 判定できないことを断定に変えない。

### 参照先 Issue の実在確認をしない理由

`Closes #43` と書いて実は #34 のつもり、という誤りは正規表現では素通りする。では
`gh issue view` で実在確認するか、というと採らない。捕まえられるのは「存在しない番号」
だけで、**より起きやすい「存在するが別の Issue」は捕まえられない**。検出力が低い一方で
API 呼び出しが 1 本増え、縮退経路(未ログイン・API 失敗時の fail-open)も 1 本増える。
`pr-gate` は縮退の一覧を明示して不変条件を守っている作りなので、利得の小さい判定の
ために縮退表を太らせるのは割に合わない。

### block の位置と `MAX_BLOCKS` の引き上げ

`G_link` は判定だけ先に済ませ、**block は最後に回す**。`G_push` / `G_CI` が止める場面では、
その block メッセージに相乗りさせる(実装中の `rider()`)。本文の修正は CI を待たずに
済むので、単独で 1 往復を消費させる理由がない。ただし `G_stack`(`gh stack link` の
案内)は相乗りさせない。リンクは CI が緑になってから 1 回だけ行う手順
(stacked-pr スキル、github/gh-stack#319)なので、CI 待ちの block で案内すると手順書と
食い違う。`G_stack` は CI が通った後の単独 block だけが担う(wrap-up inbox の気づき。
`rider()` の順序は link → visual → prior、単独 block の順序は link → visual → stack →
prior のまま)。block の回数の数え方は変わらない — `G_stack` は元から最悪の連鎖に 1 回分
数えてあり(下の「`MAX_BLOCKS` を 5 から 6 に上げた理由」)、相乗りを外しても連鎖の
最大長は増えない。

単独で block するのは push も CI も通った後 —— 「あとは終わるだけ」の一点で、まさに
リンクが忘れられる瞬間だ。

judgement が 1 つ増えたぶん、`PR_GATE_MAX_BLOCKS` の既定を 3 から **4** に上げた。
最悪の連鎖(push → 本文修正 → CI 待ち)が正当に 3 回 block する可能性があるため、3 のままだと
最後の 1 回が escalate に化ける。相乗りのおかげでこの連鎖は実際には起きにくいが、
上限は最悪ケースで決める。

## 中断ハンドオフ(`Handoff: #N`)— G_link / G_CI の緩和条件

`handoff` skill(`docs/agents/handoff.md`)がユーザーの指示で作業を打ち切るとき、
WIP を commit → push → Draft PR にする。この Draft PR は closing keyword を
書けない(親 Issue に `Closes` を書くと、再開後に子タスクの一部だけ終えて
マージしたとき親まで閉じてしまう — tracking-issue スキルの「全 sub-issue
closed で親を閉じる」条件に反する)し、CI が赤や pending のまま止めるのが
普通にある。この 2 点をそのまま `G_link` / `G_CI` に通すと、中断の度に
block され続ける。

判定は `isDraft == true` かつ本文(`strip_code_spans` 済み)に `Handoff: #N`
行があり、かつ `gh issue view` でその Issue が `OPEN` であることの 3 点が
揃ったときだけ成立する(「Handoff 成立」)。成立時に緩めるのは 2 つ:

- `G_link`: `MISSING` でも block せず、LINKED 相当として advisory に回す。
- `G_CI`: `EMPTY`/`MISSING`/`FAILED`/`PENDING`/`API_FAILURE` のいずれでも
  block せず、`G_CI_STATUS` を advisory の rider に載せるだけにする。

判定の 3 点のいずれかが取得できない(isDraft 不明、Handoff 行がない、
参照先 Issue が closed または取得失敗)ときは、緩めずに従来どおりの判定に
落ちる(fail-closed)。全ゲートを外す `~/.claude/pr-gate/skip` の代替として
使われることを防ぐため。

### 参照先 Issue の実在確認をする理由(上の節との対比)

上の「参照先 Issue の実在確認をしない理由」は `Closes #N` の N が正しい
Issue を指しているかまでは見ない、という判断だった。`Handoff:` はこれとは
性質が違う——`Closes` の誤りは検出力が低いだけで実害は「Issue が誤って
閉じない」程度だが、`Handoff:` は **G_CI という block そのものを解除する
スイッチ**なので、存在確認をしないと「適当な番号を書いた Draft PR が
CI 未検証のまま Stop を素通りする」という抜け道になる。ここでは検出力の
議論ではなく、block を解除する条件を宣言的に閉じておく話なので、API 呼び出し
1 本のコストを払う。

### なぜ Draft 単体では緩めないのか

`isDraft` だけを見て緩める案は、「Draft にすれば CI 待ちを回避できる」と
いう恒常的な抜け道になる(中断のたび新設する一時的なマーカーではなく、
誰でも常時使える汎用の逃げ道になってしまう)。`Handoff: #N` という中断固有の
宣言を併置させることで、緩和が「今回だけの中断」に閉じる。

## 背景の待機があるときの G_CI(wrap-up inbox の気づき)

PR を作ったあと `pr-checks-wait <PR>` を背景(`run_in_background`)で起動してターンを終えると、
CI がまだ出揃っていない最初の Stop で `G_CI`(`EMPTY` / `MISSING` / `PENDING`)が差し戻していた。
待機は既に動いていて、完了すれば通知が届くので、この差し戻しは 1 往復を無駄にする。

transcript に**未完了の背景タスクが 1 件でもあれば**、この 3 つの状態に限って block せず
advisory に落とす(`stop.rs` の `waiting_on_background`)。

- 検出: `agent_session::transcript::pending_background_tasks`(session-wrapup の
  `waiting_on_background` と同じ部品、#854)。hook 入力の `transcript_path` を読み、開始
  (`toolUseResult.backgroundTaskId` など)と完了通知(task-notification)を突き合わせる。
  1 時間を超えた古い開始は数えない(終わらない監視で際限なく緩めないため)。
- 簡易版: 待機が `pr-checks-wait` か、この PR のものかは照合しない。別の背景タスク
  (別の監視・サブエージェント)でも緩む。緩むのは「CI が出揃うまでの待ち」だけで、
  `FAILED`・`API_FAILURE` は緩めない(赤は待っても直らない)。
- 検出が漏れる場合: Stop の時点で transcript が現在のターンの最新を含まないことがある
  (Claude Code 公式 hooks 文書)。同じターンで起動した直後は検出できず、従来どおり
  block に倒れる。transcript がない・読めないときも従来どおり。
- この advisory のターンでは、単独 block に stack の案内(`gh stack link`)を載せない。
  CI が緑でないうちの案内は手順書と食い違うため(上の「block の位置」)。

## G_visual — なぜ「Before/After の視覚証跡」を block するのか

### 直そうとしている事故

`G_link` と同じ形の事故。見た目に影響する変更(GUI/Web に限らずターミナル/TUI の
見た目も含む)を merge した PR の本文に、変更前後がどう見えたかの証跡が一切ないと、
その場では何も壊れない。壊れるのは数か月後 —— 別のレビュアーや将来の自分がコードの
履歴を追ったとき、コードを読んでも「実際どう見えていたか」は再現できない。`G_link`
の「遅延コストの沈黙」とまったく同じ構造なので、advisory では構造がそのまま
再生産される。よって block する。

### 判定基準(3 択の OR)

```
(a) 本文に user-attachments の画像       — gh --attach (>= 2.99.0) が
                                            アップロード後に書く形
(b) `## Before / After` 見出し配下の
    fenced code block が 1 つ以上         — テキスト差分で十分な変更向け
(c) `No-Visual: <理由>`                   — No-Issue: と同型のエスケープハッチ
```

(a)(c) は `strip_code_spans` を通した本文で判定する。`G_link` の inline-code
回帰と同じ理由で、画像記法や `No-Visual:` を「例として」コードスパン内に引用しても
証跡として数えない。(b) だけは逆に **strip しない** —— fence 自体が判定対象の証跡
なので、strip すると判定材料ごと消えてしまう。

ローカルパスのままの画像記法(`![x](./a.png)`)はアップロードの証拠にならないので
数えない。`gh --attach` は実行後に本文の画像記法を user-attachments の URL へ
書き換える(既存の記法があればその場で、なければ末尾に追記)ため、アップロード済みか
どうかは本文の記法だけから機械的に判定できる。

### 検査しないこと

Before と After が実際にペアで揃っているか、画像が何枚か、fence の中身が本当に
対比になっているかは検査しない。`G_link` が参照先 Issue の実在を確認しないのと
同じ理由 —— 機械的に判定できるのは「証跡があるかどうか」までで、「対比として
十分か」を判定に持ち込むと、Before が存在しない正当なケース(新規追加など)を
誤って止める側に倒れる。この「対比として十分か」の判断は `pr-description` スキル
(LLM の判断)の責務にする。ゲートとスキルのどちらが何を担うかを曖昧にしないための
明示的な分担であって、単なる手抜きではない。

### block の位置と `MAX_BLOCKS` を上げない理由

`G_link` と全く同じ「あとは終わるだけ」の一点(push も CI も通過した後)で単独
block する。しかも **`G_link` と同じ block メッセージに合流させる** —— 本文の
不備は 2 種類あっても、修正は `gh pr edit` 1 回で両方直せるので、2 往復を消費
させる理由がない。

この合流のおかげで、`G_visual` を追加しても `PR_GATE_MAX_BLOCKS` は 4 のまま
据え置いた。最悪の正当チェーン(push → 本文修正 → CI 待ち = 3)の長さ自体は
変わらない —— 本文修正のステップに直す項目が 1 つ増えるだけで、chain の段数は
増えないため。

## G_stack — なぜ「stack へのリンク忘れ」を block するのか(ADR-0027)

### 直そうとしている事故

2026-09-21、ある private リポジトリで 1 セッション約 10 PR を作成した際、
`gh stack link` が実行されないまま Web UI で手動 stack を試み、束ねきれない
orphan PR が発生した(詳細は `docs/adr/0027-uncertainty-first-stacking.md`
Context、`docs/agents/stacked-pr.md`「保留条項の発火」節)。当時この種の
取り違えを機械的に block する案(`G_stack`)は「実際に取り違えが起きて
から block 化を検討する」と明示的に保留されていた(`docs/claude/
stacked-pr.md` 旧「なぜ pr-gate.sh を触らなかったか」節)。上記の
インシデントはその保留条項の発火そのものである。

作成時の base 宣言の正しさは `stack-base-guard`(`crates/stack-base-guard`)
(`docs/agents/stack-base-guard.md`)が別途・PreToolUse で強制する。
`G_stack` が塞ぐのはその先 —— base が正しく積まれていても、GitHub 上の
stack オブジェクトへのリンク(`gh stack link`)自体を忘れたまま終わる
事故は防げない。stack map・atomic prefix merge といった public preview
の利点は、リンクして初めて得られる。

### chain の検出はセッション状態を持たない

現在の PR を起点に、その回の `gh pr list --state open` で取れる base
チェーンを両方向(祖先・子孫)へたどり連結成分(chain)を求める
(`compute_stack_chain()`)。祖先方向は「base が別の open PR の head と
一致する限りさかのぼる」、子孫方向は「base がこの PR(またはその子孫)の
head と一致する PR を幅優先で拾う」。両方向を見るのは、Stop がどの段の
セッションで呼ばれても(最下段でも最上段でも中間段でも)同じ chain 全体を
一意に求めるため。

chain size が 1(他の PR と base チェーンで繋がっていない)なら stacked PR
ではないので完全に沈黙する。

### リンク判定は `stacks` API を直接見る

`gh api repos/<nwo>/stacks` が返す配列から、`open: true` かつ
`pull_requests[].number` が chain の PR 番号集合を包含する要素があるかを
判定する(`crates/pr-gate/src/gates/stack.rs`)。`gh stack view --json` は「current stack」を前提とした
ローカル追跡状態への依存が排除できないため採用しなかった
(`docs/stacked-pr-github-native.md` の実測、2026-09-09・2026-09-21 再確認)。

chain の検出(`chain`)とこのリンク判定(`is_linked`)は、`stack-base-guard` の層(iii)
(リンクしていない連鎖の非最下段へのマージを実行前に拒否する)も同じ関数を呼ぶ
(`docs/agents/stack-base-guard.md`)。

### 縮退 — advisory への降格

`gh-stack` 拡張が未導入(`gh stack --version` が失敗)、または `stacks`
API 自体が取得できない(機能撤収・ネットワーク障害のいずれか区別しない)
場合は、`G_stack` を block ではなく advisory に降格する。この縮退でも
orphan PR(base 宣言の不整合)自体は発生しない —— base チェーンの正しさは
`stack-base-guard` が `gh` CLI の引数検査だけで完結させており、
`gh-stack` 拡張や `stacks` API の可用性に依存しないため。

### 別の段の CI が pending のあいだは案内しない(2026-11-08)

`gh stack link` は、全段の CI が緑になってから 1 回だけ行う手順(stacked-pr スキル。link 後は push の CI が走らない)。
現在の PR の CI は `ci::run` が判定するが、これは**現在の PR の分だけ**で、チェーンの別の段の CI は見ない。そのため、現在の PR が
緑でも最上段の CI が pending のうちに Stop すると、手順と食い違って `gh stack link` を求めて block した。`chain` の別の段
(現在の PR 以外)に pending のチェックが 1 件でもあれば、リンクの block を出さず、advisory に「別の段(#N)の CI が pending」と
書く(`crates/pr-gate/src/stop.rs`、テストは `g_stack_link_is_not_asked_while_another_stage_is_still_pending`)。
別の段の CI を `gh pr checks` で段ごとに 1 回読むので、`gh` の呼び出しがチェーンの長さぶん増える。

### block の位置と PR 番号を指定する理由

`G_link`/`G_visual` と同じ「あとは終わるだけ」の一点で、同じ block
メッセージに合流させる(いずれも CI を再走させない修正のため)。案内文は
**ブランチ名ではなく PR 番号**を bottom→top で示す —— `gh stack link` は
ブランチ名を渡すと、そのブランチに PR がない場合に新規 PR を自動作成する
副作用があり(実機確認)、意図しない PR 生成を避けるため。

### `MAX_BLOCKS` を 5 から 6 に上げた理由

最悪の正当チェーン(push → G_pr → 本文修正 → stack link → CI 待ち)が
正当に 5 回 block するようになった(`G_stack` の追加分 1 回)。5 のまま
だと最後の 1 回が escalate に化けるため、4→5 に上げた `G_pr` 追加時と
同じ論法で 6 に上げた。

## G_prior — なぜ「既存手段: 記載の欠落」を block するのか(ADR-543)

### 直そうとしている事故

「同じことをフルスクラッチではなく既存の枯れた技術で実現できないか」
という問いは、気付いたとき・思い出したときに提起するのでは間に合わない
(`docs/adr/543-existing-means-and-deterministic-promotion.md` Context)。
Plan mode を経ない作業(直接編集・小修正)は `plan-precedent-gate` の
チェックを一切通らないため、Plan を経由しない新設コードが無審査のまま
PR に載る経路が残る。`G_prior` はその最後の関門として、PR に**新しい
道具・単位**が追加されているのに本文へ `既存手段:` の記載がない状態を
「あとは終わるだけ」の一点で block する。

### 判定エンジンは `new-tool-guard` の `is_new_tool_unit` を単一正本にする

「新しい道具・単位」の述語(shebang 付き新規ファイル・`bin`/`scripts`/
`hooks`/`cmd` を含む新規パス・パッケージマニフェストの新設)は
`crates/new-tool-guard` の `is_new_tool_unit` が単一正本で、
Write 時の hook(`new-tool-guard` 自身、着手の瞬間の前倒し gate)・
`classify` サブコマンド・この `G_prior`(PR 時点の事後確認)が同じ関数を
使う。`repo::added_files()` が `origin/<base>...HEAD` の merge-base diff から
追加ファイル(`--diff-filter=A`)だけを取り出し、`gates::prior` が
`is_new_tool_unit` を直接呼んで判定する(bash 版は `new-tool-guard classify`
を外部コマンドとして呼び、バイナリがなければ非該当にしていた。Rust 版は
同じクレートをリンクするのでこの縮退はない)。base の ref が手元にない(fetch
に失敗する)場合は判定不能として完全に沈黙する(断定に変えない —
`default_branch()` が origin/HEAD 未設定を空で返すのと同じ縮退)。

### ledger のキーは書き込み先の toplevel、パスはリポジトリ相対(#661)

Write 時の hook は ledger のキーに `CLAUDE_PROJECT_DIR` ではなく、書き込み
先ファイルが属する worktree の git toplevel を使う。並列 worktree
(`.claude/worktrees/agent-*`)のサブエージェントでは `CLAUDE_PROJECT_DIR`
が親のリポジトリを指す可能性があるため、cwd の toplevel をキーにする `register`
と別の ledger を見てしまい、register 済みの Write を拒否していた。
照合はレコードのパスも Write のパスも toplevel からの相対に正規化して
比べる(`G_prior` がリポジトリ相対で照合するのと同じ書式)ので、絶対パスで
register しても相対パスで register しても一致する。

Bash の `printf >` や heredoc でファイルを作る経路は検出しない。これは
ADR-543 D1(軸: 検出のみ)が最初から認めている残余で、作成経路を問わず
PR 作成時に追加ファイルの diff を見る `G_prior` が拾う。Write 時の hook は
「着手の瞬間に気づかせる」前倒しで、強制の最終手段ではない。

### 本文照合はパスの接頭辞衝突を避ける

`既存手段: <path> — ...` の `<path>` は正規表現エスケープした上で、
直後に空白+ダッシュ(`-`/`—`/`–` のいずれか)+空白が続くことまで
要求する(`body_has_kizon_for()`)。単純な部分文字列一致だと
`既存手段: scripts/foo.sh.bak — ...` が `scripts/foo.sh` へのクエリにも
誤って一致してしまう——ダッシュ境界を要求することで、この接頭辞衝突を
防いでいる。

`<path>` を 1 つだけ囲むバッククォート(`既存手段: `scripts/foo.sh` — ...`)は、照合の前に外す
(`strip_code_spans_keep_kizon_path()`。F45)。パスをバッククォートで囲む書き方は普通で、`ja-polish` の書き直しが
素のパスを囲むこともある。従来の `strip_code_spans()` はパスごと消すので、差し戻しの文のとおりに直しても
「記載なし」と読まれ、同じ差し戻しが続いた(2026-11-15)。行全体をコードスパンにした例
(`` `既存手段: <path> — ...` ``)とフェンスの中は、GitHub が解釈しないので、従来どおり数えない。

### block の位置と直し方

`G_link`/`G_visual`/`G_stack` と同じ「あとは終わるだけ」の一点で、同じ
block メッセージに合流させる。案内文は `## 解決策` 節への `既存手段:`
追記と `gh pr edit --body-file` を示す(pr-description スキル)。

## block の運び方

block は、終了コード 0 の標準出力の JSON(`{"decision": "block", "reason": …}`)で出す。以前は終了コード 2 と標準エラーで
出していた。Stop の結果は `agent_session::StopOutcome` に型があり、描画は `Reply::render`(Stop)の 1 か所が持つ
(`docs/agents/agent-libraries.md`)。素通りで出す advisory は、診断として標準エラーに残す。モデルへ渡る文は同じ
(標準エラーの文字列と JSON の `reason` は同一)で、利用者への表示のラベルが変わる可能性がある(未確認。後続の実機確認で見る)。

## `stop_hook_active` を見ない理由

既存の `wrapup-stop-gate` は `stop_hook_active == true` を見て即 `exit 0` する
(無限ループガード)。pr-gate に同じ形を持ち込むと、1 回目の block(例: 未 push)で
Claude が push した直後の 2 回目の呼び出しが `stop_hook_active=true` で即座に素通りし、
**CI の判定に一度も到達しない**。

これは `docs/agents/copilot-plan-review.md` の「第二次の非収束」(最終ラウンドに carry-over 判定の
機会がなく、`open set = ∅` が原理的に到達不能だった話)と同型の穴である。pr-gate は
`stop_hook_active` を無視し(型では `Reentry::Recheck`。`stop::REENTRY`)、**独自カウンタ**(`state/<sid>.count`)で上限を持つ。
`count == MAX_BLOCKS` に達したら 1 回だけ escalate 文言を返して
`state/<sid>.escalated` を touch し、以後そのセッションは無条件で素通る。
`escalated` のチェックは上限判定より**前**に置く(`docs/agents/copilot-plan-review.md` の closer /
escalated と同じ置き方)。block cap(Claude Code 側の「連続 8 回で打ち切り」)の消費は
wrapup 側と合わせて最大 5 回に収まる。

**同じ文面の block が続いたときは、上限を待たずに escalate する**(F9、`PR_GATE_SAME_BLOCK_LIMIT`、既定 2、0 で無効)。
直前の block と同じ文面が連続した回数を `state/<sid>.last`(直前の文面のハッシュと連続回数)に持ち、これが上限に達したら、
`count` の上限(6)に届く前に escalate 文言を返し、`escalated` を立てる。同じ文面が続くのは、直す手が尽きた合図で、
残りの block は往復を増やすだけだった(2026-11-11、runner から Ubuntu のミラーを名前解決できない外部の障害による赤で 6 回
block し、`AskUserQuestion` の GO/NO-GO まで抜けられなかった)。文面が変われば(別の失敗に進めば)数え直す。
再実行を起動済みの古い失敗は、block に数えない(2026-11-12、`e890057a`)ので、この規則は、最新の run の赤が同じ原因で
残り続ける場合の手当てである。

## required check がないと、ゲートは空振りする

`gh pr checks --required` は required status check が 1 件も設定されていないと
`no required checks reported` を出して **exit 0** する。つまり ruleset を先に直さないと、
pr-gate の CI ゲートは「常に緑」を返す no-op になる。実装順序:

1. `.github/workflows/{ci,nix}.yml` の `pull_request` から path / branch フィルタを外す
   (required check は「報告されない = 満たされない」ので、フィルタで報告漏れがあると
   その PR は永久に block されたままになる)— 完了。
2. `Ephemeral Initial` ruleset(id `19799324`)に `required_status_checks` を追加する
   — 2026-09-09、#129 で完了。6 job の check run 名
   (`Shell script validation` / `Escape-hatch dry-run` / `nix flake check` /
   `build personal-pop` / `build company-pop-old` / `build company-pop-new`)を
   そのまま登録した。

ruleset は `~DEFAULT_BRANCH` スコープのままにした(stacked PR まで対象を
広げると、同じ ruleset に同居する `pull_request` / `non_fast_forward` が全ブランチに
掛かってしまい作業不能になる)。stacked PR のマージ先 feature branch は自身が `main` への
PR を持ち、そちらが ruleset の対象なので、`main` への merge-time safety はそれで保たれる。

**ruleset のスコープ(適用対象)と CI の報告(発火するかどうか)は別軸** —
`~DEFAULT_BRANCH` スコープなので非 default branch の PR には
`required_status_checks` は適用されないが、両 workflow の `pull_request`
にブランチフィルタがない(手順 1)ため CI 自体は base を問わず走り、
チェックは報告される。stacked PR で quiesce モードに縮退するのは
「チェックが報告されない」からではなく「required 集合 E が空」だからで
ある、という区別は #133 で再検証済み(`docs/stacked-pr-github-native.md`
「再検証すべきこと」節)。

## 中心不変条件: 「揃っていない集合を緑と読まない」

pr-gate の G_CI を実装するときに Codex plan-review で 3 回連続して指摘された欠陥は、
すべて同じ形をしている——**「チェックがない/揃っていない」を `gh` がそのまま exit 0
で返してくる 3 つの経路**を、素通りの理由にしてしまうことだった。

| # | 経路 | 何が起きるか |
|---|---|---|
| 1 | push 直後 | check run がまだ GitHub の API に現れていない([cli/cli#7401]) |
| 2 | stacked PR | ruleset の対象外(base が `main` 以外)で required が 0 件(CI 自体は base を問わず報告される。「対象外」は E が空になることを言っており「報告されない」ことではない) |
| 3 | 部分出現 | 6 件のうち一部だけが現れ、その部分集合が pass した時点で `--watch` が早期終了する([cli/cli#9973]) |

[cli/cli#7401]: https://github.com/cli/cli/issues/7401
[cli/cli#9973]: https://github.com/cli/cli/issues/9973

3 が最も危ない。「1 件以上現れたら待機を始める」という素朴な実装では防げないため、
`gh pr checks --watch` の exit code を acceptance criterion にしない。さらに今は
`--watch` 自体を呼ばず、`--json` を取り直して判定する(下の「待ち方」節)。これは `docs/agents/copilot-plan-review.md` の「judge をシェルに置くのが要点。
acceptance criterion を確率的な写像に任せない」と同じ論理を、LLM critic ではなく `gh` という
外部コマンドに対して適用したものである。

具体的には:

1. **期待集合 E をサーバから取る** — `gh api repos/<nwo>/rules/branches/<base>` の
   `required_status_checks[].context`。単一の真実をサーバと共有することで
   「何件揃えば良いか」を推測しない。この API 呼び出しには本質的に異なる
   3 状態がある: (a) ruleset に `required_status_checks` がない、(b) `base`
   が ruleset の対象外(スコープ外のブランチ、stacked PR で起きる想定内の
   経路)、(c) API 呼び出し自体の失敗、または応答のパース失敗。(a)/(b) は
   区別不要 — どちらも「required なし」として quiesce(3.)で近似する。(c) は
   一時的な API 障害を「required なし」と誤読する可能性がある経路で、required が実在
   する状態のほうが誤読の害が大きいため、`expected_contexts()`
   (`crates/pr-gate/src/gates/ci.rs`)は (c) を `Err` で区別し、
   `ci::run()` は quiesce に縮退させず `Status::ApiFailure` として
   block する(#135)。
2. E が非空なら、報告集合 R が `E ⊆ R` になるまでポーリングして待つ(出現待ち)
3. E が空(stacked PR)なら、E の代わりに **quiescence**(報告件数が一定時間増えない)
   で「揃った」を近似する
4. `--json` を `PR_GATE_POLL_INTERVAL` ごとに取り直して `ci::decide` に通す
   (`gh pr checks --watch` は呼ばない。pending のとき gh が exit 8 を返しても、標準出力が
   配列なら読む)
5. **判定は 2 つの集合に分ける**(下の「待ち方」節): 報告された全チェックに fail/cancel が
   1 件でもあれば即 FAILED。E ⊆ R かつ E の全件が pass/skipping なら即 PASS
   (E 外の pending は待たない)

どの経路でも「0 件」も「部分集合」も PASS には落ちない。stacked PR で required が
取れないときも「緑」と主張せず、報告された全チェックで判定したことを注記した上で判定する
(`docs/agents/issue-index.md` の「嘘の正確な数字を出さない」と同じ立場)。

## 待ち方: 早期 NG・早期 OK(`pr-checks-wait`)

セッションが CI 待ちで終わらないのは、待ち方が「全部終わるまで」になっていたから。
`gh pr checks` の旗では、次の 2 つを同時に満たせない(`gh pr checks --help`、gh 2.102.0):

- `--required --watch --fail-fast`: 失敗を見る集合と OK を判定する集合が同じ(required)。
  required の `CI passed` は集約ジョブ(`.github/workflows/ci.yml` の
  `needs: [...]` + `if: always()`)で、**全ジョブの完了後にしか結果を出さない**。
  30 秒で失敗したジョブの NG が、最も遅い build の完了まで報告されない。
- `--watch --fail-fast`(`--required` なし): 赤は早く見えるが、required でない
  チェック(`Build altair` など)の完了まで OK が出ない。

そこで判定を `crates/pr-gate/src/gates/ci.rs` の純関数 `decide(E, 報告)` 1 つに置き、
Stop の G_CI と待ちの CLI `pr-checks-wait` が同じ関数を使う(判定の正本は 1 か所)。

| 順 | 条件 | 結果 |
|---|---|---|
| 1 | 報告のどれか 1 件でも bucket が `fail`(required でなくても) | **NG**(即時) |
| 2 | E が非空で、E ⊆ 報告 かつ E の全件が `pass` / `skipping` | **OK**(即時。E 外の pending は待たない) |
| 3 | E が空で、報告件数が `PR_GATE_QUIESCE` 秒静止(または出現待ちの上限)し pending が 0 | Stop の G_CI は OK(静止による近似)。`pr-checks-wait` は判定不能(exit 2。required の全緑ではないので成功と読ませない、#1343) |
| — | それ以外 | 続行(上限で PENDING / MISSING / EMPTY) |

同じ workflow に複数の run があれば、`link` の run ID が最大(最新)のものだけを判定に使う。同じ head に run が
重なると、先の run は concurrency で cancel され、その集約ジョブ(`CI passed`)は fail で報告される。新しい run の
同名のチェックがまだ作られていない間、その古い fail を NG と読むと誤報になる(#1157 で実際に起きた)。re-run は
同じ run ID のままなので、これで失敗しない。run ID のないチェック(外部の status context)は残す。

`cancel` は即時 NG にしない。同じ head の後続の run に置き換えられた(concurrency の `cancel-in-progress`)だけのことがあり、
#1157 では先の run の `cancel` を赤と読んで誤って NG を返した。E が全緑なら OK、pending が残る間は待ち、pending が 0 に
なってなお cancel が残るときに NG とする。

強制 push の直後は、新しい run のチェックがまだ現れず、古い run の取消(と、その集約ジョブの失敗)だけが見える。失敗・取消が、
すべて「取り消された run」(run の conclusion が `cancelled`。`repos/<nwo>/actions/runs/<id>` を 1 回引く)のものなら、
`PR_GATE_CANCEL_GRACE`(既定 120 秒)のあいだ、新しい run を待つ(`failures_are_only_cancelled_runs`)。猶予を過ぎても新しい run が
来なければ、本当の NG とする。失敗の中に run のないもの(外部の status)が混じるときと、run の conclusion が `cancelled` でない
ときは、待たずに NG のままである。

置き換えられた古い run の required は、2 つの扱いを追加する。(1) 古い run の required が pending(`gh run rerun --failed` の再実行中)の
あいだは、新しい run が全緑でも OK にしない(`decide` が Wait を返す)。(2) 古い run に失敗した required が残っていて、全緑で OK のときは、
OK の下に注記を出す(`stale_failure_note`。run の ID と `gh run rerun --failed <run>`)。NG にしないのは、GitHub のマージ API が
古い run の失敗でどの条件で拒否するかを文書で確かめていないため(2026-11-11 に、11 段の stack で `merge-async` が
「Required status check CI passed is failing」で拒否した 1 件の実測だけ)。

required の未出現は、他のチェックが pending の間は出現待ちの上限(`PR_GATE_CHECK_APPEAR_TIMEOUT`)で打ち切らない。
報告が 1 件もない間も同様で、出現待ちの上限では確定させず、全体の時間切れまで待つ(F77、2026-11-18。PR を作成した直後に
`pr-checks-wait` を実行したところ、workflow が 1 つも登録される前に判定不能(exit 2)で終了した。直後に確認すると全緑だった)。
報告が 1 件以上あり、pending が 0 のまま required だけが出ないときは、起動していないとみなして上限で `Missing` にする
(base が既定ブランチでない stacked PR で、required の workflow が `branches` を既定ブランチだけに絞っていると起動しない。
F23。判定不能のメッセージに、この原因の見分け方を添える)。
**実行中の workflow run がある間も、出現待ちの上限では確定しない**(F78、2026-11-24。PR 作成直後に、必須チェック(`CI passed`・`PR title`)が報告される前に
判定不能(exit 2)となり、再実行すると全緑だった。別の workflow のチェックだけが先に報告されて終了し、pending が 0 のまま 60 秒の
上限を過ぎたためと**推定**する。原因は特定できておらず、再現も取れていない)。起動していない証拠は「走っている run もない」ことなので、確定しそうな
ときだけ、PR の head の commit の run を `gh api repos/<nwo>/actions/runs?head_sha=…` で取得し、完了していない(`queued`・`in_progress`・
`waiting`・`pending`)run が 1 件でもあれば待ち続ける(`gh::in_flight_runs`、`missing_is_final` の最後の引数)。取得に失敗した場合は、
実行中の run はないものとして従来どおり確定する。全体の時間切れでは、これまでどおり確定する。
集約ジョブ(`CI passed`)は `needs` の完了までチェックとして現れないため、上限で打ち切ると、他のジョブの実行中に
誤って「揃っていない」と返す。pending が 0 のまま現れないとき(workflow が起動していない場合)のみ、上限で MISSING にする。

全体の時間切れ(`pr-checks-wait` の `--timeout`、既定 1500 秒)も同じ規則に従う。時間切れの時点で他のチェックが
pending なら、集約ジョブはまだ出ていないだけなので MISSING(判定不能、exit 2)にせず PENDING(exit 8)にする。
判定は `crates/pr-gate/src/gates/ci.rs` の `missing_is_final`(pending が 0 のときだけ確定)。2026-11-11 に、25 分かかる
`Mail lifecycle spec` の間に時間切れとなって UNKNOWN を返し、実際はその後に全緑だった。

E の取り方は、base の ruleset の required → 空なら**既定ブランチの ruleset の required**
→ それも空なら quiesce。stacked PR で base が ruleset の対象外でも、CI は base を問わず
同名のチェックを報告する(上の「ruleset のスコープと CI の報告は別軸」、#133)ので、
既定ブランチの required の全緑で OK を判定できる。既定ブランチ側の取得に失敗したら従来どおり
quiesce に縮退する(base 側の API 失敗は縮退させず `ApiFailure` で止める、#135)。

「揃っていない集合を緑と読まない」不変条件は変わらない: OK は E ⊆ 報告 のときだけで、
部分集合が全緑でも OK にならない。NG を報告全体に広げたのは、赤はどのチェックでも
修正を要する信号であり、早く返すほど手戻りが小さいから。Stop では、required でない
チェックの赤でも block する(`PR_GATE_MAX_BLOCKS` で escalate)。

### `pr-checks-wait`

```
pr-checks-wait [<PR>…] [-R OWNER/REPO] [--timeout SECS]   # 既定 1500 秒
```

**複数の PR を渡した場合は、すべてを並列で待つ**(stack の全段を渡す。#1661)。stack 最上段の PR だけを待って「全緑」と報告すると、各段の CI は
段ごとに独立して実行されるため、下位の段の赤を見落とす(2026-11-20、14 段の stack で、下位の段の `API docs` が runner のネットワーク障害で赤となった)。
いずれかが赤になった時点で、残りの PR の待機をフラグで打ち切り(`ci::wait_cancellable`)、NG(exit 1)を返す。打ち切られた PR は、時間切れではなく
`#N: 中断(別の PR が赤)` と表示する。終了コードは NG(1) > 判定不能(2) > 時間切れ(8) > OK(0) の優先順位とし、**すべてが OK のときだけ OK(0)** とする。
出力は、1 行目に全体の結果、続けて PR ごとに 1 行、OK でない PR の詳細(`--- #N ---`)とする。1 本だけ渡したときや省略したときは、従来どおり出力する。

| exit | 意味 |
|---|---|
| 0 | OK(E が全緑) |
| 1 | NG(赤 1 件以上。失敗ジョブ名・link・`gh run view … --log-failed` を出す) |
| 8 | 時間切れで pending(gh の pending と同じ値) |
| 2 | 判定不能(チェックが揃わない・required が 0 件・API 失敗・引数の誤り)。required が 0 件のときは、報告が静止して pending がなくても成功にしない(#1343)。PR が base と衝突(`mergeable: CONFLICTING`)していて CI が起動していないときは、その旨を注記する(GitHub は衝突した PR の `pull_request` CI を起動しない) |

結果は stdout の 1〜数行で、`run_in_background` の完了通知にそのまま載る。エージェントは
`gh pr checks --watch` や `until` のポーリングでなく、これを背景で実行して完了通知を待つ。

待ちの途中経過は、`PR_GATE_PROGRESS_INTERVAL`(既定 60 秒)ごとに標準エラーへ 1 行出力する(標準出力の結果行は変えない)。

```
progress: PR #12 — 完了 7/12 件、経過 180 秒、上限まで 1320 秒、pending: build, test
```

`完了 n/m 件` の `m` は「報告されたチェック + まだ現れていない required」、`n` はそのうち pending でないものである。背景タスクの出力ファイルには
標準エラーも含まれるため、`bg-watch`(`docs/agents/bg-watch.md`)がこの `n/m` を進捗として読み取り、1 分ごとの行に載せる。CI の残り時間は
件数から外挿しても当たらないことが多いため、`--timeout` までの残り(`上限まで`)も同じ行に出力する。複数の PR を渡したときは、PR ごとに行を出力する。
Stop の G_CI は同じ待ち関数を使うが、途中経過は出力しない(`ci::wait` には `on_wait` を渡さない)。

## 発火範囲

`~/.claude/pr-gate-repos`(1 行 1 nwo)にあるリポジトリだけで判定する。他ホスト・他リポジトリ
(特に会社の他リポジトリ群)ではスクリプト自体は無条件配備されているが、allowlist になければ
`git remote -v` で nwo を取った直後に完全沈黙する。会社リポジトリ側にはすでに
「検査ではなくツールを配る」(ADR 0011)という別の合意があり、その領域を無断で広げない。

## 運用

### 環境変数

| 変数 | 既定 | 意味 |
|---|---|---|
| `PR_GATE_DIR` | `~/.claude/pr-gate` | state の置き場所 |
| `PR_GATE_ALLOWLIST` | `~/.claude/pr-gate-repos` | 判定対象 nwo の一覧 |
| `PR_GATE_SAME_BLOCK_LIMIT` | `2` | 直前の block と同じ文面が連続した回数がこれに達したら、`PR_GATE_MAX_BLOCKS` を待たず escalate(0 で無効。F9) |
| `PR_GATE_MAX_BLOCKS` | `6` | escalate までの block 回数(G_link 追加時に 3→4、G_pr 追加時に 4→5、G_stack 追加時に 5→6 に引き上げ。G_visual は G_link と同じ block に合流するので据え置き。下記参照) |
| `PR_GATE_CI_TIMEOUT` | `300` | Stop で CI の判定を待つ上限(秒)。`pr-checks-wait` は `--timeout`(既定 1500) |
| `PR_GATE_POLL_INTERVAL` | `10` | 判定のためにチェックを取り直す間隔(秒、小数可) |
| `PR_GATE_PROGRESS_INTERVAL` | `60` | `pr-checks-wait` が待ちの途中経過の行を標準エラーへ出す間隔(秒、小数可) |
| `PR_GATE_CHECK_APPEAR_TIMEOUT` | `60` | 期待集合の出現待ち上限(秒) |
| `PR_GATE_QUIESCE` | `15` | stacked PR で「安定」と見なす無変化時間(秒) |
| `PR_GATE_CANCEL_GRACE` | `120` | 失敗・取消がすべて取り消された run のものであるとき、置き換える新しい run を待つ猶予(秒) |
| `PR_GATE_FETCH_TTL` | `600` | SessionStart の `git fetch` を省略する TTL(秒) |
| `SKIP_PR_GATE` | — | `1` でスキップ |

### 生成物

```
~/.claude/pr-gate/
├── state/<session_id>.count       # 消費した block 回数
├── state/<session_id>.last        # 直前の block の文面のハッシュと、同じ文面の連続回数
└── state/<session_id>.escalated   # 人間エスカレーションを 1 回に限定するフラグ
```

### エスケープハッチ

`touch ~/.claude/pr-gate/skip` または `SKIP_PR_GATE=1`。

### 自己検査

```bash
cargo test -p pr-gate
```

`gh` をスタブ(`crates/pr-gate/tests/common/mod.rs`、PATH の先頭に置く)して
hook 経路を end-to-end に駆動する。旧 `pr-gate.sh --selftest` の 111 件の check を
`tests/{stop,session_start}.rs` と unit test に 1 対 1 で移してある。回帰テストとして特に重要なのは:

- **PASS 経路が到達可能であること**(`docs/agents/copilot-plan-review.md` の「第二次の非収束」と
  同種の穴——ゲートが弾くだけで一度も通さない実装になっていないかの検査)
- **`--watch` を呼ばず、その exit code に依存していないこと** — stub の `--watch` は
  exit 97 で失敗する設計にし、`--json` が部分 pending / fail を返すケースで block されること、
  呼び出しログに `--watch` が現れないこと(上記「部分出現」の回帰テスト)
- **早期 NG・早期 OK**(`tests/stop.rs` の `g_ci_*`、`tests/checks_wait.rs`) — required が
  pending のまま E 外が赤なら即 block / NG、E が全緑なら E 外 pending を待たずに OK、
  stacked PR は既定ブランチの required で判定、取り直しながら待って緑に変わるケース
- **チェック 0 件・部分出現・stacked PR フォールバックのそれぞれで block/pass が
  正しく分岐すること**
- **`G_unpushed`**: PR なし + 未 push commit あり(block)/ PR なし + 0 件(完全沈黙)
  の両方
- **`G_pr`**: push 済み・PR なし・ahead>0 で block、merged/closed PR が既にある
  ときは block しない、`origin/HEAD` 不明のときは block しない、ahead 0 のときは
  block しない
- **`G_visual`**: 画像・fence・No-Visual: のいずれかで PASS すること、fence は
  Before/After 見出し配下でのみ証跡になること、コードスパン内の引用(画像記法・
  No-Visual:)は数えないこと、ローカルパス画像は数えないこと、`G_link` と同じ
  block メッセージに合流すること
- **hygiene advisory**: `[gone]` ブランチ・残骸 worktree(dirty なら数えない)・
  stale base(PR 有無どちらでも)がそれぞれ単独で `additionalContext` に出ること
