# pacman — vega の system 層(pacman と AUR)の宣言(ADR-1237 の Amendment 2026-12-27)。
#
# vega を CachyOS へ移行するための、apt の宣言(`dotfiles.apt.extraPackages`、../vega.nix)の対応物。
# 共通の一覧(packages/declarative/pacman-packages.txt と aur-packages.txt)に、この機体だけの分を
# 連結して `~/.config/dotfiles/` に配備する。`scripts/install-packages.sh --manager pacman` は、配備先を
# 先に読み、無ければ checkout の共通の一覧を読む(apt と同じ解決の順。home/modules/apt.nix)。
#
# option にせず、この機体のディレクトリに置く: pacman の機体は vega だけで、全機体が評価する
# home/modules/ に口を足すと、apt の機体と darwin にも使われない一覧が配備される。2 台目の pacman の
# 機体が出たら、home/modules/apt.nix と同じ形(`dotfiles.pacman.extraPackages`)に上げる。
#
# 移行の前(vega が Pop!_OS の間)に配備されても、読む者がいないだけで害はない。apt の宣言は、
# 移行が済んでから消す。
#
# 名前は、archlinux.org の検索 API と AUR の RPC で照合した(2026-12-27)。CachyOS の実機で入ることと
# 動くことは未実測。各群の理由は、apt の宣言(../vega.nix)の同じ群のコメントと同じ。
{ lib, ... }:
let
  render = lines: lib.concatMapStrings (line: line + "\n") lines;

  pacmanExtra = [
    ""
    "# --- Host-specific additions (home/hosts/vega/pacman.nix) ---"
    ""
    "# Virtualization stack (apt: libvirt-daemon-system, libvirt-clients, virt-manager):"
    "# libvirtd is a root system service. Arch's libvirt is one package (daemon and"
    "# clients); qemu-desktop is the hypervisor it drives (apt pulled qemu in as a"
    "# dependency; Arch lists it as optional), and dnsmasq serves libvirt's default"
    "# NAT network (optional on Arch for the same reason)."
    "# No counterpart for bridge-utils: not in Arch's repos (AUR only); iproute2's"
    "# `ip link` / `bridge` do the same job and iproute2 is in `base`."
    "libvirt"
    "virt-manager"
    "qemu-desktop"
    "dnsmasq"
    ""
    "# Firmware/hardware utilities (apt: mokutil, memtester)."
    "mokutil"
    "memtester"
    ""
    "# Build-toolchain headers (apt: libfontconfig1-dev, libfreetype-dev, libssl-dev,"
    "# libusb-1.0-0-dev, libxcb-xfixes0-dev, libxkbcommon-dev). Arch packages carry"
    "# their own headers, so these are the libraries themselves — listed so they are"
    "# explicitly installed rather than only present as someone's dependency."
    "fontconfig"
    "freetype2"
    "openssl"
    "libusb"
    "libxcb"
    "libxkbcommon"
    ""
    "# OCR (apt: tesseract-ocr, tesseract-ocr-jpn). Arch splits the trained data"
    "# per language; eng is listed because apt's tesseract-ocr bundled it."
    "tesseract"
    "tesseract-data-jpn"
    "tesseract-data-eng"
    ""
    "# GUI applications not yet verified under nixGL (apt: kicad, darktable, arandr)."
    "kicad"
    "darktable"
    "arandr"
    ""
    "# Android container (apt: waydroid, #323). In Arch's `extra`, so no third-party"
    "# repo. CachyOS's kernel provides binder (measured 2026-12-31, docs/waydroid.md)."
    "# python-pyclip and wl-clipboard are what Waydroid uses to share the clipboard."
    "waydroid"
    "python-pyclip"
    "wl-clipboard"
    ""
    "# Printing. CachyOS's COSMIC install has no CUPS. ghostscript is only an optional"
    "# dependency of cups-filters, but without it a PDF job to a driverless printer"
    "# stops at 'gstoraster filter failed' (2026-12-31). docs/operations.md has the"
    "# one-time queue setup."
    "cups"
    "cups-filters"
    "ghostscript"
    ""
    "# iPhone over USB: usbmuxd is the system daemon that talks to the phone and ships"
    "# its udev rules; libimobiledevice has the client tools (idevicepair, afcclient)."
    "# config/udev/71-iphone-photo-import.rules starts the photo import on plug-in."
    "usbmuxd"
    "libimobiledevice"
    ""
    "# No counterpart declared, on purpose:"
    "#   lightdm — the greeter is whatever CachyOS's installer sets up for the"
    "#     chosen desktop; this layer does not pick a second one."
    "#   gnome-software-plugin-flatpak — a part of Pop!_OS's store; the desktop's"
    "#     own store handles Flatpak on CachyOS."
    "#   system76-driver-nvidia — this machine has Intel graphics only. The AUR has"
    "#     system76-driver, system76-acpi-dkms and system76-io-dkms; which of them a"
    "#     Lemur Pro needs on a CachyOS kernel is not established, so none is listed."
    "#   ros-kilted-desktop — ROS's supported install path is Ubuntu's apt. The AUR's"
    "#     ros2-kilted has no votes and was last updated 2025-11-13; where ROS lives"
    "#     after the migration (an Ubuntu container, for one) is still open."
  ];

  aurExtra = [
    ""
    "# --- Host-specific additions (home/hosts/vega/pacman.nix) ---"
    "# Maintainer and last update as read from the AUR RPC on 2026-12-27; read each"
    "# PKGBUILD before the first build."
    ""
    "# No zulip-desktop: it depends on electron45, which no configured repository has"
    "# (2026-12-31). Zulip comes from nixpkgs instead (./zulip.nix)."
    ""
    "# apt: firefox-trunk (Mozilla's daily PPA). maintainer VitalyR,"
    "# 164.0a1.20261226, 2026-12-26."
    "firefox-nightly-bin"
    ""
    "# apt: antigravity (Google's apt repo). maintainer AlphaLynx, 2.42.0-1,"
    "# 2026-12-19; flagged out of date on the AUR when read."
    "antigravity"
    ""
    "# Installs libhoudini into Waydroid, which the ARM-only Android LINE needs on this"
    "# x86_64 machine (docs/waydroid.md). maintainer ImperatorStorm, 2026-01-12."
    "waydroid-script-git"
  ];
in
{
  xdg.configFile."dotfiles/pacman-packages.txt".text =
    builtins.readFile ../../../packages/declarative/pacman-packages.txt + render pacmanExtra;
  xdg.configFile."dotfiles/aur-packages.txt".text =
    builtins.readFile ../../../packages/declarative/aur-packages.txt + render aurExtra;
}
