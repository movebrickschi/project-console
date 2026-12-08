use std::{
    env::{self, consts::EXE_SUFFIX},
    path::{Path, PathBuf},
};

/// Finds a daemon fixture in Cargo's profile directory.
pub fn workspace_binary(name: &str) -> PathBuf {
    let test_executable = env::current_exe().expect("test executable path should be available");
    let fixture_name = format!("{name}{EXE_SUFFIX}");

    // Cargo may put tests directly in profile/deps or nest them under profile/build.
    let cargo_profile_directories = test_executable
        .ancestors()
        .filter(|directory| {
            matches!(
                directory.file_name().and_then(|name| name.to_str()),
                Some("deps" | "build")
            )
        })
        .filter_map(Path::parent);
    test_executable
        .parent()
        .into_iter()
        .chain(cargo_profile_directories)
        .map(|directory| directory.join(&fixture_name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| {
            panic!(
                "could not locate {fixture_name} from {}; run `cargo build -p console-daemon` or `cargo test --workspace`",
                test_executable.display()
            )
        })
}
