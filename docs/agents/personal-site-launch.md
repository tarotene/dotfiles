# personal-site-launch — 新しい個人用サイトを、初回の配信まで、skill 1 つで進める

スキル: `config/agents/skills/personal-site-launch/SKILL.md`
雛形: `config/agents/skills/personal-site-launch/templates/`(`static/`・`app/`・`portal/`・`common/`)
場所の解決: `crates/hub-resolve`(bin `cloudflare-hub`・`gcp-hub`)
決定: `docs/adr/1660-personal-web-app-standard.md` の Amendment 2026-12-02(D11)
標準: [`personal-web-app.md`](personal-web-app.md)(入力と保存を持つアプリ)、[`deploy-worker.md`](deploy-worker.md)(静的サイト)
全体の見取り図: [`web-delivery.md`](web-delivery.md)(型の選び方、2 つの認証の型、as-code の分担、PR Preview)

## 動機

2026-11-20 に、最初の個人用アプリを標準に沿って新設し、配信したとき、人手と往復が多かった。D1 の作成、Access の値の複写、
一回限りのトークンの発行、`10007` での配信の失敗、Website 欄の設定、人手の手順をその場で組む作業である。その後、D1 と Access の値の宣言、
`10007` の再試行、共有の配信トークン(Secret Manager から WIF で読む)が入り、サイトの追加の手順は、次の 3 つに縮んだ。

1. Google Cloud を宣言するリポジトリの許可リストに、サイトのリポジトリの数値 ID を 1 行足す(静的サイトは `static`、D1 を持つアプリは `d1`)。
2. D1 を持つ、または JWT をサイトで検証するアプリは、Cloudflare を宣言するリポジトリのサイト一覧に 1 行足す。
3. それぞれで、人が `bootstrap/` を適用する。

この skill は、その 3 つと、サイトのリポジトリの雛形、配信の確認、Website 欄の 1 行を、1 回の起動で進める。

## なぜ skill にしたか

手順には判断が必要なため(種類の選び方、plan の読み方、中断条件、失敗の読み方)、スクリプトではなく、エージェントが読んで従う散文にする。
雛形の複写と `__X__` の置換は、手順が安定するまで散文のままにする(ADR-543 の昇格型)。置換の取りこぼしは、複写後に `grep` が空であることをもって確認する。
同じ手順が逐語的に繰り返されたら、複写スクリプトへ昇格する(散文は意図とフォールバックとして残す)。

知識の層(`my-` を付けない)に置く。本人が手で打つ入口としての実績がまだない(`tooling-conventions.md` の「入口と知識の 2 層」)。

## 非公開のリポジトリを、公開の skill から指す

2 つのインフラリポジトリの名前は、公開リポジトリの skill・雛形・PR 本文には書けない(ADR-0034。bleep の `repo-ref`・`public-publish-guard` も止める)。
`desk-hub` と同様に、機体ごとの目印(`~/.config/dotfiles/cloudflare-hub`・`gcp-hub`)または環境変数(`CLOUDFLARE_HUB`・`GCP_HUB`)から絶対パスを解決する
(`docs/operations.md` のマーカーの表を参照)。未設定の場合、skill は最初の手順で停止する。

## 雛形の持ち方(ADR-1660 D11)

雛形は skill の `templates/` に正本を置き、新規サイトにのみ複写する。既存サイトへの同期は行わない。
`renovate.json`・`.github/zizmor.yml` は `repo-governance` の種まきが正本であるため、雛形には含めない。
再利用可能な workflow(`workflow_call`)に集約する案は、呼び出された workflow 内で WIF が通るかを実測できていないため見送った。実サイトで検証でき次第、移行する。

| 種類 | 雛形 | 配信 |
|---|---|---|
| `static` | `wrangler.jsonc`、`ci.yml`(build・deploy・preview)、`package.json`、`.gitignore`、README・AGENTS.md の節 | 共通の action、`access-login-check` |
| `app` | 同(build・deploy。preview なし)、`d1-database`・`vars`・`access-login-check` | 同上 + D1 のマイグレーション |
| `portal` | 同(build・deploy。preview なし)、`d1-database`。`vars`・`access-login-check` は渡さない(門は Worker 自身。ADR-1660 D12) | 同上 + D1 のマイグレーション |

## 人手の作業の進め方

SKILL.md の §6 が、同期的に 1 手順ずつ進める形式をとる(dotfiles#1662 の形式)。印刷用の手順書(HTML)は、今回含めない
(手作業の手順が 2 つのリポジトリでの `bootstrap/` の適用のみに縮小したため。手作業が増えた段階で改めて検討する)。

## 未実測

- skill の初回の実走(次回、新しいサイトを追加するとき)。
- 新しい Worker において、`database_id` なしの設定から `wrangler deploy` が D1 のバインディングを名前で作成する経路。
- 初回デプロイの `10007` の再試行が、実際の新しい Worker で成功するまでの間隔。
