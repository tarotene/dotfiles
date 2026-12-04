# System-manager declaration for the two Pop!_OS machines. Activation is separate
# from home-manager; apt still owns the scheduler daemon and kernel integration.
{
  nixpkgs.hostPlatform = "x86_64-linux";
  system-manager.allowAnyDistro = true;
  system-manager.linkCurrentSystem = false;
  services.userborn.enable = false;
  security.enableWrappers = false;
  nix.enable = false;

  environment.etc."system76-scheduler/process-scheduler/desktop-priority.kdl" = {
    source = ../config/system76-scheduler/desktop-priority.kdl;
    replaceExisting = true;
  };

  # Duplicate Tabs Closer (Chrome Web Store id gnmdbogfankgjepgglmmfmbnimcmcjle):
  # keeps the same URL from being open in two tabs — it closes the newly opened
  # duplicate and activates the existing tab. Neither browser has a built-in setting
  # for this (checked on Firefox 158 and Chrome 155, 2026-12-03).
  #
  # Declared through Chrome's managed policy rather than home-manager's
  # programs.chromium.extensions: that option is rejected for proprietary Google Chrome
  # on Linux (home-manager modules/programs/chromium.nix, the `Cannot set extensions`
  # assertion), and Chrome reads this directory only from root-owned /etc. A side
  # effect of any managed policy is that Chrome shows "Managed by your organization".
  # Both Linux hosts get it (vega since #1833, arcturus on the owner's request,
  # 2026-12-04); the Firefox counterpart is vega-only, in system/vega.nix.
  #
  # What this does NOT declare: the extension's own options ("Close tab automatically",
  # scope "All windows"). They default to "do nothing" / "active window only" and are set
  # once by hand in the extension's options page — whether the extension honours managed
  # storage is unmeasured (its manifests declare no managed schema).
  environment.etc."opt/chrome/policies/managed/duplicate-tabs-closer.json".source =
    ../config/chrome/policies/duplicate-tabs-closer.json;
}
