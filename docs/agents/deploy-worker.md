# deploy-worker — private リポジトリの静的サイトを Workers に配置し、配信手順を共通の action にまとめる

実装: `.github/actions/deploy-worker/action.yml`(composite action)
決定: `docs/adr/1553-deploy-worker-action.md`
全体の見取り図: [`web-delivery.md`](web-delivery.md)(型の選び方、2つの認証の型、as-code の分担、PR Preview)
実行環境: サイトのリポジトリの GitHub Actions(`uses: tarotene/dotfiles/.github/actions/deploy-worker@main`)

入力と保存の機能を持つアプリ(Worker + D1)は [`personal-web-app.md`](personal-web-app.md)(決定は `docs/adr/1660-personal-web-app-standard.md`)を参照。
そのアプリが使う入力 `d1-database`(配信前にマイグレーションを適用する)・`vars`(`wrangler deploy --var` で値を渡す)・`access-login-check`(配信後にログインなしで 302 のログイン転送になることを確かめる)は、この action が持つ。
配信後にリポジトリの About の Website 欄を読み戻し、空なら警告する(静的サイトも同じ。設定は人が `gh repo edit OWNER/REPO --homepage URL` で行う)。新しい Worker の最初の配信が `10007` で失敗したときは、action が `wrangler triggers deploy` を間隔を空けて再試行する(下の「失敗したとき」)。

## どちらに置くか

| サイトのリポジトリ | 置き場 | 理由 |
|---|---|---|
| public | `GitHub Pages`(`repo-governance` の `astro-site` の雛形) | 誰でも見られてよい。Workers に寄せても得るものがない |
| private で閲覧を絞りたい | `Cloudflare Workers`(この文書) | `GitHub Pages` は private 公開を組織の `GitHub Enterprise Cloud` に限っている(ADR の Context) |
| private で画面から入力して保存する(本人のみ) | `Cloudflare Workers` + `D1`([`personal-web-app.md`](personal-web-app.md)) | 入力を受け付ける口と保存先が必要。閲覧の制限はこの文書と同じ `Cloudflare Access` |
| private で誰でも見られてよい | どちらでもよい | 公開にするなら Workers ではアクセス制限を外す宣言が 1 つ必要になるため、`GitHub Pages` が手軽 |

Workers に置いたサイトの閲覧は、`Cloudflare Access` が GitHub のログインによって制限する。既定は「アカウントの全 Worker を本人だけに閉じる」であり、新しい Worker は配信した瞬間から非公開になる。アクセス制限・ログイン・共同開発者の許可・deploy 用の共有 token は、アカウントの `Cloudflare` を宣言するインフラのリポジトリ(`OpenTofu`、非公開)が管理する。token は Secret Manager に置かれ、サイトの deploy job は、この action を通して GitHub OIDC と Workload Identity Federation(WIF。鍵を置かずに GitHub の実行元を Google に証明する仕組み)経由でそれを読み出す。サイトのリポジトリは `wrangler.jsonc` と workflow だけを持ち、Cloudflare の secret も変数も持たない(インフラのリポジトリの ADR-16 Amendment 2026-12-01、Google Cloud を宣言するリポジトリの ADR-0007)。

## 共通の workflow で配信する(新しいアプリの既定)

新しいアプリは、action を直接呼ばず、共通の workflow を呼ぶ。Google Cloud がこの workflow を信頼するため、**インフラのリポジトリへの登録も、人による適用も要らない**(ADR-1553 の Amendment 2027-01-02)。

```yaml
  deploy:
    name: Deploy
    needs: [build]
    if: github.event_name == 'push' && github.ref == 'refs/heads/main'
    permissions:
      contents: read
      id-token: write # 共通の workflow が、WIF で共有の token を読む
    uses: tarotene/dotfiles/.github/workflows/deploy-worker.yml@main
    with:
      wrangler: npx --no-install wrangler
      access-app: true # 本人だけに見せ、Worker が JWT を検証するアプリ
```

ファイルや記録を Cloudflare に保存するアプリは、インフラのリポジトリの `apps/apps.tf` に 1 項目を追加する。マージすると CI が適用する。

下の「新しい private サイトの手順」は、action を直接呼ぶ既存のサイトの形である。最初のアプリで共通の workflow の動作を確かめたら、手順と雛形をこの節の形に置き換える(#2028)。

## 新しい private サイトの手順

この手順(と、サイトのリポジトリに置く雛形)を 1 回の起動で進める skill が `personal-site-launch` である([`personal-site-launch.md`](personal-site-launch.md))。以下は、その手順の根拠と、手動で行うときの形である。

1. Google Cloud を宣言するリポジトリの `bootstrap/cloudflare.tf` にある `local.site_repository_ids` に、サイトのリポジトリの数値 ID(`gh api repos/OWNER/REPO --jq .id`)を 1 行追加し(静的サイトは `static`、D1 を持つアプリは `d1`)、手動で `bootstrap/` を適用する。これで、サイトの deploy job が共有 token を読み出せるようになる。サイトのリポジトリに Cloudflare の secret も WIF の変数も置かない。D1 を持つアプリ、または JWT をサイトで検証するアプリは、さらにインフラのリポジトリのサイト一覧(`bootstrap/sites.tf` の `site_repos`)に「Worker 名 = リポジトリ名」を 1 行追加し、手動で `bootstrap/` を適用する(D1 の宣言と、Access の値を Actions 変数へ設定するため)。`d1 = true` は D1 の宣言、`app = true` は Access の値が Actions 変数に入る印である([`personal-web-app.md`](personal-web-app.md))。
2. サイトのリポジトリに下の `wrangler.jsonc` と workflow を配置する。`name` には、配信する Worker の名前を書く(アクセス制限の宣言がこの名前で Worker を参照する)。
3. `main` へ入れる。最初の配信で Worker が作成される。それまで、最初の PR の `Preview` は、段階ごとに別の理由で失敗する(下の「失敗したとき」)。手順 1 の適用前は、共有 token を読む
   `Authenticate to Google Cloud through Workload Identity Federation` の step が失敗し、適用後も Worker がまだないため `wrangler` が「You cannot upload a new version of a Worker that does not yet exist」で失敗する。
   **失敗ではなく、警告だけで成功(skipped)になるのは、job に `id-token: write` がないとき**(`::warning::the job has no id-token permission …; skipped the preview.`)であり、fork からの PR も同様である。
   token を `api-token` の入力で渡していた古い action(2026-12-02 の #1806 で入力を削除)は、token が空のときに同じく警告だけで成功にした(2026-11-28 に、あるサイトの最初の PR で、文書どおりに「失敗する」と書いて訂正した)。
   `Preview` は参考用(`continue-on-error`)のため、`CI passed` は失敗・成功のいずれでも通る。
4. 閲覧の確認: ログインなしで `https://<Worker 名>.<アカウントの workers.dev のサブドメイン>.workers.dev/` を開くとログイン画面へ転送される。GitHub でログインして本文が表示されることを確認する。
5. 共同開発者に見せるときは、インフラのリポジトリでその Worker の許可にメールか Org のチームを追加する(PR 1 本)。

## `wrangler.jsonc`(静的アセットだけ)

`compatibility_date` は UTC の日付で書く。JST の「今日」を書くと UTC では未来日になり、`wrangler` が拒否する。

```jsonc
{
  "$schema": "node_modules/wrangler/config-schema.json",
  "name": "<Worker 名>",
  "compatibility_date": "<UTC の日付>",
  "workers_dev": true,
  "preview_urls": true,
  "assets": {
    "directory": "./dist",
    "html_handling": "auto-trailing-slash",
    "not_found_handling": "404-page"
  }
}
```

## workflow の雛形

サイトの `ci.yml` に追加する 3 つの job である。build は secret を持たず、deploy と preview だけが持つ。
`wrangler` はサイトの lockfile で固定し、token を持つ job では依存のスクリプトを走らせない。
`ci-passed` の `needs` に、`deploy` と `preview` を足す。`uses: tarotene/dotfiles/...@main` は、`repo-governance` が
播く `.github/zizmor.yml`(`tarotene/*` だけを ref の固定まで緩める)が無いと、`zizmor` が `unpinned-uses` で落とす。

```yaml
jobs:
  build:
    name: Build
    runs-on: ubuntu-latest
    permissions:
      contents: read
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
        with:
          persist-credentials: false
      # サイトのビルド(依存の導入と build)。成果物は ./dist に出す。
      - run: echo "replace with the site build"
      - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2
        with:
          name: dist
          path: dist
          if-no-files-found: error
          retention-days: 7

  deploy:
    name: Deploy
    needs: [build]
    if: github.event_name == 'push' && github.ref == 'refs/heads/main'
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write   # WIF で Secret Manager の共有 token を読む(action が使う)
    concurrency:
      group: deploy-production
      cancel-in-progress: false
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
        with:
          persist-credentials: false
      # wrangler を lockfile から入れる。install スクリプトは走らせない。
      - run: npm ci --ignore-scripts
      - uses: actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333 # v8.0.2
        with:
          name: dist
          path: dist
      - uses: tarotene/dotfiles/.github/actions/deploy-worker@main
        with:
          mode: deploy
          wrangler: npx --no-install wrangler

  preview:
    name: Preview
    needs: [build]
    if: github.event_name == 'pull_request' && github.actor != 'dependabot[bot]'
    runs-on: ubuntu-latest
    continue-on-error: true
    permissions:
      contents: read
      id-token: write   # WIF で Secret Manager の共有 token を読む(action が使う)
      pull-requests: write
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
        with:
          persist-credentials: false
      - run: npm ci --ignore-scripts
      - uses: actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333 # v8.0.2
        with:
          name: dist
          path: dist
      - uses: tarotene/dotfiles/.github/actions/deploy-worker@main
        with:
          mode: preview
          wrangler: npx --no-install wrangler
```

## PR Preview のバナー

`mode: preview` は、アップロードする直前に、ビルド済みの HTML へ PR Preview のバナーを挿入する(`.github/actions/deploy-worker/pr-preview-banner.py`。決定は `docs/adr/1955-pr-preview-banner.md`)。本番ステージ(`mode: deploy`)には挿入処理がないため、本番にバナーが混入する経路はない。サイト側の変更は不要である。

- 対象: 入力 `preview-assets-directory`(既定 `dist`。`working-directory` からの相対パス)配下の全 HTML。
- 内容: `[PR PREVIEW]` の文字列、PR、差分、本番の同一ページ(About の Website 欄の URL に閲覧中のパスを付加。欄が空ならこのリンクのみ除外)、リポジトリ。
- 構造: `<body>` の直後に要素を 1 つ、`<head>` に `/__pr-preview/banner.css` と `/__pr-preview/banner.js` を追加する。インラインの `style` と `script` を使わないため、`style-src 'self'`・`script-src 'self'` のページのままで動作する。
- スタイル: sticky で最上部に固定、明暗ともにコントラスト比 4.5:1 以上、印刷時は非表示、幅 390px 以下では折り返す。sticky のサイドバーを持つページは `var(--pr-preview-offset)` だけ下げる。

## 隔離プレビュー(`preview-kind: isolated`)

既定のプレビュー(`preview-kind: version`)は Version URL で、本番のバインディングをそのまま使う。D1 を持つ Worker では本番データを読み書きし、Durable Object を持つ Worker では URL が発行されない(Cloudflare, "Version URLs"、<https://developers.cloudflare.com/workers/versions-and-deployments/version-urls/>、取得 2027-01-02)。このいずれかを持つサイトには `preview-kind: isolated` を渡す。Worker Previews(`wrangler preview`、4.135.0 以降、open beta)により、PR ごとに `pr-<番号>` のプレビューを作成する。

- サイトの `wrangler.jsonc` に `preview_urls: true` と `previews` を指定する。プレビューは本番のバインディングと変数を引き継がず、`previews` に指定したもののみを持つ。Durable Object はプレビューごとに専用のものが割り当てられる。
- `preview_urls: true` は `main` の配信によって反映される。反映前の PR(導入する PR 自身)では、プレビューの job が「URL がありません」で失敗する。job は参考用のため、マージはブロックされない。
- action は、コメントを投稿する前に、未認証のリクエストが Access のログイン画面へリダイレクトされることを確認する。リダイレクトされない場合はプレビューを削除して失敗とする。
- D1 を持つアプリは共通の workflow(`deploy-worker.yml`)から呼び出す。プレビュー専用の D1 の作成方法は [`personal-web-app.md`](personal-web-app.md) の「プレビュー」を参照。
- Worker 側でルーティングを制限している場合は、バナーの CSS と JS が通過するパスを `preview-banner-path` で渡す(例: `assets`)。
- プレビューは PR をクローズしても残る。Worker ごとの上限(Free は 100)に達すると、Cloudflare が古いものから順に削除する。

## `cf` で配信する(Wrangler からの移行中)

Wrangler の後継 CLI である `cf` に移行するサイトは、`wrangler` の代わりに `cf` の入力を渡す(ADR-1553 の Amendment 2026-12-15)。移行期間中、この action は両方の経路を保持し、全サイトの移行完了後に `wrangler` の経路を削除する。上の雛形は、その時点で `cf` に書き換える。

- 依存: `npm i -D cf`(lockfile で固定する)。静的アセットのみのサイトは `cf` の 1 つだけで、Vite も Wrangler も不要。Worker のコードを持つサイトは `@cloudflare/vite-plugin`(2.x)と `vite` を加える。`wrangler.jsonc` と wrangler の依存は削除する。
- 設定: `cf migrate` が `wrangler.jsonc` から `cloudflare.config.ts` を生成する。静的アセットのみのサイトで生成される `wrangler.config.ts` は削除し、アセットのディレクトリは action の `assets-directory` で渡す。binding は `worker.env` に書く(`bindings` というキーは `Unrecognized key` で拒否される。cf@1.1.0 で実測)。
- `vars` と D1 の ID: `cloudflare.config.ts` が `process.env` から読み取る。空の場合は例外を投げてビルドを失敗させる。D1 は `bindings.d1({ id: … })` で指定し、action には `d1-database-id: ${{ vars.D1_DATABASE_ID }}` を渡す。マイグレーションのディレクトリは `cloudflare.config.ts` に書けないため、既定の `./migrations` 以外に置くときは、action の `d1-migrations-dir` で渡す。

```yaml
      - uses: tarotene/dotfiles/.github/actions/deploy-worker@main
        with:
          mode: deploy
          cf: npx --no-install cf
          assets-directory: dist   # 静的アセットだけのサイト
```

## 失敗したとき

| 症状 | 確認箇所 |
|---|---|
| deploy が警告だけで成功し、配信されない | job に `id-token: write` がない。deploy と preview の job の `permissions:` に `id-token: write` を足す(fork からの PR も、`id-token` が付かないため同じ警告になる) |
| `Authenticate to Google Cloud through Workload Identity Federation` の step が失敗する | サイトのリポジトリの数値 ID が、Google Cloud を宣言するリポジトリの `local.site_repository_ids` に載っていないか、載せたあとの `bootstrap/` の適用がまだ。D1 付きのサイトは `d1` の側に載せ、main の push からだけ読める(PR のプレビューは読めない) |
| `wrangler` が認証で失敗する | token の期限切れ。インフラのリポジトリで `bootstrap/` を適用し直す(Secret Manager に新しい版が書かれ、サイトは最新の版を読む。サイトの secret の書き直しは要らない) |
| 配信できたが、ログインなしで本文が見える | アクセス制限の宣言が外れている。インフラのリポジトリで全 Worker を守る宣言と、その Worker の公開設定の有無を見る |
| プレビューの URL が PR に載らない | `preview` の job に `pull-requests: write` があるか確認する。`dependabot` の PR は secret がないためスキップされる |
| 新しいサイトの最初の PR で `Preview` が「You cannot upload a new version of a Worker that does not yet exist」で失敗する | 想定どおり。Worker がまだないため `wrangler` は version を上げられない。`main` への最初の配信で Worker が作成されれば、以後の PR では動く(実測: 2026-11-12、認証は通っていた) |
| 新しいサイトの最初の配信が、アップロード後に `10007`(This Worker does not exist on your account)で失敗する | action が `wrangler triggers deploy` を最大 6 回(約 10 分)再試行する。続くなら Worker が作られているか(ダッシュボードの Workers 一覧)を確認し、`wrangler triggers deploy` を手で 1 回実行する。原因は cloudflare/workers-sdk#17069 の報告(Worker 作成直後の数分間、エンドポイントが 404 を返す)とみられるが、確かめた事実ではない(実測: 2026-11-20、本人の `wrangler triggers deploy` が数分後に通った) |
| `access-login-check` で配信 job が「302 で転送されません」と失敗する | アクセス制限が開いている。インフラのリポジトリの全 Worker を守る宣言と、その Worker の公開設定の有無を見る。公開 Worker にはこの入力を渡さない |
| `vars` の「値が空です」でアップロード前に失敗する | そのサイトのリポジトリに Actions 変数が届いていない。インフラのリポジトリの `bootstrap/` を適用し、サイト一覧の `app` の印を確認する |
