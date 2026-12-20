//! Narrow credential entry point; the native installer retains its binary.
//! Argument vocabulary: OpenAI Codex rust-v0.165.0 (retrieved 2026-10-28).
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Invocation {
    protected: bool,
    cwd: Option<PathBuf>,
}

const REVIEWED: &str = include_str!("../reviewed.toml");

/// The release tag and installer revision are one reviewed unit.
pub fn reviewed() -> Result<(String, String), String> {
    let value: toml::Value = toml::from_str(REVIEWED).map_err(|_| "invalid reviewed manifest")?;
    let release = value
        .get("release")
        .and_then(toml::Value::as_str)
        .ok_or("missing reviewed release")?;
    let version = release
        .strip_prefix("rust-v")
        .ok_or("invalid reviewed release")?;
    if version.split('.').count() != 3
        || version
            .split('.')
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("invalid reviewed release".into());
    }
    let commit = value
        .get("commit")
        .and_then(toml::Value::as_str)
        .ok_or("missing reviewed commit")?;
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid reviewed commit".into());
    }
    Ok((version.into(), commit.into()))
}

/// `codex-cli X.Y.Z` の `X.Y.Z` を、数の組として読む。読めなければ `None`。
fn parse_codex_version(text: &str) -> Option<[u64; 3]> {
    let mut parts = text.strip_prefix("codex-cli ")?.trim().split('.');
    let version = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(version)
}

/// `codex --version` の出力 `found` が、レビュー済みの版 `reviewed`(`X.Y.Z`)より古いか。
/// どちらかを数の組として読めなければ `false`(古いと言い切れないので、自動の入れ直しも案内もしない)。
fn installed_is_older(found: &str, reviewed: &str) -> bool {
    matches!(
        (parse_codex_version(found), parse_codex_version(&format!("codex-cli {reviewed}"))),
        (Some(f), Some(r)) if f < r
    )
}

/// 版の不一致で止めるときのエラー文。実機の版がレビュー済みより古いときは、直し方が
/// `codex update`(レビュー済みの版を固定 commit の installer で入れる)なので、先に案内する。
/// 新しいとき、版を読めないとき(出力なし・形式違い)は、レビューの手順だけを案内する。
fn unreviewed_message(found: &str, reviewed: &str) -> String {
    let expected = format!("codex-cli {reviewed}");
    let hint = if installed_is_older(found, reviewed) {
        "the installed Codex is older than the reviewed release: run `codex update` to install \
         the reviewed version (docs/codex-plan.md, \"起動ラッパーの版固定\"). "
    } else {
        ""
    };
    format!(
        "unreviewed Codex version (found {found:?}, reviewed {expected:?}); {hint}\
         to accept another release, review the launcher vocabulary against it, repeat the \
         acceptance tests, then update reviewed.toml (docs/codex-plan.md, \"起動ラッパーの版固定\")"
    )
}

/// Install only the reviewed release, with no inherited credentials or installer overrides.
pub fn update(native: &Path, home: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    if !home.is_absolute() || native != home.join(".local/bin/codex") {
        return Err("native Codex path must be the home installation".into());
    }
    let metadata = std::fs::metadata(native).map_err(|_| "native Codex is missing")?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err("native Codex is not executable".into());
    }
    for key in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] {
        if let Some(value) = std::env::var_os(key) {
            let value = value.to_str().ok_or("invalid proxy configuration")?;
            let (scheme, authority) = value
                .split_once("://")
                .ok_or("invalid proxy configuration")?;
            if !["http", "https", "socks4", "socks4a", "socks5", "socks5h"].contains(&scheme)
                || authority.is_empty()
                || authority.contains(['@', '/', '?', '#'])
                || authority.chars().any(char::is_whitespace)
            {
                return Err("proxy configuration must not contain credentials or a path".into());
            }
        }
    }
    let (version, commit) = reviewed()?;
    let dir = tempfile::Builder::new()
        .prefix("codex-reviewed-update-")
        .tempdir()
        .map_err(|_| "cannot create installer directory")?;
    let installer = dir.path().join("install.sh");
    let url = format!(
        "https://raw.githubusercontent.com/openai/codex/{commit}/scripts/install/install.sh"
    );
    let clean = |program: &str| {
        let mut command = Command::new(program);
        command.env_clear().env("HOME", home);
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![home.join(".local/bin")];
        paths.extend(std::env::split_paths(&path));
        if let Ok(path) = std::env::join_paths(paths) {
            command.env("PATH", path);
        }
        for key in [
            "SSL_CERT_FILE",
            "NIX_SSL_CERT_FILE",
            "HTTPS_PROXY",
            "HTTP_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "TMPDIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
    };
    let status = clean("curl")
        .args(["-q", "-fsSL", &url, "-o"])
        .arg(&installer)
        .status()
        .map_err(|_| "cannot download reviewed installer")?;
    if !status.success() {
        return Err("reviewed installer download failed".into());
    }
    let status = clean("sh")
        .env("CODEX_NON_INTERACTIVE", "true")
        .arg(&installer)
        .args(["--release", &version])
        .status()
        .map_err(|_| "cannot run reviewed installer")?;
    if !status.success() {
        return Err("reviewed installer failed".into());
    }
    let output = clean(native.to_str().ok_or("invalid native path")?)
        .arg("--version")
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "cannot inspect installed Codex")?;
    if !output.status.success()
        || String::from_utf8_lossy(&output.stdout).trim_end() != format!("codex-cli {version}")
    {
        return Err("installed Codex version does not match reviewed release".into());
    }
    Ok(())
}

// Closed vocabulary. Values are data, not options; `--` ends option parsing.
fn classify(args: &[OsString]) -> Result<Invocation, &'static str> {
    if args.len() == 1
        && ["--help", "-h", "--version", "-V"]
            .iter()
            .any(|s| args[0] == *s)
    {
        return Ok(Invocation {
            protected: false,
            cwd: None,
        });
    }
    if args.first().is_some_and(|a| {
        ["help", "completion", "login", "logout"]
            .iter()
            .any(|s| a == s)
    }) {
        return Ok(Invocation {
            protected: false,
            cwd: None,
        });
    }
    let mut cwd = None;
    let mut command = "";
    let mut positional = false;
    let mut informational = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i]
            .to_str()
            .ok_or("non-UTF-8 arguments are unclassified")?;
        if a == "--" {
            break;
        }
        if a.starts_with('-') && a != "-" {
            let (flag, inline) = a.split_once('=').map_or((a, None), |(k, v)| (k, Some(v)));
            match flag {
                "--help" | "-h" | "--version" | "-V" if inline.is_none() => informational = true,
                "--model" | "-m" | "--image" | "-i" | "--cd" | "-C"
                | "--output-last-message" | "-o" | "--output-schema" | "--color"
                | "--base" | "--commit" | "--title" => {
                    let value = match inline {
                        Some(v) => OsString::from(v),
                        None => { i += 1; args.get(i).ok_or("missing option value")?.clone() }
                    };
                    // Do not mistake a native option for a consumed value.
                    if value.to_string_lossy().starts_with('-') { return Err("ambiguous option value"); }
                    if ["--cd", "-C"].contains(&flag) {
                        if cwd.is_some() { return Err("multiple working directories are unclassified"); }
                        cwd = Some(PathBuf::from(value));
                    }
                }
                "--strict-config" | "--search" | "--no-alt-screen" | "--no-daemon"
                | "--json" | "--experimental-json" | "--skip-git-repo-check"
                | "--ephemeral" | "--last" | "--all" | "--uncommitted"
                | "--include-non-interactive" if inline.is_none() => {}
                _ => return Err("unclassified or permission-changing option; use the native binary without launcher credentials for special invocations"),
            }
        } else if !positional {
            if command.is_empty() {
                match a {
                    "exec" | "e" | "resume" | "fork" | "review" | "sandbox" => command = a,
                    "agents"
                    | "tcp-tunnel"
                    | "mcp"
                    | "plugin"
                    | "app-server"
                    | "remote-control"
                    | "app"
                    | "doctor"
                    | "debug"
                    | "execpolicy"
                    | "apply"
                    | "a"
                    | "queue"
                    | "archive"
                    | "delete"
                    | "migrate-rollouts"
                    | "migrate-nfs-db"
                    | "unarchive"
                    | "cloud"
                    | "cloud-tasks"
                    | "responses-api-proxy"
                    | "stdio-to-uds"
                    | "exec-server"
                    | "features"
                    | "help"
                    | "completion"
                    | "update"
                    | "login"
                    | "logout" => {
                        return Err("unclassified command; call the native binary directly")
                    }
                    _ => positional = true,
                }
            } else if ["exec", "e"].contains(&command) && ["resume", "fork", "review"].contains(&a)
            {
                command = "exec-subcommand";
            } else {
                positional = true;
            }
        }
        i += 1;
    }
    if command == "sandbox" && !args.iter().any(|a| a == "--") {
        return Err("sandbox commands require -- before the child command");
    }
    Ok(Invocation {
        protected: !informational,
        cwd,
    })
}

const TOKEN_VARS: &[&str] = &[
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
];

fn clean_command(path: &Path) -> Command {
    let mut c = Command::new(path);
    for key in TOKEN_VARS {
        c.env_remove(key);
    }
    c
}

/// Protection-changing config is rejected both at startup and on per-thread RPCs.
/// App-server request overrides follow CLI overrides in the pinned native loader.
pub fn overrides_protections(value: &toml::Value) -> bool {
    let Some(table) = value.as_table() else {
        return true;
    };
    table.iter().any(|(key, value)| {
        [
            "default_permissions",
            "permissions",
            "sandbox_mode",
            "sandbox_workspace_write",
            "approval_policy",
            "approvals_reviewer",
            "profile",
            "shell_environment_policy",
        ]
        .iter()
        .any(|protected| key == protected || key.starts_with(&format!("{protected}.")))
            || ["features.network_proxy", "features.credential_masking"]
                .iter()
                .any(|protected| key == protected || key.starts_with(&format!("{protected}.")))
            || (key == "features"
                && value.as_table().is_none_or(|features| {
                    features.contains_key("network_proxy")
                        || features.contains_key("credential_masking")
                }))
            || key.starts_with("profiles.")
            || (key == "profiles"
                && value
                    .as_table()
                    .is_none_or(|profiles| profiles.values().any(overrides_protections)))
    })
}

/// Recheck native protections for the cwd a credential-bearing thread will use.
/// A resumed thread's saved cwd must never be assumed equal to the launch cwd.
pub fn validate_working_directory(cwd: &Path) -> Result<String, String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME missing")?);
    let cwd = std::fs::canonicalize(cwd).map_err(|_| "cannot resolve working directory")?;
    validate_config(&home, &cwd)
}

// OpenAI Codex rust-v0.165.0 core/src/config/mod.rs (0.164.0 lines 577-604,2652-2700; no change to the checked keys)
// and config/src/permissions_toml.rs:121-127 (retrieved 2026-10-28).
// https://github.com/openai/codex/tree/360319d8dee62d87e2d59fc0c21805d79519cfed/codex-rs
// Validate native protection settings only; no ownership record or other
// worktree's state participates in credential delivery.
fn validate_config(home: &Path, cwd: &Path) -> Result<String, String> {
    fn read(path: &Path) -> Result<toml::Value, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|_| format!("cannot read native config {}", path.display()))?;
        toml::from_str(&text).map_err(|_| format!("invalid native config {}", path.display()))
    }
    let config = read(&home.join(".codex/config.toml"))?;
    for key in ["network_proxy", "credential_masking"] {
        if config
            .get("features")
            .and_then(|f| f.get(key))
            .and_then(toml::Value::as_bool)
            != Some(true)
        {
            return Err(format!(
                "native protective config requires features.{key} = true"
            ));
        }
    }
    if config.get("approval_policy").and_then(toml::Value::as_str) != Some("on-request")
        || config
            .get("approvals_reviewer")
            .and_then(toml::Value::as_str)
            != Some("auto_review")
    {
        return Err(
            "native protective config requires on-request approval with auto_review".into(),
        );
    }
    if config
        .get("shell_environment_policy")
        .and_then(|policy| policy.get("set"))
        .and_then(toml::Value::as_table)
        .is_some_and(|values| {
            values.keys().any(|key| {
                TOKEN_VARS
                    .iter()
                    .any(|token| key.eq_ignore_ascii_case(token))
            })
        })
    {
        return Err("shell environment must not replace GitHub credentials or introduce conflicting provider keys".into());
    }
    let selected = config
        .get("default_permissions")
        .and_then(toml::Value::as_str)
        .ok_or("native protective config requires default_permissions")?;
    let profile = config
        .get("permissions")
        .and_then(|p| p.get(selected))
        .ok_or("native protective config selected profile is missing")?;
    if profile.get("extends").and_then(toml::Value::as_str) != Some(":workspace")
        || profile
            .get("network")
            .and_then(|n| n.get("enabled"))
            .and_then(toml::Value::as_bool)
            != Some(true)
        || profile
            .get("network")
            .and_then(|n| n.get("dangerously_allow_all_unix_sockets"))
            .and_then(toml::Value::as_bool)
            == Some(true)
        || config.get("sandbox_mode").is_some()
        || config.get("profile").is_some()
    {
        return Err("native protective config requires a network-enabled :workspace profile without unrestricted Unix sockets or legacy/profile override".into());
    }
    if config
        .get("profiles")
        .and_then(toml::Value::as_table)
        .is_some_and(|profiles| profiles.values().any(overrides_protections))
    {
        return Err("native config profiles must not override credential protections".into());
    }
    // Native loader discovers ancestor project config. Treat even untrusted
    // project layers conservatively: trust can change independently of this run.
    for ancestor in cwd.ancestors() {
        let path = ancestor.join(".codex/config.toml");
        if path == home.join(".codex/config.toml") {
            continue;
        }
        if path.exists() && overrides_protections(&read(&path)?) {
            return Err(format!(
                "project config overrides native credential protections: {}",
                path.display()
            ));
        }
    }
    Ok(selected.to_owned())
}

/// The only credential-bearing entry points are classified CLI sessions and the
/// fixed stdio app-server. Discovery and the remote TUI never inherit tokens.
pub enum Launch {
    Cli(Vec<OsString>),
    SessionServer,
    DiscoveryServer,
    RemoteTui(Vec<OsString>),
}

/// `codex --version` の stdout(末尾の改行を除く)。失敗したとき・出力が空のときは `None`。
fn native_version(native: &Path) -> Result<Option<String>, String> {
    let version = clean_command(native)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "cannot inspect native Codex version")?;
    let found = String::from_utf8_lossy(&version.stdout)
        .trim_end()
        .to_owned();
    Ok((version.status.success() && !found.is_empty()).then_some(found))
}

/// Construct the child only after validation and fresh credential acquisition.
/// The returned command must stay in the parent; never format it for logging.
pub fn command(native: &Path, launch: Launch) -> Result<Command, String> {
    let (args, invocation) = match launch {
        Launch::Cli(args) => {
            let invocation = classify(&args)?;
            (args, invocation)
        }
        Launch::SessionServer | Launch::DiscoveryServer => {
            let protected = matches!(launch, Launch::SessionServer);
            (
                vec!["app-server".into(), "--listen".into(), "stdio://".into()],
                Invocation {
                    protected,
                    cwd: None,
                },
            )
        }
        Launch::RemoteTui(args) => (
            args,
            Invocation {
                protected: false,
                cwd: None,
            },
        ),
    };
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME missing")?);
    if !home.is_absolute() {
        return Err("HOME must be absolute".into());
    }
    let real = std::fs::canonicalize(native)
        .map_err(|_| "native Codex is missing; install it using the native installer")?;
    if real == std::env::current_exe().map_err(|_| "cannot resolve launcher executable")? {
        return Err("native Codex points back to the launcher".into());
    }
    let mut child = clean_command(native);
    if invocation.protected {
        for key in ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "CODEX_PROFILE"] {
            if std::env::var_os(key).is_some() {
                return Err("alternate config environment is not inventoried".into());
            }
        }
        // Updates can introduce new subcommands / permission flags. Review the
        // parser and repeat acceptance tests before attaching credentials again.
        let (reviewed, _) = reviewed()?;
        let expected = format!("codex-cli {reviewed}");
        let mut found = native_version(native)?;
        // An older install has exactly one fix: install the reviewed release with the pinned
        // installer (`update`, which reads the version back). Do it here instead of stopping, so
        // a reviewed-release bump does not stop every launch until someone types `codex update`.
        // A newer or unreadable version still stops: credentials never reach an unreviewed release.
        if found.as_deref() != Some(expected.as_str())
            && installed_is_older(found.as_deref().unwrap_or_default(), &reviewed)
        {
            let old = found.clone().unwrap_or_default();
            eprintln!(
                "codex-launcher: installed {old} is older than the reviewed release {expected}; \
                 installing it (codex update)"
            );
            if let Err(error) = update(native, &home) {
                return Err(format!(
                    "automatic codex update failed: {error}; {}",
                    unreviewed_message(&old, &reviewed)
                ));
            }
            found = native_version(native)?;
        }
        if found.as_deref() != Some(expected.as_str()) {
            return Err(unreviewed_message(
                found.as_deref().unwrap_or("<no output>"),
                &reviewed,
            ));
        }
        let cwd = std::fs::canonicalize(
            invocation
                .cwd
                .unwrap_or(std::env::current_dir().map_err(|_| "cannot read working directory")?),
        )
        .map_err(|_| "cannot resolve working directory")?;
        let selected = validate_config(&home, &cwd)?;
        // A resumed session can retain a permission selection. Explicitly select
        // the validated profile so its managed sandbox/proxy remains active.
        child
            .arg("--config")
            .arg(format!("default_permissions={selected:?}"));
        // gh diagnostics can contain credentials: capture stdout, discard stderr.
        let output = clean_command(Path::new("gh"))
            .args(["auth", "token", "--hostname", "github.com"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| "cannot run gh auth token; install/authenticate gh first")?;
        if !output.status.success() {
            return Err("GitHub authentication failed; run gh auth login --hostname github.com in your terminal, then relaunch or resume the session to acquire credentials; no child session was started".into());
        }
        let token =
            String::from_utf8(output.stdout).map_err(|_| "invalid GitHub credential encoding")?;
        let token = token.trim();
        if token.is_empty() || token.contains(char::is_whitespace) || token.contains('\0') {
            return Err("GitHub credential is empty or invalid".into());
        }
        // The pinned broker recognizes these shapes (github.rs:14–16). Reject
        // anything it would leave raw rather than silently relying on masking.
        if token.len() < 40
            || !["github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_"]
                .iter()
                .any(|prefix| token.starts_with(prefix))
        {
            return Err(
                "GitHub credential shape is not supported by the reviewed masking provider".into(),
            );
        }
        child.env("GH_TOKEN", token);
    }
    child.args(&args);
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::unreviewed_message;

    #[test]
    fn older_installed_version_points_at_codex_update() {
        let m = unreviewed_message("codex-cli 0.164.0", "0.165.0");
        assert!(m.contains("codex update"), "{m}");
        assert!(m.contains("reviewed.toml"), "{m}");
        // 辞書順では 0.9.0 > 0.165.0 になるが、数として比べる。
        assert!(unreviewed_message("codex-cli 0.9.0", "0.165.0").contains("codex update"));
    }

    #[test]
    fn newer_unreadable_or_empty_version_keeps_only_the_review_steps() {
        for found in [
            "codex-cli 0.166.0",
            "codex-cli 1.0.0",
            "codex-cli 0.165.0-beta.1",
            "codex 0.164.0",
            "<no output>",
        ] {
            let m = unreviewed_message(found, "0.165.0");
            assert!(!m.contains("codex update"), "{found}: {m}");
            assert!(m.contains("reviewed.toml"), "{found}: {m}");
        }
    }
}
