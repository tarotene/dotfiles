# disk-sweep — ディスクが埋まらないように、再生成できるものだけを無人で定期的に消す。
#
# 動機: arcturus の `/` が 100%(空き 3GiB)になり、`hms`(ビルドが空きを要る)も通らなくなった。
# 実測(2026-11-29)で容量の 6 割以上は Cargo の `target/`(234 個、245GiB)で、worktree(herdr が
# 作る checkout)が増えるたびに、使わなくなった worktree の `target/` が残り続けていた。
#
# 何を消すか(閉じた一覧。ここに無い種類は掃除されない — 宣言 > 手続き):
#   Cargo の `target/`: 最後の更新から `keepDays` 日たったもの。`cargo build` で再生成できる。
#   Nix の世代: 30 日より古い home-manager の世代と、`nix profile` の世代。宣言から再生成できる。
#   uv のキャッシュ: `uv cache prune`(使われていない分だけ。公式が定期実行を勧める)。
#
# なぜ内容保全の証拠でなく年齢だけで消してよいか(ADR-544 との差分): git-auto-prune は、未 push の
# commit を持ちうる worktree そのものを消すので、削除の根拠を証拠の閉集合(C1/C2/C3)に限る。
# `target/` は失っても再ビルドの待ち時間だけで、内容を失わない。ADR-544 の「判定できなければ
# 消さない」「ログは残し、通知しない」は引き継ぐ(ログは journald、`journalctl --user -u
# cargo-target-sweep-<名前>`)。
#
# 道具は cargo-clean-all(dnlmlr)。flake.nix の `unstableUntil` に載せた overlay 経由で、pin 済みの
# stable(26.05)には無い。判定は「target の中身の最終更新時刻」(`--keep-days`)。cargo-sweep を
# 採らないのは、atime を読むのに `/` が `noatime` で、再ビルドされない依存ユニットが使用中でも
# 古く見えるため(src/fingerprint.rs の `accessed()`。README も "unmaintained" と明記)。
# kondo は `node_modules`・`build` まで消すので、対象を `target/` に閉じられない。
#
# 引数の形は実測した(2026-11-29、cargo-clean-all 0.6.5): DIR は 1 つしか取れず、`.` で始まる経路
# (`~/.herdr`、`~/.ghr`)は DIR に明示すれば辿れ、直近 14 日以内に更新した `target/` は
# "Ignoring" に回って消えない。DIR が 1 つなので、掃除の対象ごとに timer を 1 本作る。
#
# Nix の store そのものの GC は足さない(理由は次の段落)。この機体は Determinate Nix で、デーモン(determinate-nixd)が
# 空きに応じて GC を管理する。公式の best practices は "We recommend resisting any urge to add an
# additional garbage collection process on top of that, for example a nix-collect-garbage cron job or a
# systemd timer." と書く。足りないのは GC の前提だけで、世代が GC root として store を保持し続ける
# (344 + 176 世代)ので、世代だけを期限切れにする。`profile` の世代が多い理由: `hms` を適用するたびに
# home-manager の `installPackages` が `nix profile remove` と `add` を 1 回ずつ実行し、1 回の適用で
# 2 世代できる(2026-11-29 に世代の作成時刻と activation の出力で確認した。約 3 世代/日)。
#
# 何を自動にしないか、サイズの内訳、確認コマンド: docs/operations.md の
# 「Disk space: what is swept, and what is not」。
{
  config,
  lib,
  pkgs,
  ...
}:
let
  timerPair = import ../lib/timer-pair.nix { inherit lib pkgs; };
  home = config.home.homeDirectory;

  # 最後の更新から何日で消すか(2026-11-29、本人の裁定。~/Downloads と /tmp の 14 日と同じ)。
  keepDays = 14;

  # 掃除する根。`minute` は launchd(darwin)の時刻をずらすためだけに使う。systemd は
  # RandomizedDelaySec でずらす。
  cargoTargetRoots = {
    worktrees = {
      root = "${home}/.herdr/worktrees";
      minute = 30;
    };
    checkouts = {
      root = "${home}/.ghr";
      minute = 45;
    };
  };

  cargoTargetSweep = key: spec: {
    name = "cargo-target-sweep-${key}";
    description = "Delete Cargo target/ directories under ${spec.root} not modified for ${toString keepDays} days";
    timerDescription = "Sweep stale Cargo target/ directories under ${spec.root} once a day";
    exec = "${pkgs.cargo-clean-all}/bin/cargo-clean-all";
    args = [
      "clean-all"
      "--yes"
      "--keep-days"
      (toString keepDays)
      spec.root
    ];
    # cargo-clean-all は自分で消す(cargo も rustc も呼ばない)。PATH は PATH の定義を満たすだけ。
    path = lib.makeBinPath [ pkgs.coreutils ];
    service = {
      # 245GiB・数百万ファイルの走査。ハングして次の周期を塞がないように必ず上限を置く。
      TimeoutStartSec = "30min";
      # 掃除が作業(ビルド・エディタ)を遅くしない: CPU・IO とも最低の優先度(atop-trace と同じ)。
      Nice = 19;
      IOSchedulingClass = "idle";
    };
    schedule = {
      calendar = "daily";
      persistent = true;
      randomizedDelay = "1h";
    };
    launchd.StartCalendarInterval = [
      {
        Hour = 3;
        Minute = spec.minute;
      }
    ];
  };

  # 世代は何日残すか。これより古い世代へは `home-manager --rollback` できなくなる。
  generationKeepDays = 30;

  # システムの nix(multi-user のデフォルトプロファイル)。`hms-follow` と同じ固定の場所を使い、
  # nixpkgs の `pkgs.nix` を埋めない: `nix profile` の世代を、日々 switch している nix(Determinate)
  # と同じ版で読むため。
  systemNix = "/nix/var/nix/profiles/default/bin/nix";

  weekly = {
    calendar = "weekly";
    persistent = true;
    randomizedDelay = "2h";
  };
  # launchd の週次: 日曜 04:00 台。分は timer ごとにずらす。
  weeklyAt = minute: [
    {
      Weekday = 0;
      Hour = 4;
      Minute = minute;
    }
  ];
in
{
  imports =
    lib.mapAttrsToList (key: spec: timerPair (cargoTargetSweep key spec)) cargoTargetRoots
    ++ [
      # `profile`(home-manager-path を 1 つだけ持つ)の古い世代を消す。home-manager の世代の
      # 期限切れ(下の autoExpire)は `home-manager-N-link` だけを対象にし、`profile-N-link` には触れない。
      (timerPair {
        name = "nix-profile-expire";
        description = "Delete nix profile generations older than ${toString generationKeepDays} days";
        timerDescription = "Expire old nix profile generations once a week";
        exec = systemNix;
        args = [
          "profile"
          "wipe-history"
          "--profile"
          "${config.xdg.stateHome}/nix/profiles/profile"
          "--older-than"
          "${toString generationKeepDays}d"
        ];
        path = lib.makeBinPath [ pkgs.coreutils ];
        service.TimeoutStartSec = "10min";
        schedule = weekly;
        launchd.StartCalendarInterval = weeklyAt 15;
      })
      (timerPair {
        name = "uv-cache-prune";
        description = "Remove unused uv cache entries";
        timerDescription = "Prune the uv cache once a week";
        exec = "${pkgs.uv}/bin/uv";
        args = [
          "cache"
          "prune"
        ];
        path = lib.makeBinPath [ pkgs.coreutils ];
        # uv は他の uv が動いている間、キャッシュを変える操作を最大 5 分待つ(公式の文書)。
        service = {
          TimeoutStartSec = "15min";
          Nice = 19;
          IOSchedulingClass = "idle";
        };
        schedule = weekly;
        launchd.StartCalendarInterval = weeklyAt 30;
      })
    ];

  # home-manager の世代(`home-manager-N-link`)の期限切れ。`store.cleanup = false`: store の GC は
  # Determinate のデーモンに任せる(上のコメント)。home-manager のモジュールは systemd の timer と
  # launchd の agent の両方を同じ名前(`home-manager-auto-expire`)で作るので、1 行で足りる。
  services.home-manager.autoExpire = {
    enable = true;
    frequency = "weekly";
    timestamp = "-${toString generationKeepDays} days";
    store.cleanup = false;
  };

  # `timerNodes` は 1 行 1 束縛のリテラルで書く(crates/pipeline-map が静的に走査する。`mapAttrs'` で
  # 作ると登録箇所として見えない)。名前は `cargoTargetRoots` の key から決まる
  # (`cargo-target-sweep-<key>`)ので、key を足したらここにも 1 行足す: 足し忘れは、Nix の評価時の
  # assertion(pipeline.nix の「対応付けの無い timer」)が落とす。
  dotfiles.pipeline.timerNodes.cargo-target-sweep-worktrees = "disk-sweep";
  dotfiles.pipeline.timerNodes.cargo-target-sweep-checkouts = "disk-sweep";
  dotfiles.pipeline.timerNodes.nix-profile-expire = "disk-sweep";
  dotfiles.pipeline.timerNodes.uv-cache-prune = "disk-sweep";
  dotfiles.pipeline.timerNodes.home-manager-auto-expire = "disk-sweep";
}
