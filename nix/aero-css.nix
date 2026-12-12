# Aero TUI の CSS を、正本の Tailwind の設定の複写(vendor/design/web/aero.tailwind.config.cjs)から生成する。
#
# 1 枚だけの HTML の面(裁定ページ・プランの表示など)は、サイトの build を持たないので、
# 生成した CSS をリポジトリにコミットして使う。ここは、その生成と、コミットした生成物が
# 設定から作り直したものと一致することの検査を持つ(決定は docs/adr/ の「見た目の世界を
# Aero TUI の 1 つにする」)。
#
# - `generated`: 生成物だけを、リポジトリと同じ相対パスに持つ derivation
#   (`nix build .#aero-css`。手元への写し方は docs/agents/aero-css.md)。
# - `check`: コミットした生成物と `generated` の差がないことの検査
#   (`nix build .#checks.x86_64-linux.aero-css`。CI の `Aero CSS` ジョブが回す)。
#
# 面の一覧は nix/aero-surfaces.toml。面を足すときは、そこに 1 項目足す(ここは変えない)。
# Tailwind の CLI は、flake が固定した nixpkgs の `tailwindcss_4`(単体のバイナリ。node は要らない)。
# 版が変わると出力が変わり得るので、flake の更新の PR では、この検査が生成し直しを求める。
{ pkgs, lib }:
let
  root = ../.;
  # 正本の複写(design-pin.toml が固定する)。設定と、埋め込む書体。
  design = "vendor/design/web";
  manifest = builtins.fromTOML (builtins.readFile (root + "/nix/aero-surfaces.toml"));
  surfaces = manifest.surface;

  # 書体の CSS は、build の中だけで作る(面の入力が `@import` して、面の生成物に入る。コミットしない)。
  fontsCss = "${design}/fonts.css";
  outputs = map (s: s.output) surfaces;

  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions (
      [
        (root + "/${design}/fonts")
        (root + "/${design}/aero.tailwind.config.cjs")
      ]
      ++ lib.concatMap (
        s:
        [
          (root + "/${s.input}")
          # 生成物は、最初の生成の前には無い。
          (lib.fileset.maybeMissing (root + "/${s.output}"))
        ]
        ++ map (p: root + "/${p}") s.sources
      ) surfaces
    );
  };

  # 書体 1 つ分の @font-face。woff2 を base64 にして、CSS の中に持つ
  # (1 枚だけの HTML はファイルを添えられない。CSP は `font-src data:`)。
  face = family: weight: file: ''
    printf '@font-face{font-family:"%s";font-style:normal;font-weight:%s;font-display:swap;src:url(data:font/woff2;base64,%s) format("woff2")}\n' \
      ${lib.escapeShellArg family} ${lib.escapeShellArg weight} "$(base64 -w0 ${design}/fonts/${file})"
  '';

  generated =
    pkgs.runCommand "aero-css"
      {
        nativeBuildInputs = [ pkgs.tailwindcss_4 ];
      }
      ''
        cp -r ${src} work
        chmod -R u+w work
        cd work
        export HOME="$TMPDIR"

        # 書体。欧文 2 種は埋め込み、和文は端末の書体を「Noto Sans JP」の名前で引く
        # (設定の書体名を変えずに、端末にある和文の書体へ落とす)。
        {
          ${face "Space Grotesk" "300 700" "space-grotesk-latin-wght-normal.woff2"}
          ${face "IBM Plex Mono" "400" "ibm-plex-mono-latin-400-normal.woff2"}
          ${face "IBM Plex Mono" "500" "ibm-plex-mono-latin-500-normal.woff2"}
          cat ${design}/fonts/local-japanese.css
        } > ${fontsCss}

        ${lib.concatMapStrings (s: ''
          mkdir -p "$out/$(dirname ${lib.escapeShellArg s.output})"
          tailwindcss --input ${lib.escapeShellArg s.input} --output "$out/"${lib.escapeShellArg s.output} ${
            # 既定は、詰めて出す。`minify = false` の面は、規則を 1 行ずつ出す(テストが CSS を文字で読む面)。
            lib.optionalString (s.minify or true) "--minify"
          }
        '') surfaces}
      '';

  check = pkgs.runCommand "aero-css-check" { } ''
    cd ${src}
    fail=0
    for f in ${lib.escapeShellArgs outputs}; do
      if [ ! -f "$f" ]; then
        echo "aero-css: 生成物がコミットされていない: $f" >&2
        fail=1
      elif ! diff -q "$f" "${generated}/$f" >/dev/null; then
        echo "aero-css: 生成物が、設定から作り直したものと違う: $f" >&2
        fail=1
      fi
    done
    if [ "$fail" -ne 0 ]; then
      echo "aero-css: 生成し直す手順は docs/agents/aero-css.md(nix build .#aero-css のあと、生成物を写す)" >&2
      exit 1
    fi
    touch $out
  '';
in
{
  inherit generated check;
}
