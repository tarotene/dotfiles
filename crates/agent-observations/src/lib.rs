// unsafe は history の地方時の変換(local_tm・calendar_start)だけが許可を持つ(#1929)。
#![deny(unsafe_code)]
//! Shared observation of native agent transcripts.
pub mod claude;
pub mod codex;
pub mod experiment;
pub mod export;
pub mod history;
