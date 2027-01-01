# 起動時の LUKS の解錠を、YubiKey のタッチに替える — CachyOS

起動のたびに LUKS のパスフレーズを入力する代わりに、挿してある YubiKey(FIDO2)に触れるだけで解錠する。
パスフレーズは消さずに残すので、YubiKey がないときは従来どおりパスフレーズで開く。

2027-01-01 に、vega(CachyOS、systemd 263、cryptsetup 2.8.9、mkinitcpio、Limine 12.12.0、YubiKey 1 本)で、
下の「人の手順」の 1〜5 を実行し、YubiKey を挿したまま再起動してタッチだけで開くことを確かめた。起動の記録
(`journalctl -b`)には、`systemd-cryptsetup` の `Asking FIDO2 token for authentication.` と
`Please confirm presence on security token to unlock.` が出力される。
YubiKey を抜いた起動では、11 秒後に `Timed out waiting for security device, aborting security device based authentication attempt.` が表示されて
パスフレーズ入力へ移り、従来のパスフレーズで開くことも確かめた。

## 前提(読んで確かめたもの)

| 何 | 確かめ方 | vega の結果 |
|---|---|---|
| LUKS の版が 2 | `lsblk -o NAME,FSTYPE,FSVER` | `crypto_LUKS 2` |
| initramfs が systemd 系 | `/etc/mkinitcpio.conf` の `HOOKS` に `systemd` と `sd-encrypt` | あり |
| systemd が FIDO2 に対応 | `systemctl --version` に `+FIDO2` | あり |
| `libfido2` が入っている | `pacman -Q libfido2` | なし(`packages/declarative/pacman-packages.txt` に追加した) |
| カーネル引数の置き場 | `/etc/default/limine` の `KERNEL_CMDLINE[default]` | `rd.luks.uuid=<LUKS の UUID>` がある |

- `sd-encrypt` の hook は、`/usr/lib/libfido2.so*` があるときだけ initramfs に取り込む
  (`/usr/lib/initcpio/install/sd-encrypt`)。`libfido2` を入れたあとに、initramfs を作り直す必要がある。
- YubiKey の FIDO2 は、GPG の署名(CCID)とは別の口(HID)を使う。`scdaemon` の設定には触れない。
- 登録する資格情報は、YubiKey の常駐の枠(discoverable credential)を使わない。

## 決めたこと

- **タッチのみ(PIN なし)で登録する。** 解錠の条件は「YubiKey を持っていること」だけになる。機体と YubiKey を
  同時に失うと開く。PIN も求めるなら、手順 2 の `--fido2-with-client-pin=no` を外す(既定は `yes`)。
- **パスフレーズの鍵スロットは消さない**(`--wipe-slot` を使わない)。YubiKey の紛失・故障のときの予備にする。
- TPM2 での無操作の解錠は採らない。Secure Boot と計測された起動の経路を組んでいない構成では、機体だけを
  失ったときにログイン画面まで起動する。

出典は、この機体の man ページ(systemd 263): `systemd-cryptenroll(1)` の `--fido2-device=`・
`--fido2-with-client-pin=`・`--fido2-with-user-presence=`、`systemd-cryptsetup-generator(8)` の
`rd.luks.options=`、`crypttab(5)` の `fido2-device=`・`token-timeout=`(取得 2027-01-01)。

## 人の手順(機体の端末で、1 手順ずつ)

`<LUKS の UUID>` は、`/proc/cmdline` の `rd.luks.uuid=` の値。`<LUKS のデバイス>` は、`lsblk -o NAME,FSTYPE,UUID` で
その UUID を持つ行(例: `/dev/nvme1n1p2`)。

1. **`libfido2` を入れ、YubiKey が認識されることを確かめる。** YubiKey を 1 本だけ挿す。

   ```sh
   ./scripts/install-packages.sh
   systemd-cryptenroll --fido2-device=list
   ```

   - 完了確認: 一覧に YubiKey の行(`/dev/hidraw…`)が 1 行表示される。
2. **LUKS に YubiKey を登録する。** 既存のパスフレーズを求められたら入力し、YubiKey が点滅したら触れる(2 回の場合がある)。

   ```sh
   sudo systemd-cryptenroll --fido2-device=auto --fido2-with-client-pin=no --fido2-with-user-presence=yes <LUKS のデバイス>
   ```

   - 完了確認: `New FIDO2 token enrolled as key slot N.` が表示される。`sudo systemd-cryptenroll <LUKS のデバイス>` の一覧に、
     `password` と `fido2` の両方の行がある。
   - 予備の YubiKey があれば、挿し替えて同じコマンドをもう一度実行する。
3. **起動時に YubiKey を試すよう、カーネル引数を追加する。** `/etc/default/limine` の `KERNEL_CMDLINE[default]` の
   引用符の中の末尾に、空白で区切って次を加える。ほかの値は変えない。

   ```text
   rd.luks.options=<LUKS の UUID>=fido2-device=auto,token-timeout=10
   ```

   `token-timeout=10` は、YubiKey が見つからないときにパスフレーズの入力へ移るまでの秒数(既定は 30 秒)。
4. **initramfs とブートエントリを作り直す。**

   ```sh
   sudo limine-mkinitcpio
   ```

   - 完了確認: `sudo grep -c 'fido2-device=auto' /boot/limine.conf` が 1 以上を出力する(vega では 2)。
5. **再起動して確かめる。** YubiKey を挿したまま起動し、光ったら触れる。

   - 完了確認: パスフレーズを入力せずにログイン画面まで進む。`cat /proc/cmdline` に `rd.luks.options=` がある。
   - YubiKey を抜いて起動し、10 秒ほどでパスフレーズの入力に移って、従来どおり開くことも確かめる。待っている間に
     YubiKey を挿せば、タッチで開く(`crypttab(5)` の `token-timeout=`。vega では未実測)。

## 戻し方

- 起動で詰まったら、パスフレーズで開く(鍵スロットは残っている)。Limine のメニューでスナップショットの
  エントリを選んでも、変更前の引数で起動できる。
- やめるときは、手順 3 で足した引数を消して手順 4 を実行し、`sudo systemd-cryptenroll --wipe-slot=fido2 <LUKS のデバイス>` で
  登録を消す。
