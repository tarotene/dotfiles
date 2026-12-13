// unsafe は staging::SignalGuard(シグナルの受け口の登録)だけが許可を持つ(#1929)。
#![deny(unsafe_code)]
//! Local state backup: fail-closed replication verification.
pub mod inventory;
pub mod profile;
pub mod replication;
pub mod staging;
