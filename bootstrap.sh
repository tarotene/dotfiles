#!/usr/bin/env bash
set -euo pipefail

# Bootstrap a fresh Pop!_OS, Ubuntu, CachyOS or macOS host (the closed list is classify_os
# below) from bare metal to a fully managed home-manager environment.  One command (plus a manual YubiKey step).
#
# Usage:
#   curl -fsSL <raw-url>/bootstrap.sh | bash          # greenfield
#   ./bootstrap.sh                                     # from a clone
#   ./bootstrap.sh --dry-run                           # preview only
#
# What it does (in order):
#   1. Install Nix via the Determinate Systems installer (multi-user default).
#   2. Clone this repo (skipped when already inside a checkout).
#   3. Install system-layer packages (scripts/install-packages.sh: apt on
#      Pop!_OS/Ubuntu, pacman + AUR on CachyOS — ADR-1237 Amendment 2026-12-27;
#      scripts/install-packages-darwin.sh on macOS).
#   4. Build and run this host's home-manager activation package.
#   5. Register the Nix-provided zsh in /etc/shells (idempotent). `chsh` itself
#      stays manual — see "Next steps" — since it authenticates interactively
#      and can fail when stdin is consumed by curl|bash.
#
# After bootstrap completes you still need to:
#   - Insert the YubiKey and run `gpg --card-status` to bind the signing subkey.
#   - Update programs.git.signing.key in the host module if needed.
#
# See docs/cutover-runbook.md for the full cutover procedure on existing hosts.

REPO_URL="https://github.com/tarotene/dotfiles.git"
BRANCH="main"
CLONE_DIR="$HOME/dotfiles"
DRY_RUN=false

# Keep distro selection closed: ID_LIKE must not route an unreviewed distro to
# apt or pacman (CachyOS is the only reviewed Arch derivative — plain Arch and
# Manjaro stay unsupported). The result names the system-layer package manager.
# This check runs before Nix installation or any other host mutation.
classify_os() {
    case "$1:$2" in
        Darwin:*) printf '%s\n' darwin ;;
        Linux:pop|Linux:ubuntu) printf '%s\n' apt ;;
        Linux:cachyos) printf '%s\n' pacman ;;
        *) printf '%s\n' unsupported ;;
    esac
}

selftest_os() {
    local actual kernel distro expected
    while read -r kernel distro expected; do
        actual="$(classify_os "$kernel" "$distro")"
        if [[ "$actual" != "$expected" ]]; then
            echo "OS classification failed: $kernel $distro: $actual != $expected" >&2
            return 1
        fi
    done <<'CASES'
Darwin ignored darwin
Linux pop apt
Linux ubuntu apt
Linux cachyos pacman
Linux arch unsupported
Linux manjaro unsupported
Linux debian unsupported
Linux unknown unsupported
FreeBSD ignored unsupported
CASES
    echo "OS classification selftest passed"
}

while [[ $# -gt 0 ]]; do
    case $1 in
        --dry-run) DRY_RUN=true; shift ;;
        --selftest) selftest_os; exit ;;
        --help|-h)
            echo "Usage: $0 [--dry-run]"
            echo ""
            echo "Bootstrap a fresh host with Nix + home-manager."
            echo "Run from inside a clone or standalone (will clone for you)."
            exit 0
            ;;
        *) echo "Error: Unknown option: $1"; exit 1 ;;
    esac
done

info() { echo "==> $*"; }

# Reject unsupported platforms before Nix installation, cloning, or any package install.
SYSTEM_KERNEL="$(uname -s)"
SYSTEM_ID=""
if [[ "$SYSTEM_KERNEL" == Linux && -r /etc/os-release ]]; then
    # os-release is the distribution's local system identity file.
    ID=""
    # shellcheck disable=SC1091
    . /etc/os-release
    SYSTEM_ID="${ID:-}"
fi
SYSTEM_KIND="$(classify_os "$SYSTEM_KERNEL" "$SYSTEM_ID")"
case "$SYSTEM_KIND" in
    apt|pacman|darwin) ;;
    *) echo "Error: unsupported operating system ($SYSTEM_KERNEL, ID=${SYSTEM_ID:-unknown}); no changes made." >&2; exit 1 ;;
esac

# --- 1. Install Nix ---
if command -v nix &>/dev/null; then
    info "Nix already installed ($(nix --version))."
else
    info "Installing Nix via the Determinate Systems installer..."
    if [[ "$DRY_RUN" == "true" ]]; then
        echo "[dry-run] Would run: curl --proto '=https' --tlsv1.2 -sSf -L https://install.determinate.systems/nix | sh -s -- install --no-confirm"
    else
        curl --proto '=https' --tlsv1.2 -sSf -L \
            https://install.determinate.systems/nix | sh -s -- install --no-confirm
        # Source nix-daemon.sh so `nix` is available in this shell.
        if [[ -e /nix/var/nix/profiles/default/etc/profile.d/nix-daemon.sh ]]; then
            # shellcheck disable=SC1091
            . /nix/var/nix/profiles/default/etc/profile.d/nix-daemon.sh
        fi
    fi
fi

# --- 2. Ensure we are inside a repo checkout ---
if [[ -n "${BASH_SOURCE[0]:-}" ]]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
else
    SCRIPT_DIR=""   # curl|bash: no script file on disk → force clone path
fi

if [[ -f "$SCRIPT_DIR/flake.nix" ]]; then
    REPO_DIR="$SCRIPT_DIR"
    info "Running from existing checkout: $REPO_DIR"
else
    REPO_DIR="$CLONE_DIR"
    # A fresh CachyOS install is not guaranteed to carry git (it is not in
    # Arch's `base`; whether CachyOS's installer adds it is unverified), and the
    # clone below needs it before home-manager has provided its own.
    if [[ "$SYSTEM_KIND" == "pacman" ]] && ! command -v git &>/dev/null; then
        info "Installing git (needed to clone this repo)..."
        if [[ "$DRY_RUN" == "true" ]]; then
            echo "[dry-run] Would run: sudo pacman -S --needed --noconfirm git"
        else
            sudo pacman -S --needed --noconfirm git
        fi
    fi
    if [[ -d "$REPO_DIR/.git" ]]; then
        info "Repo already cloned at $REPO_DIR; pulling latest..."
        if [[ "$DRY_RUN" == "true" ]]; then
            echo "[dry-run] Would pull $BRANCH in $REPO_DIR"
        else
            git -C "$REPO_DIR" fetch origin
            git -C "$REPO_DIR" checkout "$BRANCH"
            git -C "$REPO_DIR" pull --ff-only
        fi
    else
        info "Cloning $REPO_URL → $REPO_DIR ..."
        if [[ "$DRY_RUN" == "true" ]]; then
            echo "[dry-run] Would clone $REPO_URL into $REPO_DIR (branch $BRANCH)"
        else
            git clone -b "$BRANCH" "$REPO_URL" "$REPO_DIR"
        fi
    fi
fi

# --- 3. System-layer packages (apt or pacman on Linux, Homebrew on darwin — ADR-0018) ---
# The Linux installer is one script for both package managers; classify_os above
# is the single place that decides which, so pass its answer down explicitly.
info "Installing system-layer packages..."
if [[ "$SYSTEM_KIND" == "darwin" ]]; then
    SYSTEM_INSTALLER=("$REPO_DIR/scripts/install-packages-darwin.sh")
else
    SYSTEM_INSTALLER=("$REPO_DIR/scripts/install-packages.sh" --manager "$SYSTEM_KIND")
fi
if [[ "$DRY_RUN" == "true" ]]; then
    "${SYSTEM_INSTALLER[@]}" --dry-run
else
    "${SYSTEM_INSTALLER[@]}"
fi

# --- 4. home-manager activation ---
# Resolve the logical host name: a marker file first, `hostname` as fallback
# (ADR-0019, mirrors crates/hms's resolve_host — kept duplicated rather
# than shared since the two scripts are independently distributed). The
# marker lets a host carry a star-codename (e.g. "altair", "vega");
# resolution never depends on the OS hostname. On Linux the rename runbook
# (docs/cutover-runbook.md, "Renaming an existing host to a star codename")
# sets the OS hostname to the same star-codename, so the `hostname` fallback
# resolves correctly even with no marker placed yet; each star-codename host
# module then declares its own marker via `xdg.configFile` on that same
# switch, and the marker is home-manager-managed from then on.
resolve_host() {
    local marker="${XDG_CONFIG_HOME:-$HOME/.config}/dotfiles/host" h
    if [[ -r "$marker" ]]; then
        h="$(head -n1 "$marker" | tr -d '[:space:]')"
        if [[ -n "$h" ]]; then
            echo "$h"
            return
        fi
    fi
    # `hostname` is in inetutils on Arch, which `base` does not pull in
    # (archlinux.org, `base` depends, read 2026-12-27); `uname -n` (coreutils)
    # reports the same node name.
    if command -v hostname &>/dev/null; then
        hostname
    else
        uname -n
    fi
}

HOSTNAME="$(resolve_host)"
info "Activating home-manager configuration for host '$HOSTNAME'..."

# Build the activation package out of this flake and run it, rather than
# `nix run home-manager -- switch` (#11). The CLI form resolves `home-manager`
# through the global flake registry — i.e. the *master* branch — while flake.nix
# pins the configuration to a release branch, so a greenfield bootstrap would
# drive a pinned config with whatever CLI master happened to be that day.
#
# The obvious fix, spelling the release branch into the `nix run` URL, just moves
# the problem: the branch name would then live in two places and one of them
# would go stale at the next channel bump. (#11's own body proposed
# `release-25.11`, which was already wrong by the time it was read — PR #17 moved
# the flake to 26.05.) Building the activation package has no version string at
# all: it uses whatever flake.lock pins, so the skew is zero by construction and
# no external fetch or registry lookup is involved.
#
# Only this first activation needs it. `programs.home-manager.enable = true` in
# home/common.nix installs the CLI from the same pinned input, so every later
# apply goes through `hms` (docs/operations.md) with no unpinned invocation left
# anywhere in the repo.
ACTIVATION_ATTR="$REPO_DIR#homeConfigurations.\"$HOSTNAME\".activationPackage"

if [[ "$DRY_RUN" == "true" ]]; then
    echo "[dry-run] Would run: nix build --no-link --print-out-paths $ACTIVATION_ATTR"
    echo "[dry-run] Would run: <result>/activate"
else
    activation_path="$(nix build --no-link --print-out-paths "$ACTIVATION_ATTR")"
    # `home-manager switch -b backup` is sugar over this same env var; calling
    # activate directly (see the comment above on why) means we must set it
    # ourselves, or a pre-existing file the host module also declares (e.g.
    # altair's own `dotfiles/host` marker, ADR-0019) makes this first
    # activation fail on a plain file/symlink conflict instead of backing it
    # up and proceeding.
    HOME_MANAGER_BACKUP_EXT=backup "$activation_path/activate"
fi

# The activation only deploys mise's config (home/modules/runtimes.nix); nothing
# installs the runtimes it pins. Without node there is no npx, and the esa and
# Playwright MCP launchers exit at start (vega, 2026-12-31). Not fatal: it needs
# the network and can be re-run by hand.
MISE="$HOME/.nix-profile/bin/mise"
if [[ "$DRY_RUN" == "true" ]]; then
    echo "[dry-run] Would run: mise install (the runtimes pinned in ~/.config/mise/config.toml)"
elif [[ -x "$MISE" ]]; then
    info "Installing the runtimes pinned in the global mise config..."
    (cd "$HOME" && "$MISE" install) || echo "Warning: 'mise install' failed — run it again by hand." >&2
fi

# --- 5. Register the Nix zsh as a valid login shell ---
NIX_ZSH="$HOME/.nix-profile/bin/zsh"
if [[ "$DRY_RUN" == "true" ]]; then
    echo "[dry-run] Would register $NIX_ZSH in /etc/shells (if not already present)"
elif [[ -x "$NIX_ZSH" ]] && ! grep -qxF "$NIX_ZSH" /etc/shells; then
    info "Registering $NIX_ZSH in /etc/shells..."
    echo "$NIX_ZSH" | sudo tee -a /etc/shells >/dev/null
fi

info "Bootstrap complete."
echo ""
echo "Next steps:"
echo "  1. Insert your YubiKey and run: gpg --card-status"
echo "  2. Verify signing key: git log --show-signature -1"
echo "  3. Set your login shell to the Nix-managed zsh, then log out and back in:"
# The full path matters: the Nix profile's own chsh comes first in PATH, is not
# setuid, and always fails with "Authentication service cannot retrieve
# authentication info" (vega, 2026-12-31).
echo "       /usr/bin/chsh -s \"$NIX_ZSH\""
echo "  4. Or just restart your current shell: exec zsh"
