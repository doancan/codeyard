//! `codeyard-exthost`: runs one extension's WebAssembly component for the app, over stdin and stdout
//! (docs/plugin-architecture.md §3). The only binary that links wasmtime and Cranelift; the app never does
//! (`scripts/arch-check.sh`).
//!
//!   codeyard-exthost --compile [--cache FILE] < extension.wasm > compiled.cwasm
//!   codeyard-exthost                (the app speaks `ext-proto` on stdin/stdout)
//!   codeyard-exthost --check-sandbox
//!
//! `--check-sandbox` tells the app whether installed code can run here: one line, `ok: <what is enforced>` with exit
//! code 0, or `unavailable: <why>` with exit code 1 (sandbox.rs).
#![deny(clippy::unwrap_used)]
#![cfg_attr(test, allow(clippy::unwrap_used))]

#[cfg(test)]
test_home::isolate!();

mod bindings;
mod convert;
mod engine;
mod incremental;
mod prints;
mod run;
mod sandbox;
mod selftest;
mod state;
mod storage;

use std::io::{Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("--compile") => match &args[1..] {
            [] => compile(None),
            [flag, file] if flag == "--cache" => compile(Some(std::path::Path::new(file))),
            _ => Err("usage: codeyard-exthost --compile [--cache FILE]".into()),
        },
        Some("--check-sandbox") => return sandbox::check(),
        Some("--sandbox-selftest") => selftest::run(&args[1..]),
        None => run::run(std::io::stdin().lock(), std::io::stdout()),
        Some(other) => Err(format!("unknown argument {other}; usage: codeyard-exthost [--compile | --check-sandbox]")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("codeyard-exthost: {e}");
            ExitCode::FAILURE
        }
    }
}

fn compile(cache: Option<&std::path::Path>) -> Result<(), String> {
    let mut wasm = Vec::new();
    std::io::stdin().read_to_end(&mut wasm).map_err(|e| e.to_string())?;
    let code = engine::compile(&wasm, cache).map_err(|e| format!("{e:#}"))?;
    std::io::stdout().write_all(&code).map_err(|e| e.to_string())
}
