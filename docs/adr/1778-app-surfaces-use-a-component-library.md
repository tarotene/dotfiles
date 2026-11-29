# ADR-1778 — app の面は、既製の部品ライブラリ(Mantine)を npm で入れて使い、選び方の表に `package` の行を足す

- Status: Accepted
- Date: 2026-11-30
- Issue: No-Issue(ADR-1703・ADR-1687・ADR-1685 の、app 面に関する改定。非公開の検討記録で下した裁定のうち、公開可能な規則と測定事実のみを記載)
- Amends: ADR-1703 D1・D3(部品選定の順序、および React 面は作らない方針)、ADR-1687 D1(CSS のみで構成する部品)、ADR-1685 D1(npm を使わない面が多い前提)

## Context

ADR-1703 は部品と振る舞いを「ブラウザ標準 → 共有の部品(`config/web/`) → 外部ライブラリ」の順に選定し、React 面は作らない(必要になった時点で再訪する、D3)とした。ADR-1687 D1 は部品を CSS のみとした。ADR-1685 D1 は、npm を使わない面が多いことを配信方法(pin 型)の前提とした。

2026-11-30 に、本人は、標準装備(フォームの検証・ダイアログ・表・キー操作・a11y など)が揃うまでの距離が遠いことを理由に、操作のある面(app の面)は、既製のフレームワークとライブラリを既定にすると裁定した(非公開の検討記録)。同日、部品ライブラリの候補を、同じ 3 つの課題(判断の表・フォーム・モーダル)で実測し、Mantine を選定した。この ADR は、その結果のうち、このリポジトリの表・検査・運用文書に関わる部分を記録する。

読んだ事実(2026-11-30。Firefox 157.0。Mantine 9.8.3、React Aria Components 1.22.1、Web Awesome 3.15.0。測定の記録は非公開):

- 標準装備: フォームの検証・ダイアログ・表・キー操作・日付が揃うのは Mantine だけである(日付は別 package)。React Aria Components はキー操作の登録用コンポーネントが無く、スタイルを持たない(同じ課題でスタイルの CSS を 70 行記述した)。Web Awesome は表・日付・検証規則が無い。
- CSP: クライアント描画のみの場合、3 つとも nonce 付きの `style-src` で、3 つの課題が違反 0 件で動作する。Mantine は nonce を 2 か所(`MantineProvider` の `getStyleNonce` と、グローバルの `__webpack_nonce__`)に渡す必要があり、2 つ目を渡さないとモーダルを開くたびに違反が発生する。
- サーバー描画: 既定のサーバー描画は HTML に `style` 属性を出力する(Mantine 21 件、React Aria Components 12 件)。nonce のみの `style-src` では、この属性がブロックされる。ページを `ssr = false`(ブラウザ描画)にすると、サーバーの HTML に `style` 属性は出力されず、nonce のみで違反 0 件、見た目の差異(計算後スタイルの差)0 件であった(Void 1.12.2 上のローカル workerd)。
- npm 依存関係の正本: npm のロックファイル(`package-lock.json`)の `integrity`(`sha512-…`)である。同梱するファイルは存在しないため、ADR-1703 の `external` の行(同梱ファイルの `sha256`)の形式では記述できない。
- 未実測: Chrome・Safari・スマートフォン、スクリーンリーダー、Mantine の別 package(`@mantine/dates`・`@mantine/notifications`)の nonce と CSP の挙動、Cloudflare 上の Worker、ISR のキャッシュと応答ごとの nonce の両立、Mantine の `use-hotkeys` がボタンの Enter・Space を奪わないこと(要件 C12)。

## Decision

### D1: 選び方の表に `way = "package"` を足す。`package`・`pin`・`integrity` を必須にして、npm の依存を、ロックファイルの値で pin する

`package` は npm のパッケージ名(`name` か `@scope/name`)。`pin` は完全な版(`MAJOR.MINOR.PATCH` の 3 つの数値のみ。範囲・タグ・プレリリースは書けない)。`integrity` は、ロックファイルの `sha512-` と、88 文字の base64(末尾は `==`)。同梱するファイルの `sha256` を pin する `external` の行は、そのまま残す。ビルドに同梱して、自分のサイトから配信する(第三者から読み込まない。ADR-1677 D6 は変えない)。

先行例: `docs/adr/1703-web-selection-order.md` D1 と `crates/repo-structure-check/src/web_selection.rs`(`external` の行は `pin` と `sha256`。閉じた語彙と、`way` ごとのキーの表) (取得 2026-11-30)
差分: 異なる — `external` は、同梱するファイルの内容を pin する。npm の依存の正本は、ロックファイルの `integrity`(sha512)で、同梱するファイルは無い。別の `way` にして、`way` ごとに必須のキーが固定される型を保つ。
軸: 表現不可能 — pin 固定 > 浮動。範囲指定の版(`^9.8.3`)と、形式の異なる `integrity` は書けない。
本命: 新しい `way = "package"`。
対抗馬: 既存の `external` に、`integrity` を任意のキーとして足す。「どちらも無い」「両方ある」の組み合わせを別の検査で防ぐ必要が生じ、`way` ごとに必須のキーが決まる型が崩れる。
外した候補: npm の tarball の `sha256` を自前で計算して、`external` の `sha256` に書く。ロックファイルの値(sha512)と別の複製を持つことになり、ずれが生じうる(複写 + 同期)。
既存手段: 拡張 — `web_selection.rs` の `keys_of`(`way` ごとのキーの表)。

### D2: 同じ `package` の行は、同じ `pin` と `integrity` を持つ

1 つのパッケージが複数の作業行(たとえばダイアログと表)に現れても、版と `integrity` は表の中で 1 つに決まる。食い違う行は書けない。

先行例: `crates/repo-structure-check/src/web_selection.rs` の `shared` 行における `files` の実在検査(別のファイルとの参照整合) (取得 2026-11-30)
差分: 一致 — 同じ型で、検査を 1 つ足す(今回は表の中の整合)。
軸: 表現不可能 — 単一正本 > 複写 + 同期。

### D3: app の面は、表の `app-` で始まる行(`package`)を、同じ作業の `platform`・`shared` の行より先に引く。React の面は作らない、は、app の面では取り下げる

ADR-1703 D1 の順序(ブラウザ標準 → 共有 → 外部)は、app でない面(閲覧面・文書・Artifact)ではそのまま残す。app の面は、標準装備を既製ライブラリが担う(D1 の `package` の行)。ADR-1703 D3 の再訪の条件(公開ページで実際に動く React の面ができた時)は、app の面を React と既製ライブラリで作る裁定により満たされたとみなし、D3 を app の面では取り下げる。ADR-1687 D1(部品は CSS だけ)は、app の面の部品には当てはまらない(部品はライブラリが担う)。`config/web/components.css` と `behavior.js` は、app でない面の部品として残る。ADR-1685 D1 の 「npm を使わない面が多い」 は、app でない面の前提として残り、app の面はロックファイルの `integrity` で pin する(D1)。

先行例: `docs/adr/1703-web-selection-order.md` D1・D3(取得 2026-11-30)
差分: 異なる — D1 の順序を、app の面では逆にする(既製ライブラリを優先)。標準装備を自前で揃えるまでの距離が本人の主訴であり、app の面に絞る。
軸: 還元 — 標準装備を担う仕事を既製ライブラリがより広く担う面では、自前の共有部品(`behavior.js` など)をその面に持ち込まない。

### D4: app の面の CSP は、nonce つきの `style-src` で、ページは `ssr = false`。nonce は面の Worker のミドルウェアで、応答ごとに作る

`style-src 'self' 'nonce-…'` にする。nonce は応答ごとにミドルウェアで生成し、ライブラリへ渡す(Mantine は 2 か所に同じ値を渡す)。サーバー描画のページは `style` 属性を HTML に出力し、nonce では許可できないため、`style-src-attr 'unsafe-inline'` が必要となる。そのため、app の面は `ssr = false` を既定とし、サーバー描画は例外として扱う。ADR-1677 D6(第三者の配信元から読み込まない)は変えない。運用の規定は `docs/agents/personal-web-app.md` に書く(機械的な検査は設けない)。

先行例: `docs/agents/personal-web-app.md` の「画面の作り方」の 1(CSP `style-src 'self'` の下の書き方) (取得 2026-11-30)
差分: 異なる — 1 は、手書きの面の規則(`.style`・`setAttribute("style"` を静的試験で禁じる)。app の面は、ライブラリが CSSOM から `style` を設定するので禁じない。向きの違う規則を、面の種類で分けて書く。
軸: 検出のみ — 運用文書の規則で、機械の検査は置かない。

## Alternatives considered

- D1: 既存の `external` に `integrity` を任意で足す案を外した(上の対抗馬)。ロックファイルでなく、自前の `sha256` を使う案も外した(上の外した候補)。
- D3: app の面も、従来の順序(ブラウザ標準 → 共有 → 外部)のままにする案を外した。標準装備(検証・ダイアログ・表・キー操作)を共有部品として自前で揃えるまでの距離が、主訴だったため。
- D4: 全面に `style-src-attr 'unsafe-inline'` を足して、サーバー描画を既定にする案を外した。許可を広げて、止められる属性を許す側に倒す。`ssr = false` で、その属性を出さない構成のほうが、表現不可能性の軸で上である。

## Consequences

- app の面を作る人(と Claude)は、手書きの前に、表の `app-` で始まる行を引く。表に無い作業(ショートカットキーなど)は、行を足して裁定を残す。ショートカットキー(`use-hotkeys`)は、要件 C12(ボタンの Enter・Space を奪わない)を測っていないので、行を置かず、`shortcut-keys` の行(`keyguard`)のままにする(未確認)。
- `@mantine/dates`・`@mantine/notifications` は、nonce と CSP を測るまで使わない(未確認)。
- 表の `integrity` は、面のリポジトリのロックファイルの値と同じでなければならない。この表と面のロックファイルの照合は、この ADR の範囲外(未実装、意図あり)。
- Cloudflare 上の Worker での配信と、ISR のキャッシュおよび応答ごとの nonce の両立(同じ HTML をキャッシュから返すなら、nonce が使い回される)は、測っていない。結果が出たとき、この ADR の Amendment で扱う。

## 執行点

- `crates/repo-structure-check/src/web_selection.rs`
- `crates/repo-structure-check/tests/tree.rs`
- `config/web/selection.toml`

## Verification

- `cargo test -p repo-structure-check`: `web_selection` のテストが 18 件通る。新しい `package` の行の検査(名前・完全な版・`integrity` の形式・必須のキー・`sha256` や `files` を書けないこと・同じ package の食い違い)と、実物の表が通ること(`the_real_table_passes`)を含む。`tests/tree.rs` の番兵は、実物の表の `package` の行(`app-dialog`)が読まれていることを確かめる。
- `config/web/selection.toml` の `integrity` を、ロックファイルの値と文字列として照合した(`@mantine/core`・`@mantine/form`。取得 2026-11-30)。
