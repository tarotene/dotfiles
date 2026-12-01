# music-performance-planning — 演奏本番の練習・合わせ・当日ロジ支援

実装: `crates/hub-resolve`(bin `performance-hub`、旧 `scripts/performance-hub` を #414 / ADR-0024 Stage 4e で Rust へ移植)
スキル: `config/agents/skills/music-performance-planning/SKILL.md`
関連: 別の private な person-state リポジトリ側の ADR-0010
(`state/performances/` のデータモデル。出典は private リポジトリ側の
ため、ここでは内容ではなく決定の存在だけを参照する)

演奏本番(アマオケ・室内楽・ソロ)の練習計画提案・合わせ調整の統合・
会場確保の委譲・タイムスケジュール資料の取り込み・付随作業の確認・
当日タイムテーブル/遠征の Calendar dispatch を行うスキル。データの正本
(`performances/*.toml`、演目・共演者・合わせ/当日の確定時刻・
付随作業の事実を含む)は、この dotfiles とは別の private リポジトリに置く
決定になっている(slot-availability の個人設定と同じ理由)。dotfiles 側は
そのデータを読み書きする手順だけを持つ。

当初、演奏の計画は person-state リポジトリの `state/performances/` にあった。その後、
person-state リポジトリから専用の private リポジトリへ、ディレクトリごと切り離した。
person-state リポジトリは、演奏の計画のリポジトリが導く 「演奏フィード」(JSON)だけを読んで
予定を射影し、会場・衣類・コマ定義・共通の関数の正本を持ち続ける。演奏のスクリプトは、
person-state リポジトリのチェックアウトを環境変数 `HUB_ROOT` から読む。

## ハブの解決

`writing-style-hub`(docs/agents/writing-style.md)と同型のマーカー方式。
`performance-hub` が、`performances/` を含む演奏の計画のリポジトリのチェックアウトパスを
解決する。person-state リポジトリは `desk-hub`(docs/agents/my-desk.md)が解決する。

- `$PERFORMANCE_HUB`(環境変数)
- `${XDG_CONFIG_HOME:-$HOME/.config}/dotfiles/performance-hub` の中身
  (1行、絶対パス)

縮退はハブ未設定・パス不在・レイアウト不一致のいずれも明示的なメッセージを
出して非 0 で終わる(`writing-style-hub` と同じ binary-existence gating)。

## TOML への書き込みは yq でサポートされない(重要な制約)

実測(2026-09-27、yq v4.50.1): `yq -i '...' -p toml -o toml file.toml` は
配列・テーブルを含む非スカラー値の TOML 出力を試みると
`only scalars ... are supported for TOML output at the moment` で失敗する。
つまり `performances/*.toml` が持つ `[[appearances]]`・`[[rehearsals]]`
のようなテーブル配列を、yq で TOML として書き戻すことはできない。

このため、このスキルの設計は「TOML の**読み取り**(yq -p toml -o json)は
決定的スクリプトが担うが、TOML への**書き込み**は Claude が Edit ツールで
行う」という分担にした(slot-availability の判定コアが担う「決定的な
判定はスクリプトに固定する」原則とは異なる領域 — TOML 書き込みは yq が
正式サポートしないツール的制約によるものであり、判断のブレを避けるため
ではない)。決定的スクリプトは「どの要素を更新すべきか」を JSON で示す
ところまでを担い、実際のファイル編集は手順内で Claude が行う。

## 6つの機能

### 1. 練習計画提案

演奏の計画のリポジトリ側の `performances/scripts/capacity-check.sh`
(需要 vs 供給)と `scripts/milestone-check.sh`(マイルストーン目標日の
到来)の出力をそのまま読み、今週の練習配分案を組み立てる。決定的
スクリプトは演奏の計画のリポジトリ側に既にあるため、このスキル側に
新規スクリプトはない — 月次レビュー(person-state リポジトリで毎月発生する
Issue「月次レビュー YYYY-MM」の Cadence 割当節)から呼ばれる想定で、割当そのものはソルバ化しない
(person-state リポジトリ側の既存決定を継承)。

### 2. 合わせ調整の統合

slot-availability(`config/agents/skills/slot-availability/`)の
`judge`/`finalize` をそのまま呼ぶ。追加するのは「確定後、演奏の計画の
リポジトリ側の `[[rehearsals]]` のどの要素を更新すべきか」を決定的に
示す jq クエリのみ(TOML 書き込み自体は上記の制約により Claude が Edit
で行う)。ADR-0014 により `rehearsal.status` が保存されなくなったため、
「交渉中」の判定は `status == "negotiating"` ではなく `start` キーの
不在で行う(演奏の計画のデータで `status` フィールド自体が
スキーマから削除された)。

### 3. 会場確保(venue-search への委譲)

会場探しそのもの(候補サービスの列挙・空き確認・候補提示)は
`config/agents/skills/venue-search/` が持つ。本スキルは「合わせが確定
していて会場未定なら委譲する」「見つかった会場を `rehearsal.location` に
書き戻す」の2点だけを担い、会場探しの判断知識を重複して持たない
(還元性 — 個人練習のスタジオ予約からも venue-search を呼べるように、
演奏本番のスキルに閉じない設計、`docs/agents/venue-search.md` 参照)。

「委譲すべきか」「委譲する前に何を確認するか」は person-state リポジトリ
側の ADR-0017 が `obligations.sh` の閉じた `stage`(`book`/`propose`/
`confirm-first`/`agree-area`)として導出済みで返す。このスキルは
`stage` を読んで venue-search 呼び出しの前段(相手への確認要否)を
分岐するだけで、規則(既定会場・コマ別の確認要否)そのものはここに
複写しない(出典は private リポジトリ側のため、ここでは決定の存在だけ
を参照する)。

### 4. タイムスケジュール資料の取り込み

主催者から払い出されるタイムスケジュールのシートは形式が主催者ごとに
異なり、実例もまだ乏しいため、専用パーサは持たない。資料の項目と
演奏の計画のリポジトリ側のフィールドの対応表を SKILL.md に持ち、資料の
有無によらず同じ項目を埋める手順にした(データモデルが資料の存在を
前提にしないようにする — 依頼にあった「それの存在を前提にはしない」を
反映)。

### 5. 付随作業の確認

会場確保・ドレスコード確認・スーツ準備/クリーニング・宿泊要否判断/予約は、
演奏の計画のリポジトリ側の `performances/scripts/obligations.sh`
が演奏データから導出するビューである(ADR-0015)。このスキル側に対応する新規
スクリプトはなく、出力をそのまま読んで対応する手順のみを持つ
(「1. 練習計画提案」が capacity-check.sh/milestone-check.sh の出力を
そのまま読むのと同じ設計)。

### 6. 当日タイムテーブル・遠征の Calendar dispatch

`day_timetable` は本番の開始からの相対時刻(ISO 8601 の期間、例 `-PT2H`)と
`key`・`activity`(任意で `duration`)を、`travel.legs[]` は `key`・`mode`・
`segment` に加えて確定した `depart`・`arrive` を、演奏ファイルに持つ。時計の時刻は
書かず、射影が本番の `start` から導く。両方が書かれた区間と、`start` が確定した
当日タイムテーブルが、PR 経由で専用の射影カレンダーに反映される。`calendar_event`
(カレンダー予定 ID へのリンク)の欄は廃止された。

資料の表記(相対時刻の書き方は主催者ごとにバラバラで、実例もまだ乏しい)を
この形へ直すところは、決定的パーサを先行開発するには投資が早すぎる
(YAGNI — `docs/agents/slot-availability.md`「アダプタはコード化しなかった」
と同じ判断)。当面は Claude が対話的に読み、本番開始時刻を確認した上で、
演奏ファイルに書く手順のみを SKILL.md に持つ。実例が複数溜まった段階で、
共通する表記が見えたら決定的スクリプト化を再検討する。

## 書き込み先

確定した当日・遠征の予定の書き込み先は演奏ファイル(演奏計画のリポジトリ側)
へ出す PR であり、主カレンダーへは直接書き込まない。マージ後、person-state リポジトリが演奏フィードを
再取得して射影する。主カレンダーは本人の手入力を受け付ける場所であり、直接書き込んでよいのは候補一覧型の仮押さえである `[hold] ` だけである
(`human-task-scheduling` の手順 4、`slot-availability` の仮押さえと同じ規則)。
かつては承認後に主カレンダーへ `create_event` で書き込む手順だったが、これは
置き換え済みの古い規則である。「Claude プロジェクト管理」 カレンダーも
新規予定の送付先としては使わない。

## CI selftest

`crates/hub-resolve/tests/hub.rs`(`cargo test --workspace`、CI の rust ジョブ)は、
縮退経路のすべてと、環境変数がマーカーより優先されることを、実機の
`$HOME`/`$XDG_CONFIG_HOME` から隔離した一時ディレクトリで検査する。
ネットワークや、実際の private リポジトリへのアクセスは不要である。

## 参照

- person-state リポジトリ側の `docs/adr/0010-music-performance-planning-data-model.md`
  (このスキルが読み書きするデータモデルの決定文書)、`docs/adr/0014-
  performance-events-projection.md`(合わせ・当日の確定時刻の射影)、
  `docs/adr/0015-performance-obligations.md`(付随作業の定型化)、
  `docs/adr/0017-rehearsal-venue-proposal-policy.md`(合わせ会場の提示
  方針)。出典はいずれも private リポジトリ側のため、ここでは決定の
  存在だけを参照する。
- 演奏計画のリポジトリ側の `performances/README.md`(スキーマ・
  検証スクリプトのポインタ)
- `docs/agents/writing-style.md`(マーカー方式の先行例)
- `docs/agents/slot-availability.md`(判定コアの分離・bash+yq+jq 移植の
  先行例、YAGNI 判断の先例)
- `docs/agents/venue-search.md`(会場探しの委譲先。ハブを共有する設計)
