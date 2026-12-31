# Waydroid(Android コンテナ)で Android 版 LINE を動かす — vega

#323。2026-12-31 に、vega(CachyOS、Intel Core Ultra 7 155U、Waydroid 1.6.3)で動いた。Android 版 LINE にサブ端末として
ログインし、メイン端末の iPhone の LINE も引き続き使えることを、本人が確かめた。

Chromium の `--app` 方式の LINE(`home/identities/personal/line.nix`)は、Chrome 版の LINE を使っている。Chrome 版は
2027-01-26 に提供が終わる(LINE ヘルプ「【終了】Chrome版およびWhale版LINE」、更新 2026-11-24、
<https://help.line.me/line/smartphone?contentId=200001456&lang=ja>、取得 2026-12-31)。

## 宣言したもの

| 何 | どこ | 理由 |
|---|---|---|
| `waydroid` | `home/hosts/vega/pacman.nix` | root のコンテナ実行環境と kernel の binder が必要。system layer(ADR-0001) |
| `python-pyclip`・`wl-clipboard` | 同上 | PC と Android のクリップボードの共有 |
| `waydroid-script-git`(AUR) | 同上 | `libhoudini` を入れる道具 |

次の手順で入るもの(Android のイメージ、`libhoudini`、ufw の規則、端末の登録)は、宣言にない。

## 人の手順(vega の端末で、1 手順ずつ)

1. **初期化する。** Play ストアから LINE を入れるので、`GAPPS` を選ぶ。

   ```sh
   sudo waydroid init -s GAPPS
   ```

   - 完了確認: `/var/lib/waydroid/images` に `system.img` と `vendor.img` がある(合わせて約 3 GB)。
2. **ufw を開ける。** ufw が有効なので、開けないと Android から外に出られない見込み(開けずに試してはいない)。
   公式文書(<https://docs.waydro.id/debugging/networking-issues>、取得 2026-12-31)の例は全体を緩めるので、`waydroid0` に絞る。

   ```sh
   sudo ufw allow in on waydroid0 to any port 53
   sudo ufw allow in on waydroid0 to any port 67 proto udp
   sudo ufw route allow in on waydroid0
   ```

3. **ARM のアプリを動かす部品を入れる。** 入れないと、Play ストアの LINE が
   「Your device isn't compatible with this version」になる。Intel の CPU には `libhoudini` を使う。

   ```sh
   sudo waydroid-extras -a 13 install libhoudini
   ```

   - 外すとき: `sudo waydroid-extras -a 13 uninstall libhoudini`。
   - Android 13 で起動しなくなったという報告がある
     (<https://github.com/casualsnek/waydroid_script/issues/237>、取得 2026-12-31)。vega では起きなかった。
4. **起動する。** 自動起動にはしていない。

   ```sh
   sudo systemctl start waydroid-container
   waydroid session start      # 動かしたままにする
   waydroid show-full-ui       # 別の端末で
   ```

   - 完了確認: `Android with user 0 is ready` が出て、ホーム画面が開く。
5. **端末を Google に登録する。** 公式文書(<https://docs.waydro.id/faq/google-play-certification>、取得 2026-12-31)の
   コマンドで `android_id` を読み、<https://www.google.com/android/uncertified> に登録する。数分待ってから
   `waydroid session stop` で起動し直す。

   ```sh
   sudo waydroid shell -- sh -c "sqlite3 /data/data/*/*/gservices.db 'select value from main where name = \"android_id\";'"
   ```

   - Google のログインで、PC の USB の YubiKey は使えない見込み(Waydroid に渡す設定が見つからなかった。実際に試してはいない)。
6. **LINE を入れて、サブ端末としてログインする。** 先に iPhone の LINE で「ホーム」>「設定」>「アカウント」>「ログイン許可」を
   オンにする。Android の LINE で「ログイン」>「サブ端末」>「OK」と進み、出た QR コードを iPhone で読む
   (<https://help.line.me/line/smartphone?contentId=20018574&lang=ja>、取得 2026-12-31)。
   **電話番号の入力や引き継ぎの画面になったら、進まない。**
   - 完了確認: トークの一覧が出て、iPhone の LINE も使える。
7. **日本語入力。** Play ストアの Gboard に日本語を足す。切り替えは Gboard の側で行う。

次回からは、アプリ一覧の「LINE」(Waydroid が作る項目)で開ける。

## 制限

- LINE は、エミュレーター(仮想環境)をサポート外としている
  (<https://help.line.me/line/android?contentId=10002433&lang=ja>、取得 2026-12-31)。
- PC の `Ctrl+Space` は、Android の入力の切り替えに届かない。原因は未調査。
- 通知と通話は未確認。
- Waydroid のイメージを更新すると、`libhoudini` の入れ直しが必要になることがある
  (<https://ivonblog.com/en-us/posts/waydroid-tips>、取得 2026-12-31)。
