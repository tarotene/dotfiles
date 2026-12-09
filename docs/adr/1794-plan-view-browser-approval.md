# ADR-1794 — プランの承認・差し戻しを、PermissionRequest の hook と手元の待ち受けで、ブラウザのページから返す

- Status: Accepted
- Date: 2026-11-30
- Issue: No-Issue(plan-view の「ブラウザでしかできないこと」を広く洗い出す依頼から始まり、本人が「ブラウザで承認まで」を選んだ)

## Context

`plan-view`(ExitPlanMode のたびにプランを HTML にして Chrome の専用ウィンドウへ出す hook。`docs/agents/plan-view.md`)は、
設計時に「表示だけ。承認は端末で行う(hook は人間の入力を待てない)」と決めていた。本人は、プランをブラウザで読んで
注釈を付け、そのまま承認・差し戻しまでブラウザで済ませたいと選んだ。この ADR は、その「スコープ外」を覆す。

覆す根拠は、Claude Code 2.1.322 での実測(2026-11-30。公式文書が書いていない点を、使い捨ての settings で
実際に Plan モードを抜けて 5 回試した)である。結果の表は `docs/agents/plan-view.md`「ブラウザでの承認」にある。要点:

- `PermissionRequest` の `allow` + `updatedInput`(`tool_input` をそのまま)で承認になり、承認の確認は出ない。
  `updatedPermissions` の `setMode` で、承認後のモード(`default`・`acceptEdits`)を選べる。
- `deny` + `message` は、Claude に届き、plan mode に残って、直して出し直す。
- hook が待っている間も、端末の承認の確認は並行して出ている。端末で先に決めると、hook は止められる(出力は読まれない)。
- 切り離したプロセスは、hook が通常に終わっても生きるが、止められた hook の後には残らない。

## Decision

### D1: 承認は `PermissionRequest`(gate を通ったあと)で返し、`PreToolUse` の plan-view は表示専用のまま

`PreToolUse` に `allow` を返させる案は、同じイベントの hook が並列で、全部が終わるまで結果が返らない
(公式文書: 「matching hooks run in parallel」「deny > defer > ask > allow」)ので、本人の判断を待つ間、gate の deny が
止まる。`PermissionRequest` は gate を全部通ったあとにしか発火しない。

不変条件は 2 つ: (1) `PreToolUse` の plan-view は、成否に関わらず stdout に何も出さず exit 0。(2) `plan-view --decide` が出力するのは、
**本人がページのボタンを押したときだけ**。待受けがない・端末で先に決めた・時間切れ・逃げ道・入力が読めない、のどれでも
何も出さずに exit 0 し、通常の承認の確認へ落ちる。

軸: 表現不可能 — 失敗が「承認」にも「拒否」にもならず、承認の確認へ落ちる形にしかならない(出力の有無で閉じる)。

### D2: 待受けは自前の最小実装(版ごとに 1 つ、`--serve`)。既製品の採用は、使い捨ての試用を経ないまま見送る

本命: 憧れ駆動 — 本人が「ブラウザで承認まで」を選び、推奨案(自前の最小の経路)に同意した。調査の前から、注釈・承認・差し戻しの
画面を `plan-view` に持たせる前提だった。
対抗馬: 既製品 Plannotator(`PermissionRequest` の hook と手元のブラウザ UI で、注釈・承認・差し戻しを持つとされる)。ライセンス・
保守状況・戻し方は、検索結果の要約しか読んでおらず、**未確認**。使い捨ての HOME で動かす実測(計画の S0 の Q6)は、
本人が自前の最小の経路を選んだため、行っていない。足りると分かれば、この D2 を「採用」に替える余地を残す(下の「Consequences」)。
外した候補: tiny_http などの HTTP の crate — 感触で外した(1 往復の承認に GET 2 本・POST 2 本で足り、依存を足すほどではないと見た。
保守状況は読んでいない)。tokio 系 — workspace にあるが、承認 1 回に非同期の実行基盤は過大と見た(分析でなく感触)。
既存手段: crates/app-window — 拡張(URL をそのまま渡して専用ウィンドウを開く `open_url`、切り離して起動する `spawn_detached`)。
HTTP の待受けは自前(`std::net` のみ)。

待受けは、PreToolUse の plan-view が切り離して起動する。新しい版が出ると、前の版の待受けに「新しい版に替わった」と伝え、
新しいものを立てる。hook の不在は、長い待ち(`/wait`)の途切れ(既定 8 秒)で見張り、ページの文を `terminal` に替える。
決まったあと(または 30 分の無操作のあと)は、自分で終わる。

軸: 還元 — 注釈つきの差し戻しは、端末の承認の確認では担えない仕事で、既製品が足りると分かるまでは、最小の経路が仕事を担う。

### D3: 待受けの安全は、合言葉・Host・Origin・CSP で閉じる。合言葉が起動引数に見えることは受け入れる

- `127.0.0.1` だけで待ち受け、128 ビットの合言葉をパスに入れる。`Host` が `127.0.0.1:<port>` と一致しない要求は通さず、
  `/decide` は `Origin` が同じオリジンで `Content-Type` が JSON のときだけ受ける(別のページからの送り込み・DNS の書き換えを通さない)。
- 配るページには、`default-src 'none'; script-src 'unsafe-inline'; connect-src 'self'; …` の CSP を付ける。ページの外へは何も送らない
  (外への要求が 0 件であることを、実ブラウザで確かめた)。
- **合言葉は、Chrome の起動引数(`ps` で見える)と状態ファイル(0600)に現れる。** 単一利用者の機体で許容する: 同じ利用者のプロセスは
  もともとプランのファイル(`~/.claude/plans/`)を読める。他の利用者がいる機体では、この許容は成り立たない(そのときは待受けを止める:
  `PLAN_VIEW_SERVE=0`)。状態ファイルは 1 日で掃除する。

軸: 表現不可能 — 合言葉なしの要求は、決定の経路に届かない(宣言された検査で閉じる)。

### D4: 承認後のモードは `default`・`acceptEdits` の 2 つに閉じる

S0 で効くことを確かめたのは、この 2 つだけである。`plan`・`bypassPermissions` などは、確かめていないので、選ばせない
(`MODES` が閉じた集合で、ページの JS も同じ集合しか出さない)。既定は「確認しながら進める」(`default`。`setMode` を返さない)。

軸: 表現不可能 — 閉語彙。未確認のモードは、送れない。

### D5: 以前の記述を覆す

`docs/agents/plan-view.md` の「承認フローに干渉しない」(hook は成否に関わらず何も出さない)と「スコープ外: ブラウザ側での承認」は、
この ADR で改訂する。前者は「`PreToolUse` の plan-view は何も出さない。判断を返すのは `PermissionRequest` の `--decide` だけで、
本人がボタンを押したときだけ」に、後者は削除する。

## Alternatives considered

- **`PreToolUse` が `allow` + `updatedInput` を返す**: 上の D1。gate の deny が、本人の判断待ちの間止まる。
- **差し戻し文を組み立ててコピーするだけ**(承認の経路は増やさない): S0 の Q1・Q2 が通らなければ採る予定だった縮退案。通ったので、採らない。
- **既製品 Plannotator の採用**: 上の D2。未確認のまま、見送った。

## Consequences

- 承認・差し戻しをブラウザで完結できる。端末の承認の確認は並行して出ているので、どちらで決めてもよい。
- 「コンテキストを消して承認」の選択肢は、hook 経由では使えない可能性がある(二次情報、未確認)。使いたいときは端末で決める。
- hook の `timeout` は 900 秒(コード側の待ちの上限は 870 秒)。待っている間、hook のプロセスが 1 本残る。
- 実機での確認(実際の Plan モードを抜けて、ボタンで承認・差し戻しが通ること、端末の確認に落ちる経路が壊れていないこと)は、
  確認の台帳に載せた。
- Plannotator を試して足りると分かったら、D2 を見直す(自前の待受けの撤去は、その時点の裁定で決める)。

## Amendment 1(2026-11-30): D4 の語彙に `auto` を足し、「モードなし」と `default` を分ける

依頼「Auto モード承認がない」を受けて、実測に基づき D4 の閉語彙を拡張した。方法と結果の対応表は`docs/agents/plan-view.md`「追加の実測: `auto`」を参照
(Claude Code 2.1.322、対話 TUI を疑似端末で 4 回検証)。

- **語彙**: `default`・`acceptEdits`・`auto` の 3 つ。`auto` は、公式文書(Hooks reference の Permission update entries。
  `setMode` の有効値、取得 2026-11-30)に記載があったものの、hook 経由で有効に機能するかは文書に記載がなかったため、実測した上で追加した(D2 の差分記述のとおり)。
  `plan`・`dontAsk`・`bypassPermissions` は引き続き送信不可。
- **D4 の「既定は確認しながら進める(`default`。`setMode` を返さない)」の修正**: auto で開始した session において、`setMode` を返さない承認では
  auto に戻り(Plan に入る前のモードへ復帰)、`default` を返すと default に遷移する。D4 が `default` を `setMode` なしと同一視していたのは、
  最初の S0 が開始モード default の session のみだったことによる誤りであった。そのため画面上では、「Plan に入る前のモードで進める」(`setMode` なし。初期選択)と
  「確認しながら進める」(`setMode: default`)を区別する。初期選択を「元のモード」とするのは、auto で開始した session において、単に承認しただけでモードが
  意図せず変化するのを防ぐためである。
- **注意書き(許容した制限事項)**: auto に非対応のモデル(Sonnet 4.5 で実測)でも、hook の `setMode: auto` 自体は動作する。端末側の承認確認プロンプトでは
  その場合この選択肢が表示されない。hook 側はモデルを認識できない(入力情報に含まれず、確認不可)ため、選択肢を非表示にできず、画面に注意書きを添える対応とした。
  ユーザー本人が明示的に押下した場合にのみ機能する(D1 の不変条件)ことから、この仕様を許容する。分類器が機能するか、および管理設定の `disableAutoMode` が有効かは未確認。

軸: 表現不可能 — 閉語彙を維持したまま、実測で確認できた値のみを追加した。

### 執行点

- `crates/plan-view/src/serve.rs`
- `crates/plan-view/src/decide.rs`
- `crates/plan-view/src/lib.rs`
- `crates/plan-view/tests/approve.rs`

## Amendment 2(2026-11-30): D2 の待受けを「版ごと」から「セッションごと」に改め、出し直しで窓を増やさない

依頼「ExitPlan が複数回呼ばれた際にウィンドウがいくつも起動するのが鬱陶しい」を受けた。原因は、再提示のたびに新しい待受けを起動し、新しいウィンドウを
開いていたことである(特に、ブラウザで差し戻したあとは、直前の待受けが 8 秒で終了し、修正版が出るまで古いウィンドウだけが残る)。

- **実測(2026-11-30)**: Chrome の `--app=<URL>` は、同一 URL のウィンドウがすでに開いていても、新しいウィンドウを開く(再利用も前面化もしない。専用プロファイルと
  デバッグポートでウィンドウ数を確認した)。ウィンドウを増やさないためには、開いているウィンドウに URL を渡さず、ページ自身が更新するほかない。
- **決定**: 待受けはセッションごとに 1 つとする。再提示時は、稼働中の待受けに `POST /replace` で新しい版(同一ディレクトリの HTML)を渡す。待受け側で
  ページ・版・段階を差し替える。ウィンドウが開いている場合(ページが `/state` を 75 秒以内に取得しており、終了時の `bye` がない場合)は新規ウィンドウを開かず、ページ側で
  版の変更を検知して保存済みの裁定を破棄し、再読み込みする。ウィンドウが存在しない場合は、同一 URL で開く。D1 の不変条件(`PreToolUse` の plan-view は stdout に何も出力しない)は
  維持する。
- **版と決定**: `/decide` は、ページが表示している版(待受けが `<meta name="plan-view-version">` として埋め込む)が現在の版と一致する場合のみ受け付ける
  (プランレビュー R1-A-1: 版の情報が `/wait` にしか存在しない場合、旧版のページから送信した承認が、未読の新版に対する承認となってしまう)。hook は、待ち始めた時点の版を `/wait` のクエリ(`v=N`)に付与して待ち、版が切り替わったら、何も出力せずに終了する。
- **寿命**: 決定後も、ウィンドウが開いている間は稼働を維持する。ウィンドウが閉じて猶予時間(8 秒)が経過するか、30 分間の無操作、または 20 時間の寿命上限(状態ファイルの 1 日ごとのクリーンアップ前)に達した時点で終了する。
- **退けた案**: 版ごとに旧ウィンドウへ `superseded` と次の URL を通知し、旧ウィンドウ側で新しい待受けへ遷移させる案(別オリジンへの遷移が同一ウィンドウ内で完結するか未検証であり、
  差し戻し後に直前の待受けが終了している場合の例外処理も必要となる)。ウィンドウの有無をサーバー送信イベント(SSE)で検知する案(ページのポーリングと `bye` で充足する)。
- **許容した限界**: 更新されたウィンドウは前面化されない(Chrome の起動引数に、既存ウィンドウを前面化するオプションが存在しない)。必要性が生じた時点で再検討する。

軸: 表現不可能 — ウィンドウ数が版数に比例する構造を排除した(URL をセッションあたり 1 つに集約)。

### 執行点

- `crates/plan-view/src/serve.rs`
- `crates/plan-view/src/decide.rs`
- `crates/plan-view/src/lib.rs`
- `crates/plan-view/tests/approve.rs`
- `crates/plan-view/tests/cli.rs`

## Amendment 3(2026-12-01): 承認の操作を承認できるときだけ出し、決定が hook に渡ってから窓を閉じ、モードの語彙から「モードなし」を外す

依頼(「Plan が収束していないのに承認とか差し戻しを押せてしまう」「押したら画面を閉じて欲しい」「Plan 中のモードで再開は要らない」)と、コードのセルフレビューを受けた。

- **「押された」と「hook に渡った」を分ける(D1 の補強)**: 待受けは、hook が `/wait` で決定を受け取った時点で `delivered` を立て、`/state` が返す。受け取られないまま
  `wait_grace` を過ぎる(または hook が消える)と、決定を捨てて `terminal` に直す。端末で先に決められて hook が止められたとき、以前は最大 8 秒(`wait_grace`)の間、
  ボタンが押せて、押した決定が誰にも渡らないのに、ページが「送りました」と言っていた。hook は `/awaiting` で自分の `pid` を伝え、待受けは `kill(pid, 0)` で
  生存を見る(`/wait` の途切れは、`pid` が分からないときの代わりとして残す)。
- **操作は、承認できる(`awaiting`)ときだけ出す**: 無効にしたボタンを並べず、それ以外の段階は状態の 1 行だけにする。出す位置は画面の下の固定の帯とする
  (固定の操作の行に入れていたときは、承認できる間じゅう約 260px を取り続けた。実 Chrome で測った)。
  「gate の途中で押せた」という観察は、実測 S0'(Claude Code 2.1.322、2026-12-01)で、`PermissionRequest` が PreToolUse の deny のあとに発火しない(対照では発火する)ことを確かめたので、
  `awaiting` に進む経路そのものでは説明できない。確かに起きていた穴は、上の hook 停止後の最大 8 秒である。`checking` の文言から、「端末でも決められます」を外した
  (gate が deny した版では、端末にも承認の確認が出ていない)。
- **D4 の語彙から「モードなし」を外す(Amendment 1 の改訂)**: `default`・`acceptEdits`・`auto` の 3 つが揃ったので、「Plan に入る前のモードで進める」(`setMode` を返さない)は、
  開始のモード次第で結果が変わる余計な選択になった。ページはこの選択肢を出さず、初期選択は最も許可の少ない `default` とする。待受けは、承認でモードの省略・空・語彙外を 400 で断る
  (ページのラジオが読めないときに、黙って別のモードへ倒す経路をなくす)。`Decision.mode` が `Option` なのは、`agent_session::Reply` の署名に合わせるためで、`parse` は承認で必ず `Some` にする。
- **決定が渡ったあと、ページが窓を閉じる(Amendment 2 の改訂)**: ページは `delivered` を確かめてから、約 0.7 秒の案内のあと、`bye` を待受けに届けて `window.close()` する。閉じられなければ、「Ctrl+W で閉じてください」と出す。
  `bye` を先に届けるのは、`pagehide` の合図だけだと、閉じた窓がブラウザの最後の窓のとき、ブラウザが終わって合図が失われ(実測)、待受けが、閉じた窓を最大 75 秒「開いている」とみなして、
  直した版の窓が開かなくなるため。
  Amendment 2 の「決まったあとも、窓が開いている間は残る」は、ブラウザで決めた窓については当てはまらなくなる。差し戻したあとの修正版は、窓が閉じているので、`replace` が `alive: false` を
  返し、新しい窓で開く。gate の deny での出し直し(決定ではない)は、従来どおり同じ窓が更新される。`--app` の窓が `window.close()` で閉じることは、実機で測った(2026-12-01、渡ってから約 1 秒で窓が消えた)。
- **再読み込みでは `bye` を送らない**: 版の更新の再読み込みは、窓が閉じたのではない。送ると、その隙間に来た出し直しが、窓をもう 1 つ開く。

軸: 表現不可能 — 渡っていない決定を「送りました」と言えない状態にし、モードのない承認と、承認できない間の操作を、表現できなくした。

### 執行点

- `crates/plan-view/src/serve.rs`
- `crates/plan-view/src/decide.rs`
- `crates/plan-view/src/lib.rs`
- `crates/plan-view/assets/plan-view.js`
- `config/claude/assets/plan-view.css`
- `crates/plan-view/tests/approve.rs`
- `crates/plan-view/tests/cli.rs`

## Amendment 4(2026-12-09): clear context をページで選ぶ・端末で決めたら窓を閉じる・待ちの上限を 1 日にする

依頼(「Clear Context のやつもラジオボタンで選ばせてほしい」「ターミナルで承認・突き返ししたときにもウィンドウ一旦閉じてほしい」「できれば時間切れによる無効化はしてほしくない」)を受けた。
調査したところ、Amendment 3 が前提としていた「端末で先に決めると、hook は止められる」は、2026-12-09 の実測では成り立たなかった。

- **実測(Claude Code 2.1.322、2026-12-09、使い捨ての herdr のペインと使い捨ての settings)**: 端末のダイアログで承認しても差し戻しても、`PermissionRequest` の hook は停止しなかった
  (hook のコマンドを `exec` で起動し、plan-view が Claude Code の直接の子になる形でも同様で、ターン終了後も残存した)。停止したのは、clear context を選んだときだけだった
  (Enter と同一秒に TERM が到達した)。そのため、端末側で決定するとページは承認待ちのまま残り、hook が待機上限(870 秒)でタイムアウトするまで、操作しても反映されないボタンを表示し続けていた。
  指摘のあった「端末で決めても窓が閉じない」「時間切れになる」は、この 2 つが原因だった。
- **端末での決定は、会話記録を監視する(D1 の補強)**: `PermissionRequest` の入力には `tool_use_id` が含まれない(2.1.322 の `executePermissionRequestHooks` は、共通項目に `tool_name`・`tool_input`・
  `permission_suggestions` を追加するのみ)。そこで hook は入力の `transcript_path` を読み、結果が未確定である最後の ExitPlanMode 呼び出し(`tool_use`)の ID を保持し、`/wait` を再呼び出しするたびに追記された行だけを読み取る。
  該当 ID の `tool_result` が記録されたら、端末で決定されたとみなして何も出力せずに終了する。待受け側は、プロセス終了を検知して直ちに `terminal` とする(Amendment 3 の `pid` 監視をそのまま利用する)。
- **端末で決定されたらウィンドウを閉じる(Amendment 3 の改訂)**: ページは、`awaiting`(または送信済み決定の引き渡し待ち)から `terminal` へ遷移したら、ブラウザで決定した際と同じ手順(`bye` を通知してから `window.close()`)で閉じる。
  最初から `terminal` であるページ(開き直したウィンドウ)は閉じない。端末で clear context を選択できなかった場合(後述)は閉じずに「端末で選んでください」と表示する。
- **閉じかけのウィンドウに次の版を渡さない**: 端末で差し戻すと修正版が約 1 秒で届くため、終了処理中のウィンドウ(案内を 0.7 秒表示してから閉じる)を「開いている」と判定し、新しいウィンドウが開かない事象が発生した(実測による)。
  待受け側は、ウィンドウが終了処理に入る状態(端末で決定された、またはブラウザの決定を引き渡した)を保持し、その間の `replace` には `alive: false` を返す。終了処理に入ったページは、それ以降 `/state` を読み出さない(再読み込みするとウィンドウが 2 重に開くため)。
- **clear context は、端末のダイアログへキー入力を送る**: hook の出力では選択できない(`allow` は `updatedInput`・`updatedPermissions` しか持たず、clear context はダイアログの画面処理の中で会話を作り直してプランを再送する)。
  hook は herdr のペインで動作しているとき、`herdr pane read` でダイアログの 1 番目の選択肢(`Yes, clear context (N% used) and …`)の文言を取得し、待受け側へ渡す(`/clear-option`)。ページは、そのときだけ 4 つ目のラジオボタン
  「コンテキストをクリアして進める」を端末の文言付きで表示する(モードの決定は Claude Code 側が行う)。選択された場合、hook はカーソル位置を読み取って上矢印キーを必要な回数だけ送信し(`herdr pane send-keys`)、カーソルが先頭に移動したことを確認したうえで、
  待受け側に「渡った」と通知して Enter を入力する。入力できなければ `/clear-done` に `ok: false` を返し、待受け側は `terminal`(理由: `clear-failed`)とする。キーの送信仕様は実測に基づいて決定した: 数字キーは、カーソルが「Tell Claude what to change」の
  入力欄にあると文字として入力されてしまう。上矢印キーは先頭から末尾へ循環する。
- **待機上限を 1 日に変更する(D1 の改訂)**: hook の `timeout` を 900 秒から 86400 秒に、コード側の上限を 870 秒から 86100 秒に引き上げた。実際の上限は、待受け側の生存上限(20 時間)に依存する。hook は 3 秒ごとに `/wait` を
  呼び出すため、待受け側の 30 分の無操作タイムアウトには抵触しない。`timeout` に上限が設けられていないことは、2.1.322 のバイナリ(`timeout:v().positive()`、実行時は `e.timeout*1000`)の解析で確認した。900 秒を超えて実際に待機させる検証は未実施(未実測)。

軸: 検出のみ — 端末での決定は会話記録で、clear context を押せたかはペイン画面の読み戻しで検知する。どちらも Claude Code の外から状態を観察するだけで、誤った状態(渡らない決定・閉じない窓)の発生を防ぐものではない。

### 執行点

- `crates/plan-view/src/decide.rs`
- `crates/plan-view/src/serve.rs`
- `crates/plan-view/src/lib.rs`
- `crates/plan-view/assets/plan-view.js`
- `config/claude/assets/plan-view.input.css`
- `config/claude/assets/plan-view.css`
- `home/modules/agents.nix`
- `crates/plan-view/tests/approve.rs`
- `crates/plan-view/tests/cli.rs`

## 執行点

- `crates/plan-view/src/serve.rs`
- `crates/plan-view/src/decide.rs`
- `crates/plan-view/src/main.rs`
- `crates/plan-view/tests/approve.rs`
- `crates/app-window/src/lib.rs`
- `home/modules/agents.nix`
- `pipeline-map.toml`

## 参考文献

- Anthropic, "Hooks reference"(PermissionRequest、matching hooks run in parallel、decision control), <https://code.claude.com/docs/en/hooks>(取得 2026-11-30)
