pub mod auth;
pub mod backends;
pub mod cli;
pub mod gui;
pub mod provider;

fn main() -> std::process::ExitCode {
    cli::run()
}
