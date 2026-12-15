//! `tickstage` 主命令：与兼容入口 `studio` 共用同一份 main.rs。
#[path = "../main.rs"]
mod app;

fn main() -> std::process::ExitCode {
    app::main()
}
