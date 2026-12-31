//! The worker by itself, for tests. The app starts itself as a worker instead.

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    foley_plugins::worker(&args)
}
