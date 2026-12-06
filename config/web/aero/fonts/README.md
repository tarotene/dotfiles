# config/web/aero/fonts — Aero TUI の欧文の書体

Fontsource(<https://fontsource.org/>)の npm 配布物から、Latin の woff2 だけを取り出したもの(取得: 2026-12-06)。`nix/aero-css.nix` が base64 化して面の CSS に埋め込む。

| ファイル | 出所 | sha256 |
|---|---|---|
| `space-grotesk-latin-wght-normal.woff2` | `@fontsource-variable/space-grotesk` 5.3.0 の `files/` | `0640890476fc1198ab4de571fb658de443c4d85b66466ec09534a8737ab1ce9d` |
| `ibm-plex-mono-latin-400-normal.woff2` | `@fontsource/ibm-plex-mono` 5.3.0 の `files/` | `08949f728dc52d528e69b1667d15c89a5686a4ee9a296ff90983985f99c380f7` |
| `ibm-plex-mono-latin-500-normal.woff2` | 同上 | `01d285447409c8a588692162439a038b8cbd7871309ee20267b0d2d91c6e8e22` |

どちらの書体も SIL Open Font License 1.1 で配布されている。ライセンスの全文は `licenses/space-grotesk.OFL` と `licenses/ibm-plex-mono.OFL`(各配布物の `LICENSE`)にある。

和文書体のファイルは置かない。`local-japanese.css` が端末にある書体を参照する。
