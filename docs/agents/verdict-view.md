# verdict-view — 裁定ページを手元の待ち受けで配り、確定を待つ

`crates/verdict-view`(Rust、ADR-0024)の設計根拠と使い方。決定は `docs/adr/1818-verdict-view-local-server.md`。
HTTP の基盤は `crates/loopback-page`(`plan-view` と共有)、ウィンドウの起動は `crates/app-window`。ページの形式と生成は
`config/agents/skills/inbox-adjudication/reference/verdict-page/`(`FORMAT.md`・`build.sh`)。

## 使い方

```
verdict-view <items.json> [--run <鍵>] [--no-open]
```

**バックグラウンドで単体起動する**(`run_in_background`)。コマンドの終了が「本人が確定した」の合図で、完了通知がセッションに届く。
`;`・`&&`・リダイレクトを連結しない(連結すると sandbox の除外条件に合わず、sandbox 内に残ってウィンドウが表示されない。
`docs/agents/sandbox-compound-guard.md`)。

| 終了コード | 意味 | 呼び出し側の動き |
|---|---|---|
| 0 | 本人が確定した。標準出力に、裁定の JSON が 1 行 | 出力を読み、`inbox-adjudication` の手順 4(適用)へ進む |
| 1 | 入力・生成・起動の失敗(`items.json` が読めない、`build.sh` が検査で止めた、待受けを作れない) | 標準エラーの理由を直して呼び直す |
| 2 | 使い方の誤り(引数、回の鍵の形) | 引数を直す |
| 8 | 無操作が続いて終えた(既定 6 時間)。保存した分は残る | 本人に伝え、`--run <鍵>` で開き直す |

進捗と URL は標準エラー出力に出力される。ウィンドウを開けない環境(ディスプレイまたはブラウザがない環境)では、URL をそのまま標準エラー出力に表示して待機するため、本人の端末の
ブラウザで開ける。

標準出力の JSON(1 行):

```json
{"confirmed": true, "run": "<鍵>", "dir": "<回の置き場>", "summary": {…ページが送った件数など…},
 "verdicts": {"<文書 id>": {…}}, "guidance": {"standing": {…}}}
```

`verdicts` と `guidance` のドキュメントは、Artifact の `db` に書き出すものと同じ形式(`verdicts.schema.json`)。

## 回の置き場

`$XDG_STATE_HOME/claude/verdict-view/<鍵>/`(既定は `~/.local/state/claude/verdict-view/<鍵>/`)。

| 中身 | 意味 |
|---|---|
| `items.json`・`page.html` | その回の入力と、作ったページ |
| `verdicts/<文書 id>.json`・`guidance/standing.json` | 項目ごとの保存(選んだ時に書く) |
| `serve.json` | 待受けのポートと合言葉(0600。終わると消える) |

`--run <鍵>` を指定して再度開くと、保存済みの裁定がページに復元される(`GET /docs`)。キーを指定しない場合は `<UNIX 秒>-<pid>`。

## 待受けの口

URL は `http://127.0.0.1:<port>/<合言葉>/`。セキュリティ設定(Host・合言葉・Origin・CSP)は `loopback-page` と共通で、`plan-view` の承認待ち受けと
同じ(`docs/agents/plan-view.md`「ブラウザでの承認」)。

| 口 | 呼ぶ側 | 内容 |
|---|---|---|
| `GET /` | ページ | ページ。`<head>` の直後に `<meta name="verdict-transport" content="local">` と `<meta name="verdict-run" content="<鍵>">` を差し込む。ページは、この meta で手元の待受けとつながっていると知る(Artifact の中にはない) |
| `GET /state` | ページ | `{"phase": "open"\|"confirmed"}` |
| `GET /docs` | ページ | 保存した文書の全部(`{verdicts: {…}, guidance: {…}}`)。再読み込みで戻す |
| `POST /save` | ページ | `{coll, id, doc}`。次の検査を通った文書だけを書く |
| `POST /confirm` | ページ | `{summary}`。確定。出力を作り、猶予のあとに終わる |
| `POST /bye` | ページ | 窓が閉じた合図(今は何もしない) |

`/save` の検証(いずれかに違反した場合は 400 で画面に表示可能なエラー理由を返し、書き込みは行わない):

- コレクションは `verdicts` か `guidance` のみ。文書 ID は DB の文書 ID と同じ文字種(英数字と `_ - . ~ : @ +`)。
- `verdicts` の文書 ID は、`key` の `:` と `/` を `.` に、`=` を `+` に換えた値と一致する(読み出し側の契約の導出。ページの `docId` と同じ)。
- `guidance` は `standing` だけ。
- 文書は `verdicts.schema.json`(`build.sh` と同じ jq の検証器)に適合する。余計なフィールド、語彙外の値、長すぎるメモは受け付けない。

確定のあとは、`/save` も 2 回目の `/confirm` も 409。

## なぜ背景のコマンドの終了を合図にするか

Artifact の確定の合図(コメントでセッションを起こす。ADR-1763)は、見張りが切れる・plan mode では起きない・編集者でないと送れない、という前提に立つ。
待機プロセスが確定を受けて自身で終了する形であれば、確定の応答先が不在となる状態は作れない。`pr-checks-wait` と同じ型であり、完了通知はバックグラウンドで動かしたコマンドの終了をハーネスがセッションへ伝える(`run_in_background` の仕様)。

## なぜ sandbox の外で動かすか

GUI の Chrome は sandbox の中ではウィンドウを表示できない(ADR-1694)。加えて、sandbox の中ではコマンドごとにネットワークの名前空間が分かれており、ある
コマンドが立てた `127.0.0.1` の待受けに別のコマンドからは接続できない(2026-12-02 の実測: バックグラウンドで起動した待受けに、別の呼び出しから
`Connection refused`。`/proc/net/tcp` に項目がなかった)。本人の Chrome からアクセスできるようにするには、sandbox の外で動かす必要がある。

除外に `google-chrome *` や `bash *` を含めると、任意のコマンドが sandbox の外で動いてしまう。`verdict-view` は受け取る対象を項目の表のパス、回の鍵、`--no-open` に絞り、ブラウザ・ウィンドウの大きさ・生成器・配置先を固定している(環境変数では変更できない)。そのため、除外と許可はこの形式(`verdict-view *`)にのみ付与する。デプロイと設定は `home/modules/packages.nix`・`home/modules/claude.nix`。

## テスト

`cargo test -p verdict-view`。実際の `build.sh` でページを生成し、待受けを別スレッドで動かして、保存・再読み込み・確定・拒否・無操作による終了を loopback の TCP で疎通確認する(`jq` がない環境では何もせず復帰する)。実際のウィンドウが表示されるか、セッションが完了通知によって再開するかは、`hms` でデプロイしたあとに目視で確認する(確認台帳: #1718)。
