use std::process::ExitCode;

use watchwoman::cli;

fn main() -> ExitCode {
    match cli::run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("watchwoman: {e:#}");
            ExitCode::from(1)
        }
    }
}

/// mimalloc is faster than the system allocator (musl's especially) when
/// threads allocate at once, and returns freed memory to the system.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;
