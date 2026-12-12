# ADR-1921 — CI の Nix のビルド成果物を、R2 に置いた署名つきの binary cache で run と job をまたいで共有する

- Status: Accepted
- Date: 2026-12-12
- Issue: #1690(CI 高速化の傘。根の子 #1691 の「再利用の方式を決める」C1)
- Amends: ADR-0024(Consequences の「自前の binary cache の要否は決めない」のうち、CI の部分に対応する。機体への配布は対象外)

## Context

2026-12-11 の再測定(#1690)では、PR の CI におけるクリティカルパスの最大の要因は、ビルド生成物が run や job をまたいで共有されないことだった。

- Renovate の PR(run 48208725968)は `config/mise/config.toml` のみを変更したが、Build vega は `dotfiles-tools-deps`(約 305 秒)と `dotfiles-tools`(約 143 秒)を再ビルドしていた。PR ではキャッシュを保存せず、main の古いキャッシュを前方一致で復元する。その時点の Cargo のマニフェストが異なれば、依存の derivation のキャッシュは外れる。
- `Rust workspace` の job には Nix のキャッシュがない。そのため clippy は毎回、依存関係からビルドし直す。
- system-manager と userborn は cache.nixos.org に存在しない。そのため、各 host で約 200 秒かけて再ビルドしていた。
- `nix-community/cache-nix-action` は Nix の DB を SQL でマージする。2026-12-10 に nix-installer v3.25.0 で DB のカラムが追加されたことで、キャッシュがヒットした run がすべて失敗した(#1913・#1917、上流の nix-community/cache-nix-action#372)。保存は 1 GiB への GC 後に行われるため、ヒットした run でも 2〜3 GiB を再取得する。
- GitHub Actions のキャッシュは上限の 10 GB に達していた(10.53 GB)。

候補の比較は計画(#1690 に反映)で行った。個人アカウントでは、GitHub の大型ランナー、Blacksmith、Depot、merge queue は使えない(各ドキュメント、2026-12-12 取得)。Namespace の 16 vCPU を本命とした草案は、独立した敵対的レビューで却下した。CPU を増やしても、キャッシュが古い問題と `headless_chrome` の直列処理の遅れは解消しないためである。

## Decision

1. **Nix 組み込みの S3 binary cache store を Cloudflare R2 に置く。** サーバーは置かない。読み取りは substituter(`s3://<bucket>?endpoint=<R2>&region=auto&profile=nix-cache`)で、書き込みは `nix copy --to` で行う(Nix reference manual "S3 Binary Cache Store"、https://nix.dev/manual/nix/latest/store/types/s3-binary-cache-store、2026-12-12 取得)。
2. **書き込むのは main への push の run だけとする。** 書き込み用の R2 トークンと署名の秘密鍵は、environment `nix-cache-write` の secret に置く。この environment にデプロイできるブランチは `main` だけである。PR の run(同一リポジトリのブランチの Renovate やエージェントを含む)は environment を使わないため、鍵を取得できない。したがって、PR がキャッシュを汚す状態は権限上発生しない。
3. **読み取るのはすべての Nix の job とする。** 読み取り用のトークンはリポジトリの secret に置く。substitution(キャッシュからの取得)は root の nix-daemon が行うため、root の `~/.aws/credentials` に `nix-cache` という profile で配置する。
4. **送るのは、各 job が名前で指定した成果物の closure(参照先を含む)。** build-host は activationPackage・systemConfigs・release の依存・herdr を、rust の job は check の依存・clippy・fmt を、spec の job は検査の結果を送る。Nix の binary cache は、参照先がキャッシュにない path を受け付けない。そのため、初版の「その runner が作った path(`ultimate`)だけを `--no-recursive` で送る」形は、main の最初の run(48927922316)で `cannot add … because the reference … is not valid` になった。closure ごと送るため cache.nixos.org にある path も送るが、2 回目からは、キャッシュに既にある path を `nix copy` がスキップする。unfree の再パッケージ(`bws`・Chrome など)も送るが、バケットは非公開(読み取りにトークンが必要)なため、再配布には当たらない(#205 の制約)。
5. **値の置き場(ADR-0034)。** バケット名と endpoint(アカウント ID を含む)は、リポジトリの secret に置き、ソースには書かない。variable にしないのは、Nix が置き換えや送信のログに store の URL を出力するからである。variable は公開ログで伏せられないが、secret は伏せられる。署名の公開鍵は variable に置く(公開してよい値だが、鍵を入れ替えるときにソースを変えずに済むため)。
6. **退路。** 設定(variable・secret)がないときは、両方の action が何もせずに終了する。substituter が失敗したとき(5xx・タイムアウト・AccessDenied、ライフサイクル規則で narinfo だけが残った path)も、`fallback = true` により Nix がソースからのビルドへフォールバックする。Nix の既定値は `fallback = false` であり、そのままでは失敗する。送信の失敗は警告にとどめ、main の CI を失敗させない。いずれの場合も、遅くなるだけで処理自体は失敗しない。導通は setup の直後に client から `nix store info` で確認し、届かなければ警告を出す。
7. **`cache-nix-action` は、R2 から取得できることを確認してから外す。** PR の run からは R2 に書き込めないため、R2 から実際に取得できるかは、main への push でキャッシュを満たした後の PR の run で初めて確認できる。2026-12-12 に、main の run 48934227464 が R2 に送信した(Build vega は 1,514 path)。`cache-nix-action` とその GC root の action を外す PR の run で、R2 から取得できることを確認してから外す(#1913・#1917 の回避と、上流の nix-community/cache-nix-action#372 の待ちも、ここで不要になった)。

## Alternatives considered

- **Cachix の private キャッシュ**: 同じ用途のマネージドサービスである(署名付きの substituter、main のみ書き込み)。価格は「問い合わせ」で未確認だった。R2 は Nix の組み込み機能だけで済み、ストレージは $0.015/GB・月、転送量は無料である(Cloudflare R2 pricing、取得 2026-12-12)。
- **Attic**: 本家のドキュメントに「まだ初期の試作」とある。感触で外した。
- **FlakeHub Cache**: 有料プランでのみ利用可能。個人アカウントで利用できるかと価格は未確認。
- **Magic Nix Cache**: GitHub の非公開キャッシュ API を解析したものであり、いつ壊れてもおかしくないと公式記事に記載がある。
- **Actions キャッシュの上限を引き上げる(課金)**: 再取得は減るが、run や job をまたいで共有されない点と、DB マージの脆さは残る。
- **Namespace などの永続ディスクを持つ runner**: フェーズ 5 の計測で、CPU バウンドであると判明したときの条件付き候補として残す。

## Consequences

- main への push 後、PR の run は変更のない derivation(依存・system-manager・herdr・bws など)を R2 から取得する。最初の 1 回は、main への push でキャッシュを満たした後に有効となる。
- R2 のストレージ容量は、ライフサイクルルール(30 日を経過したオブジェクトの削除)で上限を設ける。ルールの設定は Cloudflare の管理画面で行う手動作業である。
- `戻せない: 外部契約 — Cloudflare R2 の課金`(見込みは月 $1 前後)。
- 機体(`hms`・`hms-follow`)から R2 を読み出す構成は、ここでは決めない。秘密情報の配布(ADR-0034)が関わる、別の判断である。

## 執行点

- `.github/actions/nix-binary-cache/action.yml`
- `.github/actions/nix-binary-cache-push/action.yml`
- `.github/workflows/ci.yml`
- `.github/workflows/darwin-build.yml`
