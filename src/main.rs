pub mod auth;
pub mod backends;
pub mod cli;
pub mod config;
pub mod gui;
pub mod provider;
pub mod store;
pub mod transfer;

fn main() -> std::process::ExitCode {
    cli::run()
}
