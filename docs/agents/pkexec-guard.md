# pkexec-guard — agent セッションから root 権限コマンドを polkit 経由で許す

`crates/pkexec-guard`(Rust、ADR-0024)の設計根拠。PR #326「sudo パスワードを
pinentry 経由の SUDO_ASKPASS で渡す」を再開する grill セッション(2026-09-28)
で安全性を裁定し直した結果の設計。#326 自体は不採用として close し、この PR
が代わりの設計を実装する。

## 動機

Claude Code(および Codex CLI / Copilot CLI)の Bash ツール実行には制御端末が
ない。`tty` は「not a tty」を返し、`/dev/tty` も開けない。そのため `sudo` を
含むコマンドは「a terminal is required to read the password」で即座に失敗し、
apt 層の適用(`scripts/install-packages.sh`)のような root 権限が必要になる単発の
確認・操作は、人間が端末から起動するしかなかった。

## 採らなかった設計: SUDO_ASKPASS

PR #326 は当初、`SUDO_ASKPASS` helper が pinentry に生の Assuan プロトコルで
`GETPIN` を発行し、得たパスワードを **stdout に平文で返す**方式だった。
`permissions.ask` によるコマンド単位の確認と pinentry への入力を「二段承認」
として安全性を論証していたが、再開にあたって裁定し直した結果、次の 3 点で
不採用とした。

1. **#348 → #421 が確定した事実と衝突する。** #348 は、`pinentry-gnome3` に
   生の Assuan `GETPIN` を直接送ると、人間の操作なしに実際のログイン
   パスワードが `PASSWORD_FROM_CACHE`(libsecret 経由の外部パスワード
   キャッシュ)として返ってくることを実機で 2 回再現した。#421 は
   `services.gpg-agent.noAllowExternalCache = true` でこの経路を
   `gpg-agent` 自身からは塞いだが、ADR-0003 Amendment 5 item 2 が明記する
   とおり、**同じ uid のプロセスが pinentry を直接叩く経路は塞げない**
   残余リスクとして受け入れた。SUDO_ASKPASS 方式は、まさにその経路を
   正規の手順として使ってしまう。
2. **helper の stdout は agent から読める。** agent(プロンプト
   インジェクションされた場合を含む)が `$SUDO_ASKPASS` を直接実行すると、
   「sudo」と題した本物と見分けのつかないダイアログが出る。人間がそこに
   入力した値は、そのまま tool 出力・トランスクリプト・API に流れる。
   呼び出し元プロセスを検査する対策も、`exec > >(tee …)` してから exec
   すれば stdout だけ横取りしてすり抜けられるため、検出止まりで表現不可能
   にはできない。
3. **auto mode では「二段承認」が一段に落ちる。** #348 の記録が示すとおり
   auto mode(分類器が permission ask を代行するモード)も使われており、
   その場合コマンドを目視する関所が失われ、残る人間の関所は pinentry
   ダイアログだけになる。pinentry のダイアログにはどのコマンドが root で
   実行されるかが一切表示されない。

代わりに polkit(`pkexec`)を使う——パスワードは root 側の
`polkit-agent-helper-1` が検証するだけで agent の出力には一切出ない。しかも
`pkexec` は既にどのホストにも入っており、**agent は今でも guard なしで任意の
`pkexec` を叩ける**。この PR の実体は、既にある経路を絞る guard である。

## 仕組み

PreToolUse(`Bash`、matcher のみで `if` は付けない — 後述)専用。

### 不変条件

1. **ダイアログに映った文字列 = 実際に root で動く argv。** pkexec(1)の
   ダイアログは `cmdline_short`(polkit-org/polkit `src/programs/pkexec.c`
   tag 124)を表示する。このロジックは argv を空白で連結し、80 文字を
   超えると先頭 38 文字 + ` ... ` + 末尾 37 文字に省略する
   (https://raw.githubusercontent.com/polkit-org/polkit/124/src/programs/pkexec.c、
   取得 2026-09-28)。省略が起きると、実際に実行される引数の一部がダイアログ
   に表示されなくなる。この guard は複合コマンド・展開・80 文字超をすべて
   deny する。
2. **パスワードは同じ uid のパイプを通らない。** 上記「採らなかった設計」の
   経路の再導入を防ぐため、`sudo -A`/`-S`/`--askpass`/`--stdin`/
   `SUDO_ASKPASS` の出現を全 Agent 共通で deny する(軸: 検出のみ — 主たる
   防御はこの仕組み自体を配備しないことで、これは再導入の安全網)。
3. **裸の `pkexec` は許さない。** `config/zsh/modules/10-path.zsh` は
   `~/.local/bin`・`~/bin` を PATH の先頭に置く。ユーザーが書き込めるこの
   場所に同名の偽 `pkexec` を置かれると、本物の polkit を経由せず
   pinentry 等を直接叩かれてしまい、不変条件 2 が崩れる。`pkexec` は常に
   絶対パス `/usr/bin/pkexec` として書かれていることを要求し、実行時には
   そのバイナリ自身が root 所有・setuid・group/other 書き込み不可である
   ことも確かめる。
4. **root で実行してよい相手は閉じた許可リストのみ。** 対象パスと、
   引数中の絶対パスの各構成要素すべてが、root 所有かつ group/other
   書き込み不可であることも確かめる(相対パスは deny)。
5. **Codex CLI / Copilot CLI からは pkexec を一切許さない。** 明示的な
   ask ルール(`permissions.ask` の `Bash(/usr/bin/pkexec *)`)が auto 系
   モードでも確認を強制することを Claude Code の公式ドキュメントで確認
   できているのは Claude のみ(
   https://code.claude.com/docs/en/auto-mode-config.md、取得
   2026-09-28: 「明示的な ask ルールは分類器より先に評価され、auto mode
   でも必ず確認を出す」)。二段承認が成立しない CLI では全 deny にする。

### 許可リスト

実装時点(2026-09-28、vega)でこのホストに実在を確認した絶対パス:

```
/usr/bin/apt-get
/usr/bin/apt
/usr/bin/dpkg
/usr/bin/systemctl
/usr/bin/journalctl
/usr/bin/udevadm
/usr/sbin/ufw
```

`tailscale` は当初の裁定(Q2)で候補だったが、実装時にこのホストへ
未インストールだった(`command -v tailscale` が失敗)ため見送った。
「実装時に実在パスを確認し、実在しないものは載せない」方針(AGENTS.md の
ADR-0034 節と同じ精神)による。

**その後(2026-10-07、vega に導入後)も、追加しないと裁定した。** 実パスは
`/usr/bin/tailscale`(root:root 0755)と確認できたが、導入手順
(`scripts/install-packages.sh`)が `tailscale up --operator=$USER` を 1 度だけ
root で実行するため、以後の `tailscale set` や `tailscale status` は root
なしで通る。実際に `hms` の `tailscale-prefs apply`(`crates/tailscale-prefs`)
は sudo なしで `tailscale set` を成功させている。root が必要な操作が日常にない
のに許可リストへ追加すると、agent が root で tailscale(ネットワーク設定の変更や
ログイン先の差し替えを含む)を叩ける範囲だけが広がる。**root の tailscale が
日常的に必要な場面が実際に出たら、そのときに再検討する。**

### 検出粒度: 部分一致ではなく語単位

実装中、この crate 自身を検証するコマンドで 2 つの誤検知を実機(`hms .` で
適用したセッション)で踏んだ——どちらも「コマンド文字列に `pkexec` という
**部分文字列**が含まれるか」を検出条件にしていたことが原因:

- `jq -r '.command | test("pkexec")' crates/pkexec-guard/src/lib.rs`
  のような、単純コマンド(複合演算子なし)の引数・パスに `pkexec` が
  部分一致するだけのコマンドまで deny してしまった。
- `cargo test -p pkexec-guard | tail -30` のような、この crate 自身の名前
  (`pkexec-guard`)を含むパイプ済みコマンドまで、fail closed(複合コマンド
  は解析不能として deny する設計)に巻き込まれた。

対応(`crates/pkexec-guard/src/lib.rs` の `mentions_pkexec`):

- **解析できたコマンド**(複合演算子なし)は、分割した語のいずれかが
  `pkexec` または `/usr/bin/pkexec` と**完全一致**するときだけ「pkexec の
  呼び出しに見える」と判定する。`test("pkexec")` のような引用符内の部分
  一致や、`crates/pkexec-guard/...` のようなパスの部分一致は対象にしない。
- **解析できなかったコマンド**(複合コマンド・展開等)は、語の完全一致が
  取れないため、独立した語としての `pkexec` の出現(前後が英数字・`_`・
  `-` でない)まで許容範囲を広げる——`cd /tmp && pkexec ...` のような
  compound を引き続き fail closed にするための安全網(軸: 検出のみ)。
  `pkexec-guard` のようにハイフンで続く語は対象にしない。

### 複合コマンドの文単位判定(#548)

上記の対応後も、複合コマンドは「解析できなかったコマンド」の枠に丸ごと
入るため、`;`/`&&`/`|` 等で他の文と連結された途端、地の文で `pkexec` を
言及しているだけの引用符付き文字列(例: `bash script --check-dup
"pkexec-guard が pkexec という語を含む..."; echo done`)まで fail closed に
なっていた。回避策(この語を含む文字列は他の文と連結せず単独の Bash
呼び出しにする)をこの文書に明記するだけで済ませる案もあったが、
`command_inspection::simple_shell` の既存 quote-aware tokenizer を文分割まで拡張する対応の
方が、同じ誤検知クラスの再発(実装中に本 PR 自身の作業で 2 回踏んだ)を
構造的に防げるため、そちらを採った。

`command_inspection::simple_shell::split_segments` が `;`/`&&`/`||`/`|`/`|&`/`&`/改行(クォート
外でのみ区切りとして働く)で複合コマンドを文に分割し、各文を独立に
`split` と同じ規則で解析する。`mentions_pkexec` の判定は文ごとに次のいずれか:

- 解析できた文に `pkexec`/`/usr/bin/pkexec` と完全一致する語がある
  (**exact mention**) → 複合コマンドの中に実際の呼び出しに見える文が
  あるとして deny(不変条件1は変わらない——polkit のダイアログは pkexec に
  渡された argv しか表示せず、同じ Bash 呼び出し内の他の文は承認の目に
  入らず実行される)。
- 解析できない文(展開・リダイレクト等)が語境界一致で `pkexec` を含む
  (**fuzzy mention**) → リダイレクトで偽装された呼び出しを排除できないため
  引き続き deny(軸: 検出のみ、安全側を維持)。
- どの文にも exact/fuzzy mention が一切ない → 判定しない(pass)。上の
  引用符付き文字列の例はこれに当たる——引用符全体が1つの語として正しく
  解析でき、`pkexec` 単体とは完全一致しないため。

単一コマンド(区切りがない)の判定は一切変えていない——`split_segments`
が1文しか返さない場合は旧来どおり `split` + `mentions_pkexec` の経路を
そのまま通る。

### 引用符付きヒアドキュメントの本文は対象外(#1049)

`python3 - <<'EOF' … 'Bash(pkexec *)' … EOF` のように、語 `pkexec` を
引用符付きヒアドキュメントの本文に含むだけの呼び出しが、解析できない文として
fail closed になっていた。引用符付きの本文(`<<'EOF'`・`<<"EOF"`・`<<\EOF`・
`<<-'EOF'`)はシェルが展開も実行もしないデータなので、
`strip_quoted_heredoc_bodies` が判定の前に本文を取り除く。

- 残す(従来どおり判定する)もの: 引用符なしの `<<EOF`(本文は展開される)、
  `$(…)`・バッククォート、終端がない・構文を追えない入力。
- 受け手がシェル類(`bash`・`sh`・`eval`・`ssh` など)のときも本文を残す —
  本文がコードとして実行されるため。python 等のインタプリタに流し込む本文は
  データとして扱う(インタプリタが中で pkexec を起動する形は、語を組み立てる
  だけで従来から静的には見えない)。
- `<<` の検出は引用符・コメントの外に限る。`"$(cat <<'EOF' … EOF)"` の形
  (commit メッセージの定番)は二重引用符の中の `$(` を追って扱う。

## `permissions.ask` の拡張

`agent-settings-reconcile claude-permissions`(旧 `home/modules/agents.nix` の
`registerPermissions`)は、この PR まで `.permissions.allow` しか冪等更新して
いなかった。`retire_ask` / `ask`(旧 bash では `--retire-ask <r>… --ask <a>…`)の
2 欄を追加し、`.permissions.ask` も同じ retire/add パターンで
更新するようにした。`askRules = [ "Bash(/usr/bin/pkexec *)" ];` が唯一の
エントリ。

## 変更しないもの

- `scripts/install-packages.sh`(apt 層の一括適用): 人間が端末で実行する
  ことに変わりはない。個々の短い管理コマンド(`apt-get install <pkg>` 等)
  だけを agent の `pkexec` 経由に開放する。
- `/etc/sudoers` / `/etc/sudoers.d`
- darwin(altair): macOS の管理者権限確認ダイアログには実行コマンドが
  表示されないため、不変条件 1 を満たせない。この guard は Linux ホスト
  限定で、darwin では pkexec 自体が存在しない。

## 既知の限界

- **許可リスト内バイナリ自身のオプションによる踏み台**(GTFOBins 型)は
  対象外。例えば `dpkg` に任意の `.deb` を渡せば任意コードが root で
  実行される可能性がある——この guard は「呼び出し形とパスの所有権」だけを検証し、
  渡す**中身**の安全性までは検証しない。最終防波堤は認証ダイアログでの
  人間の目視判断であり、機械的な検証だけでは閉じない。
- **同一 uid からの Secret Service 読み取り**(#348/ADR-0003 Amendment 5)
  は、この guard の対象外——sudo askpass 経路の再導入を防ぐだけで、
  pinentry を直接叩く他の経路そのものは(#421 の対処後も)残っている。
- **agent の Bash ツールは認証ダイアログを観測できない**(既知の限界では
  なく仕様上の事実)。次節「認証フローの実態」参照。

## 認証フローの実態(実機調査、2026-09-28)

実機検証中、`/usr/bin/pkexec /usr/bin/systemctl --version` を agent から
実行したところ、tool 出力に目視できる新規の認証ダイアログが一切現れずに
成功した(`pkcheck --action-id org.freedesktop.policykit.exec --process $$
--allow-user-interaction` も即座に rc=0)。`sudo -n true` は別途パスワード
を要求するため sudo 自体がパスワードなしというわけではなく、当初は
polkit 側の cache/grant(`auth_admin_keep` 相当や、このホスト固有の
polkit ルール)を疑ったが、`journalctl -b` を調べた結果、**キャッシュでは
なく毎回の正規認証だった**ことを確認した:

```
polkitd[1090]: Operator of unix-session:3 successfully authenticated as
unix-user:tarotene to gain ONE-SHOT authorization for action
org.freedesktop.policykit.exec for unix-process:... [...eval
'/usr/bin/pkexec /usr/bin/systemctl --version' ...]
```

- `ONE-SHOT` は polkit の用語で「キャッシュ・保持なし」を意味する
  (`auth_admin_keep` のような保持型とは異なる)。実際、2 回の独立した
  `pkexec` 呼び出しそれぞれについて、独立した `successfully authenticated`
  ログが出ていた——1 回目の認証を 2 回目が使い回した形跡はない。
- PAM 側(`/usr/lib/pam.d/polkit-1` → `@include common-auth` →
  `/etc/pam.d/common-auth` の `pam_unix.so nullok`)にも、パスワードなしで
  通す仕組み(生体認証モジュール等)は設定されていない。`nullok` は
  「アカウントのパスワードハッシュ自体が空なら許す」という意味で、この
  アカウントには該当しない。
- `49-ubuntu-admin.rules`/`50-default.rules`(`/usr/share/polkit-1/
  rules.d/`)の `polkit.addAdminRule` は「`unix-group:sudo` を admin
  identity として扱う」という定義であり、認証そのものを省略する設定では
  ない。

結論: **agent の Bash ツールには制御端末がないため、polkit の認証
ダイアログ(COSMIC では `cosmic-osd`)を agent 自身は一切見ることも
操作することもできない**。しかし、その認証ダイアログは agent とは別の
経路(GUI セッション)で実際に人間に提示され、人間がそこへ入力して初めて
`pkexec` が成功している——journalctl のログはその入力が本物の PAM
認証(パスワード等)を経て成立したことを裏付けている。「新規ダイアログ
なしに成功した」ように見えたのは、agent 側にダイアログの可視性がないこと
による見かけ上の現象であり、認証そのものがスキップされたわけではない。

この構造は、この guard が前提とする「認証ダイアログを唯一の人間の関所に
する」設計と矛盾しない——むしろ `ONE-SHOT`(非保持)であることは、
`sudo` の timestamp キャッシュより強い性質(毎回人間の入力を要求する)を
意味する。

## sandbox との関係(2026-11-27、段 1)

上の「認証フローの実態」(2026-09-28)は、agent の Bash を sandbox で隔離する前の実測である。sandbox が常時有効になった
今(#1164)は、pkexec の経路は **sandbox の外でしか動かない**。arcturus で実測した:

- **sandbox の中**: `/proc/self/status` が `NoNewPrivs: 1`・`Seccomp: 2`。`/usr/bin/pkexec /usr/bin/systemctl --version` は
  `pkexec must be setuid root`(終了コード 127)で落ちる。`sudo -V` も「The "no new privileges" flag is set」で落ちる。
  setuid 実行ファイルは、no_new_privs の下では root にならない。
- **sandbox の外**(`dangerouslyDisableSandbox`、本人が許可): 同じコマンドが通り、`systemd 255 …` を返した。`journalctl -b -g ONE-SHOT` に
  `successfully authenticated as unix-user:… to gain ONE-SHOT authorization for action org.freedesktop.policykit.exec`(22:23:35)が出た。認証は
  毎回行われ、保持されない。

### `excludedCommands` には足せない(2026-11-29 に確かめた)

`hms *`・`lp *`・`google-chrome --headless=new *` と同じ型で、`excludedCommands` に `"/usr/bin/pkexec *"` を足して ask と対にする案を、いったん
配った(PR #1736 の最初の版)が、**効かなかった**。

- **実測**: 配って `hms .` で適用したセッションでも、次の日の新しいセッションでも、`/usr/bin/pkexec /usr/bin/systemctl --version` は
  `pkexec must be setuid root`(終了コード 127)のまま、sandbox の中で走った。設定の再読込の遅れでも、絶対パスの書き方の不一致でもない。
- **原因**(Claude Code 2.1.322 のバイナリを読んだ。ドキュメントには記述が無い): Claude Code は、`sudo`・`doas`・`su`・`runuser`・`pkexec`・`chroot`・
  `xargs`・`command` などの固定の集合(バイナリ内の `lnr`)を持ち、先頭語の basename がその集合に入る呼び出しを、`excludedCommands` の一致判定から
  外す(`TY` が真になり、除外の判定 `Wnn` は偽を返す)。別のコマンドを実行する道具なので、除外で丸ごと sandbox の外へ出さない、という作りに見える
  (意図の記述は見つかっていない。推測)。この集合は設定では変えられない。
- **結論**: `pkexec` を sandbox の外へ出す道は、`excludedCommands` ではなく、**落ちたあとの `dangerouslyDisableSandbox` による再試行**だけである。
  この再試行は、`permissions.ask` の `Bash(/usr/bin/pkexec *)` により、必ず本人の確認を通る(2026-11-27 に、確認 → 認証ダイアログ → 出力の順で通った
  ことを実測した)。歯止めは、この ask と polkit の認証ダイアログ(パスワードは root 側の検証プログラムだけが受け取る)で、変わらない。

したがって agent の手順は次のとおり: (1) `/usr/bin/pkexec <許可リストの絶対パス> …` を単独の Bash 呼び出しで書く(guard が通す形)。
(2) sandbox の中で `pkexec must be setuid root` が出たら、同じコマンドを `dangerouslyDisableSandbox: true` で再試行する。(3) 本人が確認を許可し、
認証ダイアログにパスワードを入れる。複合コマンドは、guard が先に deny する。

この手順は、失敗と再試行の 1 往復を含む。往復を省く案(PreToolUse の hook が、検証を通った pkexec の呼び出しの入力に `dangerouslyDisableSandbox` を
足して返す)は、Claude Code がその入力の書き換えを受け付けるかが未確認なので、採っていない(未実測)。

## askpass の再裁定(2026-11-27、段 1)

「採らなかった設計: SUDO_ASKPASS」の 3 つの理由を、今の知識で読み直した。結論は変わらない: **askpass は再導入しない**。

1. **理由 1(#348 の直叩き)**: sandbox が入り、sandbox の中の agent は D-Bus・鍵束の Unix ソケットに届かない
   (`docs/agents/agent-permissions.md` が `allowAllUnixSockets` を採らないと明記)ので、sandbox の中から pinentry を直接叩く経路は
   閉じた見込みがある。ただし未実測で、sandbox の外の経路(`dangerouslyDisableSandbox` の再試行、excludedCommands の道具)が残る。
   今も閉じ切れていない。
2. **理由 2(helper の stdout が agent から読める)**: 変わらない。同じ uid のプロセスを通るパスワードは、検出止まりで、表現不可能にならない。
3. **理由 3(ダイアログに命令が映らない)**: 変わらない。pinentry の画面には、root で動く命令が出ない。polkit なら、pkexec が渡した
   argv がダイアログに出る(不変条件 1)。

したがって、「承認だけで通す」ための認証は polkit に置く。パスワードの入力そのものはなくせない(U2F の touch は、承認がコマンドに結び付かず、
polkit の規則で YES にする案は、同じ uid のどのプロセスにも ask を迂回させる)。agent から見えない場所(root 側の検証プログラムと、GUI
セッションのダイアログ)に入力を置くことが、この設計の要である。

## 素の sudo は、書き換え案つきで deny する(2026-11-27、段 2)

それまで guard は、`sudo -A`/`-S`/`--askpass`/`--stdin` と `SUDO_ASKPASS` だけを deny し、素の `sudo whoami` は通していた
(対話端末なら sudo のプロンプトが働くため)。しかし agent の Bash には制御端末が無く、sandbox の中は no_new_privs で
setuid の sudo が root になれない(「sandbox との関係」の実測)ので、素の `sudo` は**必ず失敗する**。失敗してから原因を探させず、
実行前に、次の一手つきで返す。

- **対象**: 文の**命令位置**の語が `sudo`(先頭の `NAME=値` の代入は読み飛ばす)。複合コマンド(`;`・`&&`・`|`)の各文も見る。
  `man sudo`・`grep sudo f`・`echo sudo`・commit メッセージ・引用符付きヒアドキュメントの本文は、命令位置の語ではないので対象にしない。
  解析できない文(展開・リダイレクトを含むもの)の中の `sudo` は素通りし、実行時に失敗する(検出は案内のためで、安全の関所ではない)。
- **Claude の場合**: 許可リストにある命令は、書き換え案を返す。`sudo apt-get install foo` → `/usr/bin/pkexec /usr/bin/apt-get install foo`。
  案内には、「sandbox の中では `pkexec must be setuid root` で落ちるので、落ちたら `dangerouslyDisableSandbox: true` で再試行する」まで含める
  (「sandbox との関係」の手順)。ベース名(`apt-get`)も絶対パス(`/usr/bin/apt-get`)も受ける。許可リスト外の命令(`tee` など)と、sudo のオプション付き(`-u`・`-E`・`-i`・`-s`。
  pkexec に対応が無い)は、書き換え案を出さず、許可リストを示して、本人に `!` 付きの実行を頼むよう案内する。
- **Codex・Copilot の場合**: pkexec を全 deny している(不変条件 5)ので、書き換え案を出さず、本人が端末で実行するよう案内する。
- **`updatedInput` による自動書き換えは採らない**: hook が入力を黙って書き換えると、承認の画面にどちらの文字列が出るかが未確認で、
  承認した文字列と実行される文字列がずれるおそれがある。deny して書き直させれば、承認の対象は常に、agent が自分で書いた pkexec の形になる。

## 全文を出す専用の polkit action(2026-11-27、段 3)

不変条件 1 の 80 文字の制限は、pkexec が既定の action(`org.freedesktop.policykit.exec`)に `cmdline_short` を渡すことから来る。
polkit 124 の一次ソースを読むと、制限を外す道がある(いずれも polkit-org/polkit tag 124、取得 2026-11-27):

- `src/programs/pkexec.c` の `find_action_for_path` は、`org.freedesktop.policykit.exec.path` の注釈が実行するプログラムのパスと
  一致する action を探し、あればそれを使う(無ければ既定の action に落ちる)。
- 既定の action のときだけ、pkexec が `polkit.message`(`cmdline_short` を展開する文面)を details に入れる。専用の action では入れないので、
  `polkitbackendinteractiveauthority.c` の `get_localized_data_for_challenge` は action 自身の `<message>` を使い、`$(key)` を details から
  展開する。details には、省略なしの全文 `command_line` が入っている(`pkexec.c`、`polkit_details_insert (details, "command_line", …)`)。
- action は `/usr/share/polkit-1/actions/*.policy` だけから読まれ、ディレクトリは監視される(`polkitbackendactionpool.c`)ので、
  置いても polkitd の再起動は要らない。

したがって、許可リストの 7 本それぞれに専用の action を割り当て、`<message>` に `$(command_line)` を入れると、認証ダイアログは省略なしの
全文を出せる(`config/polkit/agent-root.policy`)。**新しい実行物は増やさない**(データのファイルだけ)。`defaults` は 3 つとも `auth_admin`
(`_keep` ではない)で、既定の action と同じ強さ(認証は毎回、保持されない)のまま緩めない。

- **置く場所**: `scripts/install-packages.sh` が、`/usr/share/polkit-1/actions/local.dotfiles.agent-root.policy` に `sudo install -D -m 0644` で置く
  (polkit のある機体だけ。`--dry-run` 対応。中身が同じなら何もしない)。system-manager は `/etc` しか書けないので使えない。
- **guard の挙動**: `full_command_dialog` が、そのファイルが root 所有で、親を含めて group/other から書き込めず、`target` への
  `exec.path` の注釈と `$(command_line)` の展開を含むときだけ、80 文字の制限を外す。入っていない機体は従来どおり 80 文字で、
  deny の理由に `install-packages.sh` の実行を案内する(機体ごとに安全側へ落ちる)。
- **許可リストとの一致**: `.policy` の `exec.path` の集合 = `ALLOWED_TARGETS` を、`cargo test` が照合する(`include_str!`。Nix のビルドが読めるよう
  `flake.nix` の crane のソース絞りに足してある)。許可リストを増やすとき、`.policy` に action を足さないとテストが落ちる。
- **実測した(arcturus、2026-11-29)**: cosmic-osd(COSMIC の認証ダイアログ)が、長い文面を切らずに出す。ソースは `.body(&self.params.message)` に
  全文を渡している(pop-os/cosmic-osd master `src/components/polkit_dialog.rs`、取得 2026-11-27)。定義を置いた機体で、120 文字超の
  `/usr/bin/pkexec /usr/bin/journalctl --no-pager -n 1 --since 2026-01-01 --until 2026-12-31 --output cat --no-hostname --quiet` を打つと、guard が通し、
  ダイアログにコマンドの全文が省略なしで出た(本人が画面で確認)。polkit のログも、`action local.dotfiles.agent-root.journalctl`(専用の定義)での認証を示した
  (定義を置く前の `install` は、既定の `org.freedesktop.policykit.exec`)。vega は、まだ置いていない。
- **arcturus は勤務先の機体**。この action は既定の action と同じ強さで、新しい権限を足さないが、システム層のファイルを置くので、
  導入するかは機体ごとに本人が決める(`install-packages.sh` を実行するかどうか)。

## スクリプトを root で走らせる案は採らない(2026-11-29、段 4)

「承認 1 回で `scripts/install-packages.sh` のようなスクリプトを丸ごと root で走らせる」案(`/nix/store` の root 所有の実体として build し、
GitHub 上の main の評価結果と一致するものだけを guard が通す)を、事前の実測まで進めて、採らないと裁定した(本人、2026-11-29)。

**実測**(arcturus、2026-11-27〜29):

- `/nix/store` は `root:nixbld` の 1775(sticky)。store の実体は root 所有で、書き込めない。
- `/usr/bin/pkexec /nix/store/<hash>-coreutils-9.12/bin/id` が通り、`uid=0(root)` を返した(本人が端末で実行)。ダイアログの文面は未確認。
- `git ls-remote` で main の SHA を取る 0.4 秒、空の `XDG_CACHE_HOME` での `nix eval --raw github:<owner>/<repo>/<SHA>#<attr>.outPath` が 7.8 秒で通った。
  `~/.cache/nix` は同じ uid から書き換えられるので、空のキャッシュで評価する。

**採らない理由**: 実体が main に結び付いても、スクリプトが読む**入力**が結び付かない。`install-packages.sh` は、ホームの
`~/.config/dotfiles/apt-packages.txt`(この機体専用の追加パッケージ入り。同じ uid が書き換えられる)を読み、各行を検査せずに `apt-get install` へ渡す。
`-o…` で始まる行は apt のオプションとして解釈され、root でコマンドを実行させられる。この機体専用の一覧は、非公開の設定リポジトリが作るので、
公開の main には存在せず、結び付けられない。ほかにも、`$USER`・`$HOME` を使う(root では `root` になる)、外部の URL から鍵を取る、といった
入力がある。「スクリプトを root で走らせる」ことは、その入力すべてを main に結び付けられるときだけ成立する。

**代わりに**: 個別の命令(`apt-get install <パッケージ>`・`systemctl`・`ufw` など)は、段 3 で、省略なしの全文つきの承認 1 つずつで通せる。
スクリプト全体の実行は、今までどおり本人が端末で行う(「変更しないもの」)。これは `ALLOWED_TARGETS`(許可リスト)が構造として担う: 許可リストの外の
実行対象は、リポジトリのスクリプトも `/nix/store` の実体も通らない(`denies_scripts_and_store_binaries_as_pkexec_targets`)。

**再訪の条件**: 入力がすべて flake(main)に閉じる作業が現れたとき。たとえば system-manager の適用(`switch --flake github:…/<SHA>#<host>`。宣言は公開の
main にある)は、store の実体 + main との照合の形で通せる見込みがある(本人は案 B として提示を受け、案 A を選んだ。要るときに再検討する)。

## 先行例との差分

- **`rulesets-write-guard`**: 同じ「`command_inspection::simple_shell::split` で語分割し、
  未知の入力は判定しない/deny-only」の型を踏襲する。ただし pkexec-guard は
  「判定できない(複合コマンド等)」を rulesets-write-guard と違い fail
  **closed** にする——rulesets-write-guard は gh の書き込みを見逃しても
  `apply-rulesets.sh` 側の検証が最終防波堤になるが、pkexec-guard には
  それに相当する後段の検証がないため。
- **実装言語**: ADR-0024 の既定どおり Rust(bash 資産を source する必要が
  ないため)。
- **Codex/Copilot 展開**: `attribution-guard`/`pr-title-guard` と同じ
  「lost-update 対策で順序付けた 2 本の activation」の型を踏襲するが、
  bash の `source` に相当する仕組みが Rust にないため、per-agent adapter
  ファイルではなく `--agent <name>` CLI フラグで出力形式を切り替える単一
  バイナリにした(`crates/pkexec-guard/src/main.rs`)。
