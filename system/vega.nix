# System-manager declaration for vega only (the personal-identity Linux host).
# arcturus is a company-identity host (home/hosts/arcturus.nix) and reads only the
# shared system/linux.nix, so anything that must not reach it goes here.
#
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
#
# Firefox (apt build) is declared the same way, through its enterprise policy file.
# Firefox 158 reads /etc/firefox/policies/policies.json when it exists and then does NOT
# read /usr/lib/firefox/distribution/policies.json (EnterprisePoliciesParent.sys.mjs,
# JSONPoliciesProvider._getLocalConfigurationFile) — so this file must repeat that file's
# own `DisableAppUpdate`, which apt owns and may change. Whether this Firefox build
# honours the /etc path at all is checked at apply time (about:policies). firefox-trunk,
# a separate apt Firefox on vega, is not covered.
#
# What this does NOT declare: the extension's own options ("Close tab automatically",
# scope "All windows"). They default to "do nothing" / "active window only" and are set
# once by hand in the extension's options page — whether the extension honours managed
# storage is unmeasured (its manifests declare no managed schema).
{
  environment.etc."opt/chrome/policies/managed/duplicate-tabs-closer.json".source =
    ../config/chrome/policies/duplicate-tabs-closer.json;

  environment.etc."firefox/policies/policies.json".source = ../config/firefox/policies/policies.json;
}
