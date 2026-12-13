# ADR-1930 — 命名クラスをリポジトリ名から導き、naming-* と lifecycle-* のトピックを廃止する

- Status: Accepted
- Date: 2026-12-12
- Issue: No-Issue(「所有するリポジトリ全ての名前を監査し直し、naming-* のような余計なタグを付けるのをやめてほしい」という依頼の計画での裁定)
- Supersedes: ADR-0014 D2(GitHub topics を正本にする)と D3 の「宣言の欠落・重複を検出する」部分、ADR-0026 D2(ライフサイクル軸)
- Amends: ADR-0020(`created_at` による cutoff を撤去する)、ADR-1829 D1(アーカイブ済みに要求する「naming の宣言」を「規則に合う名前」に読み替える)

## Context

`github-audit` の naming ドメインは、命名クラスを GitHub topics の宣言(`naming-pj` など。ADR-0014 D2)から読み、
名前がそのクラスの形に合っているかを検査していた。作成スクリプト(`create-repo.sh`)と一括修正の手順(`github-audit-triage`)は、
そのトピックと、ライフサイクル軸のトピック(`lifecycle-timeboxed`・`lifecycle-study`。ADR-0026 D2)を付与していた。

2026-12-12 に、個人側の持ち主の全リポジトリ(83 件、例外 5 件)を対象に、名前だけから導いたクラスと、付いている
`naming-*` を照合した。食い違いは 0 件だった(トピックのない 1 件を除く)。クラスの区別のうち、名前の形で決まらないのは
1 語の名前が codename(意味のない符丁)か coined(造語)かだけで、これは codename の登録一覧(ADR-0020)の有無で
決まる。つまりトピックは、名前と既存の閉語彙から決まる情報の写しであり、付与作業と「宣言がない」「宣言が名前と合わない」
という状態だけを生んでいた。ライフサイクル軸のトピックは、監査が付与候補を提示するだけで、ほかの判定は参照していなかった。

本人の裁定(2026-12-12): naming-* と lifecycle-* のトピックを両方廃止し、既存のものも外す。種別語(ハイフン区切りの名前の
末尾の語)の検査を、作成日を問わず全件に適用して洗い直す。

## Decision

### D1: 命名クラスはリポジトリ名から導く

- 順に判定する: `pj-` で始まる → pj、FQDN 形式 → site、ハイフン区切り → descriptive、1 語で codename の登録一覧にある →
  codename、それ以外の 1 語 → coined。どれにも当たらない名前は `name-unclassifiable`。
- GitHub topics は参照しない。`class-undeclared`・`class-ambiguous`・`class-unknown`・`pattern-mismatch`・
  `codename-not-registered` は、表現できない状態になったため削除する。
- 作成スクリプトと一括修正の手順では、リポジトリに `naming-*` トピックを付与しない。作成スクリプトの `--class` は廃止し、クラスは名前から導出する。

### D2: ライフサイクル軸のトピックを廃止する

- `lifecycle-timeboxed`・`lifecycle-study` を付けない。監査の `lifecycle_candidates` とその語彙
  (`config/github-audit/lifecycle-species.tsv`)を撤去する。時限性は `pj-` の名前で表す。
- 休眠の判定(lifecycle ドメイン、ADR-0023)は別物であり、変更しない。

### D3: 閉語彙の検査を全件に掛ける

- ADR-0020 の cutoff(2026-09-19 より後に作られたリポジトリだけに種別語・ドメインを検査する)を撤去する。
- 既存の名前のずれは、件ごとに「語彙に追加(名前はそのまま)/ 改名 / 例外(`overrides.tsv`)」で裁定する
  (`github-audit-triage`)。ADR-0007 の「遡って改名しない」は、本人の裁定により今回の洗い直しに限り外す。

## 先行例

- ADR-0014 D2 では、クラスを人が宣言し、監査が名前との一致を検査した。名前の形式で判定の大部分が決まると分かったため、
  宣言そのものを廃止し、食い違いが生じないようにした。
- ADR-0026 は、codename と coined を「名前だけからは区別できない」として分けた。その区別は、ADR-0020 の登録一覧の
  有無という既存の閉語彙で表せる。

## 却下した案

- **トピックを残し、名前と食い違うときだけ検出する案。** 付与の作業と検出処理が残り、利点がない。
- **coined の登録一覧を新設する案。** coined は閉語彙を持たない(ADR-0026 D1)。codename の登録一覧に載らない 1 語を
  coined とすれば足りる。

## 執行点

- `crates/github-audit/src/domains/naming.rs`
- `crates/github-audit/src/audit.rs`
- `crates/github-audit/src/model.rs`
- `crates/github-audit/src/config.rs`
- `crates/github-audit/tests/judges.rs`
- `crates/github-audit/tests/pipeline.rs`
- `config/agents/skills/repo-charter/scripts/create-repo.sh`
- `crates/repo-create-guard/src/lib.rs`
- `home/modules/packages.nix`
