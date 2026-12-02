//! A small program for scenarios to use as a hook or a custom tool.
//!
//! Hooks and custom tools run programs directly, not through a shell, and no
//! single program with the needed behaviour exists on every platform. So the
//! scenarios run this one. A scenario writes `{helper}` where its path goes.
//!
//! ```text
//! tack-test-helper exit <code> [stdout text] [stderr text]
//! tack-test-helper sleep <seconds>
//! tack-test-helper args <argument>...        prints each argument on its own line
//! tack-test-helper stdin                     copies standard input to standard output
//! tack-test-helper touch <file>              creates an empty file
//! tack-test-helper refuse-times <n> <counter file> <stderr text>
//!     exits with 2 the first <n> times it is run, then with 0
//! ```

#![forbid(unsafe_code)]

use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let text = |index: usize| arguments.get(index).map(String::as_str).unwrap_or_default();
    let number = |index: usize| text(index).parse::<u64>().unwrap_or(0);

    match text(0) {
        "exit" => {
            if !text(2).is_empty() {
                println!("{}", text(2));
            }
            if !text(3).is_empty() {
                eprintln!("{}", text(3));
            }
            exit_code(number(1))
        }
        "sleep" => {
            std::thread::sleep(Duration::from_secs(number(1)));
            ExitCode::SUCCESS
        }
        "args" => {
            let rest = &arguments[1..];
            println!("{} arguments", rest.len());
            for (index, argument) in rest.iter().enumerate() {
                println!("[{}] {argument}", index + 1);
            }
            ExitCode::SUCCESS
        }
        "stdin" => match std::io::copy(&mut std::io::stdin(), &mut std::io::stdout()) {
            Ok(_) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        "touch" => match std::fs::write(text(1), "") {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        "refuse-times" => {
            let counter = text(2);
            let runs_so_far = std::fs::read_to_string(counter)
                .ok()
                .and_then(|count| count.trim().parse::<u64>().ok())
                .unwrap_or(0);
            if runs_so_far >= number(1) {
                return ExitCode::SUCCESS;
            }
            if std::fs::write(counter, (runs_so_far + 1).to_string()).is_err() {
                return ExitCode::FAILURE;
            }
            eprintln!("{}", text(3));
            exit_code(2)
        }
        other => {
            eprintln!("tack-test-helper: unknown command `{other}`");
            exit_code(64)
        }
    }
}

fn exit_code(code: u64) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
