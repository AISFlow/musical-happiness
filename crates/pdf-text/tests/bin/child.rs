//! The child of this crate's tests: what the server's `main` does with the argument
//! of the child, alone.

use std::process::ExitCode;

fn main() -> ExitCode {
    match fvoci_pdf_text::run_if_child() {
        Some(Ok(())) => ExitCode::SUCCESS,
        Some(Err(_failed)) => ExitCode::from(2),
        None => ExitCode::from(64),
    }
}
