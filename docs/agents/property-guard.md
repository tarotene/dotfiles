# property-guard — 形式検証の性質のファイルを、エージェントが黙って書き換えないようにする

形式検証の「性質」(仕様の不変条件・安全性の性質)は、実装が正しいかを判定する基準である。実装を書くエージェントが同じ手で性質を緩めると、検査は通るが何も守らなくなる。#1929 の 3 で、性質のファイルを 3 つの仕組みで守ると決めた(形式検証まわりの技術の裁定、非公開の記録)。

## 性質のファイル(配置の規約)

次のどれかに当たるファイルを、性質のファイルとする(`crates/property-guard/src/lib.rs` の `is_property_path`)。

- `props/` ディレクトリの下のファイル
- 名前が `_props.rs` で終わるファイル
- `spec/` ディレクトリ直下の `.qnt` ファイル(このリポジトリでは `config/agents/*/spec/*.qnt`)

パスの一覧ではなく規約で決めるのは、新しく追加したファイルや改名したファイルも、漏れなく対象にするためである。

## 3 つの守り

1. **編集の時点で本人を介在させる。** `home/modules/claude.nix` の `askRules` に、`Edit(**/props/**)`・`Edit(**/*_props.rs)`・`Edit(**/spec/*.qnt)` を置いた。`Edit` の規則は Write と MultiEdit にも効き、`**/` は任意の深さに当たる(Anthropic, "Permissions", <https://code.claude.com/docs/en/permissions>、取得 2026-12-13。"`Edit` rules apply to all built-in tools that edit files.")。
   - sandbox の書き込み拒否(`sandbox.filesystem.denyWrite`)は置かない。Linux では末尾の `/**` かリテラルのパスしか効かず、`*_props.rs` のようなファイル単位の規約を表せない(Anthropic, "Settings reference", <https://code.claude.com/docs/en/settings-reference>、取得 2026-12-13、"Where wildcards work in sandbox paths": "Only a trailing `/**` works")。
   - この対策は、sandbox の外で動く git の操作(cherry-pick・revert・rebase・merge)や `gh api` による contents の書き込みで迂回できる。迂回は 2 で検知する。
2. **性質のファイルを変える PR は、本文に `Property-Change: <理由>` の行を必須にする。** CI(`.github/workflows/ci.yml` の `property-guard` の手順。required の `CI passed` に集約される)が、base と HEAD の差分(`git diff base HEAD`)で変更されたパスに性質のファイルがあれば、本文の理由の行を要求する。stack で段を分けても、性質を変える段ごとに理由が残る。性質の追加とその実装を同時に入れる正当な変更も、理由を書けば通る。
   - 本文を直しただけでは CI は再実行されない。理由の行を足したら、job を再実行する。
3. **逃げ道の語を許可リストと照合する。** 性質のファイルに現れる `assume`・`admit`・`sorry`・`external_body` を語の境界で数え、`config/agents/property-guard/allow.tsv` の回数と一致するかを確認する。増えたら許可していない逃げ道、減ったら許可リストが古いとして、どちらも失敗とする。現在の性質のファイルには 1 つも現れないため、許可リストは空である。

## 使い方

```console
cargo run -p property-guard -- scan                                         # 逃げ道の語の照合
cargo run -p property-guard -- check-pr --base <sha> --body-file <本文のファイル>   # PR の差分と本文の照合
```

## 未確認

- 性質が自明に成り立っていないか(vacuity)の検査は、まだない。先行例の文献を確かめてから導入する。
