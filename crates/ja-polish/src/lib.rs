//! ja-polish — 日本語の文書を、`llm` 経由で Gemini に書き直させる。通した段落は記録に残し、
//! 関所(投稿の PreToolUse、文書ファイルの Stop)が「通していない日本語の段落」を拾う。
//!
//! 設計と手順: docs/agents/ja-polish.md。
//!
//! - `blocks`: 文書を段落に分け、日本語かどうかとハッシュを出す
//! - `carry`: 改番で数字だけが変わった段落に、元の段落の「通した」記録を引き継ぐ(`ja-polish carry`)
//! - `mask`: コード・URL・参照・見出しなどを伏せ字にし、戻りを照合する
//! - `llm`: `llm` コマンドの呼び出しと、指示文・依頼文・応答の読み取り
//! - `textlint`: Gemini の前後に挟む、textlint の自動修正(定型の冗長表現)
//! - `polish`: 書き直しの本体と、未通過の段落の判定(`polish::pending`)
//! - `records`: 通した段落の記録(形式の正本)
//! - `config`: 設定ファイル。あれば有効な機体
//! - `gate`: 投稿の関所(PreToolUse)。記録にない日本語の段落を持つ本文を拒否する
//! - `snapshot`: 書き込み前の基点と、触れた文書の一覧(PreToolUse の規則)
//! - `stop`: 文書ファイルの関所(Stop)
//! - `baseline`・`style`: 基点の内容と、書き直しの基準(文体規約)の取得
//! - `app`: 1 回分の流れと報告
//! - `bench`: 固定の見本で、モデル × 思考量の組ごとに、時間と質の物差しを測る(`ja-polish bench`)

pub mod app;
pub mod baseline;
pub mod bench;
pub mod blocks;
pub mod carry;
pub mod config;
pub mod gate;
pub mod llm;
pub mod mask;
pub mod polish;
pub mod records;
pub mod snapshot;
pub mod stop;
pub mod style;
pub mod textlint;
