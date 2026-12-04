//! `plan-view --print-check`: プランの印刷の体裁を、PDF と一覧画像で確かめる入口。
//!
//! 紙の体裁(用紙の幅・ページ分け・刷られない枠)は画面では見えない。実 Chrome でヘッドレスに PDF にして、ページを画像にして読む。
//! その手順(HTML 化 → CSS を足す → Chrome → `pdfinfo` → `pdftoppm` → 一覧画像)を、前回(#1798)と今回の 2 回、その場のスクリプトで組んだので、
//! 1 本の入口にした(`docs/agents/plan-view.md`「印刷の確認」)。
//!
//! `--css <新>` と `--before-css <旧>` を渡すと、旧・新の 2 通りの CSS で同じプランを刷り、一覧画像に左右(旧 | 新)で並べる。
//! Playwright の `page.pdf` は使わない(用紙が A4 にならず、本文が右で切れた。2026-11-30 の実測)。Chrome は sandbox の外で動かす。

use crate::{Config, ViewOpts};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// A4(595.28 × 841.89 pt)から、この範囲(pt)を超えて外れたら、A4 でないとみなす。
const A4_TOLERANCE_PT: f32 = 2.0;
const A4_PT: (f32, f32) = (595.28, 841.89);
/// 一覧画像に並べる 1 ページの幅(px)。
const SHEET_PAGE_WIDTH: u32 = 300;
const CHROME_TIMEOUT: Duration = Duration::from_secs(90);
const DPI: &str = "80";

/// `pdfinfo` の出力から読む値。
#[derive(Debug, PartialEq)]
pub struct PdfInfo {
    pub pages: u32,
    pub width_pt: f32,
    pub height_pt: f32,
}

impl PdfInfo {
    pub fn is_a4(&self) -> bool {
        (self.width_pt - A4_PT.0).abs() <= A4_TOLERANCE_PT
            && (self.height_pt - A4_PT.1).abs() <= A4_TOLERANCE_PT
    }
}

/// `pdfinfo` の出力の `Pages:` と `Page size:` の行を読む。どちらかがなければ None。
pub fn parse_pdfinfo(out: &str) -> Option<PdfInfo> {
    let mut pages = None;
    let mut size = None;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("Pages:") {
            pages = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix("Page size:") {
            // 例: `594.96 x 841.92 pts (A4)`
            let nums: Vec<f32> = rest
                .split(|c: char| c == 'x' || c.is_whitespace())
                .filter_map(|t| t.parse::<f32>().ok())
                .collect();
            if nums.len() >= 2 {
                size = Some((nums[0], nums[1]));
            }
        }
    }
    let (w, h) = size?;
    Some(PdfInfo {
        pages: pages?,
        width_pt: w,
        height_pt: h,
    })
}

/// 1 通りの刷り方(旧か新)。
pub struct Variant {
    pub label: String,
    /// この刷り方の CSS(`PLAN_VIEW_CSS` の上書き)。なければ、環境の探索のとおり。
    pub css: Option<PathBuf>,
}

/// 1 通りの結果。
pub struct Printed {
    pub label: String,
    pub pdf: PathBuf,
    pub info: PdfInfo,
    pub pages: Vec<PathBuf>,
}

/// ヘッドレス Chrome で HTML を PDF にする引数。`--no-pdf-header-footer` で、日付や URL の見出し・脚注を除く。
pub fn chrome_pdf_args(profile: &Path, pdf: &Path, html: &Path) -> Vec<OsString> {
    let mut print_to = OsString::from("--print-to-pdf=");
    print_to.push(pdf);
    let mut user_dir = OsString::from("--user-data-dir=");
    user_dir.push(profile);
    let mut url = OsString::from("file://");
    url.push(html);
    vec![
        "--headless=new".into(),
        "--disable-gpu".into(),
        user_dir,
        "--no-pdf-header-footer".into(),
        print_to,
        url,
    ]
}

/// ヘッドレス Chrome で HTML をスクリーンショットにする引数(一覧画像)。
pub fn chrome_shot_args(
    profile: &Path,
    png: &Path,
    html: &Path,
    width: u32,
    height: u32,
) -> Vec<OsString> {
    let mut shot = OsString::from("--screenshot=");
    shot.push(png);
    let mut user_dir = OsString::from("--user-data-dir=");
    user_dir.push(profile);
    let mut url = OsString::from("file://");
    url.push(html);
    vec![
        "--headless=new".into(),
        "--disable-gpu".into(),
        "--hide-scrollbars".into(),
        user_dir,
        format!("--window-size={width},{height}").into(),
        shot,
        url,
    ]
}

/// 一覧画像の HTML。旧・新を列にして、ページを上から並べる。ページ画像は、ファイル名で参照する(同じディレクトリに置く)。
pub fn sheet_html(columns: &[(String, Vec<String>)]) -> String {
    let esc = crate::html_escape;
    let mut s = String::from(
        "<!doctype html><meta charset=\"utf-8\"><title>印刷の一覧</title>\
<style>body{margin:0;padding:12px;background:#888;font:13px sans-serif;display:flex;gap:16px;align-items:flex-start}\
.col{display:flex;flex-direction:column;gap:10px}h2{margin:0;color:#fff;font-size:14px}\
img{display:block;width:",
    );
    s.push_str(&SHEET_PAGE_WIDTH.to_string());
    s.push_str("px;background:#fff;box-shadow:0 0 0 1px #000}</style>");
    for (label, pages) in columns {
        s.push_str(&format!(
            "<div class=\"col\"><h2>{}({} ページ)</h2>",
            esc(label),
            pages.len()
        ));
        for (n, p) in pages.iter().enumerate() {
            s.push_str(&format!(
                "<img src=\"{}\" alt=\"{} の {} ページ目\">",
                esc(p),
                esc(label),
                n + 1
            ));
        }
        s.push_str("</div>");
    }
    s
}

/// 一覧画像のウィンドウの大きさ(px)。列の数と、いちばん多いページ数から出す。
pub fn sheet_size(columns: usize, max_pages: usize) -> (u32, u32) {
    let page_h = (SHEET_PAGE_WIDTH as f32 * A4_PT.1 / A4_PT.0).ceil() as u32;
    let w = 24 + columns as u32 * (SHEET_PAGE_WIDTH + 16);
    let h = 24 + 30 + max_pages as u32 * (page_h + 10);
    (w.max(320), h.max(200))
}

fn env_or(name: &str, default: &str) -> String {
    match std::env::var(name) {
        Ok(v) if !v.is_empty() => v,
        _ => default.to_string(),
    }
}

fn run_chrome(browser: &str, args: &[OsString]) -> bool {
    let mut cmd = Command::new(browser);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    process_control::status_with_group_timeout(&mut cmd, CHROME_TIMEOUT)
}

/// プランを、刷り方ごとに PDF にし、ページの画像と一覧画像を `out_dir` に出す。
/// 失敗は、どの段(HTML・Chrome・pdfinfo・pdftoppm)かを返す。
pub fn run(
    cfg: &Config,
    src: &Path,
    variants: &[Variant],
    out_dir: &Path,
) -> Result<(Vec<Printed>, PathBuf), String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("{} を作れません: {e}", out_dir.display()))?;
    let pdfinfo = env_or("PLAN_VIEW_PDFINFO", "pdfinfo");
    let pdftoppm = env_or("PLAN_VIEW_PDFTOPPM", "pdftoppm");
    let browser = cfg.window.browser.clone();
    let profile = tempfile::tempdir()
        .map_err(|e| format!("Chrome の使い捨てのプロファイルを作れません: {e}"))?;
    let mut printed = Vec::new();
    for v in variants {
        let mut c = cfg.clone();
        if let Some(css) = &v.css {
            c.css_override = css.display().to_string();
        }
        let html = out_dir.join(format!("{}.html", v.label));
        if !c.view_plan(src, "", &v.label, &html, false, &ViewOpts::default()) {
            return Err(format!(
                "{}: HTML の生成に失敗しました(pandoc を確かめてください)",
                v.label
            ));
        }
        let pdf = out_dir.join(format!("{}.pdf", v.label));
        let _ = fs::remove_file(&pdf);
        run_chrome(&browser, &chrome_pdf_args(profile.path(), &pdf, &html));
        if !pdf.is_file() {
            return Err(format!(
                "{}: Chrome が PDF を作りませんでした(`{browser}`。sandbox の中では、Chrome がソケットを作れず落ちます。外で動かしてください)",
                v.label
            ));
        }
        let out = Command::new(&pdfinfo)
            .arg(&pdf)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("{}: `{pdfinfo}` を起動できません: {e}", v.label))?;
        let info = parse_pdfinfo(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| {
            format!(
                "{}: `{pdfinfo}` の出力から、ページ数と用紙の大きさを読めません",
                v.label
            )
        })?;
        let prefix = out_dir.join(format!("{}-page", v.label));
        let ok = Command::new(&pdftoppm)
            .args(["-r", DPI, "-png"])
            .arg(&pdf)
            .arg(&prefix)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return Err(format!("{}: `{pdftoppm}` が失敗しました", v.label));
        }
        let mut pages: Vec<PathBuf> = fs::read_dir(out_dir)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with(&format!("{}-page", v.label)) && n.ends_with(".png")
                })
            })
            .collect();
        pages.sort();
        printed.push(Printed {
            label: v.label.clone(),
            pdf,
            info,
            pages,
        });
    }

    let columns: Vec<(String, Vec<String>)> = printed
        .iter()
        .map(|p| {
            (
                p.label.clone(),
                p.pages
                    .iter()
                    .filter_map(|x| x.file_name().and_then(|n| n.to_str()).map(String::from))
                    .collect(),
            )
        })
        .collect();
    let sheet_page = out_dir.join("sheet.html");
    fs::write(&sheet_page, sheet_html(&columns))
        .map_err(|e| format!("一覧の HTML を書けません: {e}"))?;
    let sheet = out_dir.join("sheet.png");
    let (w, h) = sheet_size(
        columns.len(),
        columns.iter().map(|c| c.1.len()).max().unwrap_or(1),
    );
    let _ = fs::remove_file(&sheet);
    run_chrome(
        &browser,
        &chrome_shot_args(profile.path(), &sheet, &sheet_page, w, h),
    );
    if !sheet.is_file() {
        return Err("一覧画像を撮れませんでした(Chrome のスクリーンショット)".to_string());
    }
    Ok((printed, sheet))
}

/// 結果の文。用紙が A4 でなければ、その行に印を付ける。
pub fn summarize(printed: &[Printed], sheet: &Path) -> (String, bool) {
    let mut all_a4 = true;
    let mut s = String::new();
    for p in printed {
        let a4 = p.info.is_a4();
        all_a4 &= a4;
        s.push_str(&format!(
            "{}: {} ページ、{:.2} × {:.2} pt{}  PDF: {}\n",
            p.label,
            p.info.pages,
            p.info.width_pt,
            p.info.height_pt,
            if a4 {
                "(A4)"
            } else {
                "(A4 でない。Chrome の印刷の設定か、CSS の @page を確かめる)"
            },
            p.pdf.display()
        ));
    }
    s.push_str(&format!("一覧画像: {}\n", sheet.display()));
    (s, all_a4)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFO: &str = "Title:          x\nPages:          3\nEncrypted:      no\nPage size:      594.96 x 841.92 pts (A4)\nPage rot:       0\n";

    #[test]
    fn pdfinfo_is_parsed() {
        let i = parse_pdfinfo(INFO).unwrap();
        assert_eq!(i.pages, 3);
        assert!((i.width_pt - 594.96).abs() < 0.01 && (i.height_pt - 841.92).abs() < 0.01);
        assert!(i.is_a4());
    }

    #[test]
    fn a_non_a4_page_is_flagged() {
        // Playwright の `page.pdf` で出た大きさ(2026-11-30 の実測)。
        let i = parse_pdfinfo("Pages: 1\nPage size: 241 x 312 pts\n").unwrap();
        assert!(!i.is_a4());
    }

    #[test]
    fn a_missing_line_is_none() {
        assert!(parse_pdfinfo("Pages: 3\n").is_none());
        assert!(parse_pdfinfo("Page size: 595 x 842 pts\n").is_none());
        assert!(parse_pdfinfo("").is_none());
    }

    #[test]
    fn chrome_prints_without_header_and_footer() {
        let a: Vec<String> =
            chrome_pdf_args(Path::new("/p"), Path::new("/o.pdf"), Path::new("/h.html"))
                .iter()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
        assert!(a.contains(&"--no-pdf-header-footer".to_string()));
        assert!(a.contains(&"--print-to-pdf=/o.pdf".to_string()));
        assert!(a.contains(&"--user-data-dir=/p".to_string()));
        assert_eq!(a.last().unwrap(), "file:///h.html");
    }

    #[test]
    fn sheet_places_one_column_per_variant_and_escapes() {
        let h = sheet_html(&[
            (
                "旧<css>".into(),
                vec!["a-page-1.png".into(), "a-page-2.png".into()],
            ),
            ("新".into(), vec!["b-page-1.png".into()]),
        ]);
        assert_eq!(h.matches("class=\"col\"").count(), 2);
        assert_eq!(h.matches("<img ").count(), 3);
        assert!(h.contains("旧&lt;css&gt;(2 ページ)"));
        assert!(!h.contains("旧<css>"));
    }

    #[test]
    fn sheet_window_grows_with_pages_and_columns() {
        let (w1, h1) = sheet_size(1, 1);
        let (w2, h2) = sheet_size(2, 3);
        assert!(w2 > w1 && h2 > h1);
    }
}
