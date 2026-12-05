//! Writes (or with `--check`, verifies) the BUI contracts: `bui-contracts [--check] [--out-dir DIR]`.
//! The default directory is `bui/contracts/`.

use std::{path::PathBuf, process::ExitCode};

use bui::contracts;

fn main() -> ExitCode {
    let mut check = false;
    let mut dir = contracts::default_dir();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--check" => check = true,
            "--out-dir" => match args.next() {
                Some(d) => dir = PathBuf::from(d),
                None => return usage(),
            },
            _ => return usage(),
        }
    }

    if check {
        match contracts::stale(&dir) {
            Ok(stale) if stale.is_empty() => {
                println!("bui contracts up to date");
                ExitCode::SUCCESS
            }
            Ok(stale) => {
                eprintln!("stale bui contracts (run `just gen`): {}", stale.join(", "));
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("reading {}: {e}", dir.display());
                ExitCode::FAILURE
            }
        }
    } else if let Err(e) = contracts::write(&dir) {
        eprintln!("writing {}: {e}", dir.display());
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: bui-contracts [--check] [--out-dir DIR]");
    ExitCode::from(2)
}
