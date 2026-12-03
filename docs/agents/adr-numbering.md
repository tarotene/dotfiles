# adr-numbering — ADR 番号をローカル連番でなく導入 PR の番号にする

設計判断の記録: `docs/adr/380-adr-number-by-pr.md`(Amends ADR-0008)
checker(単一ソース): `scripts/adr-number-check`
サーバ側 required check: `.github/workflows/ci.yml` の `dry-run` job
人間層(利便性): `crates/adr-number`(Rust、PostToolUse、段 3。判定は `crates/github-command`)

ADR の採番衝突がこのリポジトリで 2 回起きた(2026-09-19 の ADR-0020→0021、
2026-09-23 の ADR-0033 二重)。原因は連番が分散システム(並列 worktree・
並列セッション)に置かれた中央アロケータであること。lock ファイルのような
「共有セルを守る」対策ではなく、番号を PR 番号にすることで「共有セルそのものをなくす」——GitHub が原子的に採番するため衝突が構造的に不可能になる
(先行例: rust-lang/rfcs、kubernetes/enhancements の KEP)。

## 番号帯

| 番号帯 | 意味 | 検査 |
|---|---|---|
| `n < 0100` | grandfathered 連番(既存の 0001〜0099 帯) | 重複のみ |
| `n >= 0100` | PR-number era。`n` は導入 PR の番号と一致必須 | 全項目 |
| `0000` | 起草中(PR 未作成)。main に載ってはならない | 存在すれば fail |

閾値を固定値 `0100` にしたのは、grandfather 境界を「この PR の番号」の
ような可変値にすると、並行して採られる連番 ADR(緩衝帯 `0035..0099`)との
調整がマージ順に依存してしまうため。固定閾値なら調整が一切不要になる。

## なぜ Issue 番号(KEP 型)でなく PR 番号か

KEP は tracking issue の番号をそのまま使う一相方式(リネーム不要)だが、
このリポジトリの `AGENTS.md` は `No-Issue: <reason>` を正式な escape hatch
と規定し「番号が欲しいだけの捨て Issue を作るな」と明記している。実測でも
ADR の `Issue:` 欄は `No-Issue(...)` が最頻であり、Issue 番号方式は既存
規範と両立しない。そのため PR 番号 + 二相方式(起草 → PR 作成後に改番)を
採る。

## 起草フロー(二相)

1. `docs/adr/0000-<slug>.md` を書く(本文 H1 も `# ADR-0000 — ...`)。`cargo run -p docs-index -- render` で索引に載せる
2. commit → push → `gh pr create`
3. `<PR番号>-<slug>.md` へ改番し、本文 H1 も書き換える
   - 段 3 が着地していれば PostToolUse hook が自動で実行する。hook は opt-in:
     対象プロジェクトが自前の `scripts/adr-number-check`(governance
     テンプレートが播く複製)を持つときだけ動き、なければ何もしない
     (PATH 上のバイナリや dotfiles 側の複製は適用判定に使わない)
   - まだなら手動: `adr-number-check --fix <PR番号>`
4. `cargo run -p docs-index -- render` で `docs/README.md` の索引を書き直す(`docs/agents/docs-index.md`)。
   `--fix` は索引の `ADR-0000` の行の番号を書き換えるが、並び順(仮番号は最後、それ以外は番号の昇順)は
   直さないため、実行しないと `crates/docs-index/tests/tree.rs` が失敗する。**hook(手順 3)は、改番のあと、これを自動で行う**
   (`crates/adr-number` が `docs_index::expected` で索引を作り直し、変わったら `docs/README.md` を stage する。F73)。
   手動で `--fix` したときと、rebase で索引が衝突したときは、生成ブロックを `render` で作り直せば解消できる。
   hook はあわせて、書き換わった文書の `ja-polish` の記録を、数字だけが違う段落に引き継ぐ(`ja-polish carry`、
   `docs/agents/ja-polish.md`「改番で数字だけが変わった段落は、記録を引き継ぐ」。F80・F90)。
5. commit + push(この時点で CI が green になる)

`--fix` は `0000-*.md` のリネームだけでなく、既に採番済みの ADR を
別番号へ改番する用途(2026-09-19 の `ec16267` 相当の手動改番)にも使える
——`<file>` を明示すれば任意の `docs/adr/*.md` を対象にできる。

### 他ファイルからの参照も書き換える(#644)

`0000-*.md` の改番では、ファイル名と H1 に加えて、base との差分で**追加された
行**にある起草中の参照も書き換える: `ADR-0000-<slug>` と `ADR-0000` は
`ADR-<PR番号>` に、`docs/adr/0000-` は `docs/adr/<PR番号>-` にする。1 つの PR で追加できる
ADR は最大 1 本(B 系統の項目 5)なので、その PR の
`ADR-0000` は必ず改番した ADR を指す — 参照先が曖昧にならない。

書き手は、起草中の ADR をコード・コメント・文書から参照するとき、題名ではなく
`ADR-0000`(リンクなら `adr/0000-<題名>.md`)と書く。書き換えの対象はこの
2 つの形式だけで、題名での参照(「`docs/adr/` の「…」」など)は改番で修正されず、
番号のない参照が残る(2026-10-20 に実際に起き、後の段で手で直した)。

- base は `--base <ref>` で渡す(PostToolUse hook は `gh pr view` の
  `baseRefName` から `origin/<base>` を渡す)。省略時は `origin/HEAD`。
  どちらも解決できなければ書き換えをスキップする。
- 書き換えるのは追加行だけ。base に既にある説明文は触らない。
- 採番済み ADR を別番号へ付け替える `--fix <PR番号> <file>` では、旧番号の
  参照が正当な場合があるので書き換えない。
- 採番の仕組みを説明・検査するファイル(この文書、`adr-number-check`、
  hook の実装 `crates/adr-number/src/lib.rs` と `tests/hook.rs`)は
  `ADR-0000` を正当に含むので除外する。除外リストは
  環境変数 `ADR_REF_ALLOW`(リポジトリ相対パスの空白区切り、既定値は
  `adr-number-check` の `ADR_REF_ALLOW_DEFAULT`)で上書きできる。

hook を通らない経路(手動の `gh pr create`、`--web`、hook 未配備の環境)で
書き換えが走らなくても、CI の項目 7 が取りこぼしを検出する。

## push 前の自己検査

ADR や `## Amendment` を追加する PR は、push の前に、CI の required check と同じ判定を手元で
走らせる。CI で初めて失敗すると、push のやり直しが 1 往復増える(2026-10-15、Amendment ごとに
`### 執行点` が必要だと `decision-colocation-check` に拒否された。#808)。

```
cargo run -p decision-colocation --bin decision-colocation-check -- --base origin/main
scripts/adr-number-check --base origin/main
```

- 積み重ねた PR(stacked PR)の 2 段目以降は、`origin/main` でなく、その段の PR の base
  (直下の段のブランチ)を `--base` に渡す。CI は PR の base と比べるので、同じ範囲で見る
- `scripts/adr-number-check` を `--base` 無しで実行しても、`origin/HEAD` との merge-base からの
  差分に追加された起草中の参照は検出される(#762)。ただし ADR の追加数や PR 番号との一致
  (B 系統の項目 5・6)には `--base` が必要になる。起草中の ADR(`docs/adr/0000-*.md`)が作業ツリー
  にあるあいだは、起草中の参照が正当なので、この検出はスキップされる
- `## Amendment` を追加するときは、`### 執行点` に、非 `.md`・非 `docs/` の実体がこの PR で
  変更されているかも確かめる。計画段階での確かめ方は `precedent-grounding` スキルの §1b

## 判定エンジンの 2 系統

判定項目は適用範囲が 2 系統に分かれる。混ぜると既着地の ADR を現在の PR
番号で誤判定する(例: `ADR-0376` 着地後、ADR を追加しない PR `#380` で
`0376 != 380` となり required check が永久に通らなくなる)。

- **A. リポジトリ全体**(`docs/adr/` を丸ごと走査、PR 番号を使わない):
  番号重複なし / `0000-*.md` なし / ファイル名の番号 == 本文 H1 の番号 /
  全 ADR が `docs/README.md` の索引にリンクされている
- **B. base 差分で新規追加された ADR にのみ適用**(`--base` 必須):
  追加は最大 1 本 / `n >= 0100` なら PR 番号と一致(`n < 0100` の緩衝帯は
  無条件で通過) / 差分の追加行に起草中の参照(`ADR-0000`、`docs/adr/0000-`)が
  ない(`ADR_REF_ALLOW` のファイルを除く、#644)

CI では push イベント(base/PR 番号がない)は A のみ、pull_request
イベントは base SHA を追加 fetch した上で A + B の両方を判定する。

## `github-audit` にドメインを作らない理由

`github-audit`(`crates/github-audit`)の `judge_titles` は「個別 PR の適合性は client
guard と required check の仕事であり、audit がそれを見ると CI が green
なのに drift を報告する状態になる」と既に明記している(ADR-0031)。ADR
番号の重複はまさにその instance conformance に当たるため、同じ原則で
audit ドメインを作らない。

## スコープ外(意図的)

- `github-audit` での配線 presence detection — 検査が播かれているかを
  横断監査で見るのは、必要になったら `judge_titles` と同型で追加する。
- 既存の連番衝突(ADR-0020→0021)のバックフィル — ADR-0008 の immutable
  原則により、事後の一括改番はしない。

## hook の実装(Rust)と checker が bash のままの理由

hook は #415(ADR-0024 Stage 4a)で bash から Rust(`crates/adr-number`、
`adr-number --agent claude|codex`)になった。Claude 版と Codex adapter は
1 バイナリに統合され、違いは「プロジェクト dir を示す環境変数」
(`CLAUDE_PROJECT_DIR` / `CODEX_PROJECT_DIR`)だけ。`gh pr create` の検出は
`command-inspection` の `command::parse` + `gh_command_at`。挙動は旧 `adr-number.sh --selftest` の全ケースを
`crates/adr-number/tests/hook.rs` に写し、bash 版にも同じテストを流して
一致を確認した。

一方 **checker `adr-number-check` は bash のまま**にした。上の「他リポジトリへの
播種」のとおり単一ソースのテンプレートが他リポジトリへ複製され、そこでは
その複製が CI(`adr-number.yml`)と hook の両方から直接実行される。Rust 化
すると播種先に dotfiles のバイナリを要求することになり、governance
テンプレートが自己完結しなくなる。hook は従来どおり対象プロジェクトの
`scripts/adr-number-check` を子プロセスとして呼ぶ(opt-in 判定も同じ)。

## 他リポジトリへの播種

checker は `config/agents/skills/repo-governance-common/templates/scripts/adr-number-check`
が単一ソースで、このリポジトリの `scripts/adr-number-check` はその symlink。
`adr-number.yml`(CI workflow)と合わせて、`repo-governance-common` の core 型と
typst/rust/astro の各 `copy-files.sh` が播く。`docs/adr/` を持たない
リポジトリでは何も検査せず通過する。

索引ファイルの検査(全 ADR が索引にリンクされている)は環境変数
`ADR_INDEX` で切り替える: 未設定は `docs/README.md`(このリポジトリの
既定)、空文字は無効化、パスを渡すとそのファイル。播種される workflow は
索引を持たないリポジトリを想定して既定を空にしている。索引ファイル自体がないときは、ADR ごとの
「未リンク」を並べず、`adr-number-check: ADR の索引 <パス> がありません。索引を持たないリポジトリは
ADR_INDEX= を空にして呼ぶ` の 1 行だけを出して失敗する(終了コードは変えない。手元で
`scripts/adr-number-check` を直接走らせて、全 ADR が未リンクと出力されて本来の失敗が埋もれた、2026-11-05)。
