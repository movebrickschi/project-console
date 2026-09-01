//! Local tar.gz pack and unpack used by packed SFTP transfers.

use std::{
    fs::File,
    path::{Component, Path, PathBuf},
};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use tar::{Archive, Builder};

pub(crate) fn pack_tar_gz(source: &Path, archive: &Path) -> Result<u64, String> {
    let file = File::create(archive).map_err(|error| format!("creating {archive:?}: {error}"))?;
    let encoder = GzEncoder::new(file, Compression::default());
    let mut builder = Builder::new(encoder);
    let name = source
        .file_name()
        .ok_or_else(|| format!("{source:?} has no file name"))?;
    if source.is_dir() {
        builder
            .append_dir_all(name, source)
            .map_err(|error| format!("packing {source:?}: {error}"))?;
    } else {
        builder
            .append_path_with_name(source, name)
            .map_err(|error| format!("packing {source:?}: {error}"))?;
    }
    builder
        .finish()
        .map_err(|error| format!("finalizing {archive:?}: {error}"))?;
    std::fs::metadata(archive)
        .map(|meta| meta.len())
        .map_err(|error| format!("sizing {archive:?}: {error}"))
}

pub(crate) fn unpack_tar_gz(archive: &Path, destination: &Path) -> Result<(), String> {
    std::fs::create_dir_all(destination)
        .map_err(|error| format!("creating {destination:?}: {error}"))?;
    let file = File::open(archive).map_err(|error| format!("opening {archive:?}: {error}"))?;
    let decoder = GzDecoder::new(file);
    let mut tarball = Archive::new(decoder);
    let entries = tarball
        .entries()
        .map_err(|error| format!("reading {archive:?}: {error}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| format!("reading {archive:?}: {error}"))?;
        let path = entry
            .path()
            .map_err(|error| format!("entry path in {archive:?}: {error}"))?
            .into_owned();
        if path
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::Prefix(_)))
        {
            return Err(format!(
                "refusing to extract {} from {archive:?}: path escapes the destination",
                path.display()
            ));
        }
        entry
            .unpack_in(destination)
            .map_err(|error| format!("extracting {} : {error}", path.display()))?;
    }
    Ok(())
}

pub(crate) fn temp_archive(prefix: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir();
    let name = format!("{prefix}-{}.tar.gz", uuid::Uuid::new_v4().simple());
    Ok(dir.join(name))
}

pub(crate) fn remove_file_silent(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::{pack_tar_gz, unpack_tar_gz};
    use std::fs;

    #[test]
    fn round_trips_a_directory_tree() {
        let root = std::env::temp_dir().join(format!("pc-archive-{}", uuid::Uuid::new_v4()));
        let source = root.join("src");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::write(source.join("nested/hello.txt"), b"hi").unwrap();
        let archive = root.join("pack.tar.gz");
        pack_tar_gz(&source, &archive).unwrap();
        let dest = root.join("out");
        unpack_tar_gz(&archive, &dest).unwrap();
        let recovered = fs::read(dest.join("src/nested/hello.txt")).unwrap();
        assert_eq!(recovered, b"hi");
        let _ = fs::remove_dir_all(root);
    }
}
