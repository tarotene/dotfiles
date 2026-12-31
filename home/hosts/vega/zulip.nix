# Zulip desktop client (vega only).
#
# From nixpkgs rather than the AUR: on CachyOS the AUR's zulip-desktop 5.14.3-1 could not be
# installed, because it depends on electron45, which is in none of the configured pacman
# repositories (2026-12-31). nixpkgs' package carries its own electron. An Electron GUI
# application, so it goes through the nixGL wrapper (ADR-0006).
{ pkgs, ... }:
let
  nixGLWrap = import ../../lib/nixgl.nix { inherit pkgs; };
in
{
  home.packages = [ (nixGLWrap pkgs.zulip) ];
}
