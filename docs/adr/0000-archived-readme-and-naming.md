# ADR-0000 — アーカイブ済みのリポジトリにも、トップの README と名称を要求する

- Status: Accepted
- Date: 2026-12-03
- Issue: No-Issue(「アーカイブ済みも含めて、監査に通らない自分のリポジトリを整備し直す」という依頼の計画へのフィードバックでの裁定)
- Amends: ADR-833(D1 の免除を撤回する。D2 は維持する)、Issue 278 の「アーカイブ済みは naming 以外 `not-applicable`」

## Context

`github-audit` は、アーカイブ済みのリポジトリを、naming 以外の 5 ドメインでは `not-applicable` にしていた。読み取り専用の
リポジトリの governance drift は直されることがない、という理由である(Issue 278)。ADR-833 は、その理由を naming の宣言の欠落
(`class-undeclared`)にも適用し、「直す手段が状態の往復(解除と再アーカイブ)しか無い要求は、監査が出し続けても収束しない」として免除した。

2026-12-03 に、免除を外した使い捨ての監査をアーカイブ済み 45 件に実施した。43 件が README の基準で不合格となった(バナー欠落 25、README 欠落 18、
目的文の不一致 17、見出し構成の不備 15、余分な見出し 14 など)。名称の宣言がないものは 29 件だった。公開 3 件を含む。
これらはリポジトリの内容を読むための入口(README)と、名前を示す宣言(名称)であり、いずれもアーカイブ済みになって
から整えられていない。

本人の裁定(2026-12-03): アーカイブ済みも、必要時に内容を整理・サルベージできる状態にしておく。名称とトップの
README.md は現在変更してよい。README の水準は稼働中と同じ既存基準をそのまま適用し、縮約した別基準は作成しない。

## Decision

### D1: アーカイブ済みにも、トップの README と naming の宣言を要求する

- `naming` は、`naming-*` が 0 個のアーカイブ済みにも `class-undeclared` を出す(ADR-833 D1 を撤回する)。
- `charters` は、アーカイブ済みでも `judge_charters` を呼び出し、結果の `missing` を、閉じた許可リスト
  (`ARCHIVED_CHARTERS_TOKENS`)で絞り込む。許可リストは、トップの README の token(`readme-missing`・`no-purpose-paragraph`・
  `purpose-mismatch`・`readme-banner-missing`・`readme-schema-incomplete-or-out-of-order`・`readme-stray-heading`・
  `litmus-not-migrated`・`readme-cjk-present`・`lang-ja-stale`)、`no-topics`、README を指す `nav-doc-*` である。
- 判定ロジックは複写しない。アーカイブ済み用の別の README 基準は持たない(単一正本)。

### D2: ほかのドメインと、CONTRIBUTING などは要求しない

- `rulesets`・`settings`・`renovate`・`titles`・`docs`・`workflows`・`releaser`・`routines`・`lifecycle` は、アーカイブ済みでは
  従来どおり `not-applicable`。動かないリポジトリに CI・ruleset・設定を足しても改善しない。
- `charters` のうち `contributing-*`・`root-doc-not-allowlisted`・`claude-md-*`・`skills-not-routed`・README 以外の `nav-doc-*` は
  要求しない。サルベージの入口ではない。
- ADR-833 D2(宣言済みのときの検査は、アーカイブ済みでも変えない)は維持する。

## 先行例

- ADR-833。アーカイブ済みのリポジトリには、直す手段のない要求を課さない、という線を引いた。本決定は、その線を「直せるか」から「サルベージの入口として
  見えるか」に引き直す。往復は 1 リポジトリにつき 1 回で、README・topics・名称を同時に修正できる。
- `docs/repo-lifecycle.md` の Deprecate-then-archive チェックリスト。アーカイブの前に description・topics・README を整える作法であり、
  本決定は、その作法から外れたままアーカイブされた既存のリポジトリを、同じ状態へ寄せる。

## 却下した案

- **アーカイブ済み専用の縮約した README 基準を新設する案。** 基準が 2 系統になり、監査の実装と文書が増える。研究・演習の記録に
  `## Install` を書かせる不自然さは、`## Scope` に中身の案内を書くことで解消できる。
- **稼働中と同じ全ドメインの基準を、アーカイブ済みに課す案。** 動かないリポジトリに CI を足すだけの作業が大半になる。

## 見つからなかったもの

- アーカイブ済みのリポジトリで、topics・description の書き込みが API で実際に拒否されることの実測。拒否されなければ、往復は
  README の変更だけで済む。段 5 の最初の実測で閉じる(`docs/agents/github-audit-triage.md`)。

## 執行点

この ADR が定義する決定を適用するために、今回変更・追加した対象:

- `crates/github-audit/src/domains/charters.rs`
- `crates/github-audit/src/domains/naming.rs`
- `crates/github-audit/src/audit.rs`
- `crates/github-audit/tests/judges.rs`
- `crates/github-audit/tests/pipeline.rs`
- `crates/github-audit/src/main.rs`
- `docs/github-audit.md`
