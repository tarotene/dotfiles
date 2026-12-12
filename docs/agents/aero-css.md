# aero-css — 1 枚だけの HTML の面に Aero TUI を載せる

面が参照する Aero TUI の値は、Tailwind の設定にある。設定の正本は非公開のデザインシステムのリポジトリが持ち(ADR-1925)、このリポジトリは、その複写 `vendor/design/web/aero.tailwind.config.cjs` を `design-pin.toml` で固定して使う。複写は手で編集しない。

サイトのビルドを持つ面は、そのビルドで Tailwind を実行する。HTML 1 枚のみの面(裁定ページ、プランの表示、Artifact の雛形)はビルドを持たないため、ここで CSS を生成し、その生成物をコミットして使う。

## 置いてあるもの

| パス | 役割 |
|---|---|
| `nix/aero-surfaces.toml` | CSS を生成する面の一覧 |
| `nix/aero-css.nix` | 生成と、生成物が設定と一致することの検査 |
| `vendor/design/web/aero.tailwind.config.cjs` | 正本の設定の複写 |
| `vendor/design/web/fonts/` | 埋め込む欧文の書体(Space Grotesk、IBM Plex Mono)と、和文を端末の書体へ落とす `local-japanese.css` の複写 |
| `vendor/design/web/specimen.html` | 見本ページの複写(入力 `specimen.input.css`、生成物 `specimen.css`)。色・文字・部品の見本と、面を作るときの手本を兼ねる。見本の CSS は、正本のリポジトリが生成する |

## 面を足す

1. 面の入力 CSS を書く。`vendor/design/web/specimen.input.css` の先頭 4 行を複製し、`@import` と `@config` のパスを `vendor/design/web/` の `fonts.css` と `aero.tailwind.config.cjs` に向け、`@source` をその面のマークアップに向ける。面の中で繰り返す組み合わせは、その入力の `@layer components` に名前を付けて定義する。面をまたいで共有はしない。
2. `nix/aero-surfaces.toml` に 1 項目追加する(`input`・`output`・`sources`)。
3. 生成する(後述)。
4. 面の HTML に生成物を埋め込む(`<style>` に入れるか、同じ場所から `<link>` で読み込む)。

## 生成し直す

入力、マークアップ、設定の複写、書体、Tailwind のバージョン(flake の更新)のいずれかを変更したときは、再生成する。

```
nix build .#aero-css --print-out-paths
cp -r --no-preserve=mode <出力されたパス>/. .
```

1 行目は生成物のみを、リポジトリと同じ相対パスに出力する。2 行目で、リポジトリのルートへコピーする。新しい面を追加したときは、先に `git add -N <入力とマークアップ>` を実行する(flake は Git の追跡対象ファイルのみを参照するため)。

検査は `nix build .#checks.x86_64-linux.aero-css` で行う。コミット済みの生成物が再生成したものと 1 バイトでも異なれば失敗する。CI の `Aero CSS` ジョブも同じコマンドを実行する。

## 正本が変わったとき

1. 手元の正本の checkout を最新にする。
2. `bash .github/actions/design-pin/check.sh sync --source-dir <正本の checkout のルート>` で、複写と `design-pin.toml` を更新する。
3. 上の 「生成し直す」 で、面の CSS を再生成する。
4. `cargo test -p repo-structure-check` と `nix build .#checks.x86_64-linux.aero-css` を通してコミットする。

## 書体

- 欧文の 2 種は、woff2 を base64 にして CSS の中に持つ。1 枚だけの HTML はファイルを添えられず、手元のウィンドウの CSP は `font-src data:` である。書体の CSS(`vendor/design/web/fonts.css`)は、生成の途中にだけ作成する(コミットしない)。
- 和文(Noto Sans JP)は、ファイルを配信しない。`vendor/design/web/fonts/local-japanese.css` が、端末にある和文フォントを 「Noto Sans JP」 の名前で参照する。設定のフォント名は変えない。
- サードパーティの配信元からは何も読み込まない。

## 明暗

設定は `darkMode: 'class'` である。画面は、描画の前に `<html>` へ `dark` を付与する小さなスクリプトを持つ(ユーザーの選択があればそれを、なければ OS の設定を使う。`vendor/design/web/specimen.js`)。ダークモードのカードはフラットにする(ぼかしも影も持たない)。印刷時もフラットにする。
