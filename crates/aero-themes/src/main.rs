//! `aero-themes render [--root <dir>] [--check]` — トークンから Tailwind の設定を作る(`--check` は、コミットした設定との一致だけを見る)。
//! `aero-themes canon [--root <dir>] [--text | --known]` — 正規形の行数・長さ・ハッシュを出す(Figma の側の値と比べる)。
//! `aero-themes import [--root <dir>] (--from <file> | --patch <file>) [--remove <鍵>]... --fnv1a <n>` — Figma から読んだ正規形を、
//! ハッシュを確かめてからトークンのファイルに書き、設定を作り直す。
//!
//! 手順は `config/web/themes/README.md`。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use aero_themes::{
    canon_lines, fnv1a, from_canon, line_key, load, render_config, write_files, Tokens, CONFIG_PATH,
};

const USAGE: &str = "usage: aero-themes render [--root <dir>] [--check]
       aero-themes canon [--root <dir>] [--text | --known]
       aero-themes import [--root <dir>] (--from <file> | --patch <file>) [--remove <collection|name>]... --fnv1a <n>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("render") => render(&args[1..]),
        Some("canon") => canon(&args[1..]),
        Some("import") => import(&args[1..]),
        _ => Err(Failure::Usage),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage) => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
        Err(Failure::Message(m)) => {
            eprintln!("aero-themes: {m}");
            ExitCode::from(1)
        }
    }
}

enum Failure {
    Usage,
    Message(String),
}

impl From<String> for Failure {
    fn from(m: String) -> Self {
        Failure::Message(m)
    }
}

fn render(args: &[String]) -> Result<(), Failure> {
    let mut root = PathBuf::from(".");
    let mut check = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => root = PathBuf::from(it.next().ok_or(Failure::Usage)?),
            "--check" => check = true,
            _ => return Err(Failure::Usage),
        }
    }
    let tokens = load(&root)?;
    if check {
        check_config(&root, &tokens)?;
        println!("OK: {CONFIG_PATH} は、トークンから作り直したものと一致しています");
    } else {
        write_config(&root, &tokens)?;
        println!("{CONFIG_PATH} を書きました");
    }
    Ok(())
}

fn write_config(root: &Path, tokens: &Tokens) -> Result<(), String> {
    let path = root.join(CONFIG_PATH);
    fs::write(&path, render_config(tokens)?).map_err(|e| format!("{}: {e}", path.display()))
}

fn check_config(root: &Path, tokens: &Tokens) -> Result<(), String> {
    let path = root.join(CONFIG_PATH);
    let committed = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if committed != render_config(tokens)? {
        return Err(format!(
            "{CONFIG_PATH} が、トークンから作り直したものと違う。`aero-themes render` で作り直す(設定を手で直さない)"
        ));
    }
    Ok(())
}

fn canon(args: &[String]) -> Result<(), Failure> {
    let mut root = PathBuf::from(".");
    let mut mode = "summary";
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--root" => root = PathBuf::from(it.next().ok_or(Failure::Usage)?),
            "--text" => mode = "text",
            "--known" => mode = "known",
            _ => return Err(Failure::Usage),
        }
    }
    let lines = canon_lines(&load(&root)?);
    match mode {
        "text" => println!("{}", lines.join("\n")),
        // Figma の側のスクリプトの KNOWN に貼る、行ごとのハッシュ。
        "known" => {
            let known: Vec<(String, u32)> = lines.iter().map(|l| (line_key(l), fnv1a(l))).collect();
            println!(
                "{}",
                serde_json::to_string(&known).map_err(|e| e.to_string())?
            );
        }
        _ => println!("{}", summary(&lines)),
    }
    Ok(())
}

fn summary(lines: &[String]) -> String {
    let text = lines.join("\n");
    format!(
        "lines={} length={} fnv1a={}",
        lines.len(),
        text.encode_utf16().count(),
        fnv1a(&text)
    )
}

fn import(args: &[String]) -> Result<(), Failure> {
    let mut root = PathBuf::from(".");
    let mut from = None;
    let mut patch = None;
    let mut remove = Vec::new();
    let mut expect = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or(Failure::Usage);
        match a.as_str() {
            "--root" => root = PathBuf::from(value()?),
            "--from" => from = Some(PathBuf::from(value()?)),
            "--patch" => patch = Some(PathBuf::from(value()?)),
            "--remove" => remove.push(value()?.clone()),
            "--fnv1a" => expect = Some(value()?.parse::<u32>().map_err(|_| Failure::Usage)?),
            _ => return Err(Failure::Usage),
        }
    }
    let expect = expect.ok_or(Failure::Usage)?;
    let current = load(&root)?;
    let read_lines = |p: &Path| -> Result<Vec<String>, String> {
        let text = fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(text
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect())
    };
    let mut lines = match (&from, &patch) {
        (Some(p), None) if remove.is_empty() => read_lines(p)?,
        // 差分: 手元の正規形に、Figma が「手元と違う」と返した行を重ね、Figma にない名前を消す。
        (None, Some(p)) => {
            let mut by_key: BTreeMap<String, String> = canon_lines(&current)
                .into_iter()
                .map(|l| (line_key(&l), l))
                .collect();
            for l in read_lines(p)? {
                by_key.insert(line_key(&l), l);
            }
            for k in &remove {
                if by_key.remove(k).is_none() {
                    return Err(format!("--remove の鍵が手元にない: {k}").into());
                }
            }
            by_key.into_values().collect()
        }
        _ => return Err(Failure::Usage),
    };
    lines.sort();
    let got = fnv1a(&lines.join("\n"));
    if got != expect {
        return Err(format!(
            "ハッシュが合わない(手元で組んだ正規形 {got}、Figma の値 {expect})。運ぶ途中で行が欠けたか変わった。何も書いていない({})",
            summary(&lines)
        )
        .into());
    }
    let tokens = from_canon(&lines, &current.themes)?;
    write_files(&root, &tokens)?;
    // 書いたファイルを読み直して、同じ正規形に戻ることを確かめてから、設定を作る。
    let reloaded = load(&root)?;
    if canon_lines(&reloaded) != lines {
        return Err(
            "書いたトークンを読み直すと、正規形が変わった(aero-themes の不具合)"
                .to_string()
                .into(),
        );
    }
    write_config(&root, &reloaded)?;
    println!(
        "OK: {}。トークンと {CONFIG_PATH} を書きました",
        summary(&lines)
    );
    Ok(())
}
