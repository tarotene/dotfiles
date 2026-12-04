# System-manager declaration for vega only (the personal-identity Linux host).
# arcturus is a company-identity host (home/hosts/arcturus.nix) and reads only the
# shared system/linux.nix, so anything that must not reach it goes here.
#
# Firefox (apt build): the same Duplicate Tabs Closer extension as Chrome's (declared
# for both hosts in system/linux.nix; see there for what it does and what it leaves to
# the extension's own options page), declared through Firefox's enterprise policy file.
# Firefox 158 reads /etc/firefox/policies/policies.json when it exists and then does NOT
# read /usr/lib/firefox/distribution/policies.json (EnterprisePoliciesParent.sys.mjs,
# JSONPoliciesProvider._getLocalConfigurationFile) — so this file must repeat that file's
# own `DisableAppUpdate`, which apt owns and may change. Whether this Firefox build
# honours the /etc path at all is checked at apply time (about:policies). firefox-trunk,
# a separate apt Firefox on vega, is not covered.
{
  environment.etc."firefox/policies/policies.json".source = ../config/firefox/policies/policies.json;
}
