#!/usr/bin/env bash
set -euo pipefail

# Thin system-only installer (Phase 2 / #216).
#
# One script for both Linux package managers: apt (Pop!_OS, Ubuntu) and pacman
# plus the AUR (CachyOS — ADR-1237 Amendment 2026-12-27). Only the package list,
# the third-party repo setup and the install command differ; the files this
# script drops under /etc and /usr/share are the same on both, so they live
# here once instead of in two scripts.
#
# Installs ONLY the packages that must live in the system layer (the names
# below are apt's; packages/declarative/pacman-packages.txt maps each one):
#   - login shell fallback (zsh) — Nix zsh is now the primary login shell (#245)
#   - build toolchain (build-essential, libudev-dev, pkg-config)
#   - cross C toolchain for embedded / C-Rust FFI
#   - fcitx5 client-side immodules (the daemon itself is home-manager's; apt
#     GTK/Qt apps can only load an immodule out of /usr/lib — see ADR-0001's
#     Amendment)
#   - smartcard support (scdaemon, direct CCID)
#   - mesh VPN daemon (tailscaled, root systemd system service) + host
#     firewall (ufw) — ADR-471
#   - system76-scheduler priority drop-in under /etc (Pop!_OS only; skipped
#     where system76-scheduler is absent) — ADR-0001 Amendment, #1056
#   - /tmp retention override under /etc/tmpfiles.d (systemd hosts only): /tmp
#     survives reboot and ages out after 14 days, so an agent's primary
#     artifacts are not lost to a power cut (config/tmpfiles/tmp.conf); where
#     /tmp is a tmpfs (Arch's default), tmp.mount is masked too, or the
#     override would have nothing to keep
#   - Waydroid (Android container: root, a system service, kernel binder) and
#     its apt repo, only on a host whose package list names `waydroid` — #323
#   - pkexec agent-root polkit actions under /usr/share/polkit-1/actions, so the
#     authentication dialog shows an agent's whole root command (polkit hosts
#     only; config/polkit/agent-root.policy, docs/agents/pkexec-guard.md)
#   - built-in camera (Intel IPU7) files under /etc: a udev rule opening
#     /dev/udmabuf for libcamera's software ISP, and the v4l2loopback module
#     options + load list behind the virtual camera (config/udev,
#     config/modprobe.d, config/modules-load.d; hosts with the IPU7 driver only)
#   - udev rule that starts the user's photo-import.service when an iPhone is
#     plugged in (config/udev/71-iphone-photo-import.rules; hosts with usbmuxd only)
#   - NetworkManager config that ranks an iPhone's USB tether below Wi-Fi, so that
#     plugging the phone in does not move the host onto its mobile data
#     (config/networkmanager/50-iphone-tether.conf; hosts with usbmuxd only)
#
# User-space CLIs are managed by home-manager (home/modules/packages.nix).
# Usage: ./install-packages.sh [--manager apt|pacman] [--dry-run]

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
XDG_CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
DRY_RUN=false
MANAGER=""

while [[ $# -gt 0 ]]; do
    case $1 in
        --dry-run) DRY_RUN=true; shift ;;
        --manager)
            [[ $# -ge 2 ]] || { echo "Error: --manager needs a value (apt|pacman)"; exit 1; }
            MANAGER="$2"; shift 2
            ;;
        --help|-h)
            echo "Usage: $0 [--manager apt|pacman] [--dry-run]"
            echo ""
            echo "Install system-layer packages from apt-packages.txt (apt) or from"
            echo "pacman-packages.txt + aur-packages.txt (pacman, CachyOS)."
            echo "Without --manager: pacman on CachyOS (/etc/os-release ID=cachyos), apt otherwise."
            echo "User-space CLIs are managed by home-manager — see home/modules/packages.nix."
            exit 0
            ;;
        *) echo "Error: Unknown option: $1"; exit 1 ;;
    esac
done

# Which package manager. bootstrap.sh passes --manager (its classify_os is the
# closed list of supported distros); a bare run decides from os-release the
# same way, and anything that is not CachyOS keeps the pre-existing apt path.
if [[ -z "$MANAGER" ]]; then
    MANAGER=apt
    if [[ -r /etc/os-release ]]; then
        os_id="$(. /etc/os-release && echo "${ID:-}")"
        [[ "$os_id" == "cachyos" ]] && MANAGER=pacman
    fi
fi
case "$MANAGER" in
    apt|pacman) ;;
    *) echo "Error: unknown --manager '$MANAGER' (apt|pacman)"; exit 1 ;;
esac

# Prefer the home-manager-deployed file (#3): it is the shared list plus this
# host's additions (`dotfiles.apt.extraPackages`, home/modules/apt.nix; for
# pacman, home/hosts/<host>/pacman.nix), the same resolution order
# detect-drift's `apt_declared_path()` uses (deployed path first,
# checkout-relative as a bootstrap-time fallback before the first `hms` has
# ever run).
resolve_list() {
    local deployed="${XDG_CONFIG_HOME}/dotfiles/$1"
    if [[ -f "$deployed" ]]; then
        printf '%s\n' "$deployed"
    else
        printf '%s\n' "${SCRIPT_DIR}/../packages/declarative/$1"
    fi
}

# Parse a package list (skip comments and blank lines) into the named array.
read_list() {
    local -n out="$1"
    local line
    out=()
    while IFS= read -r line; do
        [[ "$line" =~ ^[[:space:]]*# ]] && continue
        [[ -z "$line" ]] && continue
        out+=("$line")
    done < "$2"
}

PKG_FILE="$(resolve_list "${MANAGER}-packages.txt")"
if [[ ! -f "$PKG_FILE" ]]; then
    echo "Error: $PKG_FILE not found"
    exit 1
fi
packages=()
read_list packages "$PKG_FILE"

# AUR packages (pacman only): a separate file because a separate tool installs
# them — pacman cannot resolve an AUR name, so the file a name is in decides
# which command it is handed to.
aur_packages=()
if [[ "$MANAGER" == "pacman" ]]; then
    AUR_FILE="$(resolve_list aur-packages.txt)"
    if [[ ! -f "$AUR_FILE" ]]; then
        echo "Error: $AUR_FILE not found"
        exit 1
    fi
    read_list aur_packages "$AUR_FILE"
fi

if [[ ${#packages[@]} -eq 0 && ${#aur_packages[@]} -eq 0 ]]; then
    echo "No packages to install."
    exit 0
fi

UDEV_RULES="/etc/udev/rules.d/69-probe-rs.rules"

# system76-scheduler drop-in (ADR-0001 Amendment, #1056): the daemon reads
# /etc/system76-scheduler/process-scheduler/*.kdl after its packaged
# /usr/share/... profiles, so a file there corrects priorities without
# editing the package's own (upgrade-clobbered) files. Gated on the package's
# own config dir existing — hosts without system76-scheduler (non-Pop!_OS, CI)
# skip it — and on the deployed copy differing from the checkout's, so a
# re-run is a no-op.
SCHED_DIST_DIR="/usr/share/system76-scheduler"
SCHED_DROPIN_SRC="${SCRIPT_DIR}/../config/system76-scheduler/desktop-priority.kdl"
SCHED_DROPIN_DST="/etc/system76-scheduler/process-scheduler/desktop-priority.kdl"
sched_dropin_stale=false
if [[ -d "$SCHED_DIST_DIR" && -f "$SCHED_DROPIN_SRC" ]] \
    && ! cmp -s "$SCHED_DROPIN_SRC" "$SCHED_DROPIN_DST"; then
    sched_dropin_stale=true
fi

# /tmp retention override: the packaged /usr/lib/tmpfiles.d/tmp.conf has
# `D /tmp … 30d`, whose `D` empties /tmp at every boot. A same-named file in
# /etc/tmpfiles.d replaces it wholesale (tmpfiles.d(5)); ours uses `d … 14d`, so
# only the age-based sweep remains. Gated on the packaged file existing (systemd
# hosts only) and on the deployed copy differing from the checkout's, so a
# re-run is a no-op. No restart: the next boot and the daily
# systemd-tmpfiles-clean.timer pick it up.
TMP_DIST_CONF="/usr/lib/tmpfiles.d/tmp.conf"
TMP_OVERRIDE_SRC="${SCRIPT_DIR}/../config/tmpfiles/tmp.conf"
TMP_OVERRIDE_DST="/etc/tmpfiles.d/tmp.conf"
tmp_override_stale=false
if [[ -f "$TMP_DIST_CONF" && -f "$TMP_OVERRIDE_SRC" ]] \
    && ! cmp -s "$TMP_OVERRIDE_SRC" "$TMP_OVERRIDE_DST"; then
    tmp_override_stale=true
fi

# The override above only helps where /tmp is on disk. Under systemd's default
# setup /tmp is a tmpfs (tmp.mount) unless /etc/fstab says otherwise — Arch
# keeps that default, Pop!_OS does not — and a tmpfs is empty after every boot
# whatever tmpfiles.d says. Masking tmp.mount puts /tmp on the root filesystem,
# where "the /tmp contents will now be preserved between reboots (they are
# still cleaned up after 10 days though)" (ArchWiki, "Tmpfs",
# https://wiki.archlinux.org/title/Tmpfs, read 2026-12-27) — our override then
# makes that 14 days. Gated on /tmp being a tmpfs right now and the unit not
# being masked already, so it is a no-op on the apt hosts and on a re-run after
# the reboot. Takes effect at the next boot; undo with `systemctl unmask tmp.mount`.
tmp_mount_mask=false
if [[ -f "$TMP_OVERRIDE_SRC" ]] \
    && [[ "$(findmnt -n -o FSTYPE /tmp 2>/dev/null || true)" == "tmpfs" ]] \
    && [[ "$(systemctl is-enabled tmp.mount 2>/dev/null || true)" != "masked" ]]; then
    tmp_mount_mask=true
fi
# A tmpfs line for /tmp in /etc/fstab (CachyOS's installer writes one) must go
# together with the mask: systemd-fstab-generator turns the line into a hard
# requirement of local-fs.target on tmp.mount, and with the unit masked that
# target fails, so the other fstab mounts can be left unmounted — /boot was, on
# vega (2026-12-31). Checked separately from the mask so that a host already in
# that state is repaired by a re-run.
FSTAB="/etc/fstab"
FSTAB_TMP_RE='^[[:space:]]*[^#[:space:]][^[:space:]]*[[:space:]]+/tmp[[:space:]]+tmpfs[[:space:]]'
fstab_tmp_line=false
if [[ -f "$TMP_OVERRIDE_SRC" && -r "$FSTAB" ]] && grep -qE "$FSTAB_TMP_RE" "$FSTAB"; then
    fstab_tmp_line=true
fi

# pkexec agent-root polkit actions (docs/agents/pkexec-guard.md): a dedicated action per
# allow-listed binary makes the polkit authentication dialog show the command's whole text
# (`$(command_line)`) instead of pkexec's 80-character `cmdline_short`. polkitd only reads
# actions from /usr/share/polkit-1/actions, so this cannot go through system-manager
# (/etc only). Gated on that directory existing (polkit hosts; not darwin, not CI) and on the
# deployed copy differing from the checkout's, so a re-run is a no-op. No restart: polkitd
# monitors the directory.
POLKIT_ACTIONS_DIR="/usr/share/polkit-1/actions"
POLKIT_POLICY_SRC="${SCRIPT_DIR}/../config/polkit/agent-root.policy"
POLKIT_POLICY_DST="${POLKIT_ACTIONS_DIR}/local.dotfiles.agent-root.policy"
polkit_policy_stale=false
if [[ -d "$POLKIT_ACTIONS_DIR" && -f "$POLKIT_POLICY_SRC" ]] \
    && ! cmp -s "$POLKIT_POLICY_SRC" "$POLKIT_POLICY_DST"; then
    polkit_policy_stale=true
fi

# Built-in camera (Intel IPU7) system-layer files: udev rule opening /dev/udmabuf
# for libcamera's software ISP, plus the v4l2loopback module options and load
# list behind the virtual /dev/video40 the apps open (home/modules/webcam-builtin.nix
# feeds it). Gated on the IPU7 PCI driver being bound — hosts without that
# camera (vega, CI) skip it — and on each deployed copy differing from the
# checkout's, so a re-run is a no-op.
CAM_IPU7_DRIVER="/sys/bus/pci/drivers/intel-ipu7"
CAM_FILES=(
    "udev/70-udmabuf-uaccess.rules:/etc/udev/rules.d/70-udmabuf-uaccess.rules"
    "modprobe.d/v4l2loopback-builtin-camera.conf:/etc/modprobe.d/v4l2loopback-builtin-camera.conf"
    "modules-load.d/v4l2loopback-builtin-camera.conf:/etc/modules-load.d/v4l2loopback-builtin-camera.conf"
)
cam_stale=false
if [[ -d "$CAM_IPU7_DRIVER" ]]; then
    for pair in "${CAM_FILES[@]}"; do
        src="${SCRIPT_DIR}/../config/${pair%%:*}"
        dst="${pair#*:}"
        if [[ -f "$src" ]] && ! cmp -s "$src" "$dst"; then
            cam_stale=true
        fi
    done
fi

# iPhone photo import: a udev rule that asks the user's service manager for
# photo-import.service. Only where the package list names usbmuxd, which talks to the
# phone; a re-run is a no-op.
IPHONE_RULE_SRC="${SCRIPT_DIR}/../config/udev/71-iphone-photo-import.rules"
IPHONE_RULE_DST="/etc/udev/rules.d/71-iphone-photo-import.rules"
iphone_rule_stale=false
if printf '%s\n' "${packages[@]}" | grep -qx 'usbmuxd' \
    && [[ -f "$IPHONE_RULE_SRC" ]] && ! cmp -s "$IPHONE_RULE_SRC" "$IPHONE_RULE_DST"; then
    iphone_rule_stale=true
fi
IPHONE_NM_SRC="${SCRIPT_DIR}/../config/networkmanager/50-iphone-tether.conf"
IPHONE_NM_DST="/etc/NetworkManager/conf.d/50-iphone-tether.conf"
iphone_nm_stale=false
if printf '%s\n' "${packages[@]}" | grep -qx 'usbmuxd' \
    && [[ -d /etc/NetworkManager && -f "$IPHONE_NM_SRC" ]] && ! cmp -s "$IPHONE_NM_SRC" "$IPHONE_NM_DST"; then
    iphone_nm_stale=true
fi

# Tailscale apt repo/keyring (ADR-471): `tailscale` in apt-packages.txt needs
# a third-party repo added before `apt-get update` can resolve it. Gated on
# the keyring file the same way probe-rs's udev rule is gated below — a
# fresh host installs it once, a re-run is a no-op.
TAILSCALE_KEYRING="/usr/share/keyrings/tailscale-archive-keyring.gpg"
TAILSCALE_LIST="/etc/apt/sources.list.d/tailscale.list"
tailscale_repo_new=false
if [[ "$MANAGER" == "apt" && ! -f "$TAILSCALE_KEYRING" ]]; then
    tailscale_repo_new=true
fi

# pacman: `tailscale` is in Arch's own `extra` repo (archlinux.org, read
# 2026-12-27), so there is no repo to add — but the package does not enable its
# daemon. "First install" is therefore read from the unit instead of a keyring:
# tailscaled not enabled yet → enable it and run the one-time `tailscale up`.
# `systemctl is-enabled` also fails where the unit does not exist yet (before
# the install below), which is the same answer.
tailscale_enable_new=false
if [[ "$MANAGER" == "pacman" ]] && printf '%s\n' "${packages[@]}" | grep -qx 'tailscale' \
    && ! systemctl is-enabled --quiet tailscaled.service 2>/dev/null; then
    tailscale_enable_new=true
fi

# Waydroid apt repo/keyring (#323): `waydroid` is not in Ubuntu/Pop!_OS' own
# archives, so a host that lists it (home/hosts/vega.nix) needs the project's
# repo first. Same shape as Tailscale above, but only for a host whose package
# list names `waydroid` — arcturus and CI never add it. The project's own
# installer (`curl -s https://repo.waydro.id | sudo bash`) does exactly these
# two writes (read 2026-10-28, without running it): the keyring from
# https://repo.waydro.id/waydroid.gpg and a `deb [signed-by=…] https://repo.waydro.id/
# <codename> main` line; `noble` is among the codenames it accepts.
WAYDROID_KEYRING="/usr/share/keyrings/waydroid.gpg"
WAYDROID_LIST="/etc/apt/sources.list.d/waydroid.list"
waydroid_repo_new=false
if [[ "$MANAGER" == "apt" ]] && printf '%s\n' "${packages[@]}" | grep -qx 'waydroid' \
    && [[ ! -f "$WAYDROID_KEYRING" ]]; then
    waydroid_repo_new=true
fi

if [[ "$DRY_RUN" == "true" ]]; then
    echo "[dry-run] Would install ${#packages[@]} system packages with $MANAGER (from $PKG_FILE):"
    printf '  %s\n' "${packages[@]}"
    if [[ ${#aur_packages[@]} -gt 0 ]]; then
        echo "[dry-run] Would install ${#aur_packages[@]} AUR packages with paru (from $AUR_FILE):"
        printf '  %s\n' "${aur_packages[@]}"
    fi
    if [[ "$tailscale_enable_new" == "true" ]]; then
        echo "[dry-run] Would enable tailscaled.service and run 'tailscale up --operator=\$USER'"
    fi
    [[ ! -f "$UDEV_RULES" ]] && echo "[dry-run] Would install probe-rs udev rules"
    if [[ "$sched_dropin_stale" == "true" ]]; then
        echo "[dry-run] Would install $SCHED_DROPIN_DST and restart com.system76.Scheduler"
    fi
    if [[ "$tmp_override_stale" == "true" ]]; then
        echo "[dry-run] Would install $TMP_OVERRIDE_DST (/tmp kept across reboot, 14-day age sweep)"
    fi
    if [[ "$tmp_mount_mask" == "true" ]]; then
        echo "[dry-run] Would mask tmp.mount (/tmp is a tmpfs; on disk from the next boot)"
    fi
    if [[ "$fstab_tmp_line" == "true" ]]; then
        echo "[dry-run] Would comment out the /tmp tmpfs line in $FSTAB (backup: $FSTAB.bak-dotfiles)"
    fi
    if [[ "$polkit_policy_stale" == "true" ]]; then
        echo "[dry-run] Would install $POLKIT_POLICY_DST (pkexec dialog shows the full command)"
    fi
    if [[ "$cam_stale" == "true" ]]; then
        echo "[dry-run] Would install the built-in camera files (udmabuf udev rule, v4l2loopback options) and load v4l2loopback"
    fi
    if [[ "$iphone_rule_stale" == "true" ]]; then
        echo "[dry-run] Would install $IPHONE_RULE_DST (plugging in an iPhone starts photo-import.service)"
    fi
    if [[ "$iphone_nm_stale" == "true" ]]; then
        echo "[dry-run] Would install $IPHONE_NM_DST (an iPhone's USB tether ranks below Wi-Fi)"
    fi
    if [[ "$tailscale_repo_new" == "true" ]]; then
        echo "[dry-run] Would install Tailscale apt repo and run 'tailscale up --operator=\$USER'"
    fi
    if [[ "$waydroid_repo_new" == "true" ]]; then
        echo "[dry-run] Would install Waydroid apt repo ($WAYDROID_LIST)"
    fi
    exit 0
fi

if [[ "$waydroid_repo_new" == "true" ]]; then
    echo "Installing Waydroid apt repo..."
    # Same codename resolution as the project's installer: UBUNTU_CODENAME
    # (noble on Pop!_OS 24.04). The repo lists no Pop!_OS-specific suite.
    codename="$(. /etc/os-release && echo "${UBUNTU_CODENAME:-noble}")"
    curl -fsSL --proto '=https' --tlsv1.2 https://repo.waydro.id/waydroid.gpg \
        | sudo tee "$WAYDROID_KEYRING" > /dev/null
    echo "deb [signed-by=${WAYDROID_KEYRING}] https://repo.waydro.id/ ${codename} main" \
        | sudo tee "$WAYDROID_LIST" > /dev/null
fi

if [[ "$tailscale_repo_new" == "true" ]]; then
    echo "Installing Tailscale apt repo..."
    # Pop!_OS is Ubuntu-based and sets UBUNTU_CODENAME in /etc/os-release
    # (e.g. jammy on 22.04); Tailscale does not publish a Pop!_OS-specific
    # repo, but the Ubuntu one works (confirmed: pkgs.tailscale.com only
    # lists distro/release pairs, no Pop!_OS entry).
    codename="$(. /etc/os-release && echo "${UBUNTU_CODENAME:-jammy}")"
    curl -fsSL "https://pkgs.tailscale.com/stable/ubuntu/${codename}.noarmor.gpg" \
        | sudo tee "$TAILSCALE_KEYRING" > /dev/null
    curl -fsSL "https://pkgs.tailscale.com/stable/ubuntu/${codename}.tailscale-keyring.list" \
        | sudo tee "$TAILSCALE_LIST" > /dev/null
fi

echo "Installing ${#packages[@]} system packages with $MANAGER..."
if [[ "$MANAGER" == "apt" ]]; then
    sudo apt-get update -qq
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y \
        -o Dpkg::Options::=--force-confold \
        "${packages[@]}"
else
    # --needed skips what is already installed and up to date, so a re-run is a
    # no-op. No `-y` here on purpose: refreshing the sync databases without
    # also upgrading (`-Sy <pkg>`) is a partial upgrade, and upgrading the whole
    # system (`-Syu`) is not this script's job. If a download 404s because the
    # databases are stale, run `sudo pacman -Syu` and re-run this script.
    if [[ ${#packages[@]} -gt 0 ]]; then
        sudo pacman -S --needed --noconfirm "${packages[@]}"
    fi
    # AUR: paru builds as the invoking user and asks for sudo itself; it
    # refuses to run as root, so no `sudo` here. paru comes from CachyOS's own
    # repo and is in pacman-packages.txt, so the step above has installed it.
    if [[ ${#aur_packages[@]} -gt 0 ]]; then
        if ! command -v paru &>/dev/null; then
            echo "Error: paru not found — it is listed in pacman-packages.txt (CachyOS's 'cachyos' repo);" >&2
            echo "       ${#aur_packages[@]} AUR packages from $AUR_FILE were not installed." >&2
            exit 1
        fi
        echo "Installing ${#aur_packages[@]} AUR packages with paru..."
        paru -S --needed --noconfirm "${aur_packages[@]}"
    fi
fi

# probe-rs udev rules (embedded debug probes without root).
if [[ ! -f "$UDEV_RULES" ]]; then
    echo "Installing probe-rs udev rules..."
    curl -fsSL https://probe.rs/files/69-probe-rs.rules \
        | sudo tee "$UDEV_RULES" > /dev/null
    sudo udevadm control --reload-rules
    sudo udevadm trigger
fi

# system76-scheduler priority drop-in. A restart is needed (not just `reload`):
# the daemon assigns each process once and only forgets assignments when it
# restarts, so already-running processes keep their old nice until then.
if [[ "$sched_dropin_stale" == "true" ]]; then
    echo "Installing system76-scheduler priority config..."
    sudo install -D -m 0644 "$SCHED_DROPIN_SRC" "$SCHED_DROPIN_DST"
    sudo systemctl try-restart com.system76.Scheduler.service
fi

# /tmp retention override (see the TMP_OVERRIDE_* block above).
if [[ "$tmp_override_stale" == "true" ]]; then
    echo "Installing /tmp retention override..."
    sudo install -D -m 0644 "$TMP_OVERRIDE_SRC" "$TMP_OVERRIDE_DST"
fi
if [[ "$tmp_mount_mask" == "true" ]]; then
    echo "Masking tmp.mount (/tmp moves from tmpfs to disk at the next boot)..."
    sudo systemctl mask tmp.mount
fi
if [[ "$fstab_tmp_line" == "true" ]]; then
    echo "Commenting out the /tmp tmpfs line in $FSTAB (backup: $FSTAB.bak-dotfiles)..."
    sudo sed -i.bak-dotfiles -E "\\|${FSTAB_TMP_RE}|s|^|# dotfiles (tmp.mount is masked): |" "$FSTAB"
    sudo systemctl daemon-reload
fi

# pkexec agent-root polkit actions (see the POLKIT_* block above).
if [[ "$polkit_policy_stale" == "true" ]]; then
    echo "Installing the pkexec agent-root polkit actions..."
    sudo install -D -m 0644 "$POLKIT_POLICY_SRC" "$POLKIT_POLICY_DST"
fi

# iPhone photo import rule (see the IPHONE_RULE_* block above). No re-trigger: it
# applies from the next time a phone is plugged in.
if [[ "$iphone_rule_stale" == "true" ]]; then
    echo "Installing the iPhone photo import udev rule..."
    sudo install -D -m 0644 "$IPHONE_RULE_SRC" "$IPHONE_RULE_DST"
    sudo udevadm control --reload-rules
fi
# iPhone tether ranking (see the IPHONE_NM_* block above). `reload conf` rereads the
# files without dropping any connection; it applies from the next time a phone is plugged in.
if [[ "$iphone_nm_stale" == "true" ]]; then
    echo "Installing the iPhone tether ranking for NetworkManager..."
    sudo install -D -m 0644 "$IPHONE_NM_SRC" "$IPHONE_NM_DST"
    if systemctl is-active --quiet NetworkManager; then
        sudo nmcli general reload conf
    fi
fi

# Built-in camera files (see the CAM_* block above). The udev rule only tags
# newly added devices, so re-trigger /dev/udmabuf to apply it to the running
# system; modprobe loads v4l2loopback with the deployed options (a no-op when
# it is already loaded, in which case a changed option applies at next boot).
if [[ "$cam_stale" == "true" ]]; then
    echo "Installing built-in camera files..."
    for pair in "${CAM_FILES[@]}"; do
        sudo install -D -m 0644 "${SCRIPT_DIR}/../config/${pair%%:*}" "${pair#*:}"
    done
    sudo udevadm control --reload-rules
    sudo udevadm trigger --action=change --name-match=udmabuf
    sudo modprobe v4l2loopback
fi

# Bring Tailscale up once, right after its first install, so `--operator`
# is set before this host is ever used non-interactively (ADR-471). This
# blocks on a login URL the human must open in a browser — deliberately: it
# is a one-time interactive step, not something later re-runs should repeat.
if [[ "$tailscale_enable_new" == "true" ]]; then
    echo "Enabling tailscaled.service..."
    sudo systemctl enable --now tailscaled.service
fi
if [[ "$tailscale_repo_new" == "true" || "$tailscale_enable_new" == "true" ]]; then
    echo "Bringing Tailscale up — open the printed login URL in your browser to authorize this device."
    sudo tailscale up --operator="$USER"
fi

echo "Done."
