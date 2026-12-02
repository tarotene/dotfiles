# ADR-1763 — 裁定ページの確定を、待っているセッションの再開の合図にする(共有部品 `confirmer`)

- Status: Accepted
- Date: 2026-11-29
- Issue: No-Issue(本人の依頼から始まった。裁定ページで確定を押したあと、セッションに戻って手で再開させる手間をなくす。裁定ページは複数のリポジトリで、その場で書かれている)

## Context

裁定ページ(件ごとに選択とメモを入れ、最後に確定するページ)で確定を押しても、保存先には何も書かれない。選択は項目を選んだ時に保存済みで、確定は画面を完了に切り替えるだけである(`config/agents/skills/inbox-adjudication/reference/verdict-page/FORMAT.md` の「確定は保存先に何も書かない」)。セッションは、次の机か、本人が打つ「確定した」の一言で読み始める。本人は、確定したあと、セッションに戻って手で再開させている。

裁定ページは複数のリポジトリで、毎回その場で書かれている。1 枚のページの直しでは足りず、共有の部品と規範に置く必要がある。

ページから待っているセッションへ届く経路を調べた。

- ローカルの道具には無い。`herdr agent prompt` は文字を送れるが、ページから呼べない。待つ側の道具(`pr-checks-wait` の型)は、PR の CI だけを待つ。
- Artifact のコメント(`comments.sendToClaude`、実行時の契約 0.2.99 の `comments.d.ts`)だけが、ページのボタンから、そのページを公開したセッションへ届く。公式文書は、編集者が送ったコメントが見張り中のセッションに届くと書く(Anthropic, Claude Code docs「Artifacts」、取得 2026-11-29)。ページの API から送った場合と、アイドル中のセッションが動き出すかは、文書に記述が無い。

### 実測(2026-11-29): ページのボタンから送ったコメントで、アイドル中のセッションが動き出す

最小の非公開ページ(`capabilities: {comments: {}}`)を公開し、確定のボタンが `anchorFor` → `sendToClaude` を呼ぶようにした。セッションが何も入力されていない状態で、本人がボタンを 1 回押した。

| 測ったこと | 結果 |
|---|---|
| アイドル中のセッションが、入力なしに動き出すか | 動いた。本人がボタンを押したあと、セッションへの入力なしに、Artifact のコメントへの自動返信の通知が届き、新しいターンが始まった(押下からの所要時間は測っていない) |
| `canSendToClaude()` の返り値 | `available`(本人の報告) |
| コメントの見え方 | スレッドに、本人の名で「ページが送った(sent to you)」として本文が残り、Claude の返信「受信」が続いた(`ArtifactComments` の `read` で確認) |
| スレッドの解決 | `ArtifactComments` の `resolve` で解決できた |

未確認: 同意の確認の出方(本人からの報告なし)、スレッドの数の上限、見張りが切れたときの失敗の出方、承認が要る permission mode で聞かれる承認の数(実測したセッションの permission mode も記録していない)、Ctrl+Enter(キー)から送った場合(実測の送信はクリック)、`publish_files` で `comments` の宣言を渡せるか。

## Decision

### D1: 確定の合図は、Artifact のコメントで、見張り中のセッションに送る

確定のあとに、ページが `comments.sendToClaude` で 1 件のコメントを送る。本文は、確定した合図と回の識別だけを書く(4 KiB まで。裁定の中身は入れない)。セッションは、既存の読み戻し(保存先を読む)をする。保存先の形は変えない(読む側の契約を、個人側・会社側で直さないため。`FORMAT.md` (a))。

軸: 還元 — 「人が戻って一言打つ」を、ボタン 1 回で担える安い手段に置き換える。

### D2: 送る処理は、共有部品 `pageBehavior.confirmer` の 1 か所にする

`config/web/behavior.js` に、`saver`・`keyguard`・`viewstate` と同じ型(依存なし、`textContent` だけ、失敗を握りつぶさない)で `confirmer` を足す。

- `check()`: 送れるかを、確定の前に画面へ出す。送れないときは、理由と代わりの手順(セッションに「確定した」と伝える)を、確定の前に書く。
- `send()`: 確定の操作の中で送る。**操作の前に `await` を挟まない**(`comments` の書き込みは、利用者自身の直近の操作から呼ばれたものだけを受けるため)。送れると確かめていないとき、本文が 4 KiB を超えるときは送らない。
- 失敗には、再送の操作を出す。成功・失敗・使えないをイベント(`confirm-sent`・`confirm-failed`・`confirm-unavailable`)にも載せる。

軸: 表現不可能 — 単一正本。起こす経路が無いのに「確定」だけがある面を、共有部品を使う限り書きにくくする。

### D3: 確定は保存先に何も書かない。回の識別は、コメントの本文で伝える

保存先の形(`verdicts.schema.json`)は変えない。変えると、保存先 Schema の sha256 を pin している個人側・会社側の読む側の契約を、側の数だけ直すことになる(`FORMAT.md` (a))。

軸: 還元 — コメントの本文だけで足りる。戻せない: 外部契約 — 他リポジトリが pin した保存先の形。

### D4: 規範は、型の要件 F11 と、選び方の表の行に置く

- `config/web/page-types.toml` の `form` に F11「確定は、待っているセッションを起こす合図を送る。送れるかを確定の前に出し、送れないときは理由と代わりの手順を書く。失敗には再送の操作を出す」(`walkthrough`。人が通す検査)。
- `config/web/selection.toml` に作業の行「確定でセッションを再開する」(`way = shared`)。
- 機械で締められる部分は、公開する名前の検査(`web_behavior`)が、`confirmer` の公開と、見本の呼び出しを検査する。裁定ページの雛形が `confirmer` を呼び、確認画面で可否を出し、確定の操作と同じ tick で送ることは、`build.sh --selftest` が検査する。

軸: 検出のみ — F11 は人が見る検査なので、書き漏れの検出にとどまる。

## Alternatives considered

- **`room.sendToClaudeSession`**: 送る前に、画面の側の確認が要り、並んで開いた会話にだけ届く。端末のセッションには届かない見込み(型定義の記述。未実測)。人手なしで起こせるかの軸で外した。
- **ページからローカルの受信口へ送る**: 感触で外した(https のページからの制約と、sandbox の中で待ち受けられない見込み。どちらも未実測)。分析ではない。
- **保存先に「確定」の文書を足し、次のセッションが見つける**: 起こす経路にならない(読み始めるのは人)。保存先の形も変わる。

## Consequences

- 見張りが切れている(数時間の無活動)、plan mode、編集者でない表示では、自動では再開しない。確定の前の表示で分かるので、本人は「確定した」と伝える。裁定は保存先に残っているので失われない。
- 承認が要る permission mode では、セッションが、読む・返信するたびに承認を求める(公式文書の記述。未測定)。
- 1 時間に 60 件で自動返信が止まる(公式文書の記述)。1 回の確定は 1 件なので、通常は届かない。
- 他のリポジトリの裁定ページの取り込みは、各リポジトリの持ち主が行う。合図が来たあとの読み方は、今の読み戻しと同じ。

## 執行点

- `config/web/behavior.js`
- `config/web/behavior_selftest.py`
- `config/web/page-types.toml`
- `config/web/selection.toml`
- `crates/repo-structure-check/src/web_behavior.rs`
- `config/agents/skills/inbox-adjudication/reference/verdict-page/template.html`
- `config/agents/skills/inbox-adjudication/reference/verdict-page/build.sh`
- `design-pin.toml`

## Verification

- `bash config/agents/skills/inbox-adjudication/reference/verdict-page/build.sh --selftest`: 90 件が成功する(雛形の `confirmer` の配線を含む)。
- `uv run --script config/agents/skills/pr-description/scripts/visual_diff.py audit --spec …/visual/visual.toml`: 違反 0 件、通った検査 12 件(C1・C12・C16・C17・C2・C3・C4・C9・F1・F10・F2・F4)。F11 は人が見る検査(撮影した確認画面と完了画面を、明暗・幅 390px/1280px で見た)。
- `bash .github/actions/design-pin/check.sh`(`behavior.js` の区間が、正本の新しい版の sha256 と一致する)。

- `uv run --script config/web/behavior_selftest.py`(Chromium が要る): 46 件が成功する(うち `confirmer` は、使えるかの確定前の表示、操作直後の `anchorFor`、使えないときは送らない、失敗と再送、4 KiB 超、イベント)。実行したブラウザは Playwright の固定の版と別の版(1234。固定は 1243)なので、固定の版では未確認。
- `cargo test -p repo-structure-check`: 公開する名前が 4 つで、見本が 4 つとも呼ぶ。

## Amendment 1(2026-12-02): 手元の経路を足す。F11 は、2 つの経路のどちらでも満たす

裁定ページは、保存と確定の先を 2 つ持つ(ADR-1710 Amendment 1)。D1(確定の合図を Artifact のコメントで送る)は、Artifact 経路の規則として残る。ローカル経路では、`verdict-view`(バックグラウンドコマンド)が確定を受けて終了し、その終了が起動元セッションへの合図になる(ADR-1818)。

- **D4 の F11 の読み方**: 「確定は、待っているセッションを起こす合図を送る」は、Artifact 経路では `pageBehavior.confirmer`、ローカル経路では `/confirm` が満たす。「送信可否を確定前に表示する(固定バナーの注記)」「送信できないときは理由と代替手順を示す」「失敗時には再送操作を表示する」は、Artifact 経路にのみ該当する。ローカル経路では、`/confirm` が失敗したときに「確定できませんでした(理由)。もう一度押してください」を決定状態の行に表示する。
- **D3 は変わらない**: 確定処理は、保存先に何も書き込まない。ローカル経路でも、保存先(`~/.local/state/claude/verdict-view/<鍵>/`)の形式は `verdicts.schema.json` と同じである。
- **「ページからローカルの受信口へ送る」案を見送った記述(Alternatives)は、定性的な判断に基づいていた**。ローカル経路では、その案を実測して採用した(ADR-1818 の Verification)。

軸: 表現不可能 — 確定の通知先が、ローカル経路では待機プロセス自身になる。

### 執行点

- `config/agents/skills/inbox-adjudication/reference/verdict-page/template.html`
- `crates/verdict-view/src/lib.rs`
