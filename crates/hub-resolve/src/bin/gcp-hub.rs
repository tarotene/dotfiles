//! gcp-hub — personal-site-launch skill 用に、Google Cloud のプロジェクトを宣言する private
//! リポジトリの絶対パスを解決する。詳細は `hub_resolve` の lib.rs。
fn main() -> std::process::ExitCode {
    hub_resolve::run(&hub_resolve::GCP_HUB)
}
