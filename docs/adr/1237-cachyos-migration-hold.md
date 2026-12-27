# ADR-1237 — CachyOS への移行(#249)を保留し、固まりの記録で再訪の条件を確かめる

- Status: Accepted(保留は 2026-12-27 の Amendment で vega について解除した。vega を CachyOS へ移行する)
- Date: 2026-10-28
- Issue: No-Issue(#249 は保留の記録として open にしていたが、2026-11-11 の棚卸しで閉じ、この ADR を保留の正本にした。再訪の条件が成立したら、この ADR を改訂する)

## Context

#249 は、全ホストを COSMIC Desktop on CachyOS へ段階的に移行する構想で、動機は 3 つ: 性能(カーネルのチューニング、x86-64-v3 ビルド)、
AUR/pacman のエコシステム、学習。vega の「GUI が数秒固まる」が、性能の動機の中心だった。

2026-10-26 の分析(#249 のコメント)は、CachyOS の各要素を症状に当てて、「効くとは言えない」と結論した。効きそうな部分の多くは
Pop!_OS のままで得られる、という内容である(同コメントに出典と取得日。本線では再確認していない)。そのうえで、前提が 2 つ変わった。

- vega は 2026-10-27 02:54 に `apt full-upgrade` した(`/var/log/apt/history.log`、読んだ)。kernel は `7.2.6-76070206-generic`(読んだ)。
  分析の「更新待ち 1141 件」「kernel 6.17.4」は過去の値になった。
- 症状の原因の一つとされた system76-scheduler の nice 12 は、#1056 の drop-in で nice 0 に直した(`docs/operations.md`)。

2026-10-28 の #249 の追記には、会社用の EDR の installer が Pop!_OS 24.04 の deb を前提にしていること、CachyOS での会社の許容と
センサーの対応は未確認であること、fcitx5 の daemon を home-manager で持つ構成が Arch でも成り立つかは未検証であることが書かれている
(Arch Linux・CrowdStrike の公開ページの引用つき。本線では未再読)。

## Decision

**移行を保留する。** 動機のうち性能は、更新後の実測が出るまで根拠にしない。AUR と学習だけを理由にした移行は、今は選ばない。
`home-manager` が user 環境の単一正本である三層モデル(ADR-0001)は、移行しても変わらない。

再訪する条件は、次の 3 つのどれかが成立したときとする。

1. 更新済みの状態(`apt full-upgrade` 後、nice 0 の drop-in 後)でも、固まりがビルド中などの CPU の負荷が高い区間に重なって残る。
   (固まりが PSI の CPU の圧力の高い区間に重なる → まず scheduler の優先度を直し、それでも残れば BORE を試す根拠になる。
   固まりの間も PSI が低く cosmic-comp の CPU が跳ねる → 合成器の問題で、上流に報告する。#249 の判定表のとおり。)
2. apt と nix のどちらにも無く、AUR にしか無い必要なパッケージが出る。
3. 会社の EDR の提供元が、Arch 系(CachyOS)での動作を明言する。

①を確かめるために、固まりの記録を取る。道具は、#249 の手順が指名している **atop**(nixos-26.05 の 2.12.1)の raw 記録を、vega の
user service として回す。自前の timer で `/proc/pressure/*` を記録する案は、atop の raw ファイルが PSI を持つので採らない。

### 実測(2026-10-28、vega、一般ユーザー、使い捨ての `HOME`)

- `atop -w <file> 5` が root 無しで動き、`atop -r <file> -P PSI` に CPU・メモリ・IO の圧力の行が出る(avg10・avg60・avg300・累積)。
- 1 サンプルあたり約 8 KB(31 サンプル = 261 KB)。10 秒間隔で 1 日 約 65 MB。3 日分を残して消す。
- root が要るのは短命なプロセスのアカウンティング(`atopacctd`)で、持たない。固まりの前後の区間を見るには足りる、という判断(未検証)。

### 採らなかった案

- apt と pacman の対応表と、漏れを検出する CI: 移行を決めた後なら価値があるが、system-manager でシステム層を宣言する #1228 と方向がぶつかる。
- 手で atop を回す(Issue の手順のまま): 記録を取り忘れる。service にして、取り忘れを無くす。

## Consequences

- 現在の合意は「保留」。条件①〜③が成立したら、この ADR を改訂して、移行するか見送りを確定する。#249 は 2026-11-11 に閉じた(下の「残る作業と未確認の事項」)。
- vega は atop の raw ファイルを `~/.local/state/atop/atop_YYYYMMDD` に溜める(3 日分、約 200 MB)。固まったら `logger -t freeze-mark …` で印を付けて、
  `docs/operations.md` の「Freeze trace」で該当区間を開く。
- PSI の値の読みを、固まりと突き合わせる作業は人の判断で、記録が 1〜2 日溜まってから行う。

## 執行点

- `home/hosts/vega/atop-trace.nix`
- `home/hosts/vega.nix`
- `pipeline-map.toml`

## 残る作業と未確認の事項(2026-11-11、#249 から移した)

この節は決定を変えない。#249(CachyOS への移行構想の Issue)を閉じたので、Issue にしか無かった残りを、保留の正本であるこの ADR に
移した(ADR-1529 D1 の置き場 4「保留の裁定・再訪の条件」)。#249 の本文とコメント(2026-10-26 の分析、2026-10-28 の再検討)は、
経緯と出典の記録として読める。

- 残る作業: 条件①の判定は人が行う。atop の記録と `freeze-mark` の印を、PSI の CPU の圧力と突き合わせる作業である。2026-11-11 の
  時点で、判定の結果は Issue と ADR のどこにも見つからない。固まりが起きて印を付けたら、`docs/operations.md` の「Freeze trace」の
  手順で該当の区間を読み、結果をこの ADR に追記する。条件のどれかが成立したら、この ADR を改訂して、移行するか見送るかを確定する。
  移行を採ると決めたら、そのときに新しい Issue を起こす。
- 未確認のまま残す事項(再訪したときの調査の起点。詳細と出典は #249 の本文):
  - 会社用 EDR が Arch 系に対応しているか。会社が CachyOS を許容するか。
  - fcitx5 の daemon を home-manager で持つ構成が、Arch の `fcitx5-qt` と共存できるか。
  - システム層の apt パッケージに対応する pacman の候補(`base-devel`・`systemd-libs`・`pkgconf`・`arm-none-eabi-gcc`/
    `arm-none-eabi-newlib`・`gnupg` に含まれる `scdaemon`・`tailscale`・`ufw`)が、ABI と起動の面で使えるか。
  - bootstrap の CachyOS 対応。今の `bootstrap.sh` は CachyOS を検出すると、何も変えずに止まる。
  - CI の apt `--dry-run` に相当する、pacman 側の検査。
- 範囲外: nix 閉包の x86-64-v3 ソースビルドと自前のバイナリキャッシュは、この構想とは別の検討項目で、起票していない。
- 執行点の訂正: `home/modules/atop-trace.nix` は `home/hosts/vega/atop-trace.nix` に移った(`pipeline-map.toml` の `atop-trace`
  ノードの `entity`)。上の「執行点」の節を直した。

## Amendment (2026-12-27 — 保留を解き、vega を CachyOS へ移行する)

Issue: #2007(実機での移行確認と、移行後に残る宣言の切り替えを含む。上の「移行を採ると決めたら、そのときに新しい Issue を起こす」に該当)。

Decision の「移行を保留する」を、vega について改める。**vega を CachyOS へ移行する**(本人の決定、2026-12-17。再インストールは 2026-12-28 の予定)。

- 決め方: 再訪の条件 ①〜③ のいずれかが成立したためではない。本人が条件の成立を待たずに決めた。性能の動機は、この Amendment でも根拠にしていない(更新後の実測に基づく判定はしていない)。
- 条件①(固まりが残る): 判定結果は、この ADR に追記されていない(2026-12-27 に全文を確認した)。atop の記録(`home/hosts/vega/atop-trace.nix`)は、移行の前後を比較する材料として残す。
- 条件②(AUR にしかないパッケージ): 成立の記録はない。
- 条件③(会社の EDR): vega には該当しない。vega は個人の identity の機体であり、会社の EDR は導入されていない(2026-12-27 に vega で確認: `systemctl list-unit-files` の 487 件に `falcon`・`crowdstrike` などの一致は 0 件、`dpkg -l` に一致は 0 件、`/opt` に該当ディレクトリはない)。
- 範囲: vega のみ。arcturus(会社の identity の機体)は Pop!_OS のままで、条件③は arcturus について残る。arcturus を移行するかどうかは、この Amendment では決めない。
- 三層モデル(ADR-0001)は変えない。vega の system 層の管理が、apt から pacman と AUR に替わる。user 環境の正本は home-manager のまま。

### system 層の宣言と適用

- 分類: `bootstrap.sh` の `classify_os` は、`ID=cachyos` だけを `pacman` に分類する。`ID_LIKE` は読まず、Arch・Manjaro は対応外のままにする(確かめていない distro を pacman に流さない)。
- 適用: `scripts/install-packages.sh` の 1 本に、パッケージ管理の分岐(`--manager apt|pacman`)を追加した。別のスクリプトにしないのは、`/etc` と `/usr/share` に配るファイル(probe-rs の udev の規則、`/tmp` の保持、polkit の action)が、apt と pacman で同じだからである。
- 一覧: 公式リポジトリの名前は `packages/declarative/pacman-packages.txt` に、AUR の名前は `packages/declarative/aur-packages.txt` に書く。前者は `pacman -S` に、後者は `paru -S` に渡る。ファイルが導入手段を決めるため、AUR の名前が `pacman` に渡ることはない。vega だけの分は `home/hosts/vega/pacman.nix` が連結して配備する(apt の `dotfiles.apt.extraPackages` と同じ解決順)。
- AUR の導入には `paru` を使う。`paru` と `yay` は、どちらも CachyOS の `cachyos` リポジトリにある(CachyOS, packages.cachyos.org の検索 API、<https://packages.cachyos.org/api/search?search=paru>、取得 2026-12-27)。CachyOS が既定でどちらを入れるかは未確認なので、一覧に `paru` を書いて、既定に依存しないようにする。
- apt との対応は、一覧の各項目のコメントに書いた(名前の照合: Arch Linux, package search API、<https://archlinux.org/packages/search/json/>、取得 2026-12-27。AUR, RPC v5、<https://aur.archlinux.org/rpc/v5/info>、取得 2026-12-27)。
- 対応を置かなかったもの: `fcitx5-qt`(下の「『未確認のまま残す事項』の現状」の fcitx5 の項)、`lightdm`、`bridge-utils`、`gnome-software-plugin-flatpak`、`system76-driver-nvidia`、`ros-kilted-desktop`。理由は`packages/declarative/pacman-packages.txt`と`home/hosts/vega/pacman.nix`のコメントに書いた。ROS の置き場と System76 のドライバーの要否は、Issue に残した。
- 宣言の外で手動導入されていた apt のパッケージ(`detect-drift` が報告する分)は、一覧に移していない。分類規則(#4)のとおり、理由を書けるものだけを宣言に入れる。

### 「未確認のまま残す事項」の現状(2026-12-27)

- 会社用 EDR と会社の許容: vega には当たらない(上)。arcturus については未確認のまま。
- fcitx5: Arch の `fcitx5-qt` は `fcitx5` 本体に依存し、`fcitx5` は `/etc/xdg/autostart/org.fcitx.Fcitx5.desktop` を含む(archlinux.org の `fcitx5-qt` の depends と `fcitx5` のファイル一覧、取得 2026-12-27)。入れると、home-manager の daemon と二重に起動する状態になるので、`fcitx5-qt` は一覧に入れない。`fcitx5-gtk` は `glib2` だけに依存する。宣言した pacman の GUI は GTK 系である。home-manager の daemon と `fcitx5-gtk` の組で入力できるかは、未実測。
- pacman の候補: パッケージ名がリポジトリにあることは確かめた。CachyOS の実機でインストールできること、ABI と起動の面で使えることは未実測。`libudev` のヘッダは `systemd-libs` に、newlib のヘッダは `arm-none-eabi-newlib` に含まれる(各パッケージのファイル一覧、取得 2026-12-27)。`scdaemon` は `gnupg` に含まれ、`gnupg` は内蔵の CCID ドライバーのために `libusb` に依存する(`gnupg` の depends)。
- bootstrap の CachyOS 対応: 実装した。Pop!_OS の上で `os-release` を `ID=cachyos` に差し替えた `--dry-run` は、pacman の経路を通った。CachyOS の実機では未実測(Determinate の Nix の導入、`ID=cachyos` の読み取り、`pacman`・`paru` の実行)。
- `/tmp`: Arch は、systemd の既定のとおり `/tmp` が tmpfs になる(ArchWiki, "Tmpfs"、<https://wiki.archlinux.org/title/Tmpfs>、取得 2026-12-27)。`/etc/tmpfiles.d/tmp.conf` の上書きだけでは再起動で消えるため、`/tmp` が tmpfs のときは `tmp.mount` を mask する処理を、同じスクリプトに追加した。CachyOS がこの既定を変えているかは未確認。
- CI: pacman の経路の `--dry-run` を追加した。一覧を読めることだけを確かめ、インストールできるかは確かめない。apt と pacman の対応漏れを検出する CI は、今回も置かない。移行が済むと vega の apt の宣言は消え、突き合わせる対象が残らないためである。

### 執行点

- `bootstrap.sh`
- `scripts/install-packages.sh`
- `packages/declarative/pacman-packages.txt`
- `packages/declarative/aur-packages.txt`
- `home/hosts/vega/pacman.nix`
- `.github/workflows/ci.yml`
