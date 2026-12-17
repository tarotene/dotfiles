# ラベルプリンタ(Brother PT-P710BT)を Bluetooth で使う

Brother PT-P710BT に、Linux マシン(vega)から Bluetooth でラベルデータを送信する。送信ツールは `ptlabel`(`crates/ptlabel`)で、
個人の identity マシンにのみ配備している(`home/identities/personal/label-printer.nix`)。

## PC 側に要るもの・要らないもの

| 要る | 理由 |
|---|---|
| BlueZ(`bluetoothctl`) | OS の標準。ペアリングと、ペア済みのプリンタを探すのに使う |
| 1 回だけのペアリング | 下の手順。結果は BlueZ が `/var/lib/bluetooth` に保存する(このリポジトリでは宣言しない) |
| `ptouch-print`(nixpkgs) | 文字の描画にだけ使う(`--force-tape-width` と `--writepng`) |
| `ptlabel` | 組んだ画像を Brother のラスタコマンドにして、RFCOMM で送る |

| 要らない | 理由 |
|---|---|
| プリンタドライバ・CUPS のキュー | プリンタは Bluetooth の Serial Port(SPP)でラスタコマンドを直接受け付けるので、印刷システムを経由しない |
| udev のルール | USB で繋ぐときだけ要る(`ptouch-print` が USB を開く権限)。Bluetooth の経路では使わない |
| Brother の公式ソフト | Linux 版はない。Brother の簡易説明書は「PC との Bluetooth 接続は非対応」と書いている(公式のアプリがないという意味で、通信自体はできる) |

## ペアリング(1 回だけ)

1. スマートフォンの P-touch Design&Print 2 を終了し、スマートフォンの Bluetooth をオフにする。PT-P710BT は別の端末と接続中だと、PC のスキャンに表示されない
   (2026-12-17 に vega で確認)。
2. プリンタの電源を入れ、PC の近くに置く。
3. スキャンとペアリングを 1 つの `bluetoothctl` の中で連続して行う(スキャン結果はすぐに消去されるため、別々のコマンドに分けると
   `Device … not available` になる)。

   ```sh
   bluetoothctl
   # 対話の中で:
   scan bredr          # 「PT-P710BT####」が出るまで待つ
   pair <出たアドレス>
   trust <出たアドレス>
   scan off
   quit
   ```

4. `ptlabel status` がテープ幅とエラーなしを返せば完了。

ペアリング後も、スマートフォンで印刷するときは PC との接続を切断しておく必要がある(同時接続は不可)。

## 使い方

### TUI(引数なしで起動)

`ptlabel` を引数なしで起動すると、入力欄とプレビューの画面がすぐに開く(画面の文言は英語)。プリンターとの通信はバックグラウンドで行うため、接続を待つ間も入力でき、`Ctrl+C` でいつでも終了できる。接続が完了すると、上部枠のタイトルにプリンター名・装填中のテープ・バッテリー残量が表示され、テープ欄はそのテープに固定される。接続できないときは、テープ欄を `←` `→` で選び、デザインと PNG の保存のみを行う。

操作は、一般的なフォームの TUI に合わせた。

| キー | 動作 |
|---|---|
| `Tab`・`↓` / `Shift+Tab`・`↑` | 次の欄 / 前の欄(`Enter` も文字の欄では次の欄へ) |
| 文字の入力・`Backspace`・`Delete` | カーソルの位置で編集する(文字 1〜4・QR・画像の PNG のパス・大きさ・前後の空白・枚数) |
| `←` `→`・`Home` `End`(`Ctrl+A` `Ctrl+E`)・`Ctrl+U` | 文字の欄: カーソルの移動・行の先頭と末尾・行を消す |
| `←` `→`・`Space`・`Enter` | 選択の欄(フォント・揃え・テープ): 切り替える |
| `Ctrl+P` | 印刷する(接続し直して、入っているテープが組んだテープと同じかを確かめてから送る) |
| `Ctrl+S` | 組んだ画像を、今のディレクトリに `ptlabel-<時刻>.png` として保存する |
| `Ctrl+R` | 繋ぎ直す(電源を入れ直したあと) |
| `Esc`・`Ctrl+C`・`Ctrl+Q` | 終了 |

入力が 0.3 秒止まると、プレビューを再描画する。プレビューは、ラベルを枠に収まる 2 の累乗分の 1 の比率で縮小して描画する。QR コードは、モジュールの境界がこの縮小境界に揃う位置へ配置するため、縮小してもつぶれない。

**自動電源オフ**: 本体は、無操作がしばらく続くと電源が切れる(切れると `Host is down` で接続できなくなる)。PC から電源が切れるまでの時間を変更するコマンドは見つからなかった(2026-12-17 に、サードパーティーのプロトコル解説と公開実装を調査。Brother の公式文書は未確認)。TUI は、開いている間 2 分ごとに状態を問い合わせる。これで電源オフを防げるかは、まだ実測していない。切れたときは、本体の電源を入れて `Ctrl+R` を押す。印刷時も、毎回再接続する。

### コマンド

```sh
ptlabel status                                        # テープ幅・種類・エラー
ptlabel print -t 工具箱 -t 'Tools 2026'               # 2 行(テープ幅に合わせて自動の大きさ)
ptlabel print -q https://example.com -t 'Wi-Fi'       # 左に QR コード
ptlabel print -i logo.png -t 'ラベル' -n 3            # 白黒の PNG を置いて 3 枚
ptlabel print --dry-run --tape 12 -t テスト -o a.png  # 繋がずに端末でプレビューし、PNG に書く
```

印刷の前に、組んだ画像を端末に文字で描画する。フォントは fontconfig の名前で指定する(既定は `Noto Sans CJK JP:bold`)。
プリンタは無操作で自動的に電源が切れるため、`Host is down` が出たら電源を入れ直す。

## 仕組みと根拠

- **接続**: Linux の RFCOMM ソケット(`AF_BLUETOOTH` / `BTPROTO_RFCOMM`)を直接利用する。プリンタの SDP レコードでは、SPP は
  **チャネル 2** に割り当てられている(`sdptool browse` で確認)。チャネル 1 は Apple のアクセサリ用プロトコル(iAP)であり、データを送信すると
  `ff 55 02 00 ee 10` の繰り返しが返り、Brother のステータス応答(`80 20 42 30` で始まる 32 バイト)は返らない。公開されている実装例
  (robby-cornelissen/pt-p710bt-label-maker)は既定をチャネル 1 としているが、対象の機体では動作しなかった。
- **コマンド**: Brother "Software Developer's Manual — Raster Command Reference PT-E550W/P750W/P710BT"
  (`cv_pte550wp750wp710bt_eng_raster_102.pdf`)。Brother のサイトからこの版の PDF を直接取得できなかったため、テープ幅ごとの
  印字ピン表(3.5mm: 24、6mm: 32、9mm: 50、12mm: 70、18mm: 112、24mm: 128 ピン)は、同文書の p.20「2.3 Print Area」 を写した
  nbuchwitz/ptouch(`src/ptouch/printers.py` の `PTP710BT`、取得 2026-12-17)から引用した。`ptouch-print` の表は 12mm を 76px としていて
  食い違うため、採用していない。
- **送る順**: 無効化(NUL 100 個)→ `ESC @` → `ESC i a 01`(ラスタ)→ `ESC i ! 00`(状態の自動通知を有効化。送らないと 「印刷完了」 が返らないことがあった)→ `ESC i z`(テープの種類・幅・行数)→ `ESC i M 40`(自動カット)
  → `ESC i A 01` → `ESC i K 08` → `ESC i d`(前後の送り 14 ドット)→ `M 02`(PackBits 圧縮。この機種の系統は圧縮しないとカット
  されないという注記が nbuchwitz/ptouch にある)→ 各列の `G`/`Z` → `1A`(印刷して排出)。そのあと本体から返る状態を読み、
  「印刷完了」 か 「エラー」 で終える。
- **画素の向き**: 画像の上端(y = 0)がピン `左の余白ピン数` に当たり、ピン 0 はバイト 0 の最上位ビット。24mm テープで、
  文字が欠けず、向きも正しく、QR コードが読めることを実機で確認した(2026-12-17)。24mm 以外のテープの位置は、まだ実機で確認していない。

## 参考

- Brother, "PT-P710BT Quick Setup Guide" — PC との Bluetooth 接続は非対応の記述。https://www.manualshive.com/en/manual/brother/pt-p710bt/55149?page=10 (取得 2026-12-17)
- robby-cornelissen, "pt-p710bt-label-maker"(最終コミット 2022-09-06)。https://github.com/robby-cornelissen/pt-p710bt-label-maker (取得 2026-12-17)
- Nicolai Buchwitz, "ptouch"(`src/ptouch/printers.py`・`printer.py`)。https://github.com/nbuchwitz/ptouch (取得 2026-12-17)
- Dominic Radermacher, "ptouch-print"(nixpkgs 1.7-unstable-2026-01-23)。https://dominic.familie-radermacher.ch/projekte/ptouch-print/ (取得 2026-12-17)
