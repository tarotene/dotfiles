# personal-web-app — 入力と保存を持つ private な個人用 Web アプリを、Worker + D1 + Access で作る標準

実装: `.github/actions/deploy-worker/action.yml`(`d1-database`・`vars`・`access-login-check` の入力、初回配信の `10007` の再試行、Website 欄の読み戻し)
決定: `docs/adr/1660-personal-web-app-standard.md`
全体の見取り図: [`web-delivery.md`](web-delivery.md)(型の選び方、2 つの認証の型、as-code の分担、PR Preview)
隣の標準: [`deploy-worker.md`](deploy-worker.md)(閲覧専用の静的サイト)
新設の手順と雛形: skill `personal-site-launch`([`personal-site-launch.md`](personal-site-launch.md)。インフラのリポジトリへの 1 行ずつの追加、`bootstrap/` の適用、サイトの雛形、配信の確認を、1 回の起動で進める。雛形の持ち方の裁定は `docs/adr/1660-personal-web-app-standard.md` の D11)
先行例: 団体向けのリポジトリ(団員が Discord でログインする Worker + D1。`docs/adr/28`〜`30`・`86`、`wrangler.jsonc`、`app/`)

この文書は、本人だけが使い、画面から値を入れて保存する Web アプリの標準である。認証は団体向けの先行例の Discord でなく、Cloudflare Access(インフラのリポジトリの ADR-16。アカウントの全 Worker を本人だけに閉じる)に任せる。

## どれを選ぶか

| 作るもの | 置き場 | 理由 |
|---|---|---|
| 閲覧だけの静的サイト(private) | `Cloudflare Workers` の静的アセット([`deploy-worker.md`](deploy-worker.md)) | 保存先と Worker のスクリプトが不要 |
| 画面から入力し、保存する(private、本人だけ) | `Cloudflare Workers` + `D1`(この文書) | 入力を受ける口(API)と保存先が必要。`GitHub Pages` は private 公開を `GitHub Enterprise Cloud` に限る(ADR-1553 の Context) |
| 誰でも見てよい(public、または private で公開してよい) | `GitHub Pages`(`repo-governance` の `astro-site` の雛形) | 公開制限を外す宣言が不要。private のまま公開してよいときは、Workers でもよい(下の注) |

**置き場の分岐の正本は、[`deploy-worker.md`](deploy-worker.md) の「どちらに置くか」の表である**(ADR-1660 D1。表を 1 か所に集める)。この表は、その表の「入力して保存する」行を
このアプリの側から言い直したものであり、行の集合は同じではない。「private で誰でも見てよい」は、あちらの表では「どちらでもよい」(`GitHub Pages` が手軽)である。食い違った場合は、あちらを正とする。

claude.ai の Artifact(db つき)は、この標準の対象でない。置き場が別(claude.ai)で、リポジトリの CI・配信・About の URL と一続きにならないため。

## 形

1 つの Worker が、静的アセットと、API のスクリプトと、D1 を持つ。

```jsonc
{
  "$schema": "node_modules/wrangler/config-schema.json",
  "name": "<Worker 名>",            // インフラのリポジトリの bootstrap/sites.tf の「Worker 名」と同じにする
  "main": "app/src/index.ts",
  "compatibility_date": "<UTC の日付>", // JST の「今日」を書かない(UTC では未来日になり、wrangler が拒否する)
  "workers_dev": true,
  "preview_urls": true,             // PR のプレビューに要る。プレビューも Access の内側にある(下の「プレビュー」)
  "assets": {
    "directory": "./dist/assets",
    "binding": "ASSETS",
    "run_worker_first": true        // 静的アセットへの要求も、先に Worker を通す
  },
  "d1_databases": [
    // database_id は書かない。D1 はインフラのリポジトリが `<Worker 名>-db` の名前で宣言して作り、wrangler が名前で引く
    { "binding": "DB", "database_name": "<Worker 名>-db", "migrations_dir": "app/migrations" }
  ],
  // vars は書かない(TEAM_DOMAIN・POLICY_AUD・OWNER_EMAIL は、配信の action が Actions 変数から --var で渡す。下の「配信」)
  "observability": { "enabled": false } // 呼び出しのログに URL が入るので、既定で切る(団体向けの先行例の判断)
}
```

- `run_worker_first: true` にする理由: Access の例外(bypass)を誤って追加しても Worker が検証するため、アセットも API も公開されない。Cloudflare の文書: 「`run_worker_first = true` will unconditionally invoke your Worker script」(Static Assets, Binding、取得 2026-11-20)。
- Free の注意: 「When using `run_worker_first`, requests matching the specified patterns will always invoke your Worker script.」「If you exceed your free tier request limits, these requests will receive a 429 (Too Many Requests) response」(Static Assets, Billing and limitations、取得 2026-11-20)。1 日 100,000 回は「Accounts on the Workers Free plan have a daily request limit of 100,000 requests」(Platform Limits、取得 2026-11-20)。個人用の量には収まる。
- `TEAM_DOMAIN`・`POLICY_AUD`・`OWNER_EMAIL` は秘密でないが、サイトのリポジトリには複写しない。インフラのリポジトリが、チーム名・AUD・本人のメールを宣言し(`account/` の出力を `bootstrap/` が読む)、`app` の印のあるサイトのリポジトリの Actions 変数として書く(インフラのリポジトリの ADR-16 Amendment 2026-11-21)。サイトの `wrangler.jsonc` に値を書くと、AUD が変わったときにずれる(最初の app では、AUD をダッシュボードで読んで手で複写した)。このリポジトリ(dotfiles)には、本人のメールを書かない。
- `database_id` を書かない理由: `wrangler` は、設定に `database_id` がなくても `database_name` で D1 を名前から解決する(`d1 migrations apply --remote` も同様。workers-sdk `packages/wrangler/src/d1/utils.ts`、`wrangler@4.102.0` の変更履歴 #14275、タグ `wrangler@4.166.0`、取得 2026-11-21)。D1 が存在しないとマイグレーション時に `Couldn't find a D1 DB named …` で失敗するため、D1 は初回の配信前にインフラのリポジトリ側で宣言して作成する。

## 認証: Access が門、Worker も検証する

Access が本人以外を門で止める(インフラのリポジトリの `account/access.tf`。新しい Worker は配信した瞬間から閉じている)。それに加え、Worker が `Cf-Access-Jwt-Assertion` を検証して、本人のメールだけを通す。

`ctx.access` には頼れない。Cloudflare の文書: 「Workers with Static Assets execute behind an internal router Worker.」「However, the router does not pass `ctx.access` to the user Worker.」(Cloudflare Access for Workers、取得 2026-11-20)。同じ文書は、Worker では「You do not need to parse or validate the JWT」(Validate JWTs の Workers の節)と書くが、それは `ctx.access` を使う前提である。アセット付きの Worker は、ヘッダの JWT を手で検証する。検査する項目は文書のとおり: 「confirm that `iss` matches your expected team domain」「Also confirm that `aud` contains your application's AUD tag, `exp` is in the future, and `nbf` is not in the future.」「A valid signature alone does not establish that the token is valid for your application.」(Validate JWTs、取得 2026-11-20)。

```ts
import { createRemoteJWKSet, jwtVerify } from "jose";

let jwks: ReturnType<typeof createRemoteJWKSet> | undefined;

// 失敗は、理由を返さず false にする(経路の存在も教えない)。
export async function isOwner(request: Request, env: Env): Promise<boolean> {
  const token = request.headers.get("cf-access-jwt-assertion");
  if (!token) return false;
  try {
    jwks ??= createRemoteJWKSet(new URL(`${env.TEAM_DOMAIN}/cdn-cgi/access/certs`));
    const { payload } = await jwtVerify(token, jwks, {
      issuer: env.TEAM_DOMAIN,
      audience: env.POLICY_AUD,
      algorithms: ["RS256"],
    });
    return payload.email === env.OWNER_EMAIL;
  } catch {
    return false;
  }
}
```

- 鍵は、決め打ちで持たず、証明書の URL から取る。文書: 「Validate tokens using the external endpoint rather than saving the public key as a hard-coded value.」(同上)。署名鍵は定期的に回る(「By default, Access rotates the signing key every 6 weeks.」)。
- 本人の特定は `email` のクレームで行う。文書: 「The email address of the authenticated user, verified by the identity provider.」(Application token、取得 2026-11-20)。サービストークンの JWT には `email` がないため、ここでは認証を通らない(定時実行など機械的な呼び出し口が必要な場合は別途設計する)。
- **実測(2026-11-20)**: 最初の app の初回配信時、アセット付き Worker がアカウント全体の Access のもとでこのヘッダーを受け取り、検証に成功した。`POLICY_AUD` を改ざんした状態では 401 になった(インフラのリポジトリの Issue #32 の記述。画面および端末での確認は本人が実施した。2 回目以降の app では、改ざんした AUD の確認を配信ではなく app の単体テスト(JWT の異常系)で代替する。本人の裁定、2026-11-21)。
- **AUD はアプリごと**: Cloudflare の文書は「Cloudflare Access assigns a unique AUD tag to each application.」と書く(Validate JWTs、取得 2026-11-21)。アカウント全体のアプリ(全 Worker を本人だけに閉じる)の AUD は 1 つで、最初の app はそれで通った。共有の Worker(共同開発者に開く)は、自前のアプリを持つので、AUD が別になる。どちらの AUD を `POLICY_AUD` に渡すかは、インフラのリポジトリがサイトごとに選んで宣言する(上のとおり、サイトは値を複写しない)。

## 経路と書き込み

経路は、誰が呼べるかを宣言する表で持つ。`access` は型で必須で、省略するとコンパイルが通らない。個別の経路に認証の検査を書かせない。

```ts
export type Access = "owner" | "public"; // public は、明示したときだけ。個人用では、ほぼ使わない
export interface Route {
  readonly method: "GET" | "PUT" | "POST" | "DELETE";
  readonly path: string;
  readonly access: Access; // 必須
  readonly handler: (ctx: Context) => Promise<Response>;
}
export const routes = [/* ... */] as const satisfies readonly Route[];
```

ルータの入口の 1 か所で、(1) `access` が `owner` なら `isOwner` を検査し、失敗は 401(本文なし)、(2) 状態を変える要求(PUT・POST・DELETE)は、`Origin` が Worker 自身の origin と完全に一致し、`Content-Type` が `application/json` のときだけ通す。認証の検査は書き込みの関門より先に行う。先行例: 団体向けの先行例 ADR-29 の D2・D3(OWASP の CSRF 対策の Origin 検証)。

## データ: 項目ごとに正本を 1 か所にする

| 正本 | 持つもの |
|---|---|
| git(人が書き、PR で直す) | 計画・一次情報の引用・語彙・スキーマ・コード。ビルドが、配信するアセットと「受ける鍵の一覧(manifest)」を作る |
| D1(アプリで入れる) | 画面で入れた状態(状態語・値・日付) |

アプリは、manifest にある鍵だけを受ける(未知の鍵は 400)。値は、鍵ごとの型(閉じた語彙・日付・長さの上限)で検査する。同じ項目の値を git と D1 の両方に持たない。個人情報(連絡先・実名)の入力欄は作らない。

スキーマは `app/migrations/*.sql`(`wrangler d1 migrations apply`)。D1 の Free の上限は、Cloudflare の文書(D1 Limits、取得 2026-11-20)で、データベース 1 つが 500 MB、Time Travel が 7 日(Paid は 10 GB と 30 日)。

## 配信

build(secret なし)と deploy(secret あり)を分ける。deploy は共通の action を呼び出し、`d1-database` と `vars` を渡す。マイグレーションが先に実行され、失敗した場合は配信しない(順序制御は action 側で行うため、呼び出し側の誤設定を防げる)。`vars` の値はインフラのリポジトリで宣言された当リポジトリの Actions 変数であり、空の場合は action がアップロード前に処理を失敗させる。

```yaml
  deploy:
    name: Deploy
    needs: [build]
    if: github.event_name == 'push' && github.ref == 'refs/heads/main'
    runs-on: ubuntu-latest
    permissions:
      contents: read
      id-token: write   # WIF で Secret Manager の共有 token(D1 用)を読む。action が使う
    concurrency:
      group: deploy-production
      cancel-in-progress: false
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7
        with:
          persist-credentials: false
      - uses: actions/setup-node@949feb2413d6458794dcd2491c4babbbce0c15c1 # v7.1.0
        with:
          node-version-file: mise.toml
          package-manager-cache: false
      - run: npm ci --ignore-scripts
      - uses: actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333 # v8.0.2
        with:
          name: dist
          path: dist
      # `uses:` の参照は、deploy-worker.md の workflow の雛形と同じ(ここでは書かない)
      - uses: <deploy-worker.md の雛形の uses>
        with:
          mode: deploy
          wrangler: npx --no-install wrangler
          d1-database: <wrangler.jsonc の database_name>
          access-login-check: 'true'   # 配信のあと、ログインなしで 302 のログイン転送になることを確かめる
          vars: |
            TEAM_DOMAIN=${{ vars.TEAM_DOMAIN }}
            POLICY_AUD=${{ vars.POLICY_AUD }}
            OWNER_EMAIL=${{ vars.OWNER_EMAIL }}
```

- プレビューの job は、共通の workflow を `preview-kind: isolated` で呼び出す(下の「プレビュー」)。
- トークン・D1・変数: deploy のトークンは、サイトのリポジトリに置かない。D1 付きのサイトは、action が共有の D1 用 token(`Workers Scripts Write` と `D1 Write`)を WIF で Secret Manager から読み出す(読み出せるのは、Google Cloud を宣言するリポジトリの `local.site_repository_ids` の `d1` に数値のリポジトリ ID が記載され、main への push から動作する job のみ。インフラのリポジトリの ADR-16 Amendment 2026-12-01)。D1 と Actions 変数は、インフラのリポジトリの `bootstrap/sites.tf` がサイト一覧のフラグ(`d1`・`app`)に基づいて宣言する。`bootstrap/` の適用は手動で行う(インフラのリポジトリの ADR-16 Amendment 2026-11-20 および 2026-11-21)。`wrangler d1 create` を手動で実行して `wrangler.jsonc` に UUID を記述する手順は不要となった。
- 初回配信の `10007`: 新しい Worker の初回配信が、アップロードとマイグレーションの成功後に `10007`(Worker does not exist)で失敗することがある(cloudflare/workers-sdk#17069)。action は、`10007` のときだけ `wrangler triggers deploy` を間隔を空けて最大 6 回(合計約 10 分)再試行する。それでも失敗が続く場合、action は失敗する。手動で `wrangler triggers deploy` を実行する前に、Worker が作成されているか(ダッシュボードの Workers 一覧)を確認する。

## プレビュー

PR のプレビューは、本番と別の D1 をバインドした隔離プレビューとして提供する(ADR-1660 D14。仕組みは [`deploy-worker.md`](deploy-worker.md) の「隔離プレビュー」)。

1. インフラのリポジトリの `apps/` に `<Worker 名>-preview`(`d1 = true`)を 1 行追加する。CI が `<Worker 名>-preview-db` を作成する。ID は適用のログに出力される(秘密ではない)。
2. `wrangler.jsonc` の `previews.d1_databases` に、その名前と `database_id` を記述する。`previews` の D1 は名前では参照されないため、ID が必要となる。
3. `wrangler.preview-migrations.jsonc` に、同じ D1 を最上位の `d1_databases` として記述する(D1 のコマンドは `previews` を読み込まない)。
4. 配信の job に `d1-preview-database: <Worker 名>-preview-db` を渡す。`main` の配信のたびに、プレビューの D1 にもマイグレーションが適用される。
5. プレビューの job を追加する。

```yaml
  preview:
    name: Preview
    needs: [app]
    if: github.event_name == 'pull_request' && github.actor != 'dependabot[bot]'
    permissions:
      contents: read
      id-token: write
      pull-requests: write
    uses: tarotene/dotfiles/.github/workflows/deploy-worker.yml@main
    with:
      mode: preview
      wrangler: npx --no-install wrangler
      preview-kind: isolated
      preview-assets-directory: dist/assets
      preview-banner-path: assets
      access-app: true
```

- プレビューは参考用であり、失敗してもマージを妨げない(共通の workflow が `continue-on-error` を持つ)。`ci-passed` の `needs` には、ほかの job と同様に含める。
- PR の job は D1 の書き込み権限を持つ token を持たない(D1 の権限は DB を 1 つに絞れず、本番の D1 にも書き込めてしまうため)。そのため、マイグレーションを追加する PR のプレビューは、マージされるまで古いテーブル定義で動作する。
- プレビューの D1 は全 PR で共有し、保存した値は残る。本番の値は入れない。

## 配信の最後: About の Website 欄

配信できたら、リポジトリの About の Website 欄に URL を載せる。private は workers.dev の URL、public は Pages の URL。

```bash
gh repo edit OWNER/REPO --homepage https://<Worker 名>.<アカウントのサブドメイン>.workers.dev/
```

`gh repo edit` はリポジトリを引数に取る。`-R` は取らない(最初の app において、本稿で `-R` を渡すと記載していたのは誤り)。実行には管理者権限が必要となる。

実態: Cloudflare に置いた学習サイトは workers.dev の URL、Pages に置いた 2 つのサイトは `github.io` の URL である(2026-11-20、`gh repo list` で確認)。この手順を決めた文面は、dotfiles の `docs/adr`・Issue・個人用の記録のリポジトリには見つからなかった。deploy の action は、配信後に欄を読み戻し、空なら警告する。設定そのものは action では行わない。`GITHUB_TOKEN` は `administration` の権限を持てない(workflow の `permissions:` のキーにない)うえ、GitHub App にその権限を追加すると、ブランチ保護・ruleset・リポジトリの削除・移管にまで及ぶ(GitHub Docs, Permissions required for GitHub Apps、取得 2026-11-21)。`homepage` だけを書き換える狭い権限は、文書に記載がない。そのため、人かエージェントが、配信後に上の 1 行を実行する。

漏れは 2 か所で拾う。配信の action は、配信のたびに欄を読み戻して空なら警告する。`github-audit` の `docs` ドメインはリポジトリを横断し、配信している(workflow が共通の配信 action か `actions/deploy-pages` を使う)のに欄が空のリポジトリを `site-homepage-missing` として drift にする(配信しないまま放置されたリポジトリも拾う)。

## 完了条件(最初の app の初回配信で確かめる)

1. ログインなしで URL を開くと、Access のログインへ転送される(認証ゲートが閉じている)。**action が配信のたびに確認する**(`access-login-check: 'true'`。302 で `cloudflareaccess.com` のログインへ転送されなければ、配信の job が失敗する)。
2. 本人でログインして、画面が出る(本人のブラウザで 1 回)。
3. **Worker が JWT を受け取って検証に通っている**(2026-11-20 に最初の app で確認した。上の「認証」)。検証を壊した状態(`POLICY_AUD` を誤る)で 401 になることの確認は、本番の Worker を壊すため配信時には行わず、app の単体テスト(JWT の異常系)で確認する。
4. 未知の鍵への書き込みが 400 になる(app の単体テストと、本人のブラウザで 1 回確認)。
5. About の Website 欄に URL が載っている(action の警告が出ていない)。

## バックアップ

app の README に、段を宣言する。

| 段 | 条件 | 対応 |
|---|---|---|
| 再入力できる | 入れ直しが数分で済む状態だけ | D1 の Time Travel(Free で 7 日)だけ |
| 戻せない | 失うと戻せない記録を含む | 団体向けの先行例の ADR-86 の型(`wrangler d1 export --remote` を定時に実行し、`age` で暗号化した `*.age` だけを artifact に置く) |

`wrangler d1 export` の制約: 「A running export will block other database requests.」「Export is not supported for virtual tables」(D1 の Import and export、取得 2026-11-20)。

## 画面の作り方(ADR-1677・ADR-1685、dotfiles#1664)

この標準で作る app の画面の既定。閲覧だけの静的サイトも、1〜5 は同じである。見た目の世界観は Aero TUI の 1 つである(淡い水色のガラス面と、等幅の端末風の表示。決定は `docs/adr/` の「見た目の世界を Aero TUI の 1 つにする」)。値(色・書体・角丸・間隔・動き)の正本は、非公開のデザインシステムのリポジトリが持つ Tailwind の設定である(ADR-1925)。各画面は、それを `design-pin.toml` で複写して固定する(ADR-1685。`name` は `web/aero.tailwind.config.cjs`)。このリポジトリの複写は `vendor/design/web/` にあり、以下のパスはその複写を指す。
色・文字・部品の見た目は見本ページ `vendor/design/web/specimen.html` で確認し、読み方は `vendor/design/web/DESIGN.md` を参照する。
サイトの build を持つ画面は、その build で Tailwind を走らせる。build を持たない 1 枚だけの HTML(Artifact の雛形、手元のウィンドウに出すページ)は、設定から生成した CSS をコミットして埋め込む(`docs/agents/aero-css.md`)。雛形を持たず、その場で 1 枚だけ組むページは、見本ページの生成物をそのまま使う(`vendor/design/web/ADHOC.md`)。

1. **CSP `style-src 'self'` の下での書き方。** インラインの `style` を使わない。位置と大きさは、CSS のクラスと SVG の属性で指定する。MDN によると、`element.style.<名前> =` は止められないが、`setAttribute("style", …)` と `cssText` は止められる(MDN, "Content-Security-Policy: style-src directive"、最終更新 2025-12-15。dotfiles#1664 の記載による)。この境目に依存しないよう、静的テストで `.style`・`setAttribute("style"`・`cssText` を禁止する。
   - **React と既製のライブラリで組む app の面は、この規則ではなく、次の規則に従う(ADR-1778)。** CSP は `style-src 'self' 'nonce-…'` とする。ライブラリが実行時に `<style>` を挿入し、`style` を CSSOM から設定するためである。静的試験による禁止は、その面のライブラリの出力には適用しない(その面の自前のコードは、手書きの面と同様に `setAttribute("style"` と `cssText` を使わない)。nonce は、面の Worker のミドルウェアが応答ごとに生成してライブラリへ渡す(Mantine は、`MantineProvider` の `getStyleNonce` とグローバルの `__webpack_nonce__` の 2 か所に同じ値を渡す)。ページは `ssr = false`(Void なら、ページの `.server.ts` に `export const ssr = false`)で出力する。既定のサーバー描画では `style` 属性が HTML に出力され、nonce では許可できない(`style-src-attr 'unsafe-inline'` が必要となる)ためである。
2. **書体とスクリプト。** 第三者の配信元からは読み込まない(ADR-1677 D6。スクリプトを含める方針は ADR-1703 D4 で明確にしており、`web_assets` が検査する)。書体は Space Grotesk・Noto Sans JP・IBM Plex Mono。サイトは自分のオリジンから配り(`font-src 'self'`)、1 枚だけの HTML は、欧文の 2 種を CSS に埋め込んで(`font-src data:`)、和文は端末の書体へ落とす。外部スクリプトが必要なときは、同梱して自サイトから配信し、`sha256` を pin する。
3. **色と尺度。** 色は、設定の語(`daylight-primary`・`night-surface-container-low` など。`<テーマ>-<役割>`)で書き、16 進数を直接書かない。1 枚だけの HTML の面が色に短い名前を付けるときは、入力の CSS で `theme()` から引く。明暗は OS の設定を初期値にし、切り替えの UI と選択の保存を持ってよい。主色で塗った面の上の文字には `on-primary` を使い、固定の `#fff` は書かない(暗色表示で、淡い主色の上の白文字が 2.0〜2.5:1 になる問題が、実機確認において複数の画面で見つかったため)。コントラストは、描画した画面を、明暗の両方で `visual_diff.py audit` が測る。基準は、文字 4.5:1、図形 3:1。
4. **狭い画面の表。** 表要素のまま、CSS で 1 行 1 枚に組み替える。各欄の名前は `data-label` 属性から `::before` で出す。ARIA の role は追加しない(Adrian Roselli, "Tables, CSS Display Properties, and ARIA"、更新 2024-01-29。dotfiles#1664 の記載による)。幅の狭い画面で列を隠さない(隠した列の情報がスマートフォンで消える)。
5. **値の導出は build の 1 か所。** 状態語の意味づけ(要対応・済み・対象外など)、表の列の位置、時刻を分にした値は、build が `model.json` に載せる。ページは語や時刻の書式を知らない。CSS に語を複写しない。
6. **操作。** 次の 4 つは自作せず、共有コンポーネント `vendor/design/web/behavior.js`(`window.pageBehavior` の `saver`・`keyguard`・`viewstate`・`confirmer`。ADR-1703 D2、ADR-1763)を複製し、バージョンを固定して使用する(複数ファイルで構成する画面は `design-pin.toml` の `[[file]]`、単一ページの HTML は `begin`・`end` の区間固定)。使い方は、動作見本 `vendor/design/web/specimen.js` を参照する。
   - 保存は「保存中… → 保存済み」と出し、**書き込みの成功を確かめてから**「保存済み」にする。失敗は、その項目の横に、再保存の操作と一緒に出す(`role="status"`)。成功を先に出さない。失敗を握りつぶさない(`.catch(() => {})` を書かない)。→ `saver`
   - ショートカットのキーは、ボタン・リンク・`summary`・`select` にフォーカスがあるとき、その要素の標準のキー操作を奪わない。同じ操作を、タップできるボタンとしても置く(幅 390px で、タップだけで主なタスクが完結する)。→ `keyguard`
   - 日常の操作に確認ダイアログを使わず、選び直しで戻せる。
   - 読み込み中・失敗・空を同じ表示にしない。失敗には再読み込みの導線を出す。エラーの表示先を DOM に常に置く(初回の読み込み失敗時に表示先がなく、「読み込み中…」のまま止まる型が見つかった)。→ `viewstate`
   - 確定のあとにセッションが読み戻す面(裁定ページなど)は、確定の合図を、待っているセッションへ Artifact のコメントで送る。送れるかを確定の前に画面へ出し、送れないときは理由と代わりの手順(セッションに「確定した」と伝える)を書き、失敗には再送の操作を出す。送る操作の前に `await` を挟まない。→ `confirmer`
   - 操作部は 24×24 CSS px 以上(基準は 44px)。リンクを縦に並べるときは、行の高さを 24px 以上にする。
7. **画面の確認の仕方。**
   - Playwright の `page.route` と `route.fulfill({ path })` で、本番と同じ CSP のヘッダを付けて返す。
   - コンソールの CSP 違反が自分のページのものかは、`document.querySelectorAll('style, [style]')` で見分ける(ブラウザ拡張が差し込む `<style>` が混じる)。
   - 明暗・幅 390px と 1280px で、コントラスト・横スクロール・操作部の大きさを測る。**初期状態だけでなく、押下・エラー・解答後など、状態ごとに測る。** 初期状態だけの実測は、上の 3 の型を拾えなかった。
   - PR の Before / After は、画素の差ではなく、`pr-description` スキル §5b の意味の差分(変えた要素・文言・規則の差分)で示す。状態ごとの測定は `visual_diff.py audit` が担い、画像が必要なときは `visual_diff.py capture` で単発で撮る(Chromium で撮る)。
   - 環境の制約(2026-11-24 に実測した、Playwright MCP の Firefox): `emulateMedia` の明指定が効かず(常に暗)、`setViewportSize` は要求した幅の 0.75 倍が `innerWidth` になる(要求 520 → 390。`await` せずに投げる)。`file://` は拒否され、sandbox の内側で立てたサーバーには届かない。`visual_diff.py` は Chromium を自前で起動し、`color_scheme` と `viewport` を指定して、`route` で配信するので、この制約に当たらない(同日、sandbox の中で、明暗の描き分け・幅の一致・2 回の撮影の画素の一致を確かめた)。
8. **踏んだ落とし穴(dotfiles#1664)。** 節への移動を画面の上に留めると、狭い画面で横スクロールのバーが出た(余白を詰め、バーを隠した)。保存失敗の文が出ると、状態の欄が広がって品目名を押しつぶした(欄の幅に上限を付けた)。
9. **コンポーネント・振る舞いは、手書きする前に対応表を参照する(ADR-1703)。** `vendor/design/web/selection.toml` が、ユースケースごとに 「ブラウザ標準 → 共有部品(`vendor/design/web/`) → 外部ライブラリ」 のどれを選ぶかを管理している。ダイアログは `<dialog>`、折りたたみは `<details>`、選択肢はネイティブのラジオボタンを使う。保存の表示・ボタン・警告・空状態は、見本の組み合わせ(`vendor/design/web/specimen.input.css`)を画面の入力 CSS に転記して使う。トースト・確認ダイアログは使わない(要件 F3・F4)。表にないユースケースは、行を追加して決定事項を記録する。`popover` 属性は Baseline が newly のため、標準の行には採用できない(2026-11-24)。React と既製ライブラリで組むアプリ画面は、表の `app-` で始まる行(`way = "package"`。npm パッケージをロックファイルの `integrity` でピン留めする)を、同一ユースケースの `platform`・`shared` の行より優先して参照する(ADR-1778)。

10. **ページの構造は、課題の性質から選んで宣言する(ADR-1711)。** 縦に並べるか 1 件ずつ進めるかは、好みではなく課題の性質(軸の値)で決める。外部で構造まで決まったデザイン(デザインツールの出力を取り込む場合など)は 1〜4 を省き、5 の宣言だけを行う。進め方は次のとおり。
    1. **課題の性質を、軸の値で書く。** 項目間の独立性・比較の要否・反復頻度・1 件あたりの情報量・取り消しの可否・件数・順序の自由度。語彙は `vendor/design/web/structures.toml` の `[[axis]]`。
    2. **構造パターンを選び、退けた案と理由を書く。** 軸の値から、`[[pattern]]` の `fits` で候補が出る。順次の裁定・質問に答える画面の既定は `step`(1 件 1 画面 + 全件の概観 + 選ぶと次へ + 確認画面)。既定は強制ではなく、外れるときは理由を書く(`page-structure-deviation`)。反復する本人の画面では、利用者を閉じ込めない手当て(概観の常時表示・自動で次へ・キーだけで完結・確認画面から任意の件へ戻れる)を入れる。
    3. **「もの」が複数あり、一覧 → 詳細 → 操作になる画面だけ、〈もの・関係・操作〉の表**を、1 画面あたり 1 枚、先に書く。手順が本質の画面では不要。
    4. **構造の候補が複数あるときは、同じ架空のデータで並べた練習用の画面を、本人が操作して選ぶ。** 選んだ結果と理由を決定文書に残す。その前に、Plan モード中の静止見本(計画の `## 見本` 節の `html mock`。plan-view で見本ごとに返す。書式は `plan-view.md`「見本」)で候補を絞ってよい。静止見本で足りる問い(配置・配色・並び)は、触れる練習用の画面を作らずに決める。操作の流れそのものが問いである場合のみ、承認後の最初の段階に練習用の画面を置く。
    5. **検査する。** 宣言は `<meta name="page-structure">`・`<meta name="page-axes">`(HTML の `<head>`)に書く。リポジトリ内のすべての HTML に対し、`web_structures`(`repo-structure-check`)が宣言を要求する。`visual_diff.py audit` の F10 が、描画したページを宣言と照合する(`step` はページ全体が縦にスクロールしない)。

画面を作成・修正する際の見た目の進め方は、第三者のスキル impeccable(https://github.com/pbakaus/impeccable、Apache-2.0。配備と使い方: [`impeccable.md`](impeccable.md)、決定: ADR-1719)の手順に従う: `shape`(計画のみ。上の構造の選択が先) → 実装 → `critique`(読み取りのみの評価) → `polish`(磨き上げ) → `visual_diff.py audit` で測定し、意味の差分を PR に書く。次の 4 つは、impeccable の助言より優先する: 基準(ADR-1677)、複写して固定した区間(`design-pin`)、第三者の書体・スクリプトの禁止、構造の宣言。

`audit` の検査は、impeccable に置き換えない。最小の違反例と旧版の裁定ページを、`audit` と impeccable の検出器の両方にかけた(2026-11-25)。`keyboard`・`hover`・`input-size`・`targets`・`third-party`・`document` は、impeccable が同じ違反を検出しなかった。`overflow` は、旧版の裁定ページでは当たったが、最小の違反例では当たらなかった。`contrast` は、暗い配色の違反例を impeccable が検出せず、placeholder と `:hover` の状態は impeccable だけが測るため併用する。`structure` ほかは、上流の 62 ルールに該当するものが見つかっていない(読んだ範囲)。逆に、impeccable の「AI の癖」の 31 ルール(`side-tab`・`nested-cards`・`gradient-text` など)には、手元に該当する検査がないため、手元の検査との重複ではなく、不足を補う検査として使う。

未確認: 明るい配色の実際の画面と、スマートフォンの実機での見え方(dotfiles#1664 の記載)。上の 6 の操作の規則を、出力した HTML の検査にするかは、後続の裁定(未実装、意図あり)。

## 適用例: 登山の計画を管理する個人用リポジトリ(ダッシュボード)

そのリポジトリの README は、計画・装備・下調べの正本を markdown に置く。この標準に当てはめると次のとおり(app 本体は、そのリポジトリの Issue で追う)。

- git(markdown)が持つ: 必携品の役割と一次情報の記述、判断表の項目と基準、行程表、規制と運行の出典(題名・URL・取得日)。ビルドが `pandoc` で表を JSON にし、アセットと manifest を作る。
- D1 が持つ(manifest の鍵): `gear:<役割>`(状態語は `持っている|買う|借りる|不要|確認` の 5 語)、`go:<項目>:<前夜|当日>`(判断表の値。短い文)、`yamap:<項目>`(地図のダウンロード・登山計画の保存・登山届の提出・みまもりの通知先の**済んだ日付**)。みまもりの通知先の連絡先は、入力欄を作らない。
- 経路: `GET /`(ダッシュボード)、`GET /api/state`(D1 の値)、`PUT /api/state/<鍵>`(manifest にある鍵だけ)。いずれも `access: "owner"`。
- 導出: 山行までの残り日数、日の入りと目標時刻、取得日の古さの警告は、今日の日付から導く(宣言の欄を作らない)。
- 山の中は圏外が多いので、入力は自宅と登山口までで使う前提にする。

## 開発中の確認(sandbox の中で `wrangler dev` を使うとき)

2026-11-20 の最初の app の実装で分かったこと(インフラのリポジトリの Issue #32 の記述):

- `wrangler dev --local` は、sandbox の中では `~/.config/.wrangler` に書けず `EROFS` で失敗する。`WRANGLER_REGISTRY_PATH` と `WRANGLER_LOG_PATH` を、書き込める場所(scratchpad など)に変える。
- sandbox は、Bash の呼び出しごとにネットワークを分ける。別の呼び出しで起動したサーバーには、次の呼び出しから届かない。サーバーの起動と要求を、1 本のシェルにまとめる。

## 未実測・未確認(2026-11-21)

- 実測済み(2026-11-20): アセット付きの Worker が、アカウント全体の Access の下で JWT のヘッダを受け取り、検証が通る。`POLICY_AUD` を壊した状態で 401 になる(上の「認証」)。
- 共有の Worker(自前のアプリを持つ)で、`POLICY_AUD` に自前のアプリの AUD を渡して検証が通るか(未実測。最初の共有の app で確かめる)。
- `jose` の保守表示と最終 commit(未確認。採用する app の実装前に読む)。
- 隔離プレビューを、`Workers Scripts Write` だけの token で、D1 をバインドして作れるか(未実測。最初に導入するアプリの PR で確かめる)。
- Cloudflare に対する action の実行のうち、`10007` の再試行で通る間隔(未実測。2026-11-20 に手動で `wrangler triggers deploy` を実行して通ったのは数分後)と、`access-login-check`・`vars` の実際の配信(未実測。次に新しい Worker を追加する際、または最初の app の次の配信で確かめる)。モックの `wrangler`・`curl` で、呼び出しの順序・失敗時の停止・再試行の上限・警告の出力は確かめた(ADR-1660 Amendment 2026-11-21)。
- `database_id` を書かない `wrangler.jsonc` で、`wrangler deploy` が D1 の binding を名前で解決するか(`wrangler` のソースは読んだが、実行は未実測。deploy token の権限で、存在の確認が 403 になると、自動のプロビジョニングを飛ばす。`provision-bindings.ts`)。最初の app が `database_id` を消した最初の配信で確かめる。
