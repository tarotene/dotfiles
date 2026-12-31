# Setup Guide — ホストのセットアップ手順(Pop!_OS・CachyOS)

Bring a Pop!_OS or CachyOS host up to the declarative home-manager environment. For the
full per-host migration procedure (existing machines, rollback, greenfield
details) see [`cutover-runbook.md`](cutover-runbook.md). For a macOS host
(darwin, ADR-0018), see [`setup-macos.md`](setup-macos.md) instead — the
system layer, IME, and terminal wrapping all differ from what follows here.

## Prerequisites

- Pop!_OS 24.04 LTS, or CachyOS (ADR-1237 Amendment 2026-12-27; see
  [CachyOS host](#cachyos-host) below for what differs). `bootstrap.sh` refuses
  any other Linux distribution before it changes anything.
- Internet connection
- Your YubiKey (for identity: git signing, SSH, secret decryption)

## Greenfield host (fresh install)

One command installs Nix, the system-layer packages (apt on Pop!_OS, pacman on
CachyOS), and runs home-manager:

```bash
curl -fsSL https://raw.githubusercontent.com/tarotene/dotfiles/main/bootstrap.sh | bash
```

Or clone first and run locally (add `--dry-run` to preview):

```bash
git clone https://github.com/tarotene/dotfiles.git ~/dotfiles
cd ~/dotfiles
./bootstrap.sh
```

`bootstrap.sh`:

1. Installs Nix via the Determinate Systems installer (multi-user default).
2. Installs the system-layer packages (`scripts/install-packages.sh`, which
   picks apt or pacman from the distribution `bootstrap.sh` detected).
3. Runs `home-manager switch --flake .#"$(hostname)"`. The hostname must match a
   key in `homeConfigurations` in `flake.nix` (e.g. `vega`, `arcturus`,
   `altair`) — or the logical hostname a `~/.config/dotfiles/host` marker
   resolves to (ADR-0019), if one is placed before the first switch.
4. Registers the Nix-provided zsh in `/etc/shells` (idempotent).

## CachyOS host

The steps above are the same on CachyOS; these are the differences. They were
run on a real install for the first time on 2026-12-31 (`vega`), and the points
marked "seen on `vega`" come from that run.

1. **Hostname at install time.** A fresh install has no
   `~/.config/dotfiles/host` marker, so `bootstrap.sh` selects the
   home-manager configuration by the OS hostname. Enter the host's
   star-codename (e.g. `vega`) as the hostname in CachyOS's installer. Arch's
   `base` does not include the `hostname` command (it is in `inetutils`), so
   `bootstrap.sh` falls back to `uname -n`.
2. **`/etc/os-release` must say `ID=cachyos`.** Check before running:
   `grep '^ID=' /etc/os-release`. Plain Arch and Manjaro are refused on purpose
   (`classify_os` in `bootstrap.sh` is a closed list and does not read
   `ID_LIKE`).
3. **System layer.** `bootstrap.sh` runs
   `scripts/install-packages.sh --manager pacman`, which installs
   `packages/declarative/pacman-packages.txt` with `pacman -S --needed` and
   `packages/declarative/aur-packages.txt` with `paru -S --needed`. It does not
   refresh the package databases (`pacman -Sy` without `-u` is a partial
   upgrade, which Arch does not support — ArchWiki, "System maintenance",
   read 2026-12-27); if a download fails with a 404, run `sudo pacman -Syu`
   and re-run the script.
4. **Host-specific packages need a second run.** At bootstrap time only the
   shared lists exist. The host's own additions (`home/hosts/<host>/pacman.nix`)
   are deployed to `~/.config/dotfiles/pacman-packages.txt` and
   `aur-packages.txt` by the first home-manager activation, so run
   `./scripts/install-packages.sh` once more after bootstrap finishes. This is
   also when the AUR packages are built — read each PKGBUILD first.
5. **Tailscale.** The script enables `tailscaled.service` and runs
   `tailscale up --operator="$USER"` the first time; open the printed URL.
6. **`/tmp`.** Arch mounts `/tmp` as a tmpfs by default. The script masks
   `tmp.mount` so that `/tmp` is on disk from the next boot (the same
   14-day retention as the Pop!_OS hosts); reboot once for it to apply.
   CachyOS's installer also writes a `/tmp` line in `/etc/fstab`, and the
   script comments it out (backup: `/etc/fstab.bak-dotfiles`): with the unit
   masked and the line left in place, `/boot` was not mounted (seen on `vega`).
   After the reboot, check that `findmnt /boot` prints the EFI partition.
7. **Restore the Obsidian vault first** (hosts that declare one). The
   activation stops at `prepareObsidianVault` while the declared path
   (`dotfiles.obsidian.vaultPath`) does not hold a vault, and nothing is linked.
   Put the vault back before running `bootstrap.sh`, or re-run it afterwards
   (seen on `vega`).
8. **The first activation can time out on Flatpak.** The first download took
   almost 7 minutes on `vega`, longer than the wait for the user services. Let
   `systemctl --user status flatpak-managed-install` finish, then activate again
   (`hms`).
9. **Unlock the login keyring at login.** On CachyOS with COSMIC, greetd uses
   the `login` PAM service, which does not load `pam_gnome_keyring`, so `gh`
   and other keyring users are locked after every login. Append these two lines
   to `/etc/pam.d/login` as root (keep a copy of the file first):

   ```text
   auth       optional     pam_gnome_keyring.so
   session    optional     pam_gnome_keyring.so auto_start
   ```

## Existing host

To migrate a machine that already has the old procedural dotfiles, follow the
**Existing host cutover** procedure in
[`cutover-runbook.md`](cutover-runbook.md): install system packages,
run `home-manager switch -b backup` (backs up any file collisions), switch your
login shell, verify, then clean up the `.bak` files.

## Manual steps (identity — hardware-bound)

These cannot be declarative because identity is rooted in the YubiKey
(ADR-0003):

```bash
# 1. Insert the YubiKey, then bind the card:
gpg --card-status
gpg --import keys/*.pub        # if not already imported at activation
gpg --edit-key <KEYID>         # trust → 5 (ultimate) → quit

# 2. Set the per-host git signing key (in home/hosts/<hostname>.nix), then:
home-manager switch --flake .#"$(hostname)"

# 3. Switch your login shell to the Nix-provided zsh:
NIX_ZSH="$HOME/.nix-profile/bin/zsh"
grep -qxF "$NIX_ZSH" /etc/shells || echo "$NIX_ZSH" | sudo tee -a /etc/shells >/dev/null
/usr/bin/chsh -s "$NIX_ZSH"             # log out and back in to take effect
```

## Manual step: esa MCP token (host-local, personal identity only)

The esa.io MCP server (`@esaio/esa-mcp-server`, registered via
`home/identities/personal/esa.nix`) reads its token from `~/.config/esa/token.gpg`. The
file is host-local and never enters git. Personal hosts only (`vega`,
`altair`) — company hosts do not import this module. The token only needs
issuing once, but under the per-machine on-disk [E] subkey model (#252,
ADR-0003 Amendment 4) each host decrypts with its own [E] subkey — a blob
encrypted to only one host's [E] fails to decrypt on any other. So the
single `.gpg` blob is **multi-recipient**: encrypted to every personal
host's on-disk [E] subkey (plus the card-backed [E] as a fallback), not
copied verbatim from a single-recipient encryption. Adding a personal host
means re-encrypting to add that host's [E] as a recipient — see
[`docs/setup-macos.md`](setup-macos.md) §7 for the altair-specific walkthrough
of this re-encryption.

**Card-free decryption (recommended, #252)**: run
`gpg-subkey generate --key <personal-fingerprint> --usage encrypt`
once per host to cut a per-machine on-disk [E] subkey (mirrors the existing
on-disk [S] subkey this repo already uses for signing). Without this step,
decryption still works but requires the YubiKey inserted every time
`gpg-agent`'s cache is cold (once per login, same shape as signing before
this step existed). The card's original [E] is never revoked by this —
it stays available as a fallback.

Unlike signing, encryption needs every valid recipient listed explicitly:
GnuPG's default recipient-resolution for a bare key fingerprint picks a
single "best" [E] subkey (the newest on-disk one, if present), not every
[E] subkey bound to that identity — so a token encrypted to only the latest
host's on-disk [E] fails to decrypt on any earlier host. Pin each host's
[E] subkey explicitly with `!` and list all of them as `--recipient`:

**On esa.io** — confirmed against esa-mcp-server's README and esa's PAT v2
docs (2026-09-19). esa's own token-creation screen is screenshot-only in
its docs (no exact URL or field-label text is published), so the menu path
below is quoted verbatim from <https://docs.esa.io/posts/559> but the
literal URL/field names are unverified — if a step below doesn't match
what's on screen, the scope/name values are still the ones to use:

1. Navigate: **SETTINGS > その他 > パーソナルアクセストークン・OAuth >
   新しい PAT v2 を作成**.
2. Name/description field (if the form has one): `dotfiles-esa-mcp`.
3. Scopes — select exactly esa-mcp-server's documented minimum (least
   privilege over the blanket `read write`):
   `read:post` `write:post` `read:category` `read:tag` `read:attachment`
   `read:team` `read:member` `admin:comment`.
4. Expiry: esa's docs don't describe this field either way. If one is
   offered, "no expiry" avoids a silent renewal-day breakage; otherwise
   note the date so a future rotation isn't a surprise.
5. Copy the token value — esa will not show it again after this screen.

**Locally** — paste this whole block; it prompts once for the token and
never echoes, logs, or leaves it in shell history:

```bash
mkdir -p ~/.config/esa
read -rs ESA_TOKEN     # paste the token, press Enter (not echoed)
printf '%s' "$ESA_TOKEN" | gpg --encrypt --no-throw-keyids \
  --recipient <THIS_HOST_E_SUBKEY_FPR>! \
  --recipient <OTHER_PERSONAL_HOST_E_SUBKEY_FPR>! \
  --recipient 1DCDC49510DCC9BF58C89751B7D596E9AA6F36E8 \
  --output ~/.config/esa/token.gpg
unset ESA_TOKEN
gpg --quiet --decrypt ~/.config/esa/token.gpg | wc -c   # round-trip: prints byte length, not the token
```

List one `--recipient <fpr>!` line per personal host's on-disk [E] subkey
that should be able to decrypt this token, plus the bare master fingerprint
(no `!`) as the card-backed fallback recipient — GnuPG resolves that one to
whichever [E] the YubiKey currently carries. `--no-throw-keyids` is required
here: `home/modules/gpg.nix`'s `throw-keyids = true` applies to every
`gpg --encrypt` on this host, so without this flag every recipient key ID is
stripped and decryption falls back to trying every card-backed secret key in
the keyring in turn — one "insert card" GUI prompt per card owned. See
[`docs/agents/esa-mcp.md`](agents/esa-mcp.md) for the full incident.

Adding a new personal host means re-running the block above with the
token's current plaintext (`gpg --quiet --decrypt` the existing
`token.gpg`) and the full, updated recipient list, then distributing the
new blob to every personal host — see [`docs/setup-macos.md`](setup-macos.md)
§7 for the concrete altair walkthrough. Rotating the token itself means
revoking the old PAT v2 on esa.io first (same menu as step 1), then
re-running the block above with a fresh `ESA_TOKEN` but the same recipient
list to overwrite `~/.config/esa/token.gpg` on every personal host.

Full design + troubleshooting: [`docs/agents/esa-mcp.md`](agents/esa-mcp.md).

## Manual step: Stitch API key (host-local, personal identity only)

The Google Stitch MCP server (`https://stitch.googleapis.com/mcp`, registered via
`home/identities/personal/stitch.nix`) takes an API key in the `X-Goog-Api-Key` header. Claude Code asks
`stitch-headers-helper` (`crates/stitch-headers-helper`) for that header on every connection (a `headersHelper`),
and the helper decrypts `~/.config/stitch/api-key.gpg`. The file is host-local, never enters git, and is
created like the esa token above: **multi-recipient**, encrypted to every personal host's on-disk [E]
subkey plus the master fingerprint (the same recipient list as `~/.config/esa/token.gpg`). Personal hosts
only — company hosts do not import this module.

**On Stitch** — quoted from Stitch Docs "Stitch via MCP" (<https://stitch.withgoogle.com/docs/mcp/setup>,
retrieved 2026-12-05); the Settings screen itself needs a login and was not viewed, so if a step does not
match what is on screen, the goal is still an API key created for this purpose:

1. Open your **Stitch Settings** page.
2. Scroll to the **API Keys** section.
3. Click **Create API Key**.
4. Copy the key — keep it out of the clipboard history and out of any file.

The docs state no expiry, scope, or IP restriction for the key (not in the retrieved text), and the live
server lists a `delete_project` tool: treat it as a long-lived key that can delete projects.

**Locally** — paste this whole block; it prompts once for the key and never echoes, logs, or leaves it in
shell history. Use the same `--recipient` lines as for the esa token (placeholders below):

```bash
mkdir -p ~/.config/stitch && chmod 700 ~/.config/stitch
read -rs STITCH_KEY     # paste the key, press Enter (not echoed)
printf '%s' "$STITCH_KEY" | gpg --encrypt --no-throw-keyids \
  --recipient <THIS_HOST_E_SUBKEY_FPR>! \
  --recipient <OTHER_PERSONAL_HOST_E_SUBKEY_FPR>! \
  --recipient <PERSONAL_MASTER_FPR> \
  --output ~/.config/stitch/api-key.gpg
unset STITCH_KEY
gpg --quiet --decrypt ~/.config/stitch/api-key.gpg | wc -c   # round-trip: prints byte length, not the key
```

Check that the helper returns the header without printing the key:
`~/.local/libexec/stitch-headers-helper | jq -c 'keys'` prints `["X-Goog-Api-Key"]`. Then open a new Claude Code
session and run `/mcp`: `stitch` should be connected.

Rotating: delete the old key in Stitch Settings first, create a new one, then re-run the block above with the
same recipient list on every personal host. Adding a new personal host means re-encrypting with the full
updated recipient list, as for the esa token. Full design + troubleshooting:
[`docs/agents/stitch-mcp.md`](agents/stitch-mcp.md).

## Company host: CrowdStrike Falcon Sensor

Falcon Sensor is a root-owned system service and is installed separately from
home-manager and the ordinary apt package list. On `company-pop-new`, follow
the dedicated [Falcon Sensor runbook](falcon-sensor.md) after bootstrap.
The company-provided `.deb` and CID must remain outside Git.

## Verify

```bash
zsh --version && starship --version && sheldon --version
git config user.name && git config user.signingkey
gpg --card-status               # requires YubiKey inserted
git log --show-signature -1
which bat ripgrep fd nvim claude
```

## Customization

- **Packages / config**: edit the relevant module under `home/modules/` (or a
  literal file under `config/`), then `home-manager switch`.
- **System-layer apt packages**: edit `packages/declarative/apt-packages.txt`,
  then `./scripts/install-packages.sh`.
- **System-layer pacman / AUR packages** (CachyOS): edit
  `packages/declarative/pacman-packages.txt` (names in Arch's or CachyOS's own
  repositories) or `packages/declarative/aur-packages.txt` (AUR names); a
  host's own additions go in `home/hosts/<host>/pacman.nix`. Then
  `./scripts/install-packages.sh`.
- **Zsh modules**: edit `config/zsh/modules/`; changes apply on the next
  `home-manager switch` (they are deployed via `xdg.configFile`).

## Rollback

```bash
home-manager generations
home-manager switch --flake .#"$(hostname)" --rollback
```
