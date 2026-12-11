# Wi-Fi のローミングの失敗のあとの品質低下と、wifi-watchdog

同じ SSID の AP が複数ある場所で、AP を切り替えた(ローミングした)あとに通信の品質が落ち、Wi-Fi を
オフにしてオンに戻すと直る、という症状への対処の記録。対処の実体は `crates/wifi-watchdog`(判定と常駐のループ)と
`home/modules/wifi-watchdog.nix`(user service とショートカット)で、arcturus で有効にしている。

## 実測(2026-12-11、arcturus の 30 日分の journal)

機体: Intel Wi-Fi 7 BE201(PCI `8086:a840`)、ドライバ `iwlmld`、ファームウェア `106.c88d33af.0`
(`bz-b0-fm-c0-c106`)、kernel 7.2.6、NetworkManager 1.46.0、wpa_supplicant 2.10。接続先の AP は、
802.11r(`FT/PSK`)・802.11k・802.11v・BSS Load を出している。接続プロファイルの `key-mgmt` は `wpa-psk`。

- 30 日間で、接続とローミングが 388 回、GUI からの Wi-Fi オフ(NetworkManager の `radio-control`)が 6 回あった。
- オフの 6 回のうち 5 回は、直前(1.5〜23 分前)に同じ流れがあった。
  1. カーネルが `authentication with <ローミング先> timed out` を出す(3 回試して諦める)。
  2. wpa_supplicant が別の AP に接続する。
  3. 電波は強いのに、送信レートが低い。
- 接続直後の送信レートが 150 Mbit/s 未満だった割合(電波が -60 dBm 以上の接続に限る): タイムアウトのあとの接続は
  85%(39 件中 33 件)、それ以外の接続は 44%(129 件中 57 件)。
- 例: -45 dBm で 58.5 Mbit/s。オフ/オンのあと、同じ AP に -44 dBm・286.7 Mbit/s でつながった。AP の選び方だけでなく、
  端末側(ドライバ・ファームウェア)の状態も原因に入っていると見ている(推論。ドライバの内部状態は直接は読めない)。
- `iwlwifi: missed beacons exceeds threshold, but receiving data. Stay connected, Expect bugs.` が 30 日で 147 回出ていたが、
  オフの直前とは重ならない。別の事象として扱う。

## 一次ソースから分かったこと(取得 2026-12-11)

- **ローミングに失敗すると、そのまま切断になる。** mac80211 は、新しい AP の認証より前に今の接続を切る
  (`disconnect from AP %pM for new auth to %pM` のあと `ieee80211_set_disassoc`)。試行は `IEEE80211_AUTH_MAX_TRIES 3`。
  Linux v7.2 `net/mac80211/mlme.c`(<https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/tree/net/mac80211/mlme.c?h=v7.2>)。
- **2 番手の AP に居座りやすい。** wpa_supplicant 2.10 は、認証に失敗した AP を 1〜2 回目は 10 秒だけ候補から外す
  (`wpa_supplicant/bssid_ignore.c`)。乗り換えの判定(`events.c` の `wpa_supplicant_need_to_roam_within_ess`)は、
  今の電波が強いほど大きな改善を求める(-70 dBm 以上なら 5 dB)。
  hostap `hostap_2_10`(<https://w1.fi/cgit/hostap/plain/wpa_supplicant/events.c?h=hostap_2_10>)。
- **バックグラウンドスキャンの間隔は変えられない。** NetworkManager 1.46 は、見たことのある BSSID が 2 つ以上の
  プロファイルに `simple:30:-65:300`、それ以外に `simple:30:-70:86400` を固定で渡す。プロファイルにも
  NetworkManager.conf にも設定項目はない。`src/core/supplicant/nm-supplicant-config.c` l.619–668
  (<https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/raw/1.46.0/src/core/supplicant/nm-supplicant-config.c>)。
- **802.11r(FT)は、おそらく使われていない(推論・未確認)。** NetworkManager が `FT-PSK` を足すのは、wpa_supplicant が
  インターフェースの能力に `wpa-ft-psk` を報告するときだけ(同じファイルの l.896–902)。wpa_supplicant がそれを報告するのは、
  ドライバが nl80211 で AKM を通知したときだけで、v7.2 の iwlmld はそれを通知していない。確かめ方は下の「確かめ方」。
- **`Expect bugs` の分岐。** 19 個以上のビーコンを逃したが、直近でデータは受けているので、接続を保って何もしない。
  Linux v7.2 `drivers/net/wireless/intel/iwlwifi/mld/link.c` l.616–625。
- **ファームウェア。** linux-firmware には c107 があるが、kernel 7.2 は `IWL_BZ_UCODE_CORE_MAX 106` で c106 までしか読まない。
- **NetworkManager の dispatcher には、ローミングのイベントがない**(`nm-dispatcher.c` の action の一覧)。このため、
  監視は dispatcher ではなく、カーネルのログと定期の測定で行う。
- 「ローミングの失敗のあと遅くなり、Wi-Fi のオフ/オンで直る」に一致する既知の不具合報告は、見つからなかった
  (kernel bugzilla・linux-wireless・フォーラムを検索。未確認)。近い報告: Arch Linux のフォーラムの BE200 の
  認証タイムアウト(AX211 でも同じで、AP 側の可能性が示されている。<https://bbs.archlinux.org/viewtopic.php?id=307720>)。

## wifi-watchdog の判定と動作

- 引き金: `journalctl -k -f` の `authentication with … timed out` と `… for new auth to …`(ローミング)と、60 秒ごとの定期の測定。
  ローミングを見たら 20 秒待って測り、その後 3 分間は 10 秒ごとに測る。
- 測定: 既定ゲートウェイへの `ping` 10 回(通信がないと送信レートが下がるので、先に少し流す)と、`iw dev <if> station dump` の
  `signal avg`・`tx bitrate`。既定経路が Wi-Fi でないとき(有線接続中など)は測らない。
- 劣化の判定(`crates/wifi-watchdog/src/lib.rs` の `Judge`): 電波が -65 dBm 以上なのに、送信レート 120 Mbit/s 未満が 3 回続いたとき、
  または ping の損失が 20% 以上のとき。電波が弱いときのレートの低さは数えない。
- 行動(`decide`):
  - `observe`(既定): 通知だけ(10 分に 1 回まで)。通信は切らない。
  - `auto`: GUI と同じ `nmcli radio wifi off` → 2 秒 → `on` を行い、事後に通知する。10 分に 1 回、1 時間に 3 回まで。
    上限を超えたら通知だけ。
- 記録: すべての測定と判定を `~/.local/state/wifi-watchdog/samples.jsonl` と journal(`journalctl --user -u wifi-watchdog`)に
  1 行ずつ書く。BSSID は手元の記録にだけ置く。
- 手動: `wifi-watchdog refresh`(または `Super+Shift+W`)で、同じオフ/オンを 1 回行い、前後の電波とレートを通知する。
  `wifi-watchdog check` は 1 回だけ測って JSON を出す。
- ショートカットは、`~/.config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/custom` がないときだけ置く(COSMIC が
  実行時に書き換えるため)。すでにそのファイルがある機体では、そのファイルの `{ … }` の中に
  `config/cosmic-shortcuts/custom` の行を手で足す(COSMIC の設定アプリからも足せるはずだが、画面の名前は未確認)。書式は cosmic-settings-daemon の
  `Action::Spawn(String)`(<https://github.com/pop-os/cosmic-settings-daemon/blob/master/config/src/shortcuts/action.rs>)。
- service に `NoNewPrivileges` を付けない。arcturus は特権なしの ICMP が無効(`net.ipv4.ping_group_range = 1 0`)で、
  `/usr/bin/ping` はファイルケーパビリティ(`cap_net_raw=ep`)に頼っており、`NoNewPrivileges` はそれを無効にする。
- user service から `nmcli` で Wi-Fi を切り替えられることは、`systemd-run --user nmcli general permissions` で
  `enable-disable-wifi`・`network-control` が `yes` であることで確かめた。

## しきい値の見直し

最初の 1 週間は `observe` で回し、`samples.jsonl` の `degraded` の行と、本人が実際に遅いと感じた時刻を突き合わせる。
誤検知(遅くないのに `degraded`)がなければ、`home/hosts/arcturus.nix` の `mode` を `auto` にする。誤検知があれば、
`Thresholds` の既定値(`min_signal_dbm`・`low_tx_mbps`・`consecutive`)を記録に合わせて直す。

## 根本対策の候補と、再訪の条件

- **iwd に切り替える**(NetworkManager の `wifi.backend=iwd`)。iwd は、ドライバの AKM の通知に頼らずに FT-PSK を使い
  (`src/wiphy.c`)、`RoamRetryInterval`(既定 60 秒)でローミングの再試行を制御できる。NetworkManager では experimental 扱いで、
  システム層(apt と `/etc/NetworkManager/conf.d`)の変更になる。再訪の条件: 観察の 1 週間で劣化の検知が週 3 回以上あったとき。
- **FT が使われていないことを確かめる。** 本人の端末で次を実行し、出力の `KeyMgmt` に `wpa-ft-psk` があるかを見る
  (root が要る。読み取りだけ)。
  ```sh
  sudo busctl --system get-property fi.w1.wpa_supplicant1 "$(sudo busctl --system call fi.w1.wpa_supplicant1 /fi/w1/wpa_supplicant1 fi.w1.wpa_supplicant1 GetInterface s wlp0s20f3 | awk '{print $2}' | tr -d '"')" fi.w1.wpa_supplicant1.Interface Capabilities
  ```
- **カーネルを上げる。** c107 以降のファームウェアを読めるカーネルが来たら、`samples.jsonl` の劣化の頻度を前後で比べる。
- **AP 側。** 認証のタイムアウトと `denied authentication (status 37)` は、AP 側の負荷分散やバンドステアリングでも起きる。
  ネットワークの管理者に伝えるときは、時刻と BSSID を手元の `samples.jsonl` と journal から添える。
