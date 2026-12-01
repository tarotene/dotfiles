//! performance-hub — music-performance-planning skill 用に、演奏本番の計画を持つ private
//! リポジトリの絶対パスを解決する。詳細は `hub_resolve` の lib.rs。
fn main() -> std::process::ExitCode {
    hub_resolve::run(&hub_resolve::PERFORMANCE_HUB)
}
