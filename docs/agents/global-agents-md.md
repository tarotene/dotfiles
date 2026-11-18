# global-agents-md — グローバル agent 指示の正本を共有 AGENTS.md に一元化する

共有正本は `config/agents/AGENTS.md`。`home/modules/agents.nix` が
`~/.agents/AGENTS.md` と `~/.copilot/copilot-instructions.md` へ配る。
`home/modules/codex.nix` は同じ正本に Codex 固有の施行配線を加え、`~/.codex/AGENTS.md` へ配る。
Claude の固有指示は、同じ正本を 2 つに分けた派生物(`~/.agents/AGENTS.core.md` と `~/.agents/AGENTS.decisions.md`)を import する
(ADR-1633。印 `agent-mode:decisions` で囲んだ「決定の記録に関わる節」を、`home/lib/split-regions.nix` が切り分ける。
agent-mode が後者を `claudeMdExcludes` で外す。`docs/agents/agent-mode.md`)。正本は 1 ファイルのままで、`~/.agents/AGENTS.md`・
Codex・Copilot は全文を読む。決定の経緯・根拠は ADR-0032。

## なぜ Claude 専用のまま成長していたか

`global-claude-md.md` が記録するとおり、`~/.claude/CLAUDE.md` は「Claude
Code が全セッションに常時読み込む唯一の経路」という理由で作られた。この
時点(#252 系)では Codex CLI・Copilot CLI にグローバル指示ファイルを
配備する仕組みがなく、比較対象が存在しなかったため「グローバル指示 =
Claude 専用ファイル」という前提が疑われないまま定着した。

一方でリポジトリ単位の指示ファイルは ADR-0016 で「AGENTS.md が AI 向け
正本、CLAUDE.md は `@AGENTS.md` import + Claude 固有差分の router」という
二層構造に既に整理されていた。hook 層でも attribution-guard(#192)・
pr-title-guard(ADR-0031)が「判定エンジンを共有し、agent ごとに薄い
adapter を被せる」型を確立していた。グローバル指示ファイルだけがこの
どちらのパターンにも倣わず、Claude 専用のまま取り残されていた。

PR #350(「トピックブランチ更新は merge でなく rebase を使う」)は
git 操作という agent に依存しない規範を、Claude 専用ファイルにだけ
追記する形で発効しようとしていた。この非対称にユーザーが気づいたのが
本改修の直接のきっかけ(grill-me セッション、2026-09-22)。

## 分割線: 規範(共有 AGENTS.md)と施行(CLAUDE.md)

グリルで確定した分割方針は「原則は agent 非依存、施行手段は Claude
Code 固有」。例えば stacked PR(ADR-0027)は「同一セッションの複数 PR は
単一チェーンに積む」という原則自体はどの agent が作業していても成立する
規範だが、`stack-base-guard`(PreToolUse deny)・`pr-gate` の
`G_stack`(Stop block)という具体的な強制手段は Claude Code の hook
イベントに紐づく実装であり、Codex/Copilot に対応する adapter は存在
しない。同様に Plan mode の `## 先行例との対比` 節の書式や
`plan-precedent-gate` の自己検査は ExitPlanMode という Claude Code
専用ツールに紐づく。

この分割線に従い、以下は共有 AGENTS.md 側に移した:

- 検証可能な仮定を放置しない
- 発明する前に先行例を確認する(優先順位の原則。Plan 特有の書式は
  CLAUDE.md に残す)
- 調べ方の規律
- セッション内 PR は単一チェーンに積む(原則。gate 配線は CLAUDE.md)
- 複数項目の依頼は要求インベントリで受ける(原則。`Rn` 書式・gate 配線は
  CLAUDE.md)
- 実装タスクの完了定義
- トピックブランチの rebase 規約(#350)
- GitHub 投稿の生成元明示(フッター文言はエージェント自身の名前・URL に
  一般化。具体文面は各 CLAUDE.md 側)
- 道具を新設する前に既存手段を問い、決定論化は段階で昇格させる(原則。
  `既存手段:` 行の書式・gate 配線は CLAUDE.md、詳細な設計根拠は
  ADR-543「既存手段の前倒し接地と、決定論への昇格導線」)

## 各 CLI のマウント先を一次情報から決めた理由

「グローバル AGENTS.md」自体は agents.md 仕様(https://agents.md、
2026-09-22 取得)では未規定(リポジトリ内配置のみを規定)で、各 CLI の
独自拡張である。一次情報を確認した結果:

- **Codex CLI**: `~/.codex/AGENTS.md` をネイティブに読む。global → リポジトリ
  root → cwd の順で連結し後勝ち、合計 32 KiB 上限(OpenAI 公式 "Custom
  instructions with AGENTS.md"
  https://developers.openai.com/codex/guides/agents-md、2026-09-22 取得)。
- **Copilot CLI**: グローバル AGENTS.md には非対応。ユーザー単位の指示
  ファイルは `~/.copilot/copilot-instructions.md`(GitHub Docs "Adding
  custom instructions for GitHub Copilot CLI"
  https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-custom-instructions、
  2026-09-22 取得)。
- **Claude Code**: グローバルメモリは `~/.claude/CLAUDE.md` のみ。`@path`
  import で任意の絶対パス(`~` 展開含む)を import でき、user 層の import
  は承認ダイアログなしで信頼される(Claude Code 公式 "How Claude
  remembers your project" https://code.claude.com/docs/en/memory、
  2026-09-22 取得)。

したがって配備先は Codex/Copilot はそれぞれのネイティブパスへの直接
マウント、Claude だけ `~/.claude/CLAUDE.md` から `@~/.agents/AGENTS.md`
を import する形になり、3 者で統一的な単一パスには揃わない。

## Antigravity CLI(agy)は分割して `~/.gemini/config/rules/` へ

agy は大域の規則を `~/.gemini/GEMINI.md`・`~/.gemini/AGENTS.md`、または `~/.gemini/config/` の同名と
`rules/` から読む。1 ファイルは 24,000 バイトで切られ、全体は 20,000 トークンの予算を持ち、超えた規則は
「パスと説明の一覧」に降格される(agy 1.5.17 に同梱の `agy-customizations/docs/rules.md` の
「Size Limits and Context Budget」、取得 2026-11-27)。共有 AGENTS.md は約 99 KB なので、Codex のように
1 ファイルへ結合せず、`home/modules/antigravity.nix` が Nix の評価時に切る。

- 切る単位は `# `・`## ` の見出し。コードフェンス内の `#`(シェルのコメント)は見出しに数えない。最初の
  `# ` 節(1〜474 行)だけで 41 KB あるため、H1 だけでは足りず、H2 でも切る。
- 隣り合う単位を、フロントマター込みで 24,000 バイトに収まるよう(本文 23,500 バイトまで)貪欲に詰める。1 つの単位が
  単独で超えるときは評価が失敗する(`ruleFile` の assert)。
- 各ファイルは `trigger: always_on` と `description`(含む見出し名)を持つ。降格の対象と順は agy が決める
  (未確認。実機の確認は台帳に載せる)。
- agy 固有の施行配線は `config/antigravity/AGENTS.antigravity.md`(`00-antigravity.md`)。道具名の読み替え・
  計画の書式・PR 運用・生成元の 1 行を持つ。
- 切った結果の確認: `nix eval` で `home.file` の `.gemini/config/rules/*` のバイト数を読み、各ファイルが 24,000 バイト
  以内であることと、本文を連結すると共有 AGENTS.md と一致することを確かめた(2026-11-27、6 ファイル、
  最大 23,489 バイト)。
- 配るのは `dotfiles.antigravity.enable` の identity(個人。#9 と同じ判断)だけ。

## 配備機構: `~/.agents/skills/` と同型

正本 1 ファイルを `home.file` で複数パスにマウントする方式は、本リポジトリ
が `~/.agents/skills/` で既に採用しているクロスツール共有パターン
(`home/modules/claude.nix`、ADR-0016)をそのまま踏襲した。新しい配備機構を
発明していない。

## 効果の確かめ方

`hms .` 適用後、`readlink ~/.agents/AGENTS.md ~/.codex/AGENTS.md
~/.copilot/copilot-instructions.md` が同一 store path を指すことを確認する。
Claude Code は新規セッションで共有規範(例: rebase 規約)が常時コンテキスト
に含まれるかで確認する。Codex CLI / Copilot CLI は実際に起動して規範の
認識を確認する(手動)。
