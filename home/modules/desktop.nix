# Terminal & desktop (#214) — alacritty, fcitx5, fonts.
#
# Hybrid translation (ADR-0002): config files stay literal via xdg.configFile.
#
# The fcitx5 *daemon and mozc engine* are managed here, not by apt — see the
# Amendment to ADR-0001.  The client-side immodules stay apt
# (fcitx5-frontend-all), because an apt GTK/Qt application can only load an
# immodule out of /usr/lib.
#
# How nix-installed GUI apps actually reach fcitx5 — and what was measured
# rather than assumed — is written up in docs/ime-chrome-diagnosis.md.
#
# The fcitx5 profile is seeded once, not symlinked (fcitx5 rewrites it at
# runtime). If fcitx5 wrote its default profile before the first switch, recover
# with: rm ~/.config/fcitx5/profile && home-manager switch &&
# systemctl --user restart app-fcitx5@autostart.service
{
  config,
  lib,
  pkgs,
  repoConfig,
  ...
}:
let

  # The login shell home/modules/shell.nix declares (~/.nix-profile/bin/zsh), read
  # back from there so the path has one source.
  loginShell = config.home.sessionVariables.SHELL;

  # Alacritty's window program: every window enters the herdr
  # session through an interactive zsh.  `-i -c` reads .zshrc first and then
  # execs herdr, so the herdr server sees exactly the environment it gets when
  # `herdr` is typed by hand — in particular 05-nixgl-restore.zsh (#851) has
  # already removed the nixGL wrapper's LD_LIBRARY_PATH & co., and 10-path.zsh
  # has added ~/.local/bin.  Launching herdr straight from alacritty would hand
  # both defects to the server and to its tab-bar `command` segments.  herdr is
  # a store path, not a bare name, on ADR-0029's reasoning.
  #
  # A separate file pulled in by alacritty.toml's `general.import`, so that the
  # literal alacritty.toml stays literal (ADR-0002); a missing import is skipped
  # by alacritty, which then falls back to $SHELL.
  alacrittyShellToml = (pkgs.formats.toml { }).generate "alacritty-shell.toml" {
    terminal.shell = {
      program = loginShell;
      args = [
        "-i"
        "-c"
        "exec ${pkgs.herdr}/bin/herdr"
      ];
    };
  };

  # fcitx5 5.1.19 + mozc 2.30, from the pinned nixos-26.05.
  #
  # NOT because of the trigger-key defect in docs/ime-chrome-diagnosis.md / #14.
  # That hypothesis was measured and refuted: 5.1.16 and 5.1.19 reproduce it as
  # badly as apt's 5.1.7 (4 of 4 trials each, identical signature).  Its cause is a
  # leftover password content type, and the fix is
  # AllowInputMethodForPassword=True in config/fcitx5/config.
  #
  # The reason this moves out of apt is the layer boundary itself: fcitx5 runs as a
  # per-user process, so ADR-0001's own criterion puts it in the user environment
  # (see that ADR's Amendment).  Being able to pick the version at all is a
  # consequence worth having — apt noble caps fcitx5 at 5.1.7-1build3, tagged
  # 2024-01-16, with no newer candidate — but it is not what fixed #14.
  #
  # withConfigtool stays at its default (true) so fcitx5-config-qt matches the
  # daemon's version rather than skewing against apt's 5.1.4.
  fcitx5Package = pkgs.qt6Packages.fcitx5-with-addons.override {
    addons = [ pkgs.fcitx5-mozc ];
  };

  # GL/EGL for nix-built GUI apps on Pop!_OS (#13 / ADR-0006). Extracted to
  # home/lib/nixgl.nix (#9) so identity-scoped modules can reuse the same wrapper —
  # see that file for the full rationale.
  nixGLWrap = import ../lib/nixgl.nix { inherit pkgs; };

  # Slack Technologies, slack-desktop_4.52.182_amd64.deb and SHA-256,
  # retrieved 2026-10-28:
  # https://packagecloud.io/slacktechnologies/slack/packages/debian/jessie/slack-desktop_4.52.182_amd64.deb?distro_version_id=25
  # Pin the packagecloud artifact itself; equality with the separately hosted
  # downloads.slack-edge.com artifact has not been established.
  slackPackage = pkgs.slack.overrideAttrs (_: {
    version = "4.52.182";
    src = pkgs.fetchurl {
      name = "slack-desktop-4.52.182-amd64.deb";
      url = "https://packagecloud.io/slacktechnologies/slack/packages/debian/jessie/slack-desktop_4.52.182_amd64.deb/download.deb?distro_version_id=25";
      hash = "sha256-Vo+edqFDperWlkUZLjgTGJf4WvdkXX2BiX82/arI9wA=";
    };
  });

  # Bound rather than inlined into home.packages: the launcher entry below
  # needs this exact derivation's store path for its Exec= (ADR-0029).
  alacrittyPackage = nixGLWrap pkgs.alacritty;

in
{
  # Linux (Pop!_OS/COSMIC): the full fcitx5/nixGL/XDG-autostart stack below.
  # Darwin (ADR-0018): a much thinner slice — alacritty runs unwrapped (macOS
  # has its own native GL, no nixGL needed, ADR-0006), IME is the OS default
  # (no fcitx5/mozc on darwin), and fonts install via home.packages alone —
  # home-manager's targets/darwin copies fonts from the Nix store into
  # ~/Library/Fonts/HomeManager (symlinks are not recognized by Font Book),
  # so the Linux xdg.dataFile fontdb-seeding trick below has no darwin
  # equivalent and is not needed.
  config = lib.mkMerge [
    {
      xdg.configFile."alacritty/shell.toml".source = alacrittyShellToml;
    }

    (lib.mkIf pkgs.stdenv.isLinux {
      home.packages = [
        alacrittyPackage
        # FiraCode Nerd Font from nixpkgs (retires scripts/install-firacode-font.sh).
        pkgs.nerd-fonts.fira-code

        # GUI apps (unfree; allowUnfree is set at the flake's pkgs import).
        #
        # Chrome already runs as a native Wayland client and already binds
        # zwp_text_input_v3 — measured with WAYLAND_DEBUG=1, see
        # docs/ime-chrome-diagnosis.md. Adding --ozone-platform-hint=auto /
        # --enable-wayland-ime / --wayland-text-input-version=3 changes nothing at
        # the protocol level, so do not add them expecting to fix Japanese input.
        # Slack Desktop is native Wayland too (`ozone-platform=wayland`); with all
        # three of these running, `xprop -root _NET_CLIENT_LIST` is empty, so nothing
        # here is on XWayland or XIM.
        #
        # All three are wrapped for GL (#13 / ADR-0006). They tolerate a missing EGL
        # driver instead of dying the way alacritty does, which is exactly why it
        # went unnoticed: they just run their compositing on the CPU.
        #
        # Measured after wrapping, on company-pop-new:
        #   Chrome — GPU process holds 8 fds on /dev/dri/renderD128 and maps
        #     libEGL_mesa / libgallium; `--use-gl` is no longer `disabled` and the
        #     MESA-LOADER/eglInitialize errors are gone.
        #   Slack  — same signature: 6 /dev/dri fds, 11 mesa GL mappings.
        #   Zoom   — no longer wrapped here at all (#24). `pkgs.zoom-us` is the
        #     bwrap-sandboxed FHS build, and it never starts on any host tried:
        #     exits 0 with no output, wrapped and unwrapped alike, even for
        #     `zoom --version`. Log analysis (~/.zoom/logs) traced the real cause:
        #     `qglx_findConfig: Failed to finding matching FBConfig` →
        #     `Could not initialize GLX` → SIGABRT, swallowed by the bwrap launcher
        #     — nix's mesa/glvnd cannot bridge into the FHS sandbox's GLX resolution
        #     at all, a 2+ year stale non-NixOS defect upstream
        #     (NixOS/nixpkgs#267663). See home/modules/flatpak.nix for the
        #     replacement: Flatpak's own self-contained GL runtime sidesteps the
        #     mismatch entirely instead of trying to fix the nixGL/bwrap bridge.
        (nixGLWrap pkgs.google-chrome)
        (nixGLWrap slackPackage)

        # draw.io (#687): an Electron GUI, wrapped like Chrome/Slack so a GUI launch
        # uses nix's mesa instead of silently falling back to CPU rendering. The same
        # binary is the CLI: headless export needs a display, supplied by `xvfb-run`
        # (packages.nix). Measured 2026-10-02 on x86_64-linux with the unwrapped
        # package; nixGLIntel only sets environment variables and execs, so it does
        # not get in the way of the Xvfb run:
        #   xvfb-run -a drawio --no-sandbox -x -f svg -p 3 -b 10 --theme light \
        #     -o out.svg in.drawio
        # `--theme light` is needed: `auto` renders on a dark background. `-p` is a
        # 1-based page number.
        (nixGLWrap pkgs.drawio)

        # The nixGL wrapper itself, as an escape hatch: `nixGLIntel <cmd>` makes an
        # ad-hoc `nix run nixpkgs#...` GL application work, and is the one-line way
        # to tell "this app has no GL driver" apart from any other startup failure.
        # Its closure is already pulled in by the wrappers above, so this is free.
        pkgs.nixgl.nixGLIntel

        # The input method itself.  Also puts fcitx5-remote and fcitx5-config-qt on
        # PATH at a version matching the daemon.  Listing it here as well as in the
        # autostart Exec= keeps it a GC root of the current generation either way.
        fcitx5Package
      ];

      # Make the home-managed font discoverable by fontconfig.
      fonts.fontconfig.enable = true;

      # fcitx5 の autostart(下の `autostart/fcitx5.desktop`)の pipeline-map のノード(ADR-872)。
      dotfiles.pipeline.timerNodes.autostart-fcitx5 = "fcitx5-autostart";

      xdg.configFile = {
        # Terminal — literal alacritty.toml.
        "alacritty/alacritty.toml".source = repoConfig + "/alacritty/alacritty.toml";

        # Color emoji fallback for the terminal font.  fontconfig otherwise
        # resolves emoji to monochrome fonts (Noto Sans Symbols2 / Unifont /
        # DejaVu Sans) long before Noto Color Emoji, and monochrome glyphs
        # inherit the foreground color — which is what made the Herdr sidebar's
        # $oshi mark vanish into the selected-row background.  The rule is
        # scoped to the terminal's own family so generic monospace/sans-serif
        # matching is untouched; rationale in the file's own header and in
        # docs/agents/herdr-sidebar-metadata.md.
        "fontconfig/conf.d/75-color-emoji-fallback.conf".source =
          repoConfig + "/fontconfig/conf.d/75-color-emoji-fallback.conf";

        # fcitx5 autostart. systemd-xdg-autostart-generator turns this into
        # app-fcitx5@autostart.service (COSMIC has no native XDG autostart).
        #
        # One interpolated value in an otherwise literal file, so the file stays
        # literal with an @fcitx5@ placeholder rather than moving into Nix DSL
        # (ADR-0002: use Nix DSL only where interpolation pays).  replaceVars errors
        # on both an unmatched placeholder and an unused replacement, so a typo fails
        # the build instead of producing a silently wrong Exec=.
        #
        # The store path, not ~/.nix-profile/bin/fcitx5: a profile symlink would
        # follow package updates without a re-login, but it lets "declared" and
        # "running" diverge — exactly the property the strayFiles quarantine
        # below exists to protect.  A store path is auditable.
        "autostart/fcitx5.desktop".source = pkgs.replaceVars (repoConfig + "/autostart/fcitx5.desktop") {
          fcitx5 = "${fcitx5Package}/bin/fcitx5";
        };

        "environment.d/10-fcitx5.conf".source = repoConfig + "/environment.d/10-fcitx5.conf";

        # Session locale: LC_CTYPE=ja for JP glyph fallback (UI stays English).
        "environment.d/20-locale.conf".source = repoConfig + "/environment.d/20-locale.conf";

        # Bluetooth headphones (Shokz OpenFit Pro): play A2DP as SBC-XQ rather
        # than SBC, and move the default sink/source to the headphones on
        # connect.  Both are drop-ins for the apt-owned PipeWire stack, which
        # stays in the system layer (ADR-0001); rationale and sources are in
        # each file's header.
        "wireplumber/wireplumber.conf.d/51-bluez-sbc-xq.conf".source =
          repoConfig + "/wireplumber/wireplumber.conf.d/51-bluez-sbc-xq.conf";
        "pipewire/pipewire-pulse.conf.d/50-switch-on-connect.conf".source =
          repoConfig + "/pipewire/pipewire-pulse.conf.d/50-switch-on-connect.conf";
      }
      # Pop!_OS ships GNOME/X11-only XDG autostart entries under
      # /etc/xdg/autostart/ that exit 1 under COSMIC on every host here
      # (hidpi-daemon: GNOME only; hidpi-frontend: X11 only;
      # nvidia-settings-autostart: no NVIDIA driver on any of the three hosts).
      # Each failed unit marks the user session "degraded", which
      # home-manager's reloadSystemd activation step prints on every switch
      # regardless of whether the unit is home-manager-managed
      # (home-manager#7557; see docs/cutover-runbook.md "Known noise").
      # A user-level Hidden=true override is the XDG Autostart Specification's
      # own mechanism for disabling a system-wide entry — it takes precedence
      # over /etc/xdg/autostart without touching the apt layer, and
      # systemd-xdg-autostart-generator(8) honors it by generating no unit at
      # all.
      // lib.listToAttrs (
        map
          (name: {
            name = "autostart/${name}.desktop";
            value.text = ''
              [Desktop Entry]
              Type=Application
              Name=${name} (autostart disabled by home-manager)
              Hidden=true
            '';
          })
          [
            "hidpi-daemon"
            "hidpi-frontend"
            "nvidia-settings-autostart"
          ]
      );

      # Deliberately NOT here: a service that restarts fcitx5 on logind's
      # Session.Lock, to dodge the trigger-key failure that clusters after an unlock.
      # Tried and withdrawn — racing a hand-started fcitx5 for the D-Bus name left
      # the autostart unit dead, turning a failure that clears itself in seconds into
      # one that persists. It is retryable, but only from a verified-clean state and
      # only if it answers the open assumption; the preconditions and the required
      # design changes are in docs/ime-chrome-diagnosis.md ("Withdrawn, retryable
      # under conditions").

      # Deliberately NOT here: home.file.".xinputrc" = "run_im fcitx5".
      #
      # It was an X11-session fallback, and it is now dead code that would also be
      # actively broken.  im-config's 23_fcitx5.rc execs /usr/bin/fcitx5, which apt no
      # longer installs; and this host has no X11 clients at all
      # (`xprop -root _NET_CLIENT_LIST` is empty, and fcitx5's own x11::1 input-method
      # group holds zero input contexts).  Removed rather than repointed at the nix
      # binary: the real mechanism is environment.d + autostart, and a fallback that
      # has never once been exercised is not a fallback.  If an X11 session ever
      # becomes a requirement, add it back deliberately and test it.

      # JP-capable terminal font for cosmic-term. cosmic-text has no glyph
      # fallback for fullwidth Latin (U+FF00 block), so the configured font must
      # cover it itself or preedit text renders in a random (serif) CJK face.
      # Symlinked into ~/.local/share/fonts because cosmic-term enumerates fonts
      # via fontdb, which scans XDG data dirs but not the nix profile.
      xdg.dataFile."fonts/udev-gothic-nf".source = "${pkgs.udev-gothic-nf}/share/fonts";

      # Launcher entry for alacritty, overriding the one nixpkgs installs into
      # ~/.nix-profile/share/applications/ — XDG_DATA_DIRS puts ~/.local/share
      # ahead of the nix profile, so this one wins without the upstream entry
      # needing to be quarantined.
      #
      # Same shape and same reason as autostart/fcitx5.desktop above: one
      # interpolated value in an otherwise literal file (ADR-0002), and a store
      # path rather than a bare name so "declared" and "running" cannot
      # diverge.  Here that divergence was not hypothetical — the bare
      # `Exec=alacritty` upstream ships resolved through the COSMIC session's
      # PATH, where ~/.cargo/bin sat ahead of ~/.nix-profile/bin, so the
      # declared 0.17.0-nixgl had in practice never run (ADR-0029).  ~/.profile
      # now orders that PATH correctly, but the store path here is what makes
      # the launcher independent of it.
      xdg.dataFile."applications/Alacritty.desktop".source =
        pkgs.replaceVars (repoConfig + "/applications/Alacritty.desktop")
          {
            alacritty = "${alacrittyPackage}/bin/alacritty";
            # The "Shell without Herdr" action: `-e` overrides terminal.shell.
            shell = loginShell;
          };

      # Seed the fcitx5 input-method profile (Mozc in the default group) only when
      # absent — fcitx5 owns the file afterwards, so a store symlink would conflict.
      home.activation.seedFcitx5Profile = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
        profile="''${XDG_CONFIG_HOME:-$HOME/.config}/fcitx5/profile"
        if [ ! -e "$profile" ]; then
          run install -D -m 600 ${repoConfig + "/fcitx5/profile"} "$profile"
        fi
      '';

      # Same seed-if-absent treatment for fcitx5's main config, which fcitx5 also
      # rewrites at runtime. Two values are load-bearing for a new machine:
      #
      # AllowInputMethodForPassword=True — the fix for the trigger-key failure in
      #   docs/ime-chrome-diagnosis.md / issue #14, and the only thing measured to fix
      #   it. cosmic-comp re-activates the input method after the lock screen without
      #   re-sending content_type, so fcitx5 keeps purpose=password and
      #   Instance::inputMethod() pins the IM to keyboard-<layout>, ignoring
      #   isActive(). 0 of 4 trials failed with this True, against 18 of 18 across
      #   five control arms. The trade-off (a real password prompt can receive input
      #   from an active IM) is spelled out in config/fcitx5/config.
      #
      # ShareInputState=No — reverted from All. All shares one active state across
      #   every input context, which propagates into the lock screen's context and
      #   brings the login password field up with mozc active. Observed, not
      #   predicted, and it matters because mozc learns from what it commits. All was
      #   only ever a guess made while the cause was unknown; it never made an
      #   individual press more reliable, and the trigger-key fix above is independent
      #   of it.
      #
      # ActiveByDefault stays False on purpose: True would start terminals and the
      # omnibox in Japanese mode.
      home.activation.seedFcitx5Config = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
        cfg="''${XDG_CONFIG_HOME:-$HOME/.config}/fcitx5/config"
        if [ ! -e "$cfg" ]; then
          run install -D -m 600 ${repoConfig + "/fcitx5/config"} "$cfg"
        fi
      '';

      # Retire hand-placed entries that home-manager now supersedes, via the
      # shared quarantine (home/modules/quarantine.nix).  Both are the same
      # failure: a stray *.desktop competing with a managed one, and naming a
      # different build of the binary than the one declared here.
      #
      # org.fcitx.Fcitx5.desktop — the pre-migration autostart entry.  Both it
      # and the home-managed fcitx5.desktop become app-*@autostart.service
      # units, so they race at login and the loser dies with "Unable to request
      # dbus name" — leaving the surviving daemon nondeterministically either
      # the managed or the unmanaged one.  Now that Exec= is a store path this
      # also protects against the worse version of the same race: the stray
      # entry execs /usr/bin/fcitx5, so the winner could be apt's 5.1.7 rather
      # than the declared 5.1.19.
      #
      # alacritty.desktop — the retired shell installer's launcher entry
      # (#218 removed the installer, not its residue).  It execs
      # ~/.cargo/bin/alacritty, i.e. a cargo-built 0.15.1 with no nixGL
      # wrapper, against the declared 0.17.0-nixgl; and because it duplicates
      # StartupWMClass=Alacritty the launcher offered two identical-looking
      # entries.  See ADR-0029.
      dotfiles.quarantine.strayFiles = [
        ".config/autostart/org.fcitx.Fcitx5.desktop"
        ".local/share/applications/alacritty.desktop"
      ];

      # Seed cosmic-term's font (COSMIC settings rewrite these files at runtime,
      # so seed-if-missing like the fcitx5 profile above). Restart cosmic-term to
      # pick up newly installed fonts — fontdb only enumerates at startup.
      home.activation.seedCosmicTermFont = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
        font_name="''${XDG_CONFIG_HOME:-$HOME/.config}/cosmic/com.system76.CosmicTerm/v1/font_name"
        if [ ! -e "$font_name" ]; then
          run install -D -m 644 ${repoConfig + "/cosmic-term/font_name"} "$font_name"
        fi
      '';
    })

    (lib.mkIf pkgs.stdenv.isDarwin {
      home.packages = [
        # Unwrapped: macOS has its own native GL stack (ADR-0006), so nixGL
        # is Linux-only and simply absent from darwin's pkgs (see flake.nix).
        pkgs.alacritty
        pkgs.nerd-fonts.fira-code
        pkgs.udev-gothic-nf

        # draw.io (#687): unwrapped like alacritty above. No xvfb-run here — macOS
        # draws without an X server, so the headless-export helper is Linux-only.
        pkgs.drawio
      ];

      xdg.configFile."alacritty/alacritty.toml".source = repoConfig + "/alacritty/alacritty.toml";
    })
  ];
}
