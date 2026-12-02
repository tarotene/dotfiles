//! `verdict-view <items.json> [--run <鍵>] [--no-open]` — 裁定ページを手元の待受けで配り、確定を待つ。
//! 設計は `verdict_view`(lib.rs)の冒頭と `docs/agents/verdict-view.md`。
//!
//! 受け取るのは、項目の表のパス・回の鍵・窓を開かない指定だけ。ブラウザ・窓の大きさ・生成器の場所は固定で、
//! 環境変数や引数では替えられない(sandbox の外で動かす除外コマンドなので、口を広げない。`show-image` と同じ)。

const USAGE: &str = "使い方: verdict-view <items.json> [--run <鍵>] [--no-open]
  items.json  裁定ページの入力(inbox-adjudication の items.schema.json)
  --run <鍵>  回の鍵(英数字と . _ - の 64 文字まで)。同じ鍵で開き直すと、保存した裁定が戻る
  --no-open   専用ウィンドウを開かない(URL は標準エラーに出る)
確定されると、裁定の JSON を標準出力へ 1 行出して 0 で終わる。8 = 無操作が続いて終えた、1 = 失敗、2 = 使い方。";

fn main() {
    let mut items: Option<String> = None;
    let mut run_key: Option<String> = None;
    let mut open = true;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--no-open" => open = false,
            "--run" => match args.next() {
                Some(k) => run_key = Some(k),
                None => usage_error("--run に鍵がありません"),
            },
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            s if s.starts_with('-') => usage_error(&format!("知らない引数です: {s}")),
            _ if items.is_none() => items = Some(a),
            _ => usage_error("items.json は 1 つだけ渡してください"),
        }
    }
    let Some(items) = items else {
        usage_error("items.json がありません")
    };
    let cfg = verdict_view::Config::from_env();
    let code = verdict_view::run(
        &cfg,
        std::path::Path::new(&items),
        run_key.as_deref(),
        open,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    );
    std::process::exit(code);
}

fn usage_error(msg: &str) -> ! {
    eprintln!("verdict-view: {msg}\n{USAGE}");
    std::process::exit(2);
}
