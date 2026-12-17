//! ptlabel: Brother PT-P710BT に Bluetooth(RFCOMM)でラベルを送る CLI。
//!
//! 文字・QR コード・画像を 1 枚に組んで印刷する。描画は `ptouch-print` に任せ、送信はこの道具が
//! 行う(`ptouch-print` は USB 専用のため)。手順と経緯は docs/label-printer.md。

mod bitmap;
mod protocol;
mod render;
mod transport;
mod tui;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use bitmap::Bitmap;
use protocol::{Job, Status, Tape, STATUS_ERROR, STATUS_PRINT_DONE};
use render::{Align, Design};
use transport::{Link, DEFAULT_CHANNEL};

const USAGE: &str = "\
使い方:
  ptlabel [送り先]                    TUI でラベルを組み、プレビューを見ながら印刷する
  ptlabel status                      プリンタの状態(テープ幅・種類・エラー)を読む
  ptlabel print [デザイン] [送り先]   ラベルを組んで印刷する
  ptlabel print --dry-run [デザイン]  印刷せず、端末にプレビューを出す(--out で PNG にも書く)

デザイン:
  -t, --text <文字>    1 行(最大 4 回。空白を含むなら引用符で囲む)
  -q, --qr <文字列>    QR コード(URL など)を左端に置く
  -i, --image <png>    白黒の PNG を置く(複数可。高さはテープの印字幅まで)
  -f, --font <名前>    fontconfig のフォント名(既定: Noto Sans CJK JP:bold)
  -s, --size <pt>      文字の大きさ(既定: テープ幅に合わせて自動)
  -a, --align <l|c|r>  複数行の揃え(既定: c)
      --pad <px>       前後に足す空白
      --png <file>     組み済みの PNG をそのまま送る(デザインの指定は使わない)
  -n, --copies <N>     枚数(既定: 1)
      --tape <mm>      --dry-run のときのテープ幅(既定: 24)
  -o, --out <file>     組んだ画像を PNG に書く
      --dry-run        プリンタに繋がない

送り先:
      --address <AA:BB:..>  ペア済みのプリンタを名前で探す代わりに、アドレスで指定する
      --channel <N>         RFCOMM のチャネル(既定: 2)
";

#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    design: Design,
    png: Option<PathBuf>,
    copies: u32,
    tape_mm: Option<u8>,
    out: Option<PathBuf>,
    dry_run: bool,
    address: Option<String>,
    channel: u8,
}

fn parse_options(args: &[String]) -> Result<Options> {
    let mut o = Options {
        copies: 1,
        channel: DEFAULT_CHANNEL,
        ..Options::default()
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let mut value = || {
            it.next()
                .cloned()
                .with_context(|| format!("{flag} の値がない"))
        };
        match flag.as_str() {
            "-t" | "--text" => o.design.lines.push(value()?),
            "-q" | "--qr" => o.design.qr = Some(value()?),
            "-i" | "--image" => o.design.images.push(PathBuf::from(value()?)),
            "-f" | "--font" => o.design.font = Some(value()?),
            "-s" | "--size" => {
                o.design.font_size = Some(value()?.parse().context("--size は整数")?)
            }
            "-a" | "--align" => o.design.align = Align::parse(&value()?)?,
            "--pad" => o.design.pad = value()?.parse().context("--pad は整数")?,
            "--png" => o.png = Some(PathBuf::from(value()?)),
            "-n" | "--copies" => {
                o.copies = value()?.parse().context("--copies は整数")?;
                if o.copies == 0 {
                    bail!("--copies は 1 以上");
                }
            }
            "--tape" => {
                o.tape_mm = Some(
                    value()?
                        .trim_end_matches("mm")
                        .parse()
                        .context("--tape は mm の整数")?,
                )
            }
            "-o" | "--out" => o.out = Some(PathBuf::from(value()?)),
            "--dry-run" => o.dry_run = true,
            "--address" => o.address = Some(value()?),
            "--channel" => o.channel = value()?.parse().context("--channel は整数")?,
            other => bail!("知らない指定: {other}\n\n{USAGE}"),
        }
    }
    Ok(o)
}

fn target(o: &Options) -> Result<(String, String)> {
    match &o.address {
        Some(a) => Ok((a.clone(), a.clone())),
        None => transport::find_printer(),
    }
}

fn connect(o: &Options) -> Result<Link> {
    let (addr, name) = target(o)?;
    eprintln!("{name} に接続しています…");
    Link::connect(&addr, o.channel, Duration::from_secs(10))
}

/// TUI から使う。端末を TUI が持っているので、途中経過を書かない。
fn connect_quiet(o: &Options) -> Result<Link> {
    let (addr, _) = target(o)?;
    Link::connect(&addr, o.channel, Duration::from_secs(10))
}

fn query_status(link: &mut Link) -> Result<Status> {
    link.send(&protocol::status_request())?;
    link.read_status()
}

fn describe(status: &Status) -> String {
    let tape = match status.tape() {
        Ok(t) => format!("{} {}", t.label(), status.media_type_name()),
        Err(e) => e.to_string(),
    };
    let errors = status.errors();
    let errors = if errors.is_empty() {
        "なし".to_string()
    } else {
        errors.join("、")
    };
    format!("テープ: {tape}\nエラー: {errors}")
}

fn compose(o: &Options, tape: &Tape) -> Result<Bitmap> {
    match &o.png {
        Some(path) => Bitmap::from_png_file(path),
        None => o.design.render(tape),
    }
}

fn show(bitmap: &Bitmap, tape: &Tape) {
    eprintln!(
        "{} テープ、長さ {:.1}mm({}px):",
        tape.label(),
        bitmap.width() as f64 * 25.4 / protocol::DPI as f64,
        bitmap.width()
    );
    for line in bitmap.to_halfblocks(100, 16) {
        eprintln!("│{line}│");
    }
}

/// 印刷し、本体が「印刷完了」か「エラー」を報告するまで待つ。
fn print_one(link: &mut Link, job: &Job, bitmap: &Bitmap) -> Result<()> {
    link.send(&job.encode(bitmap)?)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let status = link.read_status()?;
        match status.status_type {
            STATUS_PRINT_DONE => return Ok(()),
            STATUS_ERROR => bail!("プリンタがエラーを報告した: {}", status.errors().join("、")),
            _ => {}
        }
        if Instant::now() > deadline {
            bail!("60 秒待っても印刷完了の報告がない");
        }
    }
}

fn cmd_status(o: &Options) -> Result<()> {
    let mut link = connect(o)?;
    let status = query_status(&mut link)?;
    println!("{}", describe(&status));
    Ok(())
}

fn cmd_print(o: &Options) -> Result<()> {
    if o.dry_run {
        let tape = Tape::from_mm(o.tape_mm.unwrap_or(24))?;
        let bitmap = compose(o, &tape)?;
        show(&bitmap, &tape);
        if let Some(out) = &o.out {
            bitmap.write_png_file(out)?;
            eprintln!("{} に書いた", out.display());
        }
        return Ok(());
    }
    let mut link = connect(o)?;
    let status = query_status(&mut link)?;
    let errors = status.errors();
    if !errors.is_empty() {
        bail!("プリンタがエラーの状態: {}", errors.join("、"));
    }
    let tape = status.tape()?;
    if let Some(mm) = o.tape_mm {
        if Tape::from_mm(mm)? != tape {
            bail!("--tape {mm}mm と、入っているテープ {} が違う", tape.label());
        }
    }
    let bitmap = compose(o, &tape)?;
    show(&bitmap, &tape);
    if let Some(out) = &o.out {
        bitmap.write_png_file(out)?;
    }
    let job = Job::new(tape, status.media_type);
    for n in 1..=o.copies {
        eprintln!("印刷中({n}/{})…", o.copies);
        print_one(&mut link, &job, &bitmap)?;
    }
    eprintln!("印刷しました。");
    Ok(())
}

fn run(args: &[String]) -> Result<()> {
    match args.split_first() {
        Some((cmd, rest)) if cmd == "status" => cmd_status(&parse_options(rest)?),
        Some((cmd, rest)) if cmd == "print" => cmd_print(&parse_options(rest)?),
        Some((cmd, _)) if cmd == "-h" || cmd == "--help" || cmd == "help" => {
            print!("{USAGE}");
            Ok(())
        }
        // 引数なし、または送り先の指定だけなら TUI。
        Some((first, _)) if first.starts_with("--") => tui::run(&parse_options(args)?),
        Some((other, _)) => bail!("知らないコマンド: {other}\n\n{USAGE}"),
        None => tui::run(&parse_options(&[])?),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ptlabel: {e:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn parse_collects_design_and_target() {
        let o = parse_options(&args(&[
            "-t",
            "工具箱",
            "--text",
            "Tools",
            "-q",
            "https://example.com",
            "-i",
            "a.png",
            "-f",
            "UDEV Gothic",
            "-s",
            "30",
            "-a",
            "left",
            "--pad",
            "4",
            "-n",
            "2",
            "--tape",
            "12mm",
            "-o",
            "out.png",
            "--dry-run",
            "--address",
            "00:11:22:33:44:55",
            "--channel",
            "3",
        ]))
        .unwrap();
        assert_eq!(o.design.lines, vec!["工具箱", "Tools"]);
        assert_eq!(o.design.qr.as_deref(), Some("https://example.com"));
        assert_eq!(o.design.images, vec![PathBuf::from("a.png")]);
        assert_eq!(o.design.font.as_deref(), Some("UDEV Gothic"));
        assert_eq!(o.design.font_size, Some(30));
        assert_eq!(o.design.align, Align::Left);
        assert_eq!(o.design.pad, 4);
        assert_eq!(o.copies, 2);
        assert_eq!(o.tape_mm, Some(12));
        assert_eq!(o.out, Some(PathBuf::from("out.png")));
        assert!(o.dry_run);
        assert_eq!(o.address.as_deref(), Some("00:11:22:33:44:55"));
        assert_eq!(o.channel, 3);
    }

    #[test]
    fn parse_defaults_to_channel_2_and_one_copy() {
        let o = parse_options(&args(&["-t", "x"])).unwrap();
        assert_eq!(o.channel, 2);
        assert_eq!(o.copies, 1);
    }

    #[test]
    fn parse_rejects_unknown_flags_missing_values_and_zero_copies() {
        assert!(parse_options(&args(&["--nope"])).is_err());
        assert!(parse_options(&args(&["--text"])).is_err());
        assert!(parse_options(&args(&["-n", "0"])).is_err());
    }
}
