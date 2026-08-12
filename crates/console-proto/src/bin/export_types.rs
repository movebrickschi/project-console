//! CLI for generating or checking the frontend protocol bindings.

use std::{env, error::Error, ffi::OsStr, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let mut check = false;
    let mut output_directory = None;

    for argument in env::args_os().skip(1) {
        if argument == OsStr::new("--check") {
            check = true;
        } else if output_directory.replace(PathBuf::from(argument)).is_some() {
            return Err("usage: export-types [--check] [output-directory]".into());
        }
    }

    let output_directory = output_directory.unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../src/api/generated")
    });

    if check {
        console_proto::verify_types(&output_directory)?;
        println!(
            "TypeScript protocol bindings are current: {}",
            output_directory.display()
        );
    } else {
        console_proto::export_types(&output_directory)?;
        println!(
            "Generated TypeScript protocol bindings: {}",
            output_directory.display()
        );
    }

    Ok(())
}
