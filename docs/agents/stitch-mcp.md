# stitch-mcp — Google Stitch の MCP サーバーと、API キーの供給

Google Stitch(UI デザインを生成するサービス)のリモート MCP サーバー `https://stitch.googleapis.com/mcp` を、Claude Code と Antigravity CLI(agy)の全セッションから、
API キーを平文で置かずに使える状態に保つ仕組み。実装は `crates/stitch-headers-helper`(Rust)の 2 つの bin で、Claude Code 用の `stitch-headers-helper`
(`headersHelper`)と、agy 用の `stitch-mcp-launcher`(stdio の起動ラッパー。配備先はどちらも `~/.local/libexec/`)。復号の手順は、同じ crate の lib(`read_key`)が 1 か所で持つ。
宣言は `home/identities/personal/stitch.nix` で、Claude には `dotfiles.agents.mcpServers.stitch`(登録の仕組み自体は
[`claude-mcp-servers.md`](../claude/claude-mcp-servers.md) の共通機構)、agy には `dotfiles.antigravity.mcpServerOverrides.stitch`。裁定と代替案の比較は
`docs/adr/0022-esa-mcp-host-local-gpg-secret.md` の Amendment(2 つ目の利用先が現れた結果の再検討)。esa の MCP の同型の仕組みは [`esa-mcp.md`](esa-mcp.md)。

## キーの管理(結論)

1. **置き場**は `~/.config/stitch/api-key.gpg`。personal identity の [E] 鍵宛てに暗号化した、機体ローカルのファイル(Git 管理外)。
   esa のトークンと同じ受信者で、同じ手順で作る(`docs/setup.md` の「Stitch API key」節)。
2. **渡し方**は、Claude Code では `headersHelper`。接続のたびに(セッション開始時と再接続時に)補助コマンドが復号して、ヘッダーの JSON を返す。キーは設定ファイル・
   Nix store・環境変数・シェルの履歴のどこにも残らない。agy には `headersHelper` がないので、stdio の起動ラッパーが起動時にだけ復号し、起動したブリッジプロセスの
   環境変数にだけ載せる(下の「Antigravity CLI(agy)への配り方」)。
3. **やらないこと**: `claude mcp add --header "X-Goog-Api-Key: …"`(公式の例。キーが `~/.claude.json` に平文で残る)。`${STITCH_API_KEY}` を
   シェルで export する(ログイン時の復号・export は ADR-0010 で廃止した形)。
4. **キーの性質**: 公式ドキュメントに、キーの権限範囲・有効期限・IP 制限の記述はない(取得した資料に記述なし)。**期限のない、プロジェクトを削除できるキー**として扱う
   (下の「Stitch 側の事実」のツールの項)。失効は Stitch の Settings での手動削除のみ。
5. **失効と再発行**: 古いキーを Stitch の Settings で削除してから、新しいキーを発行し、同じ受信者で暗号化し直して、全 personal 機体の
   `~/.config/stitch/api-key.gpg` を置き換える(手順は `docs/setup.md`)。

## 補助コマンドの契約(`crates/stitch-headers-helper`)

- 入力: 環境変数 `STITCH_API_KEY_FILE`(省略時は `${XDG_CONFIG_HOME:-~/.config}/stitch/api-key.gpg`)。引数は取らない。
- 正常系: `gpg --quiet --batch --decrypt` の出力から末尾の改行(と CR)を除き、標準出力に `{"X-Goog-Api-Key":"<キー>"}` を **1 行だけ**出力する
  (JSON として正しくエスケープ)。
- 縮退しない(esa-mcp-launcher と同じ契約): 次はすべて、診断を stderr に出して **exit 1**、標準出力は空。診断に出るのはファイルのパスだけで、キーは出ない。
  | 状況 | 診断 |
  |---|---|
  | `gpg` が PATH にない | home-manager 未適用の疑い |
  | キーのファイルがない | Stitch での発行と `docs/setup.md` の手順への誘導 |
  | 復号失敗 | [E] サブ鍵のパスフレーズ・gpg-agent の状態の確認。入力に時間がかかると Claude Code が 10 秒で打ち切るので、入力したあとに `/mcp` から再接続する |
  | 復号結果が空 | キーのファイルが壊れている |
  | 復号結果に制御文字(改行など) | キー以外の内容(複数行など)が暗号化されている。HTTP ヘッダーにできない |
  | 復号結果が UTF-8 でない | 同上 |
  黙って空のヘッダーを返すと、Stitch に Unauthorized で当たり続けるだけで、原因が見えなくなる。
- テスト(`crates/stitch-headers-helper/tests/helper.rs`、`cargo test --workspace`): `gpg` を PATH 上のスタブにして、上の表の各行・正常系の出力・エスケープ・
  XDG の既定パスを、実際の資格情報・ネットワークなしで検査する。

## Claude Code の `headersHelper` について

出典: Anthropic, Claude Code Docs「Connect Claude Code to tools via MCP」(<https://code.claude.com/docs/en/mcp>、取得 2026-12-05。WebFetch 経由で、原文との照合は一部)。

- `headersHelper` は、サーバーの設定にコマンドを書く。Claude Code が接続のたびにシェルで実行し、標準出力の JSON(文字列の組のオブジェクト)を送るヘッダーに合成する。
  結果はキャッシュされない。10 秒で打ち切られる。同じ名前の静的な `headers` は、動的なヘッダーが上書きする。
- ツール呼び出しが 401・403 を返すと、helper を実行し直し、再接続して 1 回だけ再試行する。
- リポジトリや plugin が供給する helper(project の `.mcp.json` など)には、名前に `KEY`・`TOKEN`・`SECRET`・`PASSWORD`・`AUTH` を含む環境変数が渡らない。user scope の
  サーバー(ここでの宣言)は対象外。この宣言は環境変数に頼らない(ファイルを読む)ので、どちらでも動く。

## Stitch 側の事実

出典と取得日は次のとおり(取得 2026-12-05)。公式ドキュメントの本文は iframe で読み込まれる(`stitch.withgoogle.com/docs/…` は `stitch.google.com/docs/…` へ転送される)。

- **接続**: Stitch Docs「Stitch via MCP」(<https://stitch.withgoogle.com/docs/mcp/setup>)の Claude Code 向けの例は
  `claude mcp add stitch --transport http https://stitch.googleapis.com/mcp --header "X-Goog-Api-Key: api-key" -s user`。
  認証は 2 種類: API キー(Settings で発行する永続のキー)と OAuth(gcloud のアクセストークン。約 1 時間で切れ、設定ファイルを手動で更新する)。公式は、個人の機体では API キーを勧めている。
- **発行**: 同ページの手順は「Stitch Settings page」→「API Keys」セクション→「Create API Key」。画面そのものは未確認(ログインが必要)。
- **鍵なしの応答**(2026-12-05、手元から `curl`): `tools/list` は HTTP 200 で全ツールを返す。`tools/call`(`list_projects`)は HTTP 401
  「Request is missing required authentication credential」。したがって、`tools/list` が通ることは、キーが効いていることの証拠にならない。確認は `tools/call` で行う。
- **ツール**: ライブの `tools/list` は **18 件**。公式の reference ページ(14 件、WebFetch 経由)にない 4 件(`update_project`・`delete_project`・`update_screen`・`download_file`)がある。
  読み取り専用(`readOnlyHint: true`)は 6 件: `get_project`・`list_projects`・`list_screens`・`get_screen`・`download_file`・`list_design_systems`。
  残り 12 件は書き込みで、`delete_project` を含む(`destructiveHint: true` の件数は、ライブの応答で確認していない)。
- **料金・生成回数の上限・レート制限・入力データの学習利用**: 取得した資料に記述なし。MCP の利用は Google APIs Terms of Service に従う、とだけ書かれている。
  第三者の記事には数字があるが、互いに食い違うので採っていない。
- **sandbox**: Claude Code の sandbox はシェルのコマンドだけを包み、MCP サーバーはその外で動く(Claude Code Docs「Sandboxing」)。したがって `stitch.googleapis.com` を
  sandbox の許可ドメインに足す必要はない。`headersHelper` が sandbox の外で動くかは、その文書に名指しがない。実機では動いた(下の「実機で確かめたこと」)。

## 許可の姿勢

Claude 側の `permissions.allow` には何も足さない(既存の 3 つの MCP サーバーと同じく、毎回確認する)。書き込み系の 12 ツールが確認なしで通らないことが目的であり、`delete_project` を含む。
読み取り専用の 6 ツールを通すかは、使ってから決める。通すなら `dotfiles.agentPermissions.mcp_allow` に `mcp__stitch__<tool>` を 1 件ずつ足す
(Claude と Codex の両方に効くので、レビューつきの migrate が要る。`home/modules/agent-permissions.nix`)。

## Antigravity CLI(agy)への配り方

**agy は `headersHelper` を持たない。** 同梱の資料(agy 1.5.24 の `migrate-agent-settings/SKILL.md`・`agy-customizations/docs/mcp_servers.md`、取得 2026-12-05)で確かめた範囲は次のとおり。

- HTTP の `headers` は静的な値で、`agy mcp add --header "Key: Value"` の値は設定ファイル(`~/.gemini/config/mcp_config.json`)に平文で残る。
- `${X}` の差し込みは、**プラグインの MCP の設定だけ**。`variables` に宣言した値を、本人が設定画面へ入力する形で、OS の環境変数は展開されない(入力した値は、agy の平文の
  秘密置き場に入る)。グローバルの設定で展開されるかは、資料に記述なし。
- stdio の `command`・`args`・`env` は使える。同梱の文書は、HTTP だけを話せない場合の手段として「`mcp-remote` のような stdio ブリッジを stdio サーバーとして走らせる」と書く。

このため、共有の宣言(`headersHelper`)は agy に出さず(`home/modules/antigravity.nix` の `mcpServersForAgy` が除く。出すと `url` だけが残って、鍵なしで必ず失敗する登録になる)、
agy 用の形を `dotfiles.antigravity.mcpServerOverrides.stitch` で宣言する。esa の MCP と同じ型の、stdio の起動ラッパーである。

- **`stitch-mcp-launcher`**(`crates/stitch-headers-helper/src/launcher.rs`)は、`~/.config/stitch/api-key.gpg` を起動時にだけ復号し、環境変数 `STITCH_API_KEY` に載せて、
  `npx -y mcp-remote@0.17.4 https://stitch.googleapis.com/mcp --transport http-only --header "X-Goog-Api-Key:${STITCH_API_KEY}"` を `exec` する。
  `${STITCH_API_KEY}` はブリッジ(`mcp-remote`)が自分で環境変数から展開する(README と `src/lib/utils.ts`、取得 2026-12-05)ので、キーは `ps` に見える引数に出ない。
  引数は取らない。縮退しない(esa-mcp-launcher と同じ契約): gpg 不在・ファイル欠如・復号失敗・空・制御文字・npx 不在は、診断(ファイルのパスだけ)を stderr に出して exit 1。
  テストは `crates/stitch-headers-helper/tests/launcher.rs`(`gpg`・`npx` を PATH 上のスタブにして、環境変数に載ること・argv に出ないこと・固定した引数を検査する)。
- **`mcp-remote` の版は固定する**(定数 `MCP_REMOTE`)。`@latest` のままだと npx のキャッシュが更新されるたびに別のものが動く。上げるときは意図して変える
  (`crates/playwright-mcp-launcher` の `PLAYWRIGHT_MCP` と同じ扱い)。固定する理由は 2 つある。過去に CVE-2025-6514(信頼できないサーバーへ繋ぐと OS コマンドを注入される。CVSS 9.6。
  `>= 0.0.5, < 0.1.16`、修正は 0.1.16)があった。リポジトリは geelen から punkpeye へ移っており、移転の理由は、見つけた資料に記述がない。
- **ブリッジに渡るのは、キーと、固定の URL・引数だけ。** 接続先は Google の Stitch だけで、ブリッジは信頼できない MCP サーバーへ繋がない(CVE の前提を外す)。キーは、npm の第三者パッケージ
  (`mcp-remote`)の中のプロセスの環境変数に入る。これは、esa の MCP が `@esaio/esa-mcp-server` にトークンを渡すのと同じ種類の信頼であり、ブリッジの版の固定(provenance つきの公開)が歯止めである。
- **キーが誤りか失効しているとき**: ブリッジは、起動時に OAuth の探索(`Discovered authorization server: https://accounts.google.com/` とログに出る)をし、401 が返ったときだけ
  OAuth のサインインへ進む作りである(ソースの読み取り。実行では確かめていない)。キーが正しい限り、サインインには進まない(下の「実機で確かめたこと」)。
- **許可**: Claude と同様に、agy にも許可は追加しない(agy はツールごとに確認する)。**ツールの出力の送信先**: agy のツールの出力は、別の事業者のモデルに送信される(`docs/claude/claude-mcp-servers.md` の既存の記録)。
  agy が使うモデルの一覧は、今回の確認では取得できなかった(sandbox 内からは agy のログイン記録を参照できない)ため、どの事業者のモデルかは未確認である。Stitch の出力(プロジェクト名・画面の記述)を agy に渡すことは、本人の依頼に基づいて決定した。
  **非対話の実行(`agy -p`)では、許可の確認に応答できないため、ルールのない MCP の呼び出しが自動で拒否される**(実機、agy 1.5.24、2026-12-05。`a tool required the "mcp" permission that headless mode cannot prompt for, so it was auto-denied`)。
  非対話で Stitch を使うには、`permissions.allow` に `mcp(<サーバー名>/<ツール名>)` の形式のルール(例: `mcp(stitch/list_projects)`。agy 同梱の `automation/SKILL.md`)が必要となる。現時点では追加していない。
  読み取り専用の 6 ツールを非対話で許可する場合は、その都度 1 件ずつ判断する(`--dangerously-skip-permissions` は、すべての確認を無効化するため使用しない)。
- **公式の別の道を採らなかった理由**: 公式 CLI `@google/stitch` の `stitch-mcp` は stdio の MCP サーバーだが、公開するツールが `stitch_find` など別の 7 個で、リモートの 18 件と違い、接続先も
  `/v2alpha` である(取得 2026-12-05)。公式 SDK の `StitchProxy` はリモートのツールをそのまま転送するが、`bin` がなく、JS のファイルと依存の置き場が要る。

## なぜ personal identity 層限定か・Codex の扱い

- `home/identities/personal/stitch.nix` は personal identity だけが評価する。キーの gpg 宛先が personal の master fingerprint なので、会社の機体では原理的に復号できない
  (esa と同じ。[`esa-mcp.md`](esa-mcp.md) の「なぜ personal identity 層限定か」)。
- Codex には MCP サーバーを宣言する口がない(`dotfiles.agents.mcpServers` は Claude と agy だけに配られる)。繋ぐなら、新しい機構になる。

## 既知の重複

復号の基盤は、Stitch の 2 つの bin が同じ crate の lib(`read_key`)を使う。残る重複は、`crates/esa-mcp-launcher` との間の約 12 行(gpg の呼び出しと診断)である。
白紙で選ぶなら、共有ライブラリが単一の正本になる(`repo-structure-check` の `deps::LIBRARIES` に追加し、`esa-mcp-launcher` と `stitch-headers-helper` の lib を同じ動作のまま差し替える)。
意図は決まっていて、実行は wrap-up inbox に置いている。

## トラブルシュート

- `jq '.mcpServers.stitch' ~/.claude.json` が `type`・`url`・`headersHelper` だけを持つこと(キーの値は出ない)。
- `~/.local/libexec/stitch-headers-helper | jq -c 'keys'` が `["X-Goog-Api-Key"]` を返すこと(値を端末に出さない確認)。失敗なら、stderr の診断を読む。
- 接続は通るのに `tools/call` が 401 になるなら、キーが失効したか、キーのファイルが別の内容になっている。
- パスフレーズを聞かれ続ける・pinentry が出ないなどは `gpg-agent` の状態(`gpgconf --reload gpg-agent`)。[E] の鍵は keygrip ごとのキャッシュで、esa の `token.gpg`
  の前倒し(`gpg-prewarm`)が温めたキャッシュは、同じ [E] 鍵で暗号化された Stitch のファイルにも効くと推測している(未確認)。

## 実機で確かめたこと(2026-12-05、vega)

- `hms` を適用したあとの新しい Claude Code セッションで、`stitch` のツール 18 件が見え、`list_projects`(読み取り専用)が成功してプロジェクトの一覧を返した
  (1 件。鍵なしの同じ呼び出しは HTTP 401 になる。上の「鍵なしの応答」)。**`headersHelper` は動き、`gpg` と gpg-agent に届き、復号したキーが `X-Goog-Api-Key` として送られた。**
- この機体では、Bash ツールの sandbox が `~/.gnupg` の読み取りを拒否している。それでも helper が復号できたので、**`headersHelper` は Bash の sandbox の外で動く**と読める
  (推論。helper のプロセスが sandbox に入っているかは直接見ていない)。

- 起動ラッパーを、実際のキーで、agy に載せる前に確かめた(2026-12-05、vega、`hms` の適用前のビルド済みバイナリを直接実行)。JSON-RPC の `initialize`・`notifications/initialized`・
  `tools/call`(`list_projects`)を標準入力に流し、応答の `isError` はなく(成功。鍵なしの失敗は `isError: true`)、内容が 1 件返った。`mcp-remote` のログ(標準エラー)には、
  `Using custom headers: X-Goog-Api-Key`(ヘッダの名前だけで、値は出ない)、`Replacing ${STITCH_API_KEY} with environment value in header 'X-Goog-Api-Key'`、
  `Connected to remote server using StreamableHTTPClientTransport`、`Proxy established successfully between local STDIO and remote StreamableHTTPClientTransport` が出た。OAuth のサインインには進まなかった。

- agy に組み込んだ状態で検証した(2026-12-05、vega、agy 1.5.24、`hms` の適用後)。`agy mcp list` に `stitch`(stdio、`enabled`、起動ラッパー `stitch-mcp-launcher` のパス)が出力された。
  対話画面で「Stitch の list_projects を呼んで、プロジェクトの題名の一覧だけを出して」と送信すると、agy が `stitch/list_projects` を呼び出し(添付された画面の記録は `Called 1 MCP tool (stitch/list_projects)`。許可確認の画面が表示されたかは未記録)、タイトル「Aero Terminal Modern Web」を返した。
  **agy → 起動ラッパー(gpg の復号)→ `mcp-remote` → Stitch の経路が、実際のキーで開通した。** agy が起動ラッパーを呼び出す環境において、`npx` と `gpg` の双方が使用できた。
  同様のリクエストを非対話の `agy -p` で送信したところ、MCP の許可を確認できないため自動で拒否された(前述の「許可」)。接続の失敗ではない。
  なお、agy は MCP ツールの定義を `~/.gemini/antigravity-cli/mcp/stitch/`(`list_projects.json`・`instructions.md` など)に配置し、モデルがそれを読み取った上で呼び出した(添付された画面の記録より)。

## 未確認

- agy が許可の確認時に表示する、ルールの対象の形式(`stitch/list_projects` の形式か)。今回は記録していない。
- キーの誤りや失効時に、`mcp-remote` が実際に OAuth のサインイン(ブラウザ)へ進むか。ソースコードの確認のみで、実行していない。
- ログイン直後の冷えた状態(gpg-agent が [E] 鍵のパスフレーズを持っていない)で、パスフレーズの入力画面が 10 秒の打ち切りに間に合うか。今回は入力画面が出たかを記録していない。
  間に合わなければ、`/mcp` からの再接続で足りるか。
- helper が失敗したとき(キーのファイルがない、復号に失敗したなど)、Claude Code の `/mcp` と `claude mcp list` にどう表示されるか、stderr の診断が見えるか。意図して失敗させる試験はしていない。
- helper が非ゼロで終了したときや 10 秒を超えたときに、接続が失敗するのか、静的な `headers` だけで続くのか(公式の文書に記述なし)。
