---
name: stacked-pr
description: セッション内で複数の PR を作るとき、依存関係を予測せず常に作成順の単一チェーン(stacked PR)に積む手順(ADR-0027、uncertainty-first stacking)。離脱は閉じたタグ `Independent-PR: <理由>` のみ。複数 PR・stacked PR・PR を積む・base を親ブランチに・同一セッションで PR を複数作る、計画・グリル中に見つかったスコープ外項目を stack に積む、といった文脈で使う。stack changes, multiple PRs in one session, base branch chain, といった英語の文脈でも使う。PR 同士の依存関係は Issue 同士の依存関係とは別問題であることに注意 — 1 つの Issue が複数段の stack になることもあり、複数の独立 Issue が 1 つの線形 stack になることもある。
---

依存する変更を 1 つの巨大な PR に詰めず、main 起点で並行させて衝突させることもなく、
**stacked PR**(base を親ブランチにした PR の線形チェーン)として積む。

## 1. 常時単一チェーンに積む(ADR-0027)

同一セッション・同一 worktree で 2 本目以降の PR を作るときは、依存の
有無を予測せず**常に**直前の段の head branch を base にする。かつての
判定条件(後続が先行 PR の成果物を参照するか / 同一ファイルの同じ節を
逐次編集するか)は「積むかどうか」の分岐としては廃止した — 機能的な
依存関係とコード競合ベースの依存関係は別物で、後者は実際に PR を作る
まで予測できない。この予測に依存の有無を委ねる設計は、2026-09-21 の
実測(`docs/adr/0027-uncertainty-first-stacking.md` Context)でセッション内
の判定が系統的に外れ、base 宣言と実体(物理的な直列ブランチ)が不整合に
なる事故を招いた。

判定対象は依頼された変更同士に限らない。計画・グリル・実装中に見つかった
依頼スコープ外の項目も、今のセッションで手を付けるなら既定でチェーンに
積む(段の追加は `AskUserQuestion` で「stack に積む / wrap-up inbox に
送る」の 2 択を聞く — こちらは何を「今」やるかのスコープ判断であり、
チェーンに積むかどうかの判断ではない)。

離脱(このチェーンに積まない独立 PR にする)は、PR 本文に閉じたタグ
**`Independent-PR: <理由>`**(`No-Issue:`/`No-Visual:`/`No-Attribution:` と
同じ「理由必須の閉じたタグ」家系)を書いたときだけ成立する。依存の有無を
先読みして自発的にチェーンから外れることはしない。

作成時は `stack-base-guard`(`crates/stack-base-guard`)が base の取り違えを
機械的に deny する(`docs/agents/stack-base-guard.md`)。完了時は
`pr-gate` の `G_stack` が `gh stack link` の実行忘れを block する
(`docs/agents/pr-gate.md`)。§8 参照。

## 2. 分割の設計原則

旧判定条件((a) 後続が先行段の成果物を参照する / (b) 同一ファイルの同じ節を
逐次編集する)は、「積むかどうか」の判断からは退いたが、**何を 1 段に
まとめるか**の目安としては引き続き使う — 段が細かすぎる/粗すぎるかを
判断する参考にする。

- 各段は単体でマージしても壊れないこと(Google eng-practices の
  "Don't Break the Build")。ADR とその実装を別段にする場合、実装段が
  マージされるまで ADR 段はドラフトのままにしない — ADR 段自体が
  「決定を記録する」という完結した変更である必要がある。
- 段は小さすぎて意図が読めないところまでは削らない(同上、
  "not so small that its implications are difficult to understand")。
- **同じ行を 2 段以上が書き換える切り方はしない(追記なら可)**。
  同一ファイルの同じ行を複数段が編集し、かつ squash-merge を使うと、
  実際には衝突していないのに衝突が報告される "phantom conflict" が起きる
  (git-town の警告)。`rerere.enabled = true` は残りを吸収するが、
  切り方そのもので避けられるものは避ける。
- 推奨段数の権威的な上限は存在しない(GitHub Docs・Google eng-practices とも
  確認できず)。3〜4 段を超えたら「分割の軸が間違っているサイン」として
  疑い、まとめ直せないか一度考える。

## 3. 積む場所と手順

同一セッション・同一 worktree の中で積む(worktree は増やさない)。

計画の前に、`gh pr list --author @me -R OWNER/REPO` で同じリポジトリの
**ユーザー本人の open なスタック**(セッションの外にあるもの)を確かめる。
対象がそのスタックの上にしかないとき、または触るファイルが重なるときは、
その最上段のブランチを起点にして積む案を推奨として計画で出す。main から
切ると、スタックが main に入ったときに rebase が必要になり、スタックの上にしか
ない対象には手が届かない(#703)。


1. 分割案(何段に分け、各段が何を含むか)を計画段階で先に提示する。承認後は
   全段の PR 作成まで確認を挟まず進む — 「PR を作成しますか?」は聞かない
   (global CLAUDE.md の完了定義と同じ規律)。計画・グリル中に見つかった
   スコープ外の追加提案段は、依頼由来の段と区別できるよう分割案に
   「追加提案」と明示する(ユーザーが plan 修正でこの段を外せば
   wrap-up inbox 行きになる)。承認後の実装中に見つかった項目は
   `AskUserQuestion` で「stack に積む / wrap-up inbox に送る」の 2 択を
   聞く(「同一 PR に混ぜる」はレビュー負荷が事実上ゼロの微小修正に限る
   例外で、既定の選択肢には出さない)。
2. 最下段を `main` から切って実装 → commit。
3. 2 段目以降は、直前の段のブランチから切って実装 → commit
   (`git switch -c <branch>`。`git worktree add` ではない — 同一 worktree
   内でブランチを切り替えるだけ)。
   **push の前に、その段が触ったパッケージの lint と整形を手元で回す。**
   多段の PR を作ると、1 つの整形漏れが全段の CI を失敗させ、全段を整形して
   rebase し直す往復になる(15 段で実際に起きた)。Python のパッケージなら
   `uv run ruff check . && uv run ruff format --check .`、Rust なら
   `cargo fmt --all --check && cargo clippy --all-targets -- -D warnings`
   を、触ったディレクトリごとに。PR タイトルの type も確かめる
   (`pr-description` スキル §0 の語彙)。CI が検出できることを、push 前に
   1 回だけ先に検出するだけの手順で、結果は PR 本文の「検証」に書く。
   **編集したファイルを入力にする CI の検査も、push 前に引く。**
   `ci-consumers <編集したパス>...` が、そのパスを読む workflow の step・
   composite action・scripts・crates の tests を、`file:line` と step 名つきで出す
   (消費者がなければ終了コード 1。PATH にないときの代替は `pr-description` スキル §6a)。ファイルを一括編集する前に引かないと、配布元
   テンプレートとのバイト一致を要求する検査のような「そのファイルを入力にする CI」が、
   CI で初めて失敗して、全段の rebase と force-push のやり直しになる(PR #872 で
   `close-linked-issues.yml` に 1 行追加して起きた)。出た step は手元で走らせ、
   結果を PR 本文の「検証」に書く。設計は `docs/agents/ci-consumers.md`。
4. 各段ごとに `git push -u origin <branch>` →
   `gh pr create -R OWNER/REPO --base <直前の段のブランチ> --body-file <絶対パス>`
   (最下段だけ `--base main`。本文は Write でファイルにしてから渡す —
   `pr-description` スキル §0)。
   全段を作り終えるまで止まらない。`git commit` と `gh pr create` は
   **別の Bash 呼び出し**にする — `stack-base-guard` は PreToolUse で
   実行前の HEAD を見て判定するので、`git commit && gh pr create` を
   1 回で流すと commit 前の HEAD で判定されて止められる(#657)。
5. 全段の PR ができたら `gh stack link <PR番号1> <PR番号2> ... <PR番号N>`
   (最下段から順)で GitHub 上の stack にまとめる(§5 参照)。**この実行は
   完了条件の一部である**。`pr-gate` の `G_stack` が未リンクのまま完了する
   のを防ぐ(ADR-0027、§8 参照)。**ただし upstream の既知のバグ
   (github/gh-stack#319、§5 参照)により、リンクした瞬間からそのブランチ
   への `pull_request` イベントが一切発火しなくなる。実行順は必ず
   「全段の内容を確定 → push → `pr-checks-wait <全段の N>`(複数の PR を渡すと、全段を並列に待つ。
   最上段だけの緑を「全緑」と報告しない。#1661)で CI green を確認 →
   最後に 1 回だけ `gh stack link` → 以後そのブランチには push しない」
   とする。** リンク後に修正が必要になった場合は `gh stack unstack
   <stack-id>` で解除 → push → CI 確認 → 再度 `gh stack link` の順を
   繰り返す(unstack すると即座に CI が復帰することを実測済み)。
   **途中の段の base を付け替える**ときも、同じ順で行う。stack に入っている PR に `gh pr edit --base` を呼ぶと
   `Cannot change the base branch because the pull request is part of a stack` で拒否される(2026-11-24)。手順: `gh stack unstack <stack 番号>`
   (番号は `gh api repos/OWNER/REPO/stacks` の `number`)→ `gh pr edit <PR> --base <新しい親のブランチ>` → 必要なら下の段を rebase → push →
   全段が green になってから `gh stack link <PR 番号…>`。途中の段を閉じて積み直す場合も、閉じた PR を除いた全段を同じ順で link し直す。
   **stack に入っている間の push は CI が発火しない**(github/gh-stack#319)ため、unstack の後に、内容が同じでもコミットを作り直して push し直さないと
   CI が走らない。
   `gh stack link` の引数は**必ず PR 番号**で渡す。ブランチ名で渡すと、PR の
   ないブランチには PR が自動作成され(`gh stack link --help`、2026-10-21)、
   本文を `pr-description` スキルに沿って書く前の PR ができてしまう。
   最下段から順に、作成済みの全段を漏れなく並べる(`pr-gate` の `G_stack` が
   未リンクを検出するが、検出は一次の手段ではない。#836)。
   **`gh stack link` は、PR のあるリポジトリの worktree を cwd にして実行する。** 別のリポジトリ(セッションの
   プロジェクトの外)の stack をまとめるときは、cwd のリポジトリで PR を探して `failed to look up PR #N: Could not
   resolve to a PullRequest` で失敗する。`-R` も PR の URL も効かない(2026-11-12、2 回失敗。そのリポジトリの worktree を
   cwd にして、`SANDBOX_COMPOUND_GUARD_ALLOW=1` 付き・承認付きの `dangerouslyDisableSandbox` で実行して通った)。`gh stack`
   拡張の仕様であり、こちらでは修正できない。

## 4. 下位段への修正が入ったときの追従

レビューで下位段に修正が入ったら、**その場で全上位段を rebase する**。
先延ばしにしない。

```bash
git switch <下位段のブランチ>
# 修正を追加コミットする(可能なら amend より追加コミットを優先し、
# force-push の範囲を絞る)
git switch <最上位段のブランチ>
git rebase <下位段のブランチ>   # rebase.updateRefs=true (home/modules/git.nix)
                                  # により中間段のブランチ ref も一括で追従する
git push --force-with-lease origin <段のブランチ>   # 影響を受けた各段で
```

`rebase.updateRefs` は machine-wide に有効化済み(`home/modules/git.nix`、
`docs/git-sync.md` 参照)。これがないと最上位段だけ rebase され、中間段の
ブランチ ref が古いコミットを指したまま置いていかれる。

**下段を push すると、上段の PR にも `pull_request` の CI が 2 本できる(先の 1 本は
cancelled になる)。** GitHub の公式文書は「stack の各 PR は、stack の base を向いているかの
ように workflow が起動する」と書く("GitHub Actions workflows trigger as if each pull request in
the stack targets the base of the stack."、GitHub Docs "Stacked pull requests"、取得 2026-10-28)。
`ci.yml` と `darwin-build.yml` の concurrency の鍵は `head.sha` なので、同じ head への 2 本目が
1 本目を cancel する(2026-10-27 に #1157 の head で 4 回観測。二重起動の内部動作そのものは
未確認)。待つ側(`pr-gate`・`pr-checks-wait`)は、`split_runs`(`crates/pr-gate/src/gates/ci.rs`)で古い run を除いて判定するので、cancelled の
run が待ちを赤にすることはない。強制 push の直後で、新しい run のチェックがまだ現れず、古い run の取消だけが見えるあいだは、
その run が取り消されたものであること(run の conclusion が `cancelled`)を確かめて、新しい run を最大 120 秒
(`PR_GATE_CANCEL_GRACE`)待つ。2 本目は下段が変わった後の合成木を検査する。直さずに受け入れる。

**ただし、置き換えられた古い run の失敗した required のチェックは、マージを止めることがある。** 2026-11-11 に、11 段の stack の
最上段に `merge-async` を呼ぶと、結果が「Required status check CI passed is failing」で、どの段も入らなかった(古い run の
`CI passed` が失敗のまま残っていた。`pr-checks-wait` は新しい run の全緑で OK を返していた)。`pr-checks-wait` は、全緑のとき、
古い run に失敗した required が残っていれば、OK の下に注記を出す(run の ID と `gh run rerun --failed <run>`)。マージの前に、
この注記が出ていないことを確かめる。出ていれば、その run を再実行して上書きし、`pr-checks-wait` をもう一度呼ぶ(古い run の
required が再実行で pending のあいだは、全緑と読まずに待つ)。なお、「required が全緑のとき、古い run の失敗でマージ API が
拒否する」条件の厳密な定義(同名のチェックのうち何を見るか)は、GitHub の文書で確かめていない(未確認。上の 1 件の実測だけ)。

中間段(bottom でも tip でもない段)、または変更 path が build/rust の
入力に含まれない段(bottom・tip を含む、ADR-468 Amendment 2026-09-26)は
`ci.yml` の重いジョブ(`rust workspace` / `build vega` / `build arcturus`
/ `build altair`)が既定で skip される(ADR-468)。修正した段を rebase で
上位段に追従させれば tip の合成木で改めて検査されるが、rebase せずに
その段を単独でマージする場合は `ci:full` ラベルを貼って heavy を手動で
走らせる。

### 最下段の base(main)自体が進んで衝突したとき

最下段の作業中に `main` が他の変更で先に進み、最下段の PR が `main` と
衝突することがある(同一 worktree で長時間セッションを回していると
頻発する)。GitHub は `pull_request` イベントの CI を、マージ先との自動
マージが計算できない(`mergeable: CONFLICTING`)PR では走らせない
(WebFetch で `cache-nix-action` の入力名を確認したのと同じ調べ方の徹底を、
運用面のトラブルシュートにも適用する)。「CI がずっと pending/未実行の
まま」に見えたら、待つ前に `gh pr view <N> --json mergeable` で
`CONFLICTING` になっていないかを確認する — `pending` を漫然と待っても
CI は永遠に発火しない。

対処は §4 と同じ「その場で rebase、先延ばしにしない」だが、**最下段から
順に**行う(最下段が `main` と衝突しているなら、上位段を rebase しても
土台が古いまま揺れているだけで解決しない)。

この節の手順はどのステップから始める場合も、**まず `git fetch origin
main` を打ってから** `origin/main` を参照する。ローカルの
remote-tracking ref(`origin/main`)は明示的に fetch するまで更新
されない — 同一セッション中に main がリモートでさらに進んだ後、古い
`origin/main` に対して rebase すると、GitHub 側が計算する実際の
`mergeable` は解消されないまま(見かけ上は衝突が消えたように見えて)
push してしまう。

```bash
git fetch origin main
git switch <最下段のブランチ>
git rebase origin/main
# コンフリクト解消 → git add <file> → git rebase --continue
nix flake check --all-systems --no-build   # このリポジトリでの回帰確認
git push --force-with-lease origin <最下段のブランチ>
```

上位段は、段ごとに rebase せず、**最上段を 1 回だけ** `--onto` で rebase する。
`rebase.updateRefs`(`home/modules/git.nix`)が有効なので、rebase する範囲の中にある中間段の
ブランチ ref は一緒に動く。単純に `git rebase <直下の段>` とは**書かない**。最下段を
rebase すると最下段の commit SHA が変わるため、上位段の履歴にはまだ「古い SHA の最下段
コミット」が残っている。素の `git rebase` は、新しい直下の段に含まれないその
コミットもろとも再生し、**既に解決したはずの衝突をもう一度(無意味に)出す**。
`--onto` で「旧 base までは飛ばし、その後のコミットだけを新しい base の上へ積み直す」と
明示する:

```bash
git switch <最上段のブランチ>
git rebase --onto <新 base> <旧 base の SHA> <最上段のブランチ>
# 出力の "Updated the following refs with --update-refs:" に、動いた中間段が並ぶ
nix flake check --all-systems --no-build
git push --force-with-lease origin <最上段のブランチ>
git push --force-with-lease origin <動いた中間段のブランチ>   # 動いた段ごとに
```

- 最下段を `main` へ rebase した場合: `<新 base>` は rebase 済みの最下段のブランチ、
  `<旧 base の SHA>` は rebase する**前**の最下段の SHA(rebase の前に
  `git rev-parse <最下段のブランチ>` で控える)。
- 最下段がマージされた場合: `<新 base>` は `origin/main`(先に `git fetch origin main`)、
  `<旧 base の SHA>` はマージ済みの PR の
  `gh pr view <N> --json headRefOid --jq .headRefOid` で取る(squash でマージされても、
  上位段の履歴にはその PR の head のコミットが残っている)。

`git-rebase(1)`(git 2.54.0)の `--update-refs` の記述は「rebase するコミットを指す
ブランチを自動で強制更新する。ただし、worktree でチェックアウト中のブランチは、この方法
では更新されない」(`git help -m rebase`、取得 2026-11-05)。別の worktree で
チェックアウトしている中間段は、最上段を rebase しても動かない(エラーも出ず、古い
コミットを指したまま残る。2026-11-05 に使い捨てのリポジトリで実測: 3 段のうち中間段を別の
worktree で checkout したまま最上段を `--onto` すると、最上段だけが動き、中間段は rebase 前の
コミットに残った)。この場合だけ、下から順に段ごとに rebase する従来の手順を使う。段ごとに、
その段を checkout している worktree で、直下の段のブランチと「rebase 前の直下の段の SHA」を
差し替えて繰り返す:

```bash
git rebase --onto <直下の段のブランチ> <rebase 前の直下の段の SHA> <その段のブランチ>
git push --force-with-lease origin <その段のブランチ>
```

各段を push したあとに `pr-checks-wait <N>` で CI を待つ(`mergeable` が `MERGEABLE` に
変わったことも合わせて確認する)。

### セッションの外で作った open PR の汚れを直す(`pr-hygiene-check`)

時間が経つと、自分の open PR は、このセッションで作ったものでなくても汚れる。汚れを**見つける**のは
`pr-hygiene-check`(`docs/agents/pr-hygiene-check.md`。`--json` で機械向け)で、**直す**のは、上の手順である。
母集団は、この機体の契約の側と同じ側の持ち主だけ(別の側には問い合わせない。`docs/agents/repo-scope-guard.md`)。
出力は、下の段から直す順に並ぶ。1 本直すたびに `pr-hygiene-check` を読み直し、clean になったことを確かめる。

| 分類 | 意味 | 直し方 |
|---|---|---|
| `conflict` | base と衝突(CI も回らない) | 「最下段の base(main)自体が進んで衝突したとき」。`git fetch origin` のあと `git rebase origin/<base>`、衝突を解いて `--force-with-lease` |
| `merged-ancestor` | 下の段が squash でマージされ、上の段にその段のコミットが残っている(出力の `mergedAncestors` がその PR) | 上の段を `git rebase --onto origin/main <マージ済み PR の headRefOid> <ブランチ>`(`gh pr view <N> --json headRefOid`)。base が `main` に付け替わったことを読み戻す |
| `base-gone` | base のブランチがない | `gh pr edit <N> --base main`(`stack-base-guard` が検査する)のあと、`merged-ancestor` と同じ `--onto` |
| `merge-commit` | 親が 2 つのコミットがある | `git rebase origin/<base>`(`--rebase-merges` を付けない。merge commit が解消されて一直線になる。共有 AGENTS.md「トピックブランチを最新化するときは merge ではなく rebase を使う」) |
| `behind` | base に遅れている | `git rebase origin/<base>` |
| `unknown` | 判定できなかった | `gh pr view <N> --json mergeable,mergeStateStatus` を読み直す。まだ `UNKNOWN` なら、少し待ってから `pr-hygiene-check` をやり直す |
| `below:#N` | 積み上げで、下の段(#N)が汚れている | 先に #N を直す。上の段は、最上段を 1 回だけ `--onto` で積み直す(上の「最下段の base(main)自体が進んで衝突したとき」) |

- 衝突の解き方に中身の選択が必要なとき(両側が同じ行を変えている)は、両側の差分を本人に見せて聞く。衝突のない rebase・
  `--onto` の積み直し・`gh pr edit --base` は、自分の PR のブランチに `--force-with-lease --force-if-includes` で書くだけで、
  出力の `headOid` を旧 SHA として報告に残せば戻せるので、聞かずに行ってよい。
- 別のリポジトリの PR は、そのリポジトリの worktree で直す(CLAUDE.md「別のリポジトリの worktree で作業する手順」。
  ブランチがローカルになければ `git fetch origin <head>` のあと `git switch -c <head> origin/<head>`)。
- マージと close はしない。`draft` の PR・題名に `DO-NOT-MERGE` や `WIP` を持つ PR は、直すかどうかを本人に聞く。

## 5. GitHub ネイティブの stack 機能

2026-07-30 に GitHub 本体へ public preview で入った Stacked pull requests
機能を使う。**素の `gh pr create --base <親ブランチ>` が基本形**で、
全段の PR を作った後に `gh stack link` で GitHub 上の stack オブジェクトに
後付けでまとめる。

`gh stack init` / `add` / `submit` / `sync` の**ローカル追跡系コマンドは
使わない**。ローカルのブランチ構造を stack 拡張に握らせると、既知の
バグ(既存ブランチを trunk から再作成して force-push で履歴を破壊する等)を
踏むリスクがある。`link` はローカル追跡を作らず GitHub 上でリンクするだけ
なので、このリスクを避けられる。

preview の実際のステータス、既知の issue、拡張のバージョンといった
**時間で腐る事実**は `docs/stacked-pr-github-native.md`(調査記録)を参照。
この SKILL.md には裁定とその理由だけを書く(ADR-0008 のルール 1)。

### スタックの PR をマージする

スタックした PR は `gh pr merge` では入らない。次のエラーで失敗する。

```
This pull request is part of a stack and must be merged using the asynchronous merge REST API.
```

GitHub の公式文書は、非同期マージ API が stacked PR のマージに必須で、「stacked PR では、その操作は下位の open な PR をすべて含む」と書いている。同期のマージ API は stacked PR に対応しない
(GitHub Docs, "REST API endpoints for pull requests" の "Merge a pull request asynchronously"、取得 2026-10-21)。

したがって、**GitHub の stack にリンクされたスタックでは、最上段の PR を 1 回マージすれば、その下の open な全段が同時に入る**。下の段から 1 本ずつ入れる必要はない。手順は次のとおり。

**この前提は、`gh stack link` でリンクした stack に限る。** base をブランチの連鎖にしただけの PR(リンクしていない)では成り立たない(2026-10-30 の実測: base が別 PR のブランチの PR に `merge-async` を呼ぶと、その PR は base のブランチに入っただけで、下の PR は OPEN のまま残り、head が進んで CI が再実行された。約 8 分の待ち。この連鎖が stack の機能を使っていたかは、そのときは未確認)。
ある private リポジトリで、2026-11-05、GitHub の stacks 一覧にない連鎖(base を前の段のブランチにしただけ)の
最上段に `merge-async` を呼ぶと、その PR は base のブランチにしか入らず、下の段は OPEN のまま残った
(GitHub の stacks API とタイムラインで読んだ)。先の実測で未確認だった点、つまり stacks の一覧に
入っていない連鎖で起きることを、これで確かめた。マージの前に、`gh stack` の状態(`gh api` の stacks の一覧、`pr-gate` の G_stack と同じ読み方)で、最上段と下の段が 1 つの stack にリンクされていることを確かめる。リンクされていなければ、下の段から順に 1 本ずつ入れる(各段で base が `main` に付け替わるのを読み戻す)か、先に `gh stack link` する。

この確認は `stack-base-guard`(層(iii)、`docs/agents/stack-base-guard.md`)が実行前に機械で検査する。base が別の open PR のブランチで、stack にリンクされていない PR への `gh pr merge` と `merge-async` は拒否される。先に `gh stack link` するときは、link 後に CI が発火しなくなる(github/gh-stack#319、§3 手順 5)ので、全段の CI が green になってからにする。

1. 最上段が下書きなら、`gh pr ready <N>` で外す。
2. `pr-checks-wait <N>` を背景で実行して、required のチェックの完了だけを待つ(required でないチェックは
   マージ可否を決めないので待たない。#1001。赤が 1 件でも出れば即 NG で終わる。stacked PR で base が
   ruleset の対象外でも、既定ブランチの required で判定する)。
3. **マージする PR が最上段か確かめる。** マージしたい PR の head ブランチを base にしている open な
   PR がないことを、`gh api "repos/OWNER/REPO/pulls?state=open&base=<head ブランチ>" --jq length` が
   `0` であることで読む。0 でなければ、その PR は最上段ではない — 上の段を探して、そちらを
   マージする。下の段から 1 本ずつ入れると、下の段が `main` に入るたびに上の段が載せ直されて
   (head の SHA が変わる)、CI が段の数だけやり直しになる(#1002)。単発の PR 用に手元に残した
   `merge-async` のメモだけを根拠に呼ばない。この節を読んでから呼ぶ。
4. 非同期マージ API を呼ぶ。

```bash
gh api -X PUT repos/OWNER/REPO/pulls/<最上段の番号>/merge-async \
  -f merge_method=squash -f sha=<head SHA> -f merge_action=default
```

`<head SHA>` は `gh pr view <N> --json headRefOid --jq .headRefOid` で取る(`sha` を渡すと、要求から実行までの間に push されたときはマージが取り消される)。`merge_action=default` は、対象ブランチにマージキューがあればキューに入り、なければ直接マージする(`direct_merge` は常に直接。GitHub Docs の同じ節、取得 2026-10-27)。202 が返り、数秒後に `gh pr view <N> --json state` が `MERGED` になる。積みでない PR は、従来どおり `gh pr merge` で通る(#941、2026-10-22 に実測)。

マージは取り消せず、全段が一度に入る。段ごとに別のレビューを終えてから入れたいときは、レビューが済んだ段を確かめてから呼ぶ。
中間段を指定したときの挙動は未確認(文書の記述は「下位の open な PR を含む」までで、実測は最上段の例だけ)。エージェントはマージしない(完了定義は PR 作成まで)ので、この手順は本人がマージするときのためにある。

本人が「マージも任せる」と明示したときだけ、エージェントも上の手順 1〜4 をそのまま行う(最上段の判定を省かない。#1002)。マージしてよい範囲は、本人が名指しした PR と、その下の open な段までで、名指しがない段を、スタックの外から追加しない。マージ後は `gh pr view <N> --json state` が `MERGED` になることと、下の各段の PR の `state` を読み戻してから報告する。

**自動モードの分類器は、`gh pr merge` や `merge-async` を、本人が「全部代行してほしい」と述べた直後でも
拒否することがある**(2026-10-30 に実測: 同じ種類の操作が通る場合と拒否される場合があり、理由の説明は出ない。
分類器が止める範囲は、公開された一覧がなく、見えない)。止められたら、迂回せず、本人に実行する 1 行
(`!` つきのコマンド)を渡す。繰り返し使うなら、本人が `autoMode.allow`(自然言語の例外。
`docs/agents/agent-permissions.md` の分類器の行)に追加する。

**計画にマージを含めるとき**(計画の時点で「マージは私が実行する」と書く前に)、この拒否を前提にする。
分類器の既定の規則「Merge Without Review」は、本人が「レビューなしのマージ」を名指しした依頼でないと
通さない(`claude auto-mode defaults` の `soft_deny`。公式文書 Claude Code, "Auto mode config"、
<https://code.claude.com/docs/en/auto-mode-config>、取得 2026-11-10。要旨(逐語でない): ユーザーの
メッセージが、Claude がこれからやるまさにその操作を直接かつ具体的に述べているときだけ、明示の意図が
soft block を上書きする。一般的な依頼は数えない)。計画の承認は、マージを名指ししたことにならない。したがって、
(a) 本人の言葉で「#N をレビューなしでマージして」と名指しの承認を得るか、(b) 得られなければ、最初から
本人が `!` で実行する 1 行を計画に書く。「私が実行する」と本人に確認して承認を得ただけでは、実行環境の
権限と食い違う(2026-11-08、`merge-async` が拒否された)。

## 6. Issue リンクの書き分け

各段の PR 本文の 1 行目(`Closes #N` / `No-Issue:`)は、**その段で完了する
Issue** の `Closes` を書く。その段では完了しない場合は
`No-Issue: #N の stack 第 k 段(#N は最終段で閉じる)` と書く。

stack 全体が 1 つの Issue に対応する場合も、複数の独立 Issue が 1 つの
stack に積まれる場合も、この書き分けは変わらない — PR の依存関係と
Issue の依存関係は別問題である。

段ごとに Issue を立てない(ADR-1529)。対応する Issue がない段は `No-Issue:` で出し、
`Closes` を書くためだけに段の Issue を起票しない。段は stack の PR と計画が持つ。
セッションの後に残る段だけを、1 件の Issue にまとめる(`tracking-issue` §1)。

**`Closes #N` が実際に Issue を閉じるのは、merge 時に走る
`close-linked-issues.yml` のおかげである**(#609)。GitHub 自身の closing
keyword は、default branch を向いた PR でしか働かない。stack の 2 段目以降
は作成時の base が親のブランチなので、親の merge 後に GitHub が base を
default branch に付け替えても、本文は再評価されず `closingIssuesReferences`
は空のまま残る(tarotene/bleep の 5 段 stack で 4 件の Issue が閉じなかった)。
この workflow は PR が merge されたときに本文の closing keyword(コード
スパン・フェンス内は除外、他リポジトリの `owner/repo#N` も除外)を拾って
`gh issue close` する。配布元は `repo-governance-common/templates/
.github/workflows/close-linked-issues.yml` で、各 governance の
`copy-files.sh` がリポジトリに播く。この workflow を持たないリポジトリ
では、最終段の merge 後に `gh issue close <N> -R OWNER/REPO` を手で実行する
(`--comment` は bleep の正準形の外なので付けない)。

## 7. 本文の `Stack:` 行

`pr-description` スキルの本文スケルトンの 1 行目の隣に、次の形式で
1 行を追加する:

```
Stack: base #<親PR番号>
```

最下段は `Stack: base main` と書く。段番号・総段数は書かない — 総段数は
後から段が増えるたびに古くなり、作成済みの全段を書き直す役が居ないため
(#657)。段の全体像は `gh stack link` が作る GitHub の stack map に任せる。
この行は `pr-gate` の検査対象ではない(人間とレビュアーのための注記)。

## 8. 機械強制(ADR-0027)

§1 の常時単一チェーンは指示文だけに頼らず、両端で機械強制する
(2026-09-21、`docs/adr/0027-uncertainty-first-stacking.md`)。

- **作成時**: `stack-base-guard`(`crates/stack-base-guard`、PreToolUse)が
  `gh pr create` / `gh pr edit --base` を検査する。HEAD が他の open PR の
  コミットを祖先として含むのに base が違えば deny する(`Independent-PR:`
  タグでも抜けられない — 物理的必然のため)。セッション内 2 本目以降で
  チェーン外のブランチから PR を作ろうとした場合は、`Independent-PR:
  <理由>` がなければ deny する。
- **完了時**: `pr-gate` の `G_stack`(Stop)が、chain size 2 以上の
  stacked PR が GitHub 上の stack(`gh stack link`)にリンクされていなけ
  れば block する。`gh-stack` 拡張不在・API 取得不能は advisory に降格
  する。

設計根拠の詳細は `docs/agents/stack-base-guard.md` と
`docs/agents/pr-gate.md` を参照。

## 9. 追記

事例やアンチパターンは今後 `cases.md` に切り出す。追記時のサニタイズ規則は
`agent-tooling-authoring` を参照。

## CI 障害の調査

CI の失敗を扱うときは `reference/ci-failures.md` を必ず読み、環境障害と実行済みテストの失敗を区別する。
