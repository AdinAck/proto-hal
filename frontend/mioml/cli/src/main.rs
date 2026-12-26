//! The MIOML command, validating the models of the devices described in source files.
//!
//! ```text
//! mioml check foo.mio bar.mio
//! ```

use std::{fs, path::PathBuf, process::ExitCode};

use clap::Parser;
use diagnostic::Diagnostics;
use source::{SourceId, Sources};

/// The MIOML command.
#[derive(Parser)]
#[command(version)]
enum Command {
    /// Validate the models of the devices described in the provided files.
    Check {
        /// The files to validate.
        #[arg(value_name = "FILE", required = true)]
        paths: Vec<PathBuf>,
    },
}

fn main() -> ExitCode {
    match Command::parse() {
        Command::Check { paths } => check(paths),
    }
}

/// Validate the model of the device each of the provided files describes, rendering the diagnostics to be emitted and a
/// summary of them. If any is an error, or a file cannot be read, returns a failure.
fn check(paths: impl IntoIterator<Item = PathBuf>) -> ExitCode {
    let sources = Sources::default();
    let mut diagnostics = Diagnostics::default();
    let mut code = ExitCode::SUCCESS;

    for path in paths {
        match fs::read_to_string(&path) {
            Ok(text) => {
                let (source, ..) = sources.add(path, text);

                diagnostics.extend(validate(source, &sources));
            }
            Err(error) => {
                eprintln!("cannot read `{}`: {error}", path.display());
                code = ExitCode::FAILURE;
            }
        }
    }

    for diagnostic in &diagnostics {
        anstream::println!("{}\n", diagnostic.render(&sources));
    }

    if !diagnostics.is_empty() {
        println!("encountered {}", diagnostics.summary());
    }

    match diagnostics.contain_errors() {
        true => ExitCode::FAILURE,
        false => code,
    }
}

/// Compose and validate the model of the device the provided source describes, producing the diagnostics to be emitted.
fn validate(source: SourceId, sources: &Sources) -> Diagnostics {
    let (model, mut diagnostics) = mioml::compose(source, sources);

    if let Some(model) = model {
        let (.., emitted) = model.validate();

        diagnostics.extend(emitted);
    }

    diagnostics
}
