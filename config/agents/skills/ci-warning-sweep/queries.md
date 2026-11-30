# ci-warning-sweep のクエリと関数

`SKILL.md` の手順 3・4 で使う実物。2026-11-30 に dotfiles で動かしたもの。`OWNER`・`REPO`・日時は置き換える。
`gh` は 1 回の呼び出しに 1 コマンドだけ置く(`|`・`;`・ループ・`>` を足さない。#1164)。絞り込みは `--jq` に任せる。

## 3. annotation(GraphQL)

### 既定ブランチの履歴(1 回で全コミット)

```
gh api graphql -f query='query { repository(owner:"OWNER", name:"REPO") { defaultBranchRef { target { ... on Commit { history(first:80, since:"2026-11-22T00:00:00Z") { totalCount nodes { oid checkSuites(first:10, filterBy:{appId:15368}) { nodes { workflowRun { workflow { name } } checkRuns(first:30) { nodes { name conclusion annotations(first:10) { nodes { annotationLevel message } } } } } } } } } } } } }' --jq '.data.repository.defaultBranchRef.target.history | {total: .totalCount, commits: (.nodes|length), runs_seen: ([.nodes[].checkSuites.nodes[].checkRuns.nodes[]]|length), annotated: ([ .nodes[] | .checkSuites.nodes[] | (.workflowRun.workflow.name // "?") as $w | .checkRuns.nodes[] | .name as $j | .annotations.nodes[] | {w:$w,j:$j,lvl:.annotationLevel,m:(.message[0:150])} ] | group_by([.w,.j,.lvl,.m]) | map({w:.[0].w,j:.[0].j,lvl:.[0].lvl,m:.[0].m,n:length}))}'
```

- `filterBy:{appId:15368}` を外すと、check を持たない App(netlify・renovate など)の suite が先頭を埋めて、`checkRuns` が空になる。
- `commits` が `totalCount` と一致することを確かめる(80 を超えたら `first` を上げる)。`runs_seen` が 0 なら、クエリが空振りしている。
- フィールド名の注意点: `CheckAnnotation` に `startLine` はない(`path`・`message`・`annotationLevel` を使う)。

### PR(10 件ずつ、カーソルで続ける)

```
gh api graphql -f query='query { repository(owner:"OWNER", name:"REPO") { pullRequests(first:10, after:"<前回の endCursor。初回は after 引数ごと省く>", orderBy:{field:UPDATED_AT, direction:DESC}) { pageInfo { endCursor } nodes { number updatedAt commits(last:3) { nodes { commit { checkSuites(first:8, filterBy:{appId:15368}) { nodes { workflowRun { workflow { name } } checkRuns(first:16) { nodes { name annotations(first:4) { totalCount nodes { annotationLevel message } } } } } } } } } } } } }' --jq '{cursor: .data.repository.pullRequests.pageInfo.endCursor, oldest: ([.data.repository.pullRequests.nodes[].updatedAt]|min), found: ([.data.repository.pullRequests.nodes[] | .commits.nodes[].commit.checkSuites.nodes[]? | (.workflowRun.workflow.name // "?") as $w | .checkRuns.nodes[]? | .name as $j | select(.annotations.totalCount > 0) | .annotations.nodes[] | select(.annotationLevel != "FAILURE") | {w:$w,j:$j,lvl:.annotationLevel,m:(.message[0:150])}] | group_by([.w,.j,.lvl,.m]) | map({w:.[0].w,j:.[0].j,lvl:.[0].lvl,m:.[0].m,n:length}))}'
```

- `oldest` が期間の開始日時より前になったら止める。
- 10 件より大きくすると、部分的に null が返り、`gh` が終了コード 1 で生の JSON を出力する(応答の末尾に `errors` がある)。刻み直す。
- 出所の特定(どの PR・run・job か)は、同じクエリに `number`・`workflowRun{databaseId}`・`checkRuns{databaseId}` を足し、
  `select(.annotationLevel=="WARNING")` で絞る。job のログは `gh run view --job <checkRun の databaseId> --log`。

## 4. ログ本文の種類

`gh run view <id> --log` の出力は、1 行が `ジョブ名<TAB>ステップ名<TAB>時刻 本文` の形式になる。保存したファイルに対し、次の関数で種類別に分類する。

```
kinds() { awk -F'\t' '{m=$3; sub(/^[0-9T:.Z-]+ /,"",m); print $1 "| " substr(m,1,220)}' "$1" \
  | grep -i -E "warn|deprecat|##\[error\]|##\[notice\]|error:|not found|unable|could not|cannot|retry|falling back|rate limit|denied|unsupported|will be removed|missing|trace:|no server|timed out|broken pipe|failed to|unexpected" \
  | grep -v -F -e '[36;1m' -e '... ok' -e 'test result: ok' -e 'Running phase' -e 'deleting ' \
  | grep -v -E "\| test |pipefail|^[^|]+\|   [A-Za-z_]+: " \
  | sed -E 's/[0-9a-f]{32,}/<h>/g; s/[0-9a-z]{32}-/<h>-/g; s/[0-9]+(\.[0-9]+)?(ms|s|MB|KB|GB|B)\b/<n>/g; s/[0-9]{2,}/<n>/g' \
  | sort -u; }
```

- 基準: `kinds <最初の日のログ> > base.kinds`。他の日: `kinds <ログ> > d.kinds; comm -13 base.kinds d.kinds`。
- 差分の多くは、ホスト名や一時ディレクトリ名の揺らぎ(`runnervm…`・`/tmp/tmp.…`)である。意味のある新規の差分だけを抽出する。
- 絞り込みの正規表現は、**その workflow に合わせて追加する**(`##[warning]` のラベル付きの形式やツール固有の語)。漏れが疑われるときは、
  `awk` で `##[` の行だけを数え直す。
- 日ごとの出現数(混入時期の特定): `grep -c '<警告の一部>' <各日のログ>`。
- 一時ファイルは、システム指示で指定された scratchpad の絶対パスに置く(`$TMPDIR` や `/tmp` は sandbox の内外で異なる)。

## 5. 裏取りの例

- rustdoc の警告が `-D warnings` でエラーになるか: `RUSTDOCFLAGS="-D warnings" cargo test --doc -p <crate> --offline`(sandbox 内で実行可能)。
- `nix path-info --json --json-format 2 --all` の形式(キー・`ca`・`ultimate`): デーモンのソケットが必要なため、sandbox の外で読み取りのみを実行する。
- selftest の出力の揺らぎ: 同じ selftest を 20 回実行し、出現回数を数える(CI で毎回発生するにもかかわらず手元で 0 回の場合は、バージョンやタイミングの差異を疑う)。
