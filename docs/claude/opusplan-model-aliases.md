# opusplan-model-aliases — Plan/実行のモデルをペアで切り替える

`~/.claude/settings.json` の `model: "opusplan"` は「Plan 中は Opus、実行中は
Sonnet」と説明されるが、実際に固定されているのは**モデルではなくエイリアス**で
ある。Plan 側が `opus` エイリアス、実行側が `sonnet` エイリアスを解決するだけで、
各エイリアスがどの具体モデルに解決されるかは別に宣言できる。

**したがってここでのモードは常に (Plan 側, 実行側) のペアであり、ペアとして
名前を付ける。** 片側だけを指す名前(旧 `fable` / `opus`)は「Plan=Opus,
実行=Fable」のように誤読されるので使わない。

| モード | Plan 側 | 実行側 | 用途 |
|--------|---------|--------|------|
| `opus/sonnet` | Opus | Sonnet | 既定。計画に Fable の約 2 倍の時間をかけない(下の「既定を opus/sonnet にしている理由」) |
| `fable/sonnet` | Fable(1M) | Sonnet | Fable に計画を任せたいときに意図して選ぶ |
| `fable/opus` | Fable(1M) | Opus | Plan は Fable のまま、実装を Opus に任せる |

`opus` エイリアスを差し替えると副作用として `/model opus` も Fable になる。つまり
Fable 固有のリミットが枯れたとき、セッション内から Opus へ戻る道が塞がる。その
往復路が `claude-plan-model`(`crates/claude-plan-model`、`~/.local/bin/claude-plan-model`)である。

```
claude-plan-model              # 巡回 (opus/sonnet -> fable/sonnet -> fable/opus -> ...)
claude-plan-model fable/opus   # 明示指定(冪等)。旧名 fable / opus も別名として受ける
claude-plan-model status       # 現在のモードを見るだけ
claude-plan-model sync         # モードは保ったまま具体 ID を引き直す(activation 用)
claude-plan-model --force ...  # .model が "opusplan" でなくても強行する
```

引数なしを 3 モードの巡回にしているのは、「1 コマンドで倒す」という使い方を
保つため。元のモードへ戻るのに 2 回叩くことになるが、方向を覚える必要がない。

## 既定を opus/sonnet にしている理由(実測)

以前の既定は `fable/sonnet`(Plan を Fable に任せる)だった。2026-10-27 に既定を
`opus/sonnet` へ変えた。判断の入力は、この機体の Claude Code の履歴
(`~/.claude/projects/*/*.jsonl` の主スレッド、2026-09-25〜2026-10-26、集計は同日)である。

| 物差し | Fable 5.1 | Opus 5.5 | Sonnet 5.5 |
|---|---|---|---|
| 計画を書き終えるまでの稼働時間の中央値(p90) | 655 秒(1118) | 322 秒(1009) | 114 秒(442) |
| 同じ区間の道具呼び出しの中央値 / 出力トークンの中央値 | 40 回 / 12.4 万 | 22 回 / 5.7 万 | 13 回 / 7.1 万 |
| 計画の件数(稼働時間の集計) | 84 | 90 | 24 |
| `ExitPlanMode` が承認された割合(その呼び出し数) | 67%(58) | 65%(98) | 70%(91) |

読み方と限界:

- 稼働時間は、人の発言から `ExitPlanMode` の呼び出しまでの、イベント間の間隔が 120 秒以下の
  区間の合計。人が答える待ち(`AskUserQuestion` や承認)を除く。道具を 1 回以上呼んだ計画に限り、
  区間で最も多く出たモデルに帰属させる。`ExitPlanMode` の承認は、その呼び出しの結果がエラーでない割合。
- Fable は計画に約 2 倍の時間と出力トークンを使うが、承認された割合には差が見えない(67% 対 65%)。
- モデルの割当てはランダムではない。Fable に難しい仕事が偏っていた可能性は残る。
  Sonnet 5.5 の計画は、軽い仕事が多い可能性が高く、Opus と同列には比べない。
- 実行側の推論量は、Sonnet 5.5 の high と medium でイベント間隔の中央値が 1.6 秒対 1.8 秒
  (p90 は 7.3 秒対 7.9 秒)と差が出なかった。medium に下げても速くならないので、今の high のまま。
  この間隔は、assistant の書き込みが内容ブロックごとに分かれるため、API 1 回分の待ちより短い。

失うもの: 既定では Fable 固有の利用枠を使わなくなる。以前の既定の理由は「Plan を安く長く
回す」だった。Fable に任せたい計画のときは、`claude-plan-model fable/sonnet` で選ぶ。
既に設定済みのモードは変えない(既定が効くのは、キーが不在のときの seed だけ)。

## 状態の所有者を 2 つに割っている

| 何 | 誰が持つか | どこに出るか |
|----|-----------|-------------|
| **モード**(ペア 3 種) | `claude-plan-model`(実行時状態) | 2 つの env キーの値の系統 |
| **そのモードの具体モデル ID** | 宣言(activation の `sync`) | 同じキーの値そのもの / `.fallbackModel` |

モードを宣言で固定しないのは、`.model` を宣言で固定しないのと同じ理由 —
Fable のリミットが枯れたのを見て本人が倒す一時スイッチであり、`hms` を打った
瞬間に枯れたモデルへ黙って戻されては困る。

逆に具体 ID を Nix に書かないのは、**書くと必ず腐るから**。実際、宣言が
`claude-fable-5` を pin していた一方で、claude 2.1.263 の baked catalog は
`latest_per_family.fable = "claude-fable-5-1"` を指しており、`.model` も
`"claude-fable-5-1[1m]"` になっていた。宣言だけが 1 世代取り残されていた。

## モードの表現

| モード | `..._OPUS_MODEL`(Plan 側) | `..._SONNET_MODEL`(実行側) | `.fallbackModel` |
|--------|---------------------------|----------------------------|------------------|
| `fable/sonnet` | `<latest_per_family.fable>` | 削除 | `[<latest_per_family.opus>]` |
| `opus/sonnet` | `<latest_per_family.opus>` | 削除 | 削除 |
| `fable/opus` | `<latest_per_family.fable>` | `<latest_per_family.opus>` | `[<latest_per_family.sonnet>]` |
| 未初期化 | キー不在 | (不問) | — |

判定はキーの値の系統だけを見る。Plan 側: 不在 → `opus/sonnet` で seed、
`claude-fable-*` → Fable、`claude-opus-*` → Opus、それ以外 → **据え置き + 警告**。
実行側: 不在 → Sonnet(エイリアス既定がそのまま望みの値)、`claude-opus-*` → Opus、
それ以外 → **据え置き + 警告**。他の経路で入れた値を奪わないという規律なので、
具体 Sonnet ID(こちらが書かない値)が入っていたら Sonnet モードと**みなさない**。

`opus/sonnet` を「キー削除」ではなく**具体 Opus ID の書き込み**で表すのが要点。
キー不在を「未初期化」の意味に温存しないと、`sync` が新規マシンと意図的に選んだ
モードを区別できず、`hms` のたびに既定へ引き戻してしまう。実行側は逆で、Sonnet
実行はエイリアス既定なので**キー不在**で表す — つまり `*/sonnet` の 2 モードの
バイト列は SONNET キーを導入する前と同一で、移行処理が不要である。ただし
`fable/opus` から抜けるときは SONNET キーを**必ず削除する**(残骸が残るとモードが
嘘になる)。

`fallbackModel` はモードごとに置き、**そのモードが既に使っているモデルには
決してしない**(Claude Code が「fallback が main model と同じ」を拒否するため:
"Fallback model cannot be the same as the main model.")。

- `fable/sonnet` → 最新 Opus。縮退した Plan からの脱出口
- `opus/sonnet` → 削除。Plan 側が Opus 本人であり、既に縮退した Plan から
  さらに下位モデルに下がると Plan の質が読めなくなるため、黙って下げる取引はしない
- `fable/opus` → 最新 Sonnet。このモードが押しのけた実行側の家系であり、
  Plan(Fable)・実行(Opus)のどちらとも衝突しない。`sonnet` エイリアスを Opus で
  乗っ取っていても、`fallbackModel` は具体 ID なので本物の Sonnet にフォールバックする

## なぜ env なのか

エイリアスの解決は `ANTHROPIC_DEFAULT_<FAMILY>_MODEL` を**最優先**で読む。
claude 2.1.263 の実装(バイナリから抽出、名前は minify 後のもの):

```js
function $l(){let e=a.ANTHROPIC_DEFAULT_OPUS_MODEL;if(e!==void 0)return cS(e);return rl("opus")??en()}
function en(e=ec()){return nl("opus",e)??e.opus5}          // カタログ既定
function Mp(){let e=a.ANTHROPIC_DEFAULT_SONNET_MODEL;if(e!==void 0)return cS(e);return rl("sonnet")??Za()}
```

`opusplan` はこの 2 つを permission mode で振り分ける(Plan 側が `$l()`、実行側が
`Mp()`)。つまり `ANTHROPIC_DEFAULT_OPUS_MODEL` が Plan 側、
`ANTHROPIC_DEFAULT_SONNET_MODEL` が実行側のツマミであり、**モードはこの 2 つの
ペア**になる。Sonnet 実行のときは SONNET キーを書かない — カタログ既定がそのまま
望みの値であり、書けば「不在=未初期化」という番兵と、腐らない pin という性質の
両方を捨てることになる。

env の置き場は settings.json の `env` キー。`home.sessionVariables` ではなく
こちらを選んだのは、(1) 効くのが Claude Code だけでスコープが正確、(2) 次回
ログインを待たず次の `claude` 起動から効く、(3) settings.json への冪等マージが
すでに確立したパターンだから。

## エイリアス文字列は env の値として使えない

`ANTHROPIC_DEFAULT_OPUS_MODEL=fable` と書けば世代追従できそうに見えるが、**できない**。
値は恒等関数(`function cS(e){return e}`)を通ってそのまま渡るだけで、API が拒否する:

```
$ claude --settings /tmp/s.json -p --model opus --output-format json 'say ok'
[claude-code:unrecognized_model] {"model":"fable","query_source":"sdk"}
```

`modelOverrides` も使えない。これは Anthropic ID → provider 固有 ID(Bedrock の
inference profile ARN 等)の写像であって、permission mode 別のモデル指定ではない。

**したがって opus エイリアスを乗っ取る以上、具体 ID は構造的に必須**であり、
その具体 ID を腐らせない仕組みが `latest_per_family` の引き直しである。

## `latest_per_family` の引き直し

インストール済みの claude バイナリに、モデルカタログの最新表が焼かれている:

```
$ LC_ALL=C grep -aom1 'latest_per_family:{[^}]\+}' "$(readlink -f "$(command -v claude)")"
latest_per_family:{fable:"claude-fable-5-1",opus:"claude-opus-5",sonnet:"claude-sonnet-5",haiku:"claude-haiku-4-5"}
```

- `strings` ではなく `grep -a` を直に使うので binutils に依存しない。`-m1` で
  早期打ち切りするため 215MB のバイナリでも ~50ms。
- 空の `latest_per_family:{}` も別の場所に現れるので、パターンは中身が 1 文字
  以上あることを要求する(`[^}]\+`)。
- 抽出に失敗したとき・`claude` が未インストールのときは **settings.json に
  一切触らず警告のみ**。起動する claude がないのに env だけ置いても意味がなく、
  中途半端な model 設定のほうが有害だから。

追従の粒度は「**インストール済み CLI のバージョン**」になる。サーバ側 catalog が
先行しても、CLI が更新されるまでは気付かない。引き直しの契機は 3 つ:
`hms`(activation)・トグル実行時・`claude update`(`config/zsh/modules/
53-tools-claude.zsh` が update/upgrade を横取りして直後に sync、ADR-457)。
claude 本体は native installer が正で自動更新を宣言で止めているため
(`home.sessionVariables.DISABLE_AUTOUPDATER`)、更新はこの手動コマンドの
1 経路に絞られており、3 つ目の契機で確実に捕まえられる。SessionStart フックには
していない — env は起動時に process.env へ焼き込まれるため、SessionStart で
sync しても効くのは次のセッションからで、毎起動でバイナリを読むコストを払う
価値が薄い。

## 実測の落とし穴: settings.json の env は shell env を上書きする

`FOO=bar claude ...` 形式で挙動を確かめると**嘘の結果が出る**。settings.json の
`env` は起動時に process.env へ書き込まれ、**launch 時の shell env を上書きする**
(`if(RUe(e,o))process.env[e]=o`)。settings.json に既に
`ANTHROPIC_DEFAULT_OPUS_MODEL` があると、シェルで何を渡しても settings.json の値が
勝つ。

**検証は必ず `--settings <tmpfile>` で行うこと。**

```bash
printf '{"env":{"ANTHROPIC_DEFAULT_OPUS_MODEL":"claude-opus-5"}}' > /tmp/s.json
claude --settings /tmp/s.json --permission-mode plan -p --model opusplan \
  --output-format json 'say ok' | jq '.modelUsage | keys'
```

同じ理由で、**env は起動時に焼き込まれるので切り替えは実行中セッションに効かない**。
`claude-plan-model` は毎回その旨を出力する。

## 実測 (claude 2.1.263)

上の手順(`--settings` 経由)で取得した `modelUsage` のキー:

| `..._OPUS_MODEL` | `..._SONNET_MODEL` | `--model` | permission mode | 解決されたモデル |
|------------------|--------------------|-----------|-----------------|------------------|
| `claude-fable-5-1` | (不在) | `opusplan` | `plan` | `claude-fable-5-1[1m]` |
| `claude-fable-5-1` | (不在) | `opusplan` | `acceptEdits` | `claude-sonnet-5` |
| `claude-opus-5` | (不在) | `opusplan` | `plan` | `claude-opus-5[1m]` |
| `claude-fable-5-1` | `claude-opus-5` | `opusplan` | `plan` | `claude-fable-5-1[1m]` |
| `claude-fable-5-1` | `claude-opus-5` | `opusplan` | `acceptEdits` | `claude-opus-5` |
| `fable`(エイリアス文字列) | — | `opus` | — | **`unrecognized_model` エラー** |

下 2 行が `fable/opus` モードの実測で、Plan/実行の分離を保ったまま実行側だけが
Opus になっていることを示す。

Plan 側に `[1m]` が付くのは Opus Plan Mode 自身の挙動であり、こちらで指定したものではない。Plan 中は 1M context で読める。ただし、会話が 20 万トークンを超えると、Plan 中でも実行側のモデルが応答する(次の節)。

## Plan 中でも、20 万トークンを超えると実行側のモデルになる(実測 2026-12-06)

`opusplan` で Plan の途中から Sonnet が応答することがある。過負荷などのサーバー側のフォールバックではなく、Claude Code 自身の判定である。claude 2.1.322 の実装(バイナリから抽出):

```js
function ptt(e){let{permissionMode:n,mainLoopModel:r,exceeds200kTokens:s=!1}=e;
  if(n!=="plan")return{model:r,clampWarning:null};
  let h=e.setting===void 0?yS():e.setting,y=Kpe(h);
  if(y===null||y==="opus"&&s)return{model:r,clampWarning:null}; …}
function Kpe(e){if(e==="opusplan"||e==="opusplan[1m]")return"opus";if(e==="haiku")return"sonnet";return null}
function Oce(e){let r=e.findLast((h)=>h.type==="assistant");if(!r)return!1;let s=JN(r);return s?$O(s)>200000:!1}
```

- Plan 中で、設定が `opusplan`(`opusplan[1m]` も同じ分類)であり、かつ直前の assistant 応答の usage の合計が 200,000 を超えると、`mainLoopModel`(実行側。`sonnet` エイリアスの解決先)をそのまま要求する。警告(`clampWarning`)は `null` であり、画面には何も表示されない。
- 単一モデルの設定では `Kpe` が `null` を返し、この分岐でモデルは変わらない。単一モデルで発生しないのはこのためである。
- 公式ドキュメント(Anthropic, "Model configuration", <https://code.claude.com/docs/en/model-config.md>、取得 2026-12-06)に、この条件の記述はない。upstream では未解決の不具合として報告されている(anthropics/claude-code#95206、open、取得 2026-12-06。Anthropic 所属者の返答はない)。条件の意図を述べた一次情報は見つかっていない(未確認)。

### この機体の記録での規模

`~/.claude/projects/*/*.jsonl` の主スレッド(直近 30 日の 241 ファイル、応答 43,313 件、claude 2.1.285 と 2.1.322、集計 2026-12-06)。文脈量は、応答ごとの input + cache_read + cache_creation + output の合計である。応答は `message.id` で重複を除き、Plan 中かどうかは `permission-mode` 行と `plan_mode` 系の attachment で追った。

- 直前の応答が 20 万未満なら次は Plan 側のモデル、20 万以上なら Sonnet。境界は 199,969 と 200,001 の間。
  `requestedModel` と応答したモデルの不一致は 0 件で、切り替え直前に過負荷・利用上限・コンパクションの行は 0 件。
- Plan 中の応答 5,655 件のうち、Sonnet が 1,859 件(33%)。
- 境界の近くでは往復する。Sonnet は同じ会話を約 4% 少なく数えるため、Sonnet に切り替わると 20 万を下回って
  Plan 側に戻り、再び超える。

| | 件数 | p10 | p25 | 中央値 | p75 | p90 | 20 万超 |
|---|---|---|---|---|---|---|---|
| 承認された `ExitPlanMode` の時点 | 191 | 15.5 万 | 19.0 万 | 22.8 万 | 27.6 万 | 34.5 万 | 127 件(66%) |
| 差し戻された `ExitPlanMode` の時点 | 80 | 16.9 万 | 20.2 万 | 22.8 万 | 28.5 万 | 37.1 万 | 62 件(78%) |
| Plan の開始時(セッション最初の Plan) | 183 | 9.8 万 | 10.2 万 | 10.8 万 | 11.6 万 | 12.3 万 | 0 件 |
| Plan 中の増加量 | 191 | 3.9 万 | 7.7 万 | 11.2 万 | 15.7 万 | 21.0 万 | — |

- 承認された `ExitPlanMode` の呼び出しの 64%、計画ファイルへの最後の書き込みの 61% が Sonnet だった。
- 途中で 20 万を超えた 123 件の Plan では、超えるのは応答の 53% 目(中央値)で、以後の応答(中央値 12 件)は
  ほぼ Sonnet だった。調査の前半は Plan 側のモデル、計画の本文を書く後半は Sonnet、という形が半分以上を占める。
- 再 Plan(8 件)は、開始時の中央値が 63 万で、すべて最初から Sonnet だった。

### 開始時の約 10.8 万の内訳

20 万までの余地は約 9.2 万で、Plan 中の増加量の中央値(11.2 万)より小さい。開始量が今のままなら、
半分以上の計画が境界を超える。最初のリクエストの内訳(`api-request-shape` 行と、最初の応答より前の
attachment の文字数。Plan で始まった 198 セッションの中央値。合計は約 21.5 万文字):

| 部分 | 文字数 | 割合 |
|---|---|---|
| ツール定義(22 個) | 64,016 | 30% |
| 指示ファイル(共有の AGENTS.md、Claude Code の CLAUDE.md、各リポジトリの AGENTS.md) | 63,266 | 29% |
| skill の一覧 | 24,501 | 11% |
| システムプロンプト本体 | 13,031 | 6% |
| スラッシュコマンドの本文(ある場合) | 12,444 | 6% |
| サブエージェントの一覧 | 12,306 | 6% |
| sandbox の説明 | 7,520 | 3% |
| 遅延ツールの一覧 | 6,128 | 3% |
| SessionStart hook の注入 | 5,707 | 3% |
| Plan mode の説明 | 4,938 | 2% |
| MCP サーバの説明 | 4,888 | 2% |

指示ファイルと追加のツールが少ないセッション(23 件)は、3.4 万〜4.0 万で始まっていた。週ごとの中央値は、
9.5 万(2026-11-02 の週)から 11.4 万(2026-11-30 の週)へ増えている。

### 避ける手の実測(claude 2.1.322、2026-12-06)

一時ディレクトリで、ユーザー設定を読み込まない設定(`--setting-sources project` と `--settings <一時ファイル>`)の
`claude -p --model opusplan` を使った。ダミーテキストで約 30.4 万トークンの会話を実行モードで 1 回作成し、
それを `--resume <id> --fork-session --permission-mode plan` で分岐して、次の応答のモデルを記録から確認した。
Plan 側は Fable 5.2(親セッションの env が入れ子に渡る)、実行側は Sonnet 5.5。

| 条件 | Plan 中・約 30 万での応答 |
|---|---|
| 設定なし | Sonnet 5.5(条件の再現) |
| `ANTHROPIC_DEFAULT_SONNET_MODEL` を Opus にする(`fable/opus` モード) | Opus 5.5 |
| mod の `turn.step` hook で `e.model` を Plan 側のモデルに書き換える | Fable 5.2 |
| `autoCompactWindow: 190000`(全モデル) | 1 手目は Sonnet。2 手目の前に自動コンパクション(306,160 → 4,895)が走り、Fable 5.2 に戻る |
| `modelSettings.<Plan 側のモデル>.autoCompactWindow: 190000` | 2 手とも Sonnet。コンパクションは走らない |

読み方:

- 切り替え先は「実行側のエイリアスの解決先」である。`fable/opus` モードでは、20 万を超えた Plan を Opus が引き継ぐ。
- mod の `turn.step` は `model` を書き換えられる(型定義の記述どおり)。条件そのものを打ち消せる、確認できた唯一の手段である。
  PoC は、主ループで Sonnet に解決された手をすべて Fable に書き換えるだけのもので、Plan 中かどうかを hook から読む手段は
  確かめていない(未確認)。常用の mod にはしていない。
- コンパクションの窓は、全モデルに置けば、超えたあとに Plan 側へ戻せる。ただし、実行(Sonnet)の窓も 19 万になる。
  Plan 側のモデルにだけ置いた窓は、超えたあとには効かない(その時点で応答しているのは Sonnet で、Sonnet の窓は既定のまま)。
  超える前に Plan 側のモデルの窓で先に圧縮されるかは、確かめていない(未実測)。
- この機体の実際のセッションでは、コンパクション直後の文脈量が 11 万〜21 万ある(13 件。開始時の約 10.8 万が
  そのまま戻るため)。19 万の窓は、圧縮しても境界のすぐ下に戻るだけになる。窓で解決するなら、先に開始量を減らす必要がある。
  上の実測は開始量が約 2 万の環境なので、この点は再現していない。

### 計画の承認時に文脈を消す選択肢

計画の承認画面には、文脈を消して計画だけで実装を始める選択肢(`Yes, clear context and …`)がある。2.1.81 で
既定では非表示となり、`"showClearContextOnPlanAccept": true` で戻せる(Anthropic, "Settings reference",
<https://code.claude.com/docs/en/settings-reference.md>、取得 2026-12-06)。この機体の記録に、使った痕跡はない
(承認直後の文脈量は、191 件すべてで直前の 0.9〜1.1 倍)。

この設定は宣言で有効にしてある(`home/modules/claude.nix` の `show_clear_context_on_plan_accept`。
`agent-settings-reconcile claude-permissions` が settings.json に書き込む)。選ぶかどうかは、承認のたびに本人が決める。

- 効く範囲: 実装側の文脈(承認時の中央値 22.8 万をそのまま引き継いでいる)と、再 Plan。
- 効かない範囲: 最初の Plan の途中で 20 万を超える分。こちらは、上の表の手か、開始量を減らすことでしか避けられない。

## Fable のリミットが枯れたときの手順

Fable のモード(`fable/sonnet`、`fable/opus`)を選んでいる間の話。既定の `opus/sonnet` では起きない。

1. `claude-plan-model opus/sonnet` — 次に起動する claude から Opus Plan になる
   (引数なしの巡回でも辿り着くが、枯れているときは明示指定が速い)
2. 実行中のセッションは、次のどちらか
   - `claude --continue` で再起動する(**推奨**。opusplan の Plan/実行の分離を保てる)
   - `/model claude-opus-5` と直に指定する(再起動不要だが、そのセッションだけ
     Plan/実行の分離が消えてフラットな Opus になる)
3. Fable に任せ続けたいなら、リミット窓がリセットしたあとに `claude-plan-model fable/sonnet` で戻す
   (戻さなければ、そのまま既定の Opus で続く)

herdr で並列にエージェントを回している場合、**既に起動済みのペインはすべて元の
モードのまま**である点に注意。

## `fallbackModel` はリミット枯渇を救わない

これがこのトグルの存在理由である。claude 2.1.263 で fallback が発火するのは:

- `model_not_found` / `permission_denied` / `server_error`
- overload(429 / 529)

の 4 経路だけで、**「Usage limit reached」は別経路**(リセットまで待つループ、
`/rate-limit-options` で制御する)に流れる。Fable の独立したリミットが枯れても
fallback は動かない。

したがって `fallbackModel` が守っているのは「一過性の overload」であり、
「リミット枯渇」は人間が `claude-plan-model` で倒す。役割は重複しない。

Plan の途中で Sonnet が応答する事象も、`fallbackModel` の働きではない。20 万トークンの条件による
クライアント側の選択であり、通知は出ない(上の「Plan 中でも、20 万トークンを超えると実行側のモデルになる」)。

なお `fallback_3p` を使う似た経路(`if(n.family==="fable")return
a.ANTHROPIC_DEFAULT_OPUS_MODEL??…`)はバイナリ内に存在するが、これは first party
では早期 return する Bedrock/Vertex 用の仕組みであり、この構成には効かない。

## 前提: `.model` が `"opusplan"` であること(書き込む前にエラーにする)

この構成が効くのは `.model == "opusplan"`(または `"opusplan[1m]"`)のときだけ。
`.model` は `/model` で本人が日常的に切り替える対象なので、home-manager も
`claude-plan-model` も**書き換えない**。代わりに、`.model` を 3 つに分類して
**書き込む前に**判断する。

| 分類 | `.model` の値 | 何が起きるか | 挙動 |
|------|--------------|-------------|------|
| `split` | `opusplan` / `opusplan[1m]` | Plan/実行の分離が存在する | 無言で続行 |
| `alias` | `opus` / `opus[1m]` / `sonnet` / `sonnet[1m]` / `haiku` / `best` | **セッション全体**がそのエイリアス経由になる | 診断して exit 1 |
| `flat` | 具体モデル ID / `fable*` / 不在 | エイリアスを迂回するので本当に無効 | 促して exit 1 |

`alias` を独立させているのが要点。ここを「`opusplan` ではない → 無効」と一括で
扱うと、**嘘をつきながら全リクエストのモデルを書き換える**。例えば
`.model = "opus[1m]"` は `opus` エイリアスそのものなので、Plan 側だけでなく
セッション全体が Fable に化ける — かつてこの分類を持たず、しかも警告を
`apply_mode` の**後**に出していたため、「このスイッチは今 inert です」と言いながら
全体を Opus から Fable へ倒すという挙動になっていた。

`.model = "haiku"` も `alias` に入る。`haiku` は `(Plan 側 = sonnet エイリアス,
実行側 = haiku エイリアス)` という別のペアであり(`$me("haiku") === "sonnet"`)、
SONNET キーはその Plan 側を直撃する。逆に `fable` / `fable[1m]` は FABLE
エイリアス経由で、こちらが書かないキーなので `flat` 扱い。

意図的に強行したいときは `--force`。`sync` はこの判定を**しない** — activation は
本人の操作ではなく、実行時の選択(`.model`)を理由に `hms` を失敗させるのは筋が
違う。`status` は分類を報告するだけで exit 0 のまま。

## 副作用: 乗っ取ったエイリアスは全域に効く

差し替えの対象はエイリアスなので、Plan 側が Fable のモード中は `/model opus` を
選んでも実体は Fable になる。`opusplan` の Plan 側だけを狙い撃ちする方法は
存在しない(Plan 側の解決経路が `opus` エイリアスそのものだから)。素の Opus を
一時的に使いたいときはエイリアスを避けてモデル名を直接指定する:
`/model claude-opus-5`。

`fable/opus` では同じことが `sonnet` エイリアスに起きる。`/model sonnet` も、
`model: sonnet` を指定したサブエージェントも Opus で走る — **安いはずの並列
サブエージェントが Opus のリミットを食う**ので、このモードは「実装を Opus に
任せたい」ときに意図して選ぶものであり、常用の既定ではない。
`claude-plan-model` はこのモードに入るたびにその 1 行を出す。

`haiku` エイリアスはどのモードでも触らない。タイトル生成のような裏方処理が
Opus に化けないのは、この線を引いているからである。

## self-test

モードがペアになった時点で、面白い壊れ方は「片方だけ書き換わって相方が残る」
「ガードが書き込みの後に出る」「`sync` が意図的なモードを既定へ引き戻す」の
ような**組み合わせ**になった。そこで
`crates/claude-plan-model/tests/selftest.rs`(`cargo test`、CI の rust ジョブ)が
状態機械を実バイナリで直接回す。bash 版の `--selftest` 41 アサーションを同じラベル
(`1a`〜`10a`)で 1 対 1 に移したもの(移植時には、旧 bash 版に向けて同じケースを走らせる
切り替えがあったが、bash 版の撤去とともに除いた)。
settings.json は jq の代わりに挿入順を保つ最小パーサで読み書きするので、利用者の
キー順は書き換えのたびに保たれる。

テスト用のシームは 2 つだけ:

- `CLAUDE_PLAN_MODEL_SETTINGS` — 対象の settings.json(既存)
- `CLAUDE_PLAN_MODEL_CATALOG` — カタログ文字列。インストール済み claude の
  世代にテストが依存しないようにするため

確かめている不変条件: 未初期化から既定モードを seed する / 3 モードの巡回順と
一巡 / `fable/opus` を抜けるとき SONNET キーが消える / steady state では mtime
すら触らない / `.model` が `alias` でも `flat` でも**ファイルを触らずに** exit 1
し、`--force` では通る / 自分が書かない値(未知の Plan 値・具体 Sonnet ID)を
奪わない / `sync` が 3 モードそれぞれを保ったまま腐った ID を更新し、`.model` が
何であっても失敗しない / 無関係なキーが保存される。

## エフォート(effort)は、実行側のモデルの設定に従う(実測 2026-11-30・12-01)

モデルの解決とは別に、送信される effort も Opus Plan Mode では Plan 側と実行側で分かれる。実測の記録(この文書の更新では再実測していない):

- **Plan 中の effort は、Plan 側のモデルの `modelSettings` ではなく、実行側(`sonnet` エイリアスの行き先)のモデルのエントリに従う**(F55)。`--settings` の `s.json` と、
  値を入れ替えた `s2.json` の 2 本で、`-p` を `plan` と `acceptEdits` の両方で実行した対照実験において、Opus 5.5 の応答が Sonnet 側のエントリの値(xhigh と low)に追従した。
  claude 本体の `modelSettings` は、実行側の 1 つしか引かない。
- **mod の `turn.step` hook で `e.effort` を書き換えると、`e.model` ごとに別の effort を送信できる**(F54)。Plan 側と実行側を別の effort にする、確認できた唯一の手段である
  (PoC 2026-11-30: opus を low、sonnet を xhigh にして、`plan` と `acceptEdits` の履歴の effort がそれぞれ low と xhigh になった)。
- **ただし、状態行の表示は書き換えに追従しない**(F56)。mod が書き換えると、状態行の表示(`Opus 5.5 · ↯ xhigh`)は native の値のままで、実際のリクエストは書き換えた値(low)になる
  (TUI の実測 2026-12-01: `plan` 中の状態行は `↯ xhigh`、mod のログと履歴の effort は low)。`claude-statusline` と herdr のサイドバーが表示する effort は、
  実際に送信した値とずれる。表示を信じず、履歴(transcript の effort)を確認する。

## 前提のバージョン依存性

上の関数名(`$l` / `Mp` / `en`)は minify 後の名前で、バージョンが上がれば変わる。
依存しているのは名前ではなく「エイリアス解決が `ANTHROPIC_DEFAULT_<FAMILY>_MODEL`
を最優先で読む」という公開された契約(env var 名とスキーマ)だけなので、実装の
内部名が変わっても設定は生き続ける。

一方 `latest_per_family` の抽出は minify されたリテラルに依存する。壊れても
settings.json は据え置かれ、警告だけが出る(pin が固まるだけで、設定が消えたり
壊れたりはしない)。挙動が怪しくなったら、上の `--settings` を使った手順で
実測を取り直すのが最短の確認手順。

## 副作用: attribution の案内がモデル切り替えのたびに出し直される(#719)

`model` を `opusplan` にすると、Plan mode と実行でモデルが切り替わる。Claude Code
はそのたびに、commit / PR の署名(`Co-Authored-By: Claude <モデル名> …`)の案内を
その時点のモデル名で `system-reminder` として出し直し、ツール結果に付けて届ける。
2026-10-05 のセッションで、署名が `Sonnet 5.5` と `Fable 5.1` の間で揺れる案内が
繰り返し届き、偽の指示の混入と疑われた(#719)。

- 発生源: ハーネス(Claude Code)自身。このリポジトリの hook・MCP は
  `Co-Authored-By` も `Attribution` も出力しない(`crates/*`・`config/claude`・
  `docs` と `~/.claude/settings.json` を検索して確かめた、2026-10-08)。
  ハーネス内部の実装そのものは未確認。
- 扱い: 最新の案内に従う。`attribution-guard` は commit の署名を検査しない
  (PR / Issue の投稿のフッターだけを見る)ので、モデル名を照合する検査は
  追加していない — opusplan では正しいモデル名が正当に変わるため、追加すると正しい
  挙動を誤検知する。
