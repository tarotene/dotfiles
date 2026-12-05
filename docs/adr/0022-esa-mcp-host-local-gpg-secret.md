# ADR-0022 — esa MCP トークンをホストローカル GPG ファイル + 専用 launcher で供給する

- Status: Accepted
- Date: 2026-09-19
- Issue: No-Issue(grill-me セッション中に発見・裁定)
- Amends: ADR-0010 の「消費者不在と判明したチャネルは復活させない」判断の
  初適用例(ADR-0010 本文は immutable のまま、関係だけをここに記録する)。
  `~/.claude.json` への登録は `home/modules/claude-mcp-servers.nix`
  (`dotfiles.claude.mcpServers` の「口」)を消費する最初の実例でもある。

## Context

esa.io MCP サーバは `~/.claude.json` に既にグローバル登録されていたが、
そのディレクトリ内で direnv を通したセッション以外では常に Unauthorized
だった。実際の供給元は別の private リポジトリ(SOPS 暗号化トークン 1 個・
direnv ローダー・プロジェクトスコープの `.mcp.json` だけを持つ「シークレット
1 個のための器」)で、`env.ESA_ACCESS_TOKEN = "${ESA_ACCESS_TOKEN}"` という
記法が使われていた。

**訂正(初稿の誤り)**: 初稿では「`${VAR}` 記法は Claude Code の MCP 起動
プロセスでは展開されない」と断定していたが、これは誤り。Claude Code 公式
ドキュメント(<https://code.claude.com/docs/en/mcp>、2026-09-19 取得)は
`~/.claude.json` / `.mcp.json` いずれの `env` でも、セッション起動時の
シェル/プロセス環境変数で `${VAR}` を展開すると明記している。実際の原因は
単純で、`ESA_ACCESS_TOKEN` という環境変数自体が、供給元だったそのディレクトリ
の direnv セッションの外では一度も export されていなかっただけだった。

この訂正は解決策の骨格を変えない: `ESA_ACCESS_TOKEN` をどのセッションでも
展開可能にするには、ログインシェル起動時に毎回この変数を復号・export する
必要がある。これは ADR-0010 が明示的に退役させたパターン(シェル起動時の
GPG PIN プロンプト・全プロセスへの秘密展開)そのものであり、採用しない。

sops を利用するローカルプロジェクトはその private リポジトリが唯一で、
`home/modules/packages.nix` が sops パッケージを残していた理由の実体もこれ
だった。ADR-0010 は Consequences に「新しいシークレットが必要になったら、
供給チャネルはそのとき都度選び直す(自動ロードを安易に復活させない)」と
残しており、本 ADR はその最初の適用例になる。

private リポジトリの実名・team 名・トークン値は本 ADR にも他のリポジトリ内
ドキュメントにも書かない(public repo。この既存 private リポジトリ自体は
本 ADR の Decision 5 に従い archive する)。

**時系列の注記**: 本 ADR の作業ブランチを切った後、`home/modules/
claude-mcp-servers.nix`(`~/.claude.json` の `.mcpServers` を宣言的に足す
汎用の「口」、`dotfiles.claude.mcpServers` extensible option)が別ブランチで
先に merge された。この機構は本 ADR が最初に書かれた時点では存在せず、後から
riベース時に発見して採用した — Decision 3 はこの機構の消費で置き換えている。

## Decision

1. **トークンはホストローカル**に置く: `~/.config/esa/token.gpg`
   (`gpg --encrypt --recipient <personal identity の master fingerprint>`、
   退役する旧 private リポジトリの `.sops.yaml` の recipient 規約を踏襲)。
   git 管理外。
2. **esa 専用の launcher**(`scripts/esa-mcp-launcher` →
   `~/.local/libexec/esa-mcp-launcher`)が MCP サーバ起動時にトークンファイルを
   復号し、`ESA_ACCESS_TOKEN` として `exec npx -y @esaio/esa-mcp-server` する。
   `${VAR}` 展開は使わない(Context の訂正どおり展開自体は機能するが、その
   ためには変数をどこかで export し続ける必要があり、それが ADR-0010 の
   退役パターンに戻ってしまうため)。汎用 secret ラッパーにはしない — env
   トークン依存の MCP サーバは esa だけで、抽象化する 2 件目の消費者がいない。
3. **`~/.claude.json` の `mcpServers.esa`** は `home/modules/
   claude-mcp-servers.nix` が公開する `dotfiles.claude.mcpServers` に
   populate するだけでよい。冪等 jq merge の仕組み自体はそちらが一元的に
   持つため、`home/modules/esa.nix` は launcher の配備と値の populate だけを
   持つ(独自の activation スクリプトは書かない)。
4. **esa.nix は personal identity 層にのみ import する**(common.nix ではない)。
   トークンの gpg 宛先が personal の master fingerprint である以上、GnuPG は
   company ホストの YubiKey では復号できない([E] サブ鍵解決、ADR-0003
   Amendment)。common.nix に置くと company ホストに「毎セッション必ず起動
   失敗する MCP 登録」だけが残る。
5. **旧 private リポジトリは archive し、ローカル checkout は削除**する。
   移行時に esa 側でトークンを再発行し旧トークンを失効する(archive 履歴に
   残るトークンをすべて無効化するため)。
6. **`home/modules/packages.nix` の `sops` パッケージを削除**する
   (ADR-0010 と同じ判断基準: 消費者不在の経路は残さない。唯一の消費者
   だったそのリポジトリの archive でこの条件が満たされる)。
   > **[本 ADR の Amendment(#451)により撤回]** 「唯一の消費者」という前提が
   > 誤りで、リポジトリ外に現役の SOPS 消費者があった。`sops` は
   > `home/modules/packages.nix` に戻した。この決定が書かれた時点の判断として残す。

## Alternatives considered

- **`${ESA_ACCESS_TOKEN}` 展開 + ログインシェル起動時に復号・export**:
  Context の訂正どおり `${VAR}` 展開自体は機能するが、変数をどのセッション
  でも見えるようにするには shell 起動のたびに GPG 復号が要る。ADR-0010 が
  明示的に退役させた形(シェル起動時の GPG PIN プロンプト・全プロセスへの
  秘密展開)そのものであり、棄却。
- **SOPS ランタイムローダーの復活**: 同じく ADR-0010 が明示的に退役させた
  機構の再導入になる。棄却。
- **旧 private リポジトリの `.mcp.json` + direnv を継続利用**: そのディレクトリ
  内のセッションでしか esa MCP が動かない現状そのものであり、「全セッションで
  動くようにする」という到達目標と矛盾する。棄却。
- **平文トークンファイル**: at-rest 保護が無い。ADR-0010 が FALCON_CID を
  SOPS ではなく対話プロンプトに倒した理由(そもそも自動ロードしない)とは
  逆に、ここは自動ロードが要件なので at-rest 暗号化を外す理由がない。棄却。
- **汎用 secret ラッパー**: 現時点で env トークンを要求する MCP サーバは
  esa 1 件のみ。抽象化する消費者がいない YAGNI。棄却(将来 2 件目が現れたら
  再検討)。
- **`home/modules/claude-mcp-servers.nix` を使わず独自の jq merge を書く**:
  本 ADR の初回実装はこれだった(当時この機構が存在しなかったため)。後から
  同機構が merge されたと分かった時点で、重複する activation スクリプトを
  2 本 `~/.claude.json` に書き込ませる状態を避けるため、独自実装を捨てて
  共通の「口」へ乗り換えた。
- **esa 公式のリモート MCP サーバー(`https://mcp.esa.io/`、OAuth 2.1、β
  公開)への切り替え**: レビュー中に指摘され一次情報で調査した(取得日
  2026-09-19)。esa 公式ドキュメント(<https://docs.esa.io/posts/582>)は
  「Claude Desktop から連携することで、Claude Code で利用可能です。
  Claude Code から連携は今後対応予定です」と明記しており、このリポジトリの
  実際の利用クライアント(Claude Code CLI)からの直接接続は esa 自身が
  未対応と述べている。リモート MCP サーバー自体も
  「本機能は現在ベータ(β)版です。仕様は予告なく変更される場合があります」
  (<https://docs.esa.io/posts/584>)と明記されたベータ機能。加えて Claude
  Code の OAuth トークン保管は、このリポジトリの主要ホスト(Linux)で
  ADR-0003 の YubiKey ルート secrets モデルと同水準の保護を持つか
  ドキュメントから確認できなかった(<https://code.claude.com/docs/en/mcp>
  は「client secret はキーチェーン(macOS)または credentials file に保管」
  としか書いておらず、Linux での暗号化・ハードウェア連動の有無が不明)。
  以上 3 点(vendor 未対応・ベータ依存・保護水準不明)により今は見送り、
  棄却。再検討条件は tarotene/dotfiles#247 に追跡する。

## Consequences

- esa MCP は YubiKey 挿入が前提になる。カード不在時は launcher が明確な
  診断(トークンファイル欠如/復号失敗いずれの原因かを区別)を出して起動
  失敗する。
  > **[ADR-0003 Amendment 4(#252)により部分的に superseded]** [E] サブ鍵が
  > on-disk per-machine 化されたことで、日常運用でのカード挿入は不要になった
  > (カード上の元 [E] は disaster-recovery 用途として残置)。この行が書かれた
  > 時点の設計上の前提だった事実として残す。
- ログイン後、esa MCP を最初に起動したときにカード PIN の pinentry が
  1 回出る(以後は gpg-agent がキャッシュ)。sign-prewarm(on-disk [S] 鍵の
  パスフレーズを前倒しする別機構)はこの PIN を温めないが、発火点が
  セッション開始 = 画面を見ている瞬間である点は同じ設計思想を共有する。
  > **[ADR-0003 Amendment 4(#252)により superseded]** sign-prewarm は [E] も
  > 対象に拡張された(独立したキャッシュエントリのため個別に温める)。「カード
  > PIN」は「on-disk [E] のパスフレーズ」に置き換わった。
- company ホストには esa MCP を配らない(company-pop-old / company-pop-new
  は esa.nix を import しない)。
- `sops` パッケージの削除により、他にリポジトリ外の SOPS 消費者が現れた
  場合は `home/modules/packages.nix` へ 1 行戻すだけで復活できる。
- `docs/claude/claude-mcp-servers.md` の esa 例示(populate 前の想定コード)は
  本 ADR の実装が実例に置き換える。

## Verification

- `nix fmt` / `nix flake check`(全ホストの活性化パッケージが評価される —
  esa.nix は personal-pop / altair 経由でのみ評価に含まれる)。
- `shellcheck scripts/esa-mcp-launcher` がクリーン、
  `./scripts/esa-mcp-launcher --selftest` が gpg/npx をスタブして
  5 ケース(トークン欠如・復号失敗・空トークン・npx 不在・token handoff)を
  ネットワークなしで検査し OK になること。
- `hms .` を実際に適用し、`~/.claude.json` の `mcpServers.esa` が launcher
  パスへ書き換わること、トークン未配置状態で launcher が意図どおり
  診断つきで fail-closed することを実機確認済み。
- 実機での secrets 配置手順は `docs/setup.md` の「esa MCP token」節を参照。

## Amendment (2026-09-24 — Decision 6 の前提訂正: リポジトリ外に現役の SOPS 消費者がある, #451)

Decision 6 は「`sops` の消費者は archive した旧 private リポジトリ 1 件だけ」
という前提で `sops` パッケージを削除した。この前提は誤りだった。このリポジトリの
外に、現役の private な消費者がある。`.sops.yaml` の creation_rule 群・
スクリプト・skill から `sops` を直接呼んでおり、削除後はそのリポジトリで
`sops: command not found` になった。ADR-0034 に従い、その名前はここに書かない。

Consequences が明記していた復旧経路をそのまま踏み、`sops` を
`home/modules/packages.nix` に戻す。Decision 6 の他の部分(esa MCP の
トークン供給を SOPS から切り離したこと)は変えない。消費者を特定しないまま
パッケージを消す判断は、ADR-0010 の「消費者不在の経路は残さない」を適用する
前に、リポジトリ外の呼び出しを確かめる手段が無いと成り立たない。今回はその
確認が無かった。

### 執行点

- `home/modules/packages.nix` — `sops` を戻す(#451)

## Amendment (2026-12-05 — 2 つ目の消費者(Google Stitch)が現れた結果の再検討)

「汎用 secret ラッパー」を棄却した理由は「env トークンを要求する MCP サーバは esa 1 件のみ。将来 2 件目が現れたら再検討」だった。2 件目として、Google Stitch の
リモート MCP サーバー(`https://stitch.googleapis.com/mcp`)が現れた。API キーを HTTP ヘッダ `X-Goog-Api-Key` で受け取る(Stitch Docs「Stitch via MCP」、
<https://stitch.withgoogle.com/docs/mcp/setup>、取得 2026-12-05)。公式の Claude Code 向け設定例は、キーを `--header` で渡し、`~/.claude.json` に平文で残す。

**再検討の結果、汎用 secret ラッパーは採らない。** 契約が違う。esa は stdio の MCP で、復号したトークンを環境変数に載せて `exec` する。Stitch は HTTP の MCP で、
Claude Code が接続のたびに実行する `headersHelper`(標準出力の JSON をヘッダに足す機能。Anthropic, Claude Code Docs「Connect Claude Code to tools via MCP」、
<https://code.claude.com/docs/en/mcp>、取得 2026-12-05)が、ヘッダの JSON を返す。共通なのは、復号の下回り(gpg の呼び出しと診断)だけである。

**決定**:

1. 置き場・受信者・暗号化の手順・personal identity 層限定(Decision 1・4)は、そのまま Stitch にも適用する。ファイルは `~/.config/stitch/api-key.gpg`。
2. 渡し方は、Stitch 専用の補助コマンド `stitch-headers-helper` を `headersHelper` に据える。`--header` の平文と、`${STITCH_API_KEY}` のシェルでの export は、
   本 ADR の棄却理由(平文の保存、ADR-0010 が退役させた形)がそのまま当てはまるので採らない。縮退しない契約(欠如・復号失敗・空は診断つきで exit 1、キーは出力しない)も、
   esa-mcp-launcher と同じ。
3. `headersHelper` を持つサーバーは、Antigravity(agy)に配らない。agy の `mcp_config.json` に同じ機能がなく、`url` だけを渡すと、認証のない必ず失敗する登録になる。
4. 白紙で選ぶなら、復号の下回りは共有ライブラリが単一の正本である(`repo-structure-check` の `deps::LIBRARIES` に追加し、`esa-mcp-launcher` を同じ動作のまま差し替える)。
   今回の `stitch-headers-helper` は、その下回り(約 12 行)を写している。意図は決まっていて、未着手(wrap-up inbox で追跡する)。

設計と手順は `docs/agents/stitch-mcp.md`、手動の操作は `docs/setup.md` の「Stitch API key」節。

### 執行点

- `crates/stitch-headers-helper/src/main.rs` — 縮退しない契約の実装(決定 2)
- `crates/stitch-headers-helper/tests/helper.rs` — 契約をテストで固定する(決定 2)
- `home/identities/personal/stitch.nix` — personal identity 層への宣言と補助コマンドの配備(決定 1・2)
- `home/modules/antigravity.nix` — `headersHelper` を持つサーバーを agy に出さない(決定 3)

## Amendment (2026-12-05 — Google Stitch を Antigravity CLI(agy)にも配る)

直前の Amendment の決定 3 では、`headersHelper` を持つサーバーを agy に配布しないとしていた。その後、agy にも Stitch を配布することに決めた(本人の依頼)。agy は `headersHelper` を持たず
(agy 1.5.24 同梱の `migrate-agent-settings/SKILL.md` と `agy-customizations/docs/mcp_servers.md`、取得 2026-12-05)、HTTP の `headers` は静的な値として設定ファイルに平文で残る。また、
`${X}` の差し込みはプラグインの MCP 設定に限られ、本人が設定画面に入力した値が agy の平文の秘密置き場に保存される。同梱の文書には、stdio ブリッジ(`mcp-remote` など)を stdio
サーバーとして実行する手段が挙げられている。

**決定**:

1. agy には、esa と同型の stdio 起動ラッパー `stitch-mcp-launcher` を配置する。`~/.config/stitch/api-key.gpg` を起動時にのみ復号し、環境変数 `STITCH_API_KEY` に設定して、
   バージョンを固定したブリッジ `mcp-remote@0.17.4`(`--transport http-only`、`--header "X-Goog-Api-Key:${STITCH_API_KEY}"`)を `exec` する。ブリッジが `${STITCH_API_KEY}` を環境変数から展開するため、キーは
   argv に露出しない(README と `src/lib/utils.ts`、取得 2026-12-05)。縮退させない契約は esa-mcp-launcher と同様とする。
2. 復号の手順は、`stitch-headers-helper` crate の lib(`read_key`)で 1 か所に集約し、Claude Code 用の `headersHelper` と agy 用の起動ラッパーで共有する。直前の Amendment の決定 4 にある
   `esa-mcp-launcher` との共有ライブラリ化には、今回も着手しない(方針は決定済みだが未着手のまま)。
3. agy 用の形式は、`dotfiles.antigravity.mcpServerOverrides` に名前ごとに宣言する。共有宣言に `headersHelper` があり、agy 用の形式の宣言がないサーバーは、従来どおり agy には配置しない。
4. 棄却した案: agy プラグインの `variables`(キーを設定画面から再入力する必要があり、agy の平文の秘密置き場に複製が増える)、`headers` への平文保存(設定ファイルに平文で残る)、
   公式 CLI `@google/stitch` の `stitch-mcp`(公開されるツールが別個の 7 個でリモートの 18 件と異なり、接続先も `/v2alpha`)、公式 SDK の `StitchProxy`(`bin` がなく、JS ファイルと依存関係の配置場所が必要)。
5. `mcp-remote` はサードパーティの npm パッケージであり、キーを保持するプロセスの環境変数を参照できる。過去に CVE-2025-6514(CVSS 9.6、`>= 0.0.5, < 0.1.16`、修正版は 0.1.16)が報告されており、リポジトリは geelen から
   punkpeye へ移行している(移行の理由は参照した資料に記載なし)。バージョンの固定と接続先の Stitch への限定を安全策とし、バージョンを更新する際は意図的に変更する。

設計と手順は `docs/agents/stitch-mcp.md` を参照。

### 執行点

- `crates/stitch-headers-helper/src/launcher.rs` — 起動ラッパー(決定 1)
- `crates/stitch-headers-helper/src/lib.rs` — 復号手順の共有(決定 2)
- `home/modules/antigravity.nix` — agy 用の形式を宣言するインターフェースと、`headersHelper` を持つサーバーの扱い(決定 3)
- `home/identities/personal/stitch.nix` — agy 用の形式の宣言と、起動ラッパーの配備(決定 1・3)
