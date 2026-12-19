# ADR-0000 — 見た目の変更の Before / After は、画素の差ではなく、形式に合った意味の差分で示す

- Status: Accepted(ADR-1698 の D1・D3 を置き換える。D2 の実装言語の判断は、残す `capture`・`audit` に引き続き適用する)
- Date: 2026-12-19
- Issue: No-Issue(本人の依頼。「何でもかんでも visual-diff つけるの、構造的に Web サイトいじる時にまっかっかになるし無意味なので一旦やめよう」)

## Context

ADR-1698 は、画面(HTML・Artifact の雛形)の見た目を変更するすべての作業において、基準の ref と作業ツリーを明暗 × 幅 × 状態の固定の組み合わせで撮影し、Before | After | Diff(変更のあった画素を赤色で表示)を並べたページを本人へ提示することを求めた(`pr-description` スキル §5b)。

Web サイトでは、要素が 1 つ増えるだけで以降の要素がすべてずれ、ほぼ全画素が「変わった」と赤く表示される。そのため差分を見ても、何が変わったかを判別できない(本人の指摘、2026-12-19)。本人の方針は、Typst や HTML など、対象形式に合わせた方法で意味の差分(semantic diff)を取得するほうが有用であり、それを前提として現状の画素単位の差分取得を廃止するというものである。

## Decision

### D1: `## Before / After` は、形式に合った意味の差分を、コードブロックで書くのを既定にする

HTML・Web の画面は、変更された要素・文言・属性のソースコードの差分か、レンダリング後の文書から抽出したテキストの差分で示す。Typst などの文書は、本文・見出し・構造の差分をソースコード単位で示す。CSS・配色・寸法は、変更した規則やトークンの変更前と変更後を対で記述する。画像は任意とし、本人が求めた場合、または意味の差分では伝わらない変更に限り、単発で撮影して添付する。`G_visual`(pr-gate)はコードブロックで通るため、変更しない。

先行例: Wilfred Hughes, difftastic — "a structural diff tool that compares files based on their syntax" https://difftastic.wilfred.me.uk/ (取得 2026-12-19)。
構文木で比較し、整形や行の移動だけの差を差分として扱わない。
差分: 異なる — ツールは現時点では導入せず、形式ごとの意味の差分を書く規律だけを定める。形式ごとの専用ツール(HTML の DOM・テキスト差分、Typst の構造差分)は未実装(意図あり)。現状は `git diff`(`--word-diff` など)とその場の抽出で書く。
軸: 還元 — 全面が赤くなる画素の差分は、PR にすでに載るソースの差分より安価な手段では担えない仕事をしていない。

### D2: `visual_diff.py` の `diff`・`page` と、並べたページの CSS の surface を撤去する。`capture`・`audit` は残す

`audit`(ADR-1701。ページの型の要件を、レンダリングした HTML で検証する)と、単発のスクリーンショット取得(TUI の画面、画像が必要な場合)で `capture` を使用するため残す。
`--ref` による抽出は、`audit` の違反件数を Before と After で比較するために残す。

先行例なし: 調査範囲は、本リポジトリにおける `visual_diff.py` の利用箇所(grep)のみ。
軸: 還元 — 不要となった機構は削除する。復元する場合は、ADR-1698 の実装を git の履歴から取得する。

## Alternatives considered

撮影の手順を任意にして`diff`・`page` のコードを残す案は見送った。使われない機構を残すと、手順書と実体が乖離するためである(分析)。また、画素差の許容値を広げる案や変更箇所のみを切り出す案は、ADR-1698 にすでに切り出しがあっても、レイアウトがずれる変更では全面が変わるため効果がない(分析)。

## Consequences

- 見た目を変更する PR の `## Before / After` は、コードブロックの意味的な差分になる。本人に Artifact のリンクを出す手順はなくなる。
- `audit` は変わらない。見た目を変更する場合は、違反が増加していないことを Before と After の `audit` で確認する(ADR-1701)。
- 形式ごとの意味の差分ツールは、未実装(意図あり)。

## 執行点

- `config/agents/skills/pr-description/SKILL.md`
- `config/agents/skills/pr-description/scripts/visual_diff.py`
- `nix/aero-surfaces.toml`

## Verification

- `uv run --script config/agents/skills/pr-description/scripts/visual_diff.py --selftest` と `--selftest --browser` が通る(2026-12-19)。
- `visual_diff.py audit --spec config/agents/skills/inbox-adjudication/reference/verdict-page/visual/visual.toml` で違反 0 件、合格 12 件(2026-12-19)。
