//! The probe of the child's confinement, for this crate's tests (`test-util`, Linux).
//!
//! It is the child's own sequence of steps ([`super::serve`]), the same function, with
//! one act in place of the reader: something the confined child should no longer be
//! able to do. Its answer is one page, the act's outcome: `done`, or `refused` and the
//! number of the error, and the death signal the kernel holds for it then; or, confined,
//! the filter kills it. Confined, it does not ask for its death signal, a call the filter
//! kills: an act let through answers, and is not taken for one the filter killed. Unfiltered (every step but the filter), the act shows what the
//! steps before the filter close; unconfined (the limits of resources alone), that it
//! can be done.
//!
//! The acts are the tests' child's (`tests/bin/child.rs`), which opens files and
//! sockets as this crate does not. It is started as `pdf-text-probe
//! confined|unfiltered|unconfined <act>`; the act's argument (a path, an address or the
//! server's process id) comes as the "PDF".

use std::io;

use fvoci_confine::Confine;

use super::{ChildError, Output, serve};
use crate::page::PageNumber;
use crate::wire;

/// The first argument that starts the executable as the probe.
const PROBE_ARGUMENT: &str = "pdf-text-probe";

/// Runs the executable as the probe if its first argument is `pdf-text-probe`: `None`
/// if it is not, else how it ended. `act` does the act its arguments name on the
/// argument that came as the PDF. As [`crate::run_if_child`], `main` calls it before
/// anything else.
#[must_use]
pub fn run_if_probe(act: fn(&str, &str) -> io::Result<()>) -> Option<Result<(), ChildError>> {
    let mut arguments = std::env::args_os().skip(1);
    if arguments.next()? != PROBE_ARGUMENT {
        return None;
    }
    let confine = match arguments.next()?.to_str()? {
        "confined" => Confine::Fully,
        "unfiltered" => Confine::Unfiltered,
        "unconfined" => Confine::ResourcesOnly,
        _ => return None,
    };
    let name = arguments.next()?.into_string().ok()?;
    Some(serve(
        confine,
        |argument, _limits, _landlock_abi, output| {
            let acted = act(&name, &String::from_utf8_lossy(&argument));
            answer(output, &outcome(acted), confine)
        },
    ))
}

/// What the probe answers of an act's outcome.
fn outcome(acted: io::Result<()>) -> String {
    match acted {
        Ok(()) => "done".to_owned(),
        Err(error) => match error.raw_os_error() {
            Some(code) => format!("refused {code}"),
            None => format!("failed: {error}"),
        },
    }
}

/// Answers one page: `text`, and the death signal the kernel holds for the probe (the
/// steps before must not have cleared it), or `unread` if the filter holds it.
fn answer(output: &mut Output<'_>, text: &str, confine: Confine) -> io::Result<()> {
    let signal = if confine == Confine::Fully {
        "unread"
    } else {
        match rustix::process::parent_process_death_signal()? {
            Some(rustix::process::Signal::Kill) => "SIGKILL",
            Some(_) => "another",
            None => "none",
        }
    };
    let first = PageNumber::new(1).expect("1 is a page number");
    wire::write_page(output, first, &format!("{text}; death signal {signal}"))?;
    wire::write_end(output, None)
}
