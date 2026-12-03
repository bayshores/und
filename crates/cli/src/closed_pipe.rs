//! End quietly when the reader of a pipe closes it, as in
//! `und explain --task | head`.
//!
//! Rust ignores the signal SIGPIPE, so a print to a closed pipe is an
//! error, and `println!` turns it into a panic with a message. A program
//! for the terminal is expected to just end. This is done for every
//! subcommand in one place, `main`.
//!
//! The way is a panic hook and a `catch_unwind`, not the default action
//! of SIGPIPE. With the default action the system would end und on the
//! spot, without running any cleanup, and `und explain --run` would leave
//! its agents running and its run row open. A panic unwinds instead, so
//! the explain job stops its agents and finishes the row first (see the
//! comment at the top of `und_core::explain::job`). The same code covers
//! Windows, which has no SIGPIPE and reports a closed pipe as an error.

use std::any::Any;
use std::panic::{self, catch_unwind, resume_unwind};
use std::process::ExitCode;

/// How the standard library starts the message of a failed print.
const PRINT_FAILED: &str = "failed printing to stdout: ";

/// The end of the system's error for a closed pipe: EPIPE on Unix, and
/// "the pipe has been ended" or "the pipe is being closed" on Windows.
#[cfg(not(windows))]
const CLOSED: &[&str] = &["(os error 32)"];
#[cfg(windows)]
const CLOSED: &[&str] = &["(os error 109)", "(os error 232)"];

/// True for the message of a print to a pipe whose reader is gone. Any
/// other failed print (a full disk, say) is a real error and stays one.
fn is_closed_pipe(message: &str) -> bool {
    message
        .strip_prefix(PRINT_FAILED)
        .is_some_and(|reason| CLOSED.iter().any(|code| reason.ends_with(code)))
}

fn message_of(payload: &(dyn Any + Send)) -> Option<&str> {
    payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
}

/// Runs `command`. When it stops because the reader of the standard
/// output closed the pipe, nothing is printed and the exit code is 0,
/// after everything on the way out has run its cleanup. Any other panic
/// is reported and ends the program as it always did.
pub fn end_quietly(command: fn() -> ExitCode) -> ExitCode {
    let default = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if !message_of(info.payload()).is_some_and(is_closed_pipe) {
            default(info);
        }
    }));
    match catch_unwind(command) {
        Ok(code) => code,
        Err(payload) if message_of(&*payload).is_some_and(is_closed_pipe) => ExitCode::SUCCESS,
        Err(payload) => resume_unwind(payload),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_print_to_a_closed_pipe_counts() {
        #[cfg(not(windows))]
        let closed = "failed printing to stdout: Broken pipe (os error 32)";
        #[cfg(windows)]
        let closed = "failed printing to stdout: The pipe is being closed. (os error 232)";
        assert!(is_closed_pipe(closed));
        assert!(!is_closed_pipe(
            "failed printing to stdout: No space left on device (os error 28)"
        ));
        assert!(!is_closed_pipe(
            "failed printing to stderr: Broken pipe (os error 32)"
        ));
        assert!(!is_closed_pipe("index out of bounds (os error 32)"));
    }

    #[test]
    fn the_message_is_read_from_both_kinds_of_payload() {
        let text: Box<dyn Any + Send> = Box::new(String::from("one"));
        let literal: Box<dyn Any + Send> = Box::new("two");
        let other: Box<dyn Any + Send> = Box::new(3);
        assert_eq!(message_of(&*text), Some("one"));
        assert_eq!(message_of(&*literal), Some("two"));
        assert_eq!(message_of(&*other), None);
    }
}
