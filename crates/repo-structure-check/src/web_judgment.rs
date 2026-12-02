//! 判断を受ける面の共有部品の不変条件: `config/web/judgment.css`(紙の枠・操作の行・決定の状態・固定の帯・カード・目次・見出し・
//! 印刷の土台)は、正本 `config/web/variables.css` の役割と尺度だけを参照し、判断を受ける面が取り込む。
//!
//! 決定: `docs/adr/` の「判断を受ける面の共有部品」(ADR-1710 D2 の保留「2 つ目の面が出たら裁定する」を、plan-view と裁定ページの
//! 2 面が出たところで裁定した)。
//!
//! - 色を 16 進で直書きしない。例外は印刷(`@page` と `@media print`。紙は明色に固定する)だけ。
//! - `var(--名前)` の名前は、すべて `variables.css` に宣言がある(共有部品が、正本にない値を作らない)。
//! - `--marker` は `--text` の輪郭と対にする(安全黄は単独で 3:1 に届かない。`web_components` と同じ規則)。
//! - 必須の部品(`.judge-tools`・`.judge-decision`・`.judge-actions`・`.judge-summary`・`.judge-turn`・`.judge-card`・`.judge-toc`)がある。
//! - `@media (prefers-color-scheme)` を書かない(明暗は変数の側が持つ)。
//! - 取り込む面は、これを読み込む: plan-view は `include_str!` で埋め込み(`crates/plan-view/src/lib.rs`)、裁定ページの雛形は固定の区間で複写する
//!   (`design-pin:begin judgment.css`。複写の一致は CI の `design-pin` が見る)。

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::manifest::Violation;
use crate::web_components::{hex_color_lines, marker_without_text_lines, var_references};
use crate::web_variables::{declarations, strip_comments};

/// 共有部品のパス(リポジトリのルートから)。
pub const JUDGMENT_PATH: &str = "config/web/judgment.css";

/// 取り込む面と、取り込みを表す文字列(リポジトリのルートからのパスと、その中にあるべき綴り)。
pub const CONSUMERS: [(&str, &str); 1] =
    [("crates/plan-view/src/lib.rs", "config/web/judgment.css")];

/// 必須の部品の綴り。
const REQUIRED: [&str; 7] = [
    ".judge-tools",
    ".judge-decision",
    ".judge-actions",
    ".judge-summary",
    ".judge-turn",
    ".judge-card",
    ".judge-toc",
];

fn violation(path: &str, detail: String) -> Violation {
    Violation {
        subject: path.to_string(),
        detail,
    }
}

/// 印刷の節(`@page { … }` と `@media print { … }`)を、空白に置き換えて取り除く(行番号を保つため、改行は残す)。
/// 紙は明色に固定するので、印刷の節だけは 16 進の色を許す。
pub(crate) fn without_print_blocks(stripped: &str) -> String {
    let bytes: Vec<char> = stripped.chars().collect();
    let mut out = String::with_capacity(stripped.len());
    let mut i = 0;
    while i < bytes.len() {
        let rest: String = bytes[i..bytes.len().min(i + 16)].iter().collect();
        if rest.starts_with("@page") || rest.starts_with("@media print") {
            // 最初の `{` から、対応する `}` まで。
            let mut depth = 0usize;
            let mut j = i;
            let mut started = false;
            while j < bytes.len() {
                match bytes[j] {
                    '{' => {
                        depth += 1;
                        started = true;
                    }
                    '}' if started => {
                        depth -= 1;
                        if depth == 0 {
                            j += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            for c in &bytes[i..j.min(bytes.len())] {
                out.push(if *c == '\n' { '\n' } else { ' ' });
            }
            i = j;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// 共有部品の文字列を検査する。`declared` は、正本が宣言する変数名。
pub fn check_judgment(path: &str, css: &str, declared: &BTreeSet<String>) -> Vec<Violation> {
    let mut out = Vec::new();
    let stripped = strip_comments(css);
    let screen = without_print_blocks(&stripped);

    for line in marker_without_text_lines(&stripped) {
        out.push(violation(
            path,
            format!("{line} 行目: `var(--marker)` を `var(--text)` の輪郭と対にしていない(安全黄は単独で 3:1 に届かない)"),
        ));
    }
    for line in hex_color_lines(&screen) {
        out.push(violation(
            path,
            format!(
                "{line} 行目: 印刷の外で、色を 16 進で直書きしている。正本の役割(`var(--…)`)を使う"
            ),
        ));
    }
    for (line, name) in var_references(&stripped) {
        // `--judge-…` は、この部品が自分で宣言する変数(`:root` の `--judge-measure`)。
        if !declared.contains(&name) && !name.starts_with("--judge-") {
            out.push(violation(
                path,
                format!("{line} 行目: `{name}` は正本 `config/web/variables.css` に宣言がない"),
            ));
        }
    }
    for needle in REQUIRED {
        if !stripped.contains(needle) {
            out.push(violation(path, format!("必須の部品 `{needle}` がない")));
        }
    }
    if stripped.contains("prefers-color-scheme") {
        out.push(violation(
            path,
            "`@media (prefers-color-scheme)` を書いている。明暗は正本の変数が持つ".to_string(),
        ));
    }
    if css.to_lowercase().contains("</style") {
        out.push(violation(
            path,
            "style 要素の終了タグの並びがある(コメントの中でも、そこから下が本文に漏れる)"
                .to_string(),
        ));
    }
    out
}

/// ツリーの共有部品を、正本の宣言と突き合わせて検査し、取り込む面が読み込んでいることを確かめる。
pub fn check_tree(root: &Path) -> Result<Vec<Violation>, String> {
    let read = |rel: &str| {
        let p = root.join(rel);
        fs::read_to_string(&p).map_err(|e| format!("{} を読めない: {e}", p.display()))
    };
    let variables = read(crate::web_variables::VARIABLES_PATH)?;
    let declared: BTreeSet<String> = declarations(&strip_comments(&variables))
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let css = read(JUDGMENT_PATH)?;
    let mut out = check_judgment(JUDGMENT_PATH, &css, &declared);
    for (consumer, needle) in CONSUMERS {
        let text = read(consumer)?;
        if !text.contains(needle) {
            out.push(violation(
                consumer,
                format!("共有部品 `{needle}` を取り込んでいない(判断を受ける面は、見た目を複写せず、これを読み込む)"),
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real() -> (String, BTreeSet<String>) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../");
        let css = fs::read_to_string(root.join(JUDGMENT_PATH)).expect("read judgment");
        let vars = fs::read_to_string(root.join(crate::web_variables::VARIABLES_PATH))
            .expect("read variables");
        let declared = declarations(&strip_comments(&vars))
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        (css, declared)
    }

    fn details(vs: &[Violation]) -> String {
        vs.iter()
            .map(|v| v.detail.clone())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_real_judgment_css_passes() {
        let (css, declared) = real();
        let vs = check_judgment(JUDGMENT_PATH, &css, &declared);
        assert!(vs.is_empty(), "{}", details(&vs));
    }

    #[test]
    fn a_raw_hex_color_outside_print_is_reported_but_inside_print_is_not() {
        let (css, declared) = real();
        // 画面の規則に 16 進を書くと失敗する。
        let bad = css.replace("color: var(--text);", "color: #1a1a1a;");
        let d = details(&check_judgment(JUDGMENT_PATH, &bad, &declared));
        assert!(d.contains("16 進で直書き"), "{d}");
        // 印刷の節の 16 進(`#ffffff` など)は、実物にあるのに通る。
        assert!(css.contains("#ffffff") && css.contains("#999999"));
        assert!(check_judgment(JUDGMENT_PATH, &css, &declared).is_empty());
    }

    #[test]
    fn print_blocks_are_blanked_with_their_line_numbers_kept() {
        let src = "a { color: #123456; }\n@media print {\n  b { color: #ffffff; }\n}\nc { color: #abcdef; }\n";
        let out = without_print_blocks(src);
        assert_eq!(out.lines().count(), src.lines().count());
        assert_eq!(hex_color_lines(&out), vec![1, 5]);
    }

    #[test]
    fn an_undeclared_variable_is_reported() {
        let (css, declared) = real();
        let bad = css.replace("var(--surface)", "var(--paper)");
        let d = details(&check_judgment(JUDGMENT_PATH, &bad, &declared));
        assert!(d.contains("`--paper` は正本"), "{d}");
    }

    #[test]
    fn a_missing_component_is_reported() {
        let (css, declared) = real();
        let bad = css.replace(".judge-toc", ".judge-index");
        let d = details(&check_judgment(JUDGMENT_PATH, &bad, &declared));
        assert!(d.contains("必須の部品 `.judge-toc`"), "{d}");
    }

    #[test]
    fn a_marker_without_the_text_outline_is_reported() {
        let (css, declared) = real();
        let bad = format!("{css}\n.judge-x {{ border-left-color: var(--marker); }}\n");
        let d = details(&check_judgment(JUDGMENT_PATH, &bad, &declared));
        assert!(d.contains("var(--marker)"), "{d}");
    }

    #[test]
    fn a_color_scheme_media_query_or_a_style_end_tag_is_reported() {
        let (css, declared) = real();
        let d = details(&check_judgment(
            JUDGMENT_PATH,
            &format!(
                "{css}\n@media (prefers-color-scheme: dark) {{ a {{ color: var(--text); }} }}\n"
            ),
            &declared,
        ));
        assert!(d.contains("prefers-color-scheme"), "{d}");
        let d = details(&check_judgment(
            JUDGMENT_PATH,
            &format!("{css}\n/* </style> */\n"),
            &declared,
        ));
        assert!(d.contains("終了タグ"), "{d}");
    }
}
