//! ラベルのデザインを 1 枚の画像にする。
//!
//! 文字(フォントの解決・テープ幅に合わせた自動の大きさ・複数行の配置)は `ptouch-print` の
//! `--force-tape-width <px> --writepng <file>` に任せる。プリンタに繋がなくても PNG を書ける
//! (ptouch-print の src/ptouch-print.c の `force-tape-width` の説明)。QR コードはこちらで PNG にして
//! `--image` で渡す。

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};

use crate::bitmap::Bitmap;
use crate::protocol::Tape;

/// `ptouch-print` が一度に組める行数の上限(src/ptouch-print.c の MAX_LINES)。
pub const MAX_LINES: usize = 4;
/// 部品(QR・画像・文字)の間の空き(px)。
pub const GAP_PX: usize = 12;
/// 既定のフォント(fontconfig の名前)。日本語が出る。
pub const DEFAULT_FONT: &str = "Noto Sans CJK JP:bold";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

impl Align {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "l" | "left" => Ok(Self::Left),
            "c" | "center" => Ok(Self::Center),
            "r" | "right" => Ok(Self::Right),
            _ => bail!("--align must be left, center or right: {s}"),
        }
    }

    fn flag(self) -> &'static str {
        match self {
            Self::Left => "l",
            Self::Center => "c",
            Self::Right => "r",
        }
    }
}

/// ラベルのデザイン。並びは左から QR → 画像 → 文字。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Design {
    pub lines: Vec<String>,
    pub font: Option<String>,
    pub font_size: Option<u32>,
    pub align: Align,
    pub qr: Option<String>,
    pub images: Vec<PathBuf>,
    /// 前後の空白(px)。印字の前後の送り(Brother の余白)とは別に足す。
    pub pad: usize,
}

impl Design {
    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|l| l.trim().is_empty())
            && self.qr.is_none()
            && self.images.is_empty()
    }

    /// 空の行を除いた文字の行。
    fn text_lines(&self) -> Vec<&str> {
        self.lines
            .iter()
            .map(String::as_str)
            .filter(|l| !l.trim().is_empty())
            .collect()
    }

    /// `ptouch-print` に渡す引数(`--writepng` の先を除く)。
    pub fn ptouch_args(&self, tape: &Tape, qr_png: Option<&Path>) -> Result<Vec<String>> {
        let lines = self.text_lines();
        if lines.len() > MAX_LINES {
            bail!("at most {MAX_LINES} text lines ({} given)", lines.len());
        }
        let mut args = vec![
            "--force-tape-width".to_string(),
            tape.print_pins.to_string(),
            "--font".to_string(),
            self.font
                .clone()
                .unwrap_or_else(|| DEFAULT_FONT.to_string()),
        ];
        if let Some(size) = self.font_size {
            args.extend(["--fontsize".to_string(), size.to_string()]);
        }
        if lines.len() > 1 {
            args.extend(["--align".to_string(), self.align.flag().to_string()]);
        }
        let mut parts = 0;
        let push_gap = |args: &mut Vec<String>, parts: &mut usize| {
            if *parts > 0 {
                args.extend(["--pad".to_string(), GAP_PX.to_string()]);
            }
            *parts += 1;
        };
        if self.pad > 0 {
            args.extend(["--pad".to_string(), self.pad.to_string()]);
        }
        if let Some(path) = qr_png {
            push_gap(&mut args, &mut parts);
            args.extend(["--image".to_string(), path.display().to_string()]);
        }
        for image in &self.images {
            push_gap(&mut args, &mut parts);
            args.extend(["--image".to_string(), image.display().to_string()]);
        }
        if let Some((first, rest)) = lines.split_first() {
            push_gap(&mut args, &mut parts);
            args.extend(["--text".to_string(), (*first).to_string()]);
            for line in rest {
                args.extend(["--newline".to_string(), (*line).to_string()]);
            }
        }
        if self.pad > 0 {
            args.extend(["--pad".to_string(), self.pad.to_string()]);
        }
        Ok(args)
    }

    /// テープに合わせて 1 枚の画像にする。
    pub fn render(&self, tape: &Tape) -> Result<Bitmap> {
        if self.is_empty() {
            bail!("nothing to print (give --text, --qr or --image)");
        }
        for image in &self.images {
            let b = Bitmap::from_png_file(image)?;
            if b.height() > tape.print_pins {
                bail!(
                    "{} is {}px tall; {} tape prints at most {}px",
                    image.display(),
                    b.height(),
                    tape.label(),
                    tape.print_pins
                );
            }
        }
        let dir = tempfile::tempdir().context("cannot create a temporary directory")?;
        let qr_png = match &self.qr {
            Some(data) => {
                let path = dir.path().join("qr.png");
                Bitmap::qr(data, tape.print_pins)?.write_png_file(&path)?;
                Some(path)
            }
            None => None,
        };
        let out = dir.path().join("label.png");
        let mut args = self.ptouch_args(tape, qr_png.as_deref())?;
        args.extend(["--writepng".to_string(), out.display().to_string()]);
        let result = Command::new("ptouch-print")
            .args(&args)
            .output()
            .context("cannot run ptouch-print (is it on PATH?)")?;
        if !result.status.success() || !out.exists() {
            bail!(
                "ptouch-print did not produce an image (exit {:?}): {}{}",
                result.status.code(),
                String::from_utf8_lossy(&result.stdout).trim(),
                String::from_utf8_lossy(&result.stderr).trim()
            );
        }
        Bitmap::from_png_file(&out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tape24() -> Tape {
        Tape::from_mm(24).unwrap()
    }

    #[test]
    fn args_for_text_only() {
        let d = Design {
            lines: vec!["工具箱".into(), "".into(), "Tools".into()],
            ..Design::default()
        };
        assert_eq!(
            d.ptouch_args(&tape24(), None).unwrap(),
            vec![
                "--force-tape-width",
                "128",
                "--font",
                DEFAULT_FONT,
                "--align",
                "c",
                "--text",
                "工具箱",
                "--newline",
                "Tools",
            ]
        );
    }

    #[test]
    fn args_put_qr_image_text_in_order_with_gaps_and_pad() {
        let d = Design {
            lines: vec!["A".into()],
            font: Some("UDEV Gothic".into()),
            font_size: Some(40),
            qr: Some("x".into()),
            images: vec![PathBuf::from("/i.png")],
            pad: 5,
            ..Design::default()
        };
        assert_eq!(
            d.ptouch_args(&Tape::from_mm(12).unwrap(), Some(Path::new("/q.png")))
                .unwrap(),
            vec![
                "--force-tape-width",
                "70",
                "--font",
                "UDEV Gothic",
                "--fontsize",
                "40",
                "--pad",
                "5",
                "--image",
                "/q.png",
                "--pad",
                "12",
                "--image",
                "/i.png",
                "--pad",
                "12",
                "--text",
                "A",
                "--pad",
                "5",
            ]
        );
    }

    #[test]
    fn too_many_lines_is_an_error() {
        let d = Design {
            lines: (0..5).map(|i| i.to_string()).collect(),
            ..Design::default()
        };
        assert!(d.ptouch_args(&tape24(), None).is_err());
    }

    #[test]
    fn empty_design_is_rejected_before_running_anything() {
        let d = Design {
            lines: vec!["  ".into()],
            ..Design::default()
        };
        assert!(d.is_empty());
        assert!(d.render(&tape24()).is_err());
    }
}
