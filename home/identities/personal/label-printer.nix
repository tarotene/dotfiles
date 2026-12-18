# Personal identity only (it lives in home/identities/personal/): the label printer
# (Brother PT-P710BT) is a personal device at home.
#
# `ptlabel` (crates/ptlabel) sends labels to it over Bluetooth (RFCOMM). It draws the
# text through `ptouch-print --writepng` — ptouch-print itself only prints over USB, so
# only its renderer is used here. No driver, CUPS queue or udev rule is needed for the
# Bluetooth path; the one manual step is pairing once with `bluetoothctl`.
# docs/label-printer.md has the procedure and the protocol notes.
#
# Linux only: the Bluetooth socket is Linux-specific (the binary builds on darwin, where
# `print` refuses and `--dry-run` still works, but there is no printer there).
{
  lib,
  pkgs,
  ...
}:
lib.mkIf pkgs.stdenv.isLinux {
  home.packages = [ pkgs.ptouch-print ];
  dotfiles.binaries.".local/bin" = [ "ptlabel" ];
}
