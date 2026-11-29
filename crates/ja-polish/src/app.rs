//! 書き直しの 1 回分の流れ(基準の読み込み → 書き直し → 記録 → gate イベント)と、
//! 利用者(Claude)に見せる報告の組み立て。CLI と統合テストが同じものを呼ぶ。

use crate::config::Config;
use crate::llm::{Backend, LlmError, Request};
use crate::polish::{polish, PolishResult, Status};
use crate::textlint::Fixer;
use crate::{records, style};
use std::path::PathBuf;

/// 実行の外部状態。テストでは一時ディレクトリを指す。
pub struct Env {
    pub config: Config,
    pub records_path: Option<PathBuf>,
    pub gate_events: Option<PathBuf>,
}

impl Env {
    pub fn from_environment(config: Config) -> Self {
        Env {
            config,
            records_path: records::records_path(),
            gate_events: agent_session::gate_event::default_path(),
        }
    }
}

/// 基準が読めないとき、依頼を出さずに全段落を素通しにするための送り先。待っても直らない失敗として返す
/// (再依頼も予備のモデルも使わない)。
struct Refuse(String);

impl Backend for Refuse {
    fn complete(&self, _: &Request) -> Result<String, LlmError> {
        Err(LlmError::permanent(self.0.clone()))
    }
}

/// 書き直しの基準の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    /// 文書(文体規約だけを基準にする)。
    #[default]
    Document,
    /// メール・メッセージの下書き(文体規約に、例文集と、例文を保つ指示を追加する)。通した段落には、記録に
    /// `message` の印が付く。
    Message,
}

/// 文書を書き直す。`dry_run` なら記録も gate イベントも書かない。
///
/// 通せなかった段落があれば、gate イベントに `fail-open`(`gate-failopen-advisory` が、
/// 続けて失敗しているときにセッションの冒頭で知らせる)。すべて通れば `pass`。
/// 書き直す段落がなかったときは、何も書かない。
pub fn run_polish(
    env: &Env,
    text: &str,
    baseline: Option<&str>,
    backend: &dyn Backend,
    fixer: &dyn Fixer,
    dry_run: bool,
    kind: Kind,
) -> PolishResult {
    // 素通しの記録は「通した」とみなさない(関所は逆。`records::load_polished` の説明)。メッセージの基準では、
    // 文書の基準で通した段落も、例文集つきの基準でもう一度対象にする。
    let known = env
        .records_path
        .as_deref()
        .map(match kind {
            Kind::Document => records::load_polished,
            Kind::Message => records::load_message_polished,
        })
        .unwrap_or_default();

    let style = match kind {
        Kind::Document => style::load(),
        Kind::Message => style::load_message(),
    };
    let mut result = match style {
        Ok(style) => polish(text, baseline, &known, &style, &env.config, backend, fixer),
        Err(reason) => polish(
            text,
            baseline,
            &known,
            "",
            &env.config,
            &Refuse(reason),
            fixer,
        ),
    };
    if kind == Kind::Message {
        result.entries = std::mem::take(&mut result.entries)
            .into_iter()
            .map(|e| e.with_message(true))
            .collect();
    }

    if !dry_run && !result.paras.is_empty() {
        if let Some(path) = &env.records_path {
            if let Err(e) = records::append(path, &result.entries) {
                eprintln!("ja-polish: 記録を書けません({}): {e}", path.display());
            }
        }
        if let Some(path) = &env.gate_events {
            let decision = if result.skipped().is_empty() {
                "pass"
            } else {
                "fail-open"
            };
            let _ = agent_session::gate_event::record(path, GATE_NAME, decision);
        }
    }
    result
}

/// gate イベントに書く名前。`gate-failopen-advisory` の監視表と同じ。
pub const GATE_NAME: &str = "ja-polish";

/// 利用者に見せる報告。書き直した段落は元と新しい本文を並べる(意味がずれていないかを
/// 読んでもらうため)。
pub fn report(label: &str, result: &PolishResult) -> String {
    let polished = result.count(|s| matches!(s, Status::Polished));
    let unchanged = result.count(|s| matches!(s, Status::Unchanged));
    let skipped = result.count(|s| matches!(s, Status::Skipped(_)));
    let mut out = format!(
        "ja-polish: {label}: 書き直し {polished} / 変更なし {unchanged} / 素通し {skipped}\n"
    );
    for (i, p) in result.paras.iter().enumerate() {
        match &p.status {
            Status::Polished => {
                out.push_str(&format!("  [段落 {}] 書き直し\n", i + 1));
                for l in p.before.lines() {
                    out.push_str(&format!("  - {l}\n"));
                }
                for l in p.after.lines() {
                    out.push_str(&format!("  + {l}\n"));
                }
            }
            Status::Skipped(reason) => {
                out.push_str(&format!("  [段落 {}] 素通し: {reason}\n", i + 1));
                // モデルが通せなくても、前段の textlint の直しは入る。入ったときは差分を見せる。
                if p.before != p.after {
                    out.push_str("  (textlint の直しだけ入った)\n");
                    for l in p.before.lines() {
                        out.push_str(&format!("  - {l}\n"));
                    }
                    for l in p.after.lines() {
                        out.push_str(&format!("  + {l}\n"));
                    }
                }
            }
            Status::Unchanged => {}
        }
    }
    out
}
