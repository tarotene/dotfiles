# ADR-1888 — Web 面のフォント CDN 読み込みを許可し、書体の固定を撤廃する

- Status: Accepted(ADR-1677 D6 の書体読み込み禁止と、ADR-1880 系の書体 3 種固定を改める)
- Date: 2026-12-07
- Issue: No-Issue(本人との作業セッションにおける裁定。外部向けスライドや単一 HTML Artifact の表示品質を保つため、フォント CDN の利用と書体の自由選択を許可する)

## Context

ADR-1677 D6 は、すべての Web 面で第三者からの書体・スタイルシートの読み込みを全面的に禁止し、書体は端末のものを既定とし、自前配信できる面のみ Web フォントを選ぶ方針とした。また ADR-1873 / ADR-1880 は Aero TUI を唯一の見た目の世界とし、書体を Space Grotesk・Noto Sans JP・IBM Plex Mono の 3 種に統一した。

しかし、自前配信経路を持たない単一 HTML や Artifact、および社外の閲覧者に見せる面では、第三者フォント CDN の禁止により端末の既定書体へフォールバックし、見出しや本文のデザイン品質が大きく損なわれる。また、面の目的や読者に合わせて書体を選び分ける自由も失われていた。

2026-12-07 に本人が以下の 2 点を裁定した。

1. 全 Web 面で Google Fonts などのフォント CDN からの書体読み込みを許可する（スクリプト・非フォント外部スタイルシート・外部画像の禁止は維持する）。
2. 全 Web 面で書体の固定（Aero 3 書体統一）を撤廃し、面の目的やデザインに合わせて書体を選べるようにする。

## Decision

### D1: フォント CDN からの書体読み込みを許可し、スクリプト等の禁止は維持する

フォント CDN からの書体読み込みは全 Web 面で許可し、第三者からのスクリプト・非フォント外部スタイルシート・画像の読み込みは引き続き禁止する。

許可するフォント CDN ホストは以下の 4 つに限定する（`@font-face` 内の外部書体 URL も許可する）。

- `fonts.googleapis.com`（スタイルシート）
- `fonts.gstatic.com`（フォントファイル）
- `fonts.bunny.net`（スタイルシート・フォントファイル）
- `use.typekit.net`（スタイルシート・フォントファイル）

`<link>` の `rel="stylesheet"`・`preconnect`・`dns-prefetch`・`preload` および CSS の `@import` は、URL のホストが上記 4 ホストのいずれかに厳密一致する場合のみ許可する。`<script>`・`import()`・`<link rel="modulepreload">` はフォント CDN ホストであっても禁止を維持する。

### D2: 全 Web 面での書体固定を撤廃する

全 Web 面に対する Space Grotesk・Noto Sans JP・IBM Plex Mono の 3 書体固定を撤廃し、面の目的やデザインに合わせて書体を自由に選択できるようにする。`config/web/aero.tailwind.config.cjs` の書体定義は既定の推奨候補として維持し、強制はしない。

## 先行例との対比

- D1: 先行例は `docs/adr/1677-web-design-baseline.md` D6・`crates/repo-structure-check/src/web_assets.rs` (取得 2026-12-07)。差分は「異なる」— 先行例はフォント CDN も一律禁止していたが、外部向け面や単一 HTML Artifact で端末書体へのフォールバックがデザイン品質を損なうため、フォント CDN のみ許可し非フォント資源の遮断を維持する。
  軸: 検出のみ
- D2: 先行例は `docs/adr/1880-web-world-aero-only.md` D1・`config/web/DESIGN.md` (取得 2026-12-07)。差分は「異なる」— 先行例は書体を 3 種に統一していたが、面ごとの書体選定を自由化し、`aero.tailwind.config.cjs` の値は既定候補に留める。
  軸: 還元

## Alternatives considered

- **Artifact や外部向け面だけを例外とし、自前配信できるサイトでは引き続きフォント CDN を禁止する案**: 面ごとに異なる制約が残ると設定や検査の二重管理が生じるため、全 Web 面で一律許可する方針を採った。
- **特定の書体セット（例: Aero 3 書体）への固定を維持し、読み込み経路だけを許可する案**: 面の目的や読者に応じて最適な書体が異なるため、書体固定自体を撤廃した。

## Consequences

- `repo-structure-check`（`web_assets.rs`）および `visual_diff.py` の `third-party` 監査は、4 つのフォント CDN ホストに対する書体・スタイルシート要求を違反としなくなる。一方で偽装 URL（パス部分にホスト名を含む別ドメイン等）やフォント CDN からのスクリプト読み込みは引き続き遮断する。
- `loopback-page` の `PAGE_CSP` は `style-src` および `font-src` に上記のフォント CDN オリジンを許可する。
- `config/web/principles.toml` の `adr-1677-d6` を `allow-font-cdn` に置き換え、`page-types.toml` の要件 `C9` を新方針に合わせる。

## 執行点

- `crates/repo-structure-check/src/web_assets.rs`
- `crates/repo-structure-check/tests/tree.rs`
- `config/web/principles.toml`
- `config/web/page-types.toml`
- `config/agents/skills/pr-description/scripts/visual_diff.py`
- `crates/loopback-page/src/lib.rs`
