//! plan-view の入口。引数があれば CLI、なければ hook として stdin を読む。

fn main() {
    plan_view::restrict_umask();
    let mut argv = std::env::args_os();
    let argv0 = argv.next();
    let args: Vec<String> = argv.map(|a| a.to_string_lossy().into_owned()).collect();
    let cfg = plan_view::Config::from_env(argv0);

    // 内部の入口(hook の登録と、親の plan-view が使う。人が打つものではない)。
    match args.first().map(String::as_str) {
        // 承認の待受け(切り離して動く。決まるまで)。
        Some("--serve") if args.len() == 3 => std::process::exit(plan_view::serve::run_server(
            std::path::Path::new(&args[1]),
            std::path::Path::new(&args[2]),
        )),
        // `PermissionRequest` の hook。決定があったときだけ stdout に書き、何があっても exit 0 する。
        Some("--decide") if args.len() == 1 => {
            let stdin = agent_session::entry::read_stdin();
            let _ = std::panic::catch_unwind(|| plan_view::decide::run_decide(&cfg, &stdin));
            std::process::exit(0);
        }
        _ => {}
    }

    if !args.is_empty() {
        std::process::exit(plan_view::run_cli(&cfg, &args));
    }

    // hook モード: 何があっても stdout に書かず exit 0 する(stdout の JSON は
    // permissionDecision として解釈され、承認フローに干渉してしまう)。
    let stdin = agent_session::entry::read_stdin();
    let _ = std::panic::catch_unwind(|| plan_view::run_hook(&cfg, &stdin));
    std::process::exit(0);
}
