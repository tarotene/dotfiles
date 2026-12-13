#![forbid(unsafe_code)]
//! property-guard の CLI。CI(`.github/workflows/ci.yml`)が呼ぶ。
//!
//!   property-guard check-pr --base <sha> --body-file <path>
//!       base と HEAD の差分で変わったパスに性質のファイルがあれば、本文に `Property-Change: <理由>` を要求する。
//!   property-guard scan [--allow <path>]
//!       git が追跡する性質のファイルの逃げ道の語を、許可リスト(既定 config/agents/property-guard/allow.tsv)と照合する。
//!
//! 終了コード: 0 = 合格、1 = 違反、2 = 使い方・入出力の誤り。

use property_guard::{check_pr, is_property_path, parse_allow, scan, REASON_TAG};
use std::collections::BTreeMap;
use std::process::{Command, ExitCode};

const DEFAULT_ALLOW: &str = "config/agents/property-guard/allow.tsv";

fn git_lines(args: &[&str]) -> Result<Vec<String>, String> {
    let out = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn run(args: &[String]) -> Result<bool, String> {
    match args.first().map(String::as_str) {
        Some("check-pr") => {
            let base = flag(args, "--base").ok_or("--base <sha> が要る")?;
            let body_file = flag(args, "--body-file").ok_or("--body-file <path> が要る")?;
            let body = std::fs::read_to_string(body_file).map_err(|e| format!("{body_file}: {e}"))?;
            // 二点の差分にする(CI の checkout は浅く、三点の `base...HEAD` は merge base を引けない。
            // decision-colocation と同じ取り方)。
            let changed = git_lines(&["diff", "--name-only", base, "HEAD", "--", "."])?;
            match check_pr(&changed, &body) {
                Ok(()) => {
                    println!("property-guard check-pr: ok");
                    Ok(true)
                }
                Err(touched) => {
                    eprintln!(
                        "property-guard check-pr: 性質のファイルを変えているのに、PR 本文に `{REASON_TAG} <理由>` の行がない:"
                    );
                    for p in touched {
                        eprintln!("  {p}");
                    }
                    eprintln!("本文に理由の行を足したら、この job を再実行する(本文の編集だけでは CI は走り直さない)。");
                    Ok(false)
                }
            }
        }
        Some("scan") => {
            let allow_path = flag(args, "--allow").unwrap_or(DEFAULT_ALLOW);
            let allow_text = std::fs::read_to_string(allow_path).map_err(|e| format!("{allow_path}: {e}"))?;
            let allow = parse_allow(&allow_text).map_err(|e| format!("{allow_path}: {e}"))?;
            let mut files = BTreeMap::new();
            for path in git_lines(&["ls-files"])? {
                if is_property_path(&path) {
                    let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
                    files.insert(path, text);
                }
            }
            let violations = scan(&files, &allow);
            if violations.is_empty() {
                println!("property-guard scan: ok(性質のファイル {} 本)", files.len());
                Ok(true)
            } else {
                eprintln!("property-guard scan: 逃げ道の語が許可リスト({allow_path})と合わない:");
                for v in violations {
                    eprintln!("  {v}");
                }
                Ok(false)
            }
        }
        _ => Err("使い方: property-guard check-pr --base <sha> --body-file <path> | property-guard scan [--allow <path>]".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("property-guard: {e}");
            ExitCode::from(2)
        }
    }
}
