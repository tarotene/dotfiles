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
use protocol::{Job, Status, Tape, STATUS_ERROR, STATUS_PRINT_DONE, STATUS_TURNED_OFF};
use render::{Align, Design};
use transport::{Link, DEFAULT_CHANNEL};

const USAGE: &str = "\
Usage:
  ptlabel [TARGET]                   open the TUI: design a label with a live preview and print it
  ptlabel status [TARGET]            show the loaded tape, battery and errors
  ptlabel print [DESIGN] [TARGET]    compose a label and print it
  ptlabel print --dry-run [DESIGN]   preview in the terminal without printing (--out also writes a PNG)

Design:
  -t, --text <TEXT>     one line of text (up to 4; quote it if it has spaces)
  -q, --qr <DATA>       a QR code (URL etc.) on the left
  -i, --image <PNG>     a black-and-white PNG (repeatable; at most the tape's print height)
  -f, --font <NAME>     fontconfig font name (default: Noto Sans CJK JP:bold)
  -s, --size <PT>       font size (default: fit the tape)
  -a, --align <l|c|r>   alignment of multiple lines (default: c)
      --pad <PX>        blank space added before and after
      --png <FILE>      send a ready-made PNG as is (design options are ignored)
  -n, --copies <N>      number of copies (default: 1)
      --tape <MM>       tape width for --dry-run (default: 24)
  -o, --out <FILE>      also write the composed image as a PNG
      --dry-run         do not connect to the printer

Target:
      --address <AA:BB:..>  use this Bluetooth address instead of the paired PT-P710BT
      --channel <N>         RFCOMM channel (default: 2)
";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
                .with_context(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "-t" | "--text" => o.design.lines.push(value()?),
            "-q" | "--qr" => o.design.qr = Some(value()?),
            "-i" | "--image" => o.design.images.push(PathBuf::from(value()?)),
            "-f" | "--font" => o.design.font = Some(value()?),
            "-s" | "--size" => {
                o.design.font_size = Some(value()?.parse().context("--size takes an integer")?)
            }
            "-a" | "--align" => o.design.align = Align::parse(&value()?)?,
            "--pad" => o.design.pad = value()?.parse().context("--pad takes an integer")?,
            "--png" => o.png = Some(PathBuf::from(value()?)),
            "-n" | "--copies" => {
                o.copies = value()?.parse().context("--copies takes an integer")?;
                if o.copies == 0 {
                    bail!("--copies must be at least 1");
                }
            }
            "--tape" => {
                o.tape_mm = Some(
                    value()?
                        .trim_end_matches("mm")
                        .parse()
                        .context("--tape takes a width in mm")?,
                )
            }
            "-o" | "--out" => o.out = Some(PathBuf::from(value()?)),
            "--dry-run" => o.dry_run = true,
            "--address" => o.address = Some(value()?),
            "--channel" => o.channel = value()?.parse().context("--channel takes an integer")?,
            other => bail!("unknown option: {other}\n\n{USAGE}"),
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
    eprintln!("Connecting to {name}…");
    Link::connect(&addr, o.channel, Duration::from_secs(10))
}

/// TUI から使う。端末は TUI が使っているので、途中経過を書かない。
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
        "none".to_string()
    } else {
        errors.join(", ")
    };
    format!(
        "Tape:    {tape}\nPower:   {}\nErrors:  {errors}",
        status.battery_name()
    )
}

fn compose(o: &Options, tape: &Tape) -> Result<Bitmap> {
    match &o.png {
        Some(path) => Bitmap::from_png_file(path),
        None => o.design.render(tape),
    }
}

fn show(bitmap: &Bitmap, tape: &Tape) {
    eprintln!(
        "{} tape, {:.1} mm long ({} px):",
        tape.label(),
        bitmap.width() as f64 * 25.4 / protocol::DPI as f64,
        bitmap.width()
    );
    for line in bitmap.to_halfblocks(100, 16) {
        eprintln!("│{line}│");
    }
}

/// 印刷し、本体が「印刷完了」か「エラー」を報告するまで待つ。
/// 1 枚の印刷の結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Printed {
    /// 本体が「印刷完了」を報告した。
    Confirmed,
    /// 送り終えたが、60 秒のうちに完了の報告が来なかった(印刷はできていることが多い)。
    Unconfirmed,
}

/// 印刷し、本体が「印刷完了」か「エラー」を報告するまで待つ。1 回の読み取りの待ち時間(10 秒)が
/// 切れても失敗にせず、60 秒まで読み直す。
fn print_one(link: &mut Link, job: &Job, bitmap: &Bitmap) -> Result<Printed> {
    link.send(&job.encode(bitmap)?)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        let Some(status) = link.poll_status()? else {
            continue;
        };
        match status.status_type {
            STATUS_PRINT_DONE => return Ok(Printed::Confirmed),
            STATUS_ERROR => bail!("printer reported an error: {}", status.errors().join(", ")),
            STATUS_TURNED_OFF => bail!("printer turned off while printing"),
            _ => {}
        }
    }
    Ok(Printed::Unconfirmed)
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
            eprintln!("Wrote {}", out.display());
        }
        return Ok(());
    }
    let mut link = connect(o)?;
    let status = query_status(&mut link)?;
    let errors = status.errors();
    if !errors.is_empty() {
        bail!("printer is in an error state: {}", errors.join(", "));
    }
    let tape = status.tape()?;
    if let Some(mm) = o.tape_mm {
        if Tape::from_mm(mm)? != tape {
            bail!(
                "--tape {mm}mm does not match the loaded {} tape",
                tape.label()
            );
        }
    }
    let bitmap = compose(o, &tape)?;
    show(&bitmap, &tape);
    if let Some(out) = &o.out {
        bitmap.write_png_file(out)?;
    }
    let job = Job::new(tape, status.media_type);
    for n in 1..=o.copies {
        eprintln!("Printing {n}/{}…", o.copies);
        if print_one(&mut link, &job, &bitmap)? == Printed::Unconfirmed {
            eprintln!("Sent, but the printer did not confirm completion within 60 seconds.");
        }
    }
    eprintln!("Done.");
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
        Some((other, _)) => bail!("unknown command: {other}\n\n{USAGE}"),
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
