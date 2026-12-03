# ADR-1830 — github-audit は、持ち主の表の「機体と同じ側」の持ち主をすべて監査する

- Status: Accepted
- Date: 2026-12-03
- Issue: No-Issue(「アーカイブ済みも含めて、監査に通らない自分のリポジトリを整備し直す」という依頼の調査で見つけた死角)
- Amends: ADR-0015(`github-audit` は所有者を 1 つ固定で見る)

## Context

`github-audit` は、`GITHUB_AUDIT_OWNER`(既定は個人アカウント)が所有するリポジトリだけを判定する。個人側の組織
(個人の契約機体にとって同じ側の持ち主)が持つリポジトリは、一度も監査されていなかった。2026-12-03 に個人側の 2 つの
組織を個別に監査したところ、非 fork の 3 リポジトリがすべて drift していた(CI の失敗、README と CONTRIBUTING の欠落、settings 全般)。

所有者を増やすには、2 つの設計が必要となる。

1. どの所有者を見るか。持ち主の表(`~/.config/dotfiles/github-owners.toml`)は、機体の契約の側ごとの持ち主を既に保持している(ADR-1608)。
2. 同じ名前のリポジトリが複数の所有者に存在する(`.github`)。台帳と overrides のキーをリポジトリ名だけにすると区別できない。

## Decision

### D1: 所有者は、持ち主の表の「機体と同じ側」から引く(`--all-owners`)

- `github-audit --all-owners` が、`repo-scope` の `Policy::same_side_owners()` が返す持ち主を順に監査する。所有者の一覧を
  `github-audit` の設定に複写しない(単一正本)。
- 個人の契約機体では、会社側の持ち主は構造上入らない。会社側の非公開リポジトリを読まない規則(ADR-1608)に反しない。
- 各所有者で、`viewerPermission` が `ADMIN` のリポジトリだけを判定する(`GITHUB_AUDIT_VIEWER_PERMISSION` で変更可能)。他者の
  リポジトリは数えない。fork は従来どおり対象外とする。
- 表のファイルがない機体では使えない(終了コード 2)。`GITHUB_AUDIT_OWNER` との併用時も終了コード 2 とする。
- いずれかの所有者の取得に失敗した場合は全体を失敗とする(一部のみの結果は出力しない。#614 と同様)。

### D2: 台帳と overrides の鍵に所有者を加える

- 各リポジトリの判定に `owner` を持たせる(`--json` および台帳。単一所有者の実行時にも出力する)。
- overrides の 1 列目は、従来の `<repo>`(全所有者の同名リポジトリ)と、`<owner>/<repo>`(指定した所有者のリポジトリのみ。所有者の大文字・小文字は
  区別しない)の両方を受け付ける。既存の行の意味は変わらない。
- 人が読む出力では、所有者が 2 つ以上の場合にのみ `repo=<owner>/<repo>` と表記する。

## 先行例

- ADR-1608。機体の契約種別と所有者の表から、読み取りを許可する所有者を判定する単一実装。`pr-hygiene-check` も同じ表から母集団を生成している。
  本決定は、その適用範囲を監査にも拡大する。
- `docs/github-audit.md` の「Running against another owner」節(#533)。所有者を 1 つ差し替えて実行する従来の手段。会社側の組織を
  参照する用途のために残す。

## 却下した案

- **`GITHUB_AUDIT_OWNERS` に所有者を列挙する案。** 所有者の表と食い違う(複写 + 同期)。
- **所有者ごとに別の台帳・別の overrides を持つ案。** `.github` のように複数の所有者にある名前の免除を、所有者の数だけ書くことになる。

## 見つからなかったもの

- 組織のログイン名の大文字小文字(表は小文字で保持)と、App の snapshot の `owner/repo` の字面の突き合わせ。releaser の判定は大文字小文字を
  区別して照合する。個人側の組織が releaser App を使い始めたら、揃える。

## 執行点

この ADR が定義する決定を適用するために、今回変更・追加した実体:

- `crates/github-audit/src/owners.rs`
- `crates/github-audit/src/audit.rs`
- `crates/github-audit/src/vocab.rs`
- `crates/github-audit/src/model.rs`
- `crates/github-audit/src/main.rs`
- `crates/github-audit/tests/pipeline.rs`
- `docs/github-audit.md`
