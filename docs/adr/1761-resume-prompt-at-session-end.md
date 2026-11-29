# ADR-1761 — セッションの終わりの最終報告に、再開用プロンプトを置く(本人の番が無いとき)

- Status: Accepted
- Date: 2026-11-29
- Issue: #1760

## Context

本人から 2 つの依頼があった(2026-11-29)。(1) セッションの終わりにログが流れてうるさい。(2) 本人の番が無くなったとき、
仕切り直したセッションに貼る再開用のプロンプトを、コピーできる形で渡すこと。「セッション管理という大きな問題として
結びついているはずなので、事前に調査・分析を」とも頼まれた。調査の結果を残す。

### 調査 1: 流れているログの正体は、作業終わりの振り返り(retro)

直近 40 セッションの記録(`~/.claude/projects/*/*.jsonl`)を数えた(取得 2026-11-29)。

- 応答の終わり(Stop)の差し戻し 48 回のうち 45 回(27 セッション)が retro(`kind="retro"`)。残りは
  `main-checkout-guard` 1、stack の案内 1、CI 待ち 1。
- retro 1 回あたりのツール呼び出しは中央値 6、最大 23。内訳は `--retro-add` が 50%(1 行 1 コマンド)、
  `--retro-procedure` 13%、`--retro-close` 13%、その他 24%。
- 最終報告を書いた直後の Stop で差し戻され(`crates/session-retrospective/src/lib.rs` の `stop_check`)、モデルが
  手順書を実行する。画面では「差し戻しの表示 → コマンドが何本も流れる → 短い文」となり、**最終報告(結論・あなたの番)が
  画面の上へ流れる**。
- セッションを閉じた(/exit)あとに走る処理は `herdr-agent-metadata` の 1 本だけで、正常時は無言。`pr-gate` の素通り時の
  標準エラーは、終了コード 0 の成功 hook として画面に出ない(Anthropic, Claude Code Hooks guide, "Check what a hook did"、
  <https://code.claude.com/docs/en/hooks-guide>、取得 2026-11-29)。この 2 つは対象外。

### 調査 2: 公式仕様

Anthropic, Claude Code Hooks reference(<https://code.claude.com/docs/en/hooks>、取得 2026-11-29)と commands reference
(<https://code.claude.com/docs/en/commands>、同日)から:

- Stop の入力に `last_assistant_message`(最終応答の本文)がある。transcript は書き込みが遅れて最終メッセージを含まない
  ことがあるので、直前の応答を扱う hook はこちらを読むよう書かれている。
- SessionEnd は止められず、JSON 出力は捨てられる。終わりの処理に再開用プロンプトを置けない(ADR-697 D1 の既存の判断と一致)。
- `/copy` は直前の応答のコードブロックを選んでクリップボードに写せる。

### 分析: 2 つの問題は、Stop が走る同じ瞬間でつながっている

1. **順序。** retro の差し戻しのあと、モデルの最後の発言は「retro closed」になる。再開用プロンプトを最終報告に入れても、
   retro のあとの最後のメッセージが別物なら `/copy` で拾えない。retro を静かにする作業と、報告を最後に出し直す手順は、
   同時に設計しないと一方がもう一方を壊す。
2. **置き場。** 両方とも「Stop で、セッション単位の状態を持って、モデルを差し戻す」仕組みである。Claude Code は Stop hook を
   並列実行するので、別 hook にすると順序が保証できない(ADR-697 D5)。同一プロセス(`session-wrapup stop`)の中で、
   「振り返り → 再開用プロンプトの検査 → inbox」の順に呼ぶ。
3. **既存の決定との関係。** 最終報告の骨格(結論 / あなたの番 / 済んだこと / 未確認・保留)は #1264 で決まっていて、
   再開用プロンプトの定めは無い。「最終メッセージから作業の終わりを推測する案」は退けられている(`docs/agents/retro.md`、
   ADR-478 D1)ので、検査は推測せず固定の見出しの有無だけを読む。`handoff` スキルの `handoff:ai` Issue が最も近いが、
   発火は本人の中断指示だけで、プロンプトの文面を出す定めは無い。本 ADR は、Issue を立てない軽い続きを担い、重い続きは
   従来どおり `handoff` に任せる。

この ADR は、上の(2)(本人の番が無いときの再開用プロンプト)を決める。(1)の retro の静音化は、ADR-697 の Amendment と
ADR-1472 の Amendment が担う。

## Decision

### D1: 最終報告で「あなたの番」が「ありません」のとき、末尾に再開用プロンプトを置く

次のどちらか。

- 見出し `再開用プロンプト` の下に、コードブロック 1 つ。中身は、リポジトリ(owner/repo)と作業ブランチ、PR・Issue の URL
  (番号だけにしない)、状況 1〜2 行、次の一手 1 つ、完了の確かめ方。文脈が空のセッションに貼るだけで続きが始められる形で、
  セッション限りの一時パス(scratchpad など)は書かない(#1579)。
- 続きが無いときは、1 行 `再開するものはありません`。

規範は共有 AGENTS.md の、終わりの報告の骨格の節に書く。

### D2: Stop の検査は `last_assistant_message` を読み、固定の見出しの有無だけで判定する

`crates/resume-prompt-gate`(lib)が、`session-wrapup stop` の中で、振り返りの判定の後に呼ばれる。

1. `あなたの番` の見出しが無い → 素通り(報告でない発言。推測しない)。
2. その節が `ありません` で始まらない → 素通り(本人の番があるので不要)。
3. `再開するものはありません` の行、または `再開用プロンプト` 見出しの後の空でないコードブロックがあり、`/tmp/claude-` を
   含まない → 素通り。
4. それ以外 → 差し戻す。指示文に仕様の全文を入れる(共有 AGENTS.md が Codex に全文届くかが未確認のため、指示を理由文だけで
   自足させる)。

上限は、同一本文を続けて差し戻さないことと、セッション全体で 3 回(到達したら標準エラーに 1 行出して通す)。`stop_hook_active`
では抜けない(`Reentry::Recheck`。振り返りの差し戻しで続けさせられたターンの、出し直された報告を検査するため)。
バックグラウンド待ちのターンは、既存の早期 return で除外される。

### D3: 検査は新しい lib crate に置き、別 hook にしない

状態(カウンタと直近の本文の指紋)の持ち主を、部品ごとに 1 つにする。`session-retrospective` に同居させると、責務が
振り返りと別になる(ADR-697 が `pr-gate` への同居を同じ理由で外した)。`<hook-directive>` 外枠の許可リストに足す
(ADR-625 の Amendment)。

## 先行例との対比

- D2: 先行例は Anthropic, Claude Code Hooks reference の Stop の入力 <https://code.claude.com/docs/en/hooks>(取得 2026-11-29)。
  差分は一致。軸は検出のみ(「あなたの番」の見出しを書かない報告は素通りする)。
- D2: 見出しだけを読む点の先行例は `docs/agents/retro.md`(「`last_assistant_message` から報告で終えるターンかを推定する案は
  採らない」、ADR-478 D1、取得 2026-11-29)。差分は一致(推定せず、閉じた見出しの有無だけで判定する)。
- D3: 先行例は ADR-697 D5(取得 2026-11-29)。差分は一致(同一プロセスで順に処理する)。部品を crate に分ける点は、
  `session-retrospective` の構成に揃える。軸は表現不可能(状態の持ち主を 1 つにする)。

## Alternatives considered

- **SessionEnd で渡す**: 止められず、JSON 出力は捨てられる。ADR-697 D1 が使わないと決めたのと同じ理由で採らない。
- **別の Stop hook にする**: 並列実行で、振り返りとの順序が保証できない。
- **文章の規範だけ(検査なし)**: 抜けが再発するまで検査を置かない選択。本人が検査つきを選んだ(2026-11-29)。
- **`handoff` の Issue を毎回立てる**: Issue は「マージ後も残る状態を持ち、ほかに置き場が無いもの」だけ(ADR-1529)。軽い続きで
  Issue を立てると、見返さない一覧が積もる。

## Consequences

- 見出し `あなたの番` を書かない報告は、検査を素通りする(検出のみ)。再発したら、骨格をテンプレート化する昇格を検討する(ADR-543)。
- 差し戻しは、報告が長いほど最終メッセージの末尾を読む前提になる。`last_assistant_message` が長い本文を切り詰めるかは、
  仕様書に記述が無い(未確認)。
- Codex でも Stop の入力に `last_assistant_message` がある(`crates/codex-plan-gate/src/main.rs`)ので同じ crate が効く。
  Copilot の Stop は `session-wrapup` を通らないので対象外。

## 執行点

- crates/resume-prompt-gate/src/lib.rs
- crates/agent-session/src/stop.rs
- crates/session-wrapup/src/lib.rs
- crates/session-wrapup/tests/resume_prompt.rs
- crates/session-wrapup/tests/directive_scope.rs
- config/agents/AGENTS.md

## Verification

- `cargo test -p resume-prompt-gate -p session-wrapup -p agent-session` — 判定の表、上限、同一本文の再送、入口の配線、
  振り返りとの順序。
