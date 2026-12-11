//! コミットしたトークンと設定の検査(リポジトリの木を読む)。CI の `cargo test --workspace` が回す。

use std::fs;
use std::path::PathBuf;

use aero_themes::{
    canon_lines, from_canon, load, render_config, to_files, CONFIG_PATH, TOKENS_DIR,
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// コミットした設定は、トークンから作り直したものと 1 バイトも違わない(設定を手で直した変更は、ここで落ちる)。
#[test]
fn committed_config_is_what_the_tokens_render() {
    let tokens = load(&root()).unwrap();
    let committed = fs::read_to_string(root().join(CONFIG_PATH)).unwrap();
    assert!(
        committed == render_config(&tokens).unwrap(),
        "{CONFIG_PATH} が、トークンから作り直したものと違う。`cargo run -p aero-themes -- render` で作り直す"
    );
}

/// コミットしたトークンのファイルは、書き出しの正規の形である(読んで書き直すと同じバイト列になる)。
/// 手で直したときに、並びや字下げだけの差分が次の import で混ざらないようにする。
#[test]
fn committed_token_files_are_in_the_written_form() {
    let tokens = load(&root()).unwrap();
    let again = from_canon(&canon_lines(&tokens), &tokens.themes).unwrap();
    for (name, text) in to_files(&again).unwrap() {
        let committed = fs::read_to_string(root().join(TOKENS_DIR).join(&name)).unwrap();
        assert!(
            committed == text,
            "{TOKENS_DIR}/{name} が、書き出しの形と違う"
        );
    }
}

/// どのテーマも、中心と同じ役割の集合を持つ((設定に、テーマごとに全部の色の鍵がある))。
#[test]
fn every_theme_has_every_role() {
    let tokens = load(&root()).unwrap();
    for (name, token) in &tokens.roles {
        assert_eq!(token.values.len(), tokens.themes.len(), "{name}");
    }
    let config = render_config(&tokens).unwrap();
    for theme in &tokens.themes {
        for role in tokens.roles.keys().filter_map(|k| k.strip_prefix("color/")) {
            let key = format!("        '{}-{role}': '#", theme.prefix);
            assert!(
                config.lines().any(|l| l.starts_with(&key)),
                "{}: {role}",
                theme.name
            );
        }
    }
}
