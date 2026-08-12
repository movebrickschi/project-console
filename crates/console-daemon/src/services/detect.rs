//! Reading a project's own manifests for commands it already knows how to run.
//!
//! Entering a command by hand means splitting it into a program and an argument
//! array, and deciding which package manager should front it. Most projects
//! already answer both questions in a file at their root, so the console reads
//! that answer out and offers it rather than asking anyone to reconstruct it.
//!
//! Everything here is a *draft*: nothing is stored, nothing is validated
//! against the command rules, and a suggestion that turns out to be wrong costs
//! only the edit the operator would have made anyway.

use std::{fs, path::Path};

use console_proto::{DetectedCommand, DetectedCommandSource};
use serde_json::Value;

/// A manifest larger than this is treated as absent. Nothing useful is
/// summarized out of a megabyte of JSON, and the read happens while an RPC
/// waits on it.
const MAX_MANIFEST_BYTES: u64 = 1_024 * 1_024;
const MAX_DETECTED: usize = 64;
const MAX_DETAIL_CHARS: usize = 200;

/// Node package managers, keyed by the lockfile that identifies them. Order
/// decides which one wins when a project carries more than one.
const NODE_LOCKFILES: [(&str, &str); 5] = [
    ("pnpm-lock.yaml", "pnpm"),
    ("yarn.lock", "yarn"),
    ("bun.lockb", "bun"),
    ("bun.lock", "bun"),
    ("package-lock.json", "npm"),
];

/// The cargo subcommands worth offering without parsing the manifest: every
/// Rust project supports them, and which one is wanted is the operator's call.
const CARGO_SUBCOMMANDS: [&str; 3] = ["run", "test", "build"];

pub(crate) fn detect(root: &Path) -> Vec<DetectedCommand> {
    let mut detected = node_scripts(root);
    detected.extend(cargo_commands(root));
    detected.truncate(MAX_DETECTED);
    detected
}

fn node_scripts(root: &Path) -> Vec<DetectedCommand> {
    let Some(manifest) = read_manifest(&root.join("package.json")) else {
        return Vec::new();
    };
    let Ok(manifest) = serde_json::from_str::<Value>(&manifest) else {
        return Vec::new();
    };
    let Some(scripts) = manifest.get("scripts").and_then(Value::as_object) else {
        return Vec::new();
    };

    let manager = node_package_manager(root);
    scripts
        .iter()
        .filter(|(name, _)| !name.trim().is_empty())
        .filter_map(|(name, body)| {
            Some(DetectedCommand {
                name: name.clone(),
                program: manager.to_owned(),
                args: vec!["run".to_owned(), name.clone()],
                source: DetectedCommandSource::PackageJson,
                detail: summarize(body.as_str()?),
            })
        })
        .collect()
}

/// The lockfile is the only honest signal: `packageManager` is advisory and
/// often absent, and guessing wrong sends the operator a command that installs
/// a second dependency tree.
fn node_package_manager(root: &Path) -> &'static str {
    NODE_LOCKFILES
        .iter()
        .find(|(lockfile, _)| root.join(lockfile).exists())
        .map_or("npm", |(_, manager)| *manager)
}

fn cargo_commands(root: &Path) -> Vec<DetectedCommand> {
    if read_manifest(&root.join("Cargo.toml")).is_none() {
        return Vec::new();
    }
    CARGO_SUBCOMMANDS
        .iter()
        .map(|subcommand| DetectedCommand {
            name: format!("cargo {subcommand}"),
            program: "cargo".to_owned(),
            args: vec![(*subcommand).to_owned()],
            source: DetectedCommandSource::CargoToml,
            detail: String::new(),
        })
        .collect()
}

fn read_manifest(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn summarize(body: &str) -> String {
    let body = body.trim();
    if body.chars().count() <= MAX_DETAIL_CHARS {
        return body.to_owned();
    }
    body.chars()
        .take(MAX_DETAIL_CHARS)
        .chain(std::iter::once('…'))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use uuid::Uuid;

    use super::*;

    struct TemporaryRoot(PathBuf);

    impl TemporaryRoot {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "project-console-detect-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            fs::create_dir_all(&path).expect("temporary root should be created");
            Self(path)
        }

        fn write(&self, name: &str, contents: &str) {
            fs::write(self.0.join(name), contents).expect("fixture should be written");
        }
    }

    impl Drop for TemporaryRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn scripts_are_offered_through_the_package_manager_the_lockfile_names() {
        let root = TemporaryRoot::new();
        root.write(
            "package.json",
            r#"{ "scripts": { "dev": "vite --port 5173", "build": "tsc && vite build" } }"#,
        );

        // No lockfile: npm is the only assumption that works everywhere.
        let detected = detect(&root.0);
        assert_eq!(
            detected
                .iter()
                .map(|command| (command.name.as_str(), command.program.as_str()))
                .collect::<Vec<_>>(),
            vec![("build", "npm"), ("dev", "npm")]
        );
        assert_eq!(detected[1].args, vec!["run".to_owned(), "dev".to_owned()]);
        assert_eq!(detected[1].detail, "vite --port 5173");

        root.write("pnpm-lock.yaml", "lockfileVersion: '9.0'\n");
        assert!(
            detect(&root.0)
                .iter()
                .all(|command| command.program == "pnpm")
        );
    }

    #[test]
    fn a_manifest_that_says_nothing_useful_produces_nothing() {
        let root = TemporaryRoot::new();
        assert!(
            detect(&root.0).is_empty(),
            "an empty project has no scripts"
        );

        root.write("package.json", "{ not json at all ");
        assert!(detect(&root.0).is_empty(), "a broken manifest is not fatal");

        root.write(
            "package.json",
            r#"{ "scripts": { "dev": 42, "": "noop" } }"#,
        );
        assert!(
            detect(&root.0).is_empty(),
            "entries that are not named scripts are skipped"
        );
    }

    #[test]
    fn a_rust_project_offers_the_subcommands_every_crate_supports() {
        let root = TemporaryRoot::new();
        root.write("Cargo.toml", "[package]\nname = \"demo\"\n");

        let detected = detect(&root.0);
        assert_eq!(
            detected
                .iter()
                .map(|command| command.args.join(" "))
                .collect::<Vec<_>>(),
            vec!["run", "test", "build"]
        );
        assert!(
            detected
                .iter()
                .all(|command| command.source == DetectedCommandSource::CargoToml)
        );
    }
}
