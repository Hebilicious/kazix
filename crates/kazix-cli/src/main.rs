//! Kazix CLI entry point.

mod app;
mod ci_release_pr;
mod github_release;
mod init;
mod release_init;
mod workspace;

use std::io::Write;
use std::sync::Arc;

use acid_cat_core::cli::{CliOptions, run_cli_process};

#[tokio::main]
async fn main() {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let application = app::build_app();
    let options = CliOptions::new("kazix", kazix_core::crate_version());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = run_cli_process(application, Arc::new(cwd), options, args).await;
    let _ = std::io::stdout().lock().flush();
    let _ = std::io::stderr().lock().flush();
    std::process::exit(code);
}
