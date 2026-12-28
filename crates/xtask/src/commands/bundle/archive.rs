//! Assembling a bundle on disk, writing the archive, and reading it back.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::runner::{Cmd, Runner};

use super::layout::{Format, Item, Source};

/// Whether an entry is stored rather than deflated.
///
/// JXL is already compressed, so deflating it spends time to make it slightly
/// larger. Everything else in a bundle is a binary, a PNG or text, and the
/// first of those is the one that compresses several fold.
pub fn stored(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("jxl"))
}

/// Build the bundle as a directory under `parent`, and answer where it is.
///
/// A directory first, because it is what the verification boot stages into the
/// desktop guest: what is under test there is the lookup a user's machine does,
/// walking up from the executable to the `textures/` beside it, and that needs
/// the real layout rather than an archive.
pub fn assemble(parent: &Path, name: &str, items: &[Item]) -> Result<PathBuf, String> {
    let root = parent.join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    for item in items {
        let target = root.join(&item.path);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        match &item.source {
            Source::File(source) => {
                std::fs::copy(source, &target).map_err(|e| {
                    format!(
                        "the bundle needs {} and cannot copy it: {e}",
                        source.display()
                    )
                })?;
            }
            Source::Made(bytes) => {
                std::fs::write(&target, bytes)
                    .map_err(|e| format!("cannot write {}: {e}", target.display()))?;
            }
        }
    }
    Ok(root)
}

/// Write the archive the target's format names, from the assembled directory.
pub fn write(
    format: Format,
    root: &Path,
    name: &str,
    items: &[Item],
    output: &Path,
) -> Result<u64, String> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let _ = std::fs::remove_file(output);
    match format {
        Format::Zip => write_zip(root, name, items, output),
        Format::TarGz => write_tar_gz(root, name, items, output),
    }?;
    std::fs::metadata(output)
        .map(|meta| meta.len())
        .map_err(|e| format!("the bundle writer left no {}: {e}", output.display()))
}

fn write_zip(root: &Path, name: &str, items: &[Item], output: &Path) -> Result<(), String> {
    let file = std::fs::File::create(output)
        .map_err(|e| format!("cannot create {}: {e}", output.display()))?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    for item in items {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(if stored(&item.path) {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            })
            // Meaningless to the extractor Windows ships and read by the ones
            // it does not, which is the whole reason the mode question belongs
            // to the tarball instead.
            .unix_permissions(if item.executable { 0o755 } else { 0o644 })
            // zip records the writing host's system otherwise, and a reader
            // takes Unix modes only from an entry that says it is Unix's.
            .system(zip::System::Unix)
            // A release binary is under the four-gigabyte mark by two orders of
            // magnitude, so this is about the header the reader gets rather
            // than about the size.
            .large_file(false);
        let entry = format!("{name}/{}", item.path);
        zip.start_file(&entry, options)
            .map_err(|e| format!("cannot start {entry} in the zip: {e}"))?;
        let bytes = std::fs::read(root.join(&item.path))
            .map_err(|e| format!("cannot read the assembled {}: {e}", item.path))?;
        zip.write_all(&bytes)
            .map_err(|e| format!("cannot write {entry} into the zip: {e}"))?;
    }
    zip.finish()
        .map_err(|e| format!("cannot finish the zip: {e}"))?
        .flush()
        .map_err(|e| format!("cannot flush the zip: {e}"))
}

fn write_tar_gz(root: &Path, name: &str, items: &[Item], output: &Path) -> Result<(), String> {
    let file = std::fs::File::create(output)
        .map_err(|e| format!("cannot create {}: {e}", output.display()))?;
    let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    for item in items {
        let bytes = std::fs::read(root.join(&item.path))
            .map_err(|e| format!("cannot read the assembled {}: {e}", item.path))?;
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(if item.executable { 0o755 } else { 0o644 });
        header.set_mtime(0);
        header.set_uid(0);
        header.set_gid(0);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        let entry = format!("{name}/{}", item.path);
        builder
            .append_data(&mut header, &entry, bytes.as_slice())
            .map_err(|e| format!("cannot write {entry} into the tarball: {e}"))?;
    }
    builder
        .into_inner()
        .map_err(|e| format!("cannot finish the tarball: {e}"))?
        .finish()
        .map(|_| ())
        .map_err(|e| format!("cannot finish the gzip stream: {e}"))
}

/// One entry as the finished archive itself reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archived {
    pub path: String,
    pub bytes: u64,
    /// The mode in the header, for the format that has one. A zip's external
    /// attributes are not a file mode on the platform that reads them, so this
    /// is `None` there rather than a number nobody should trust.
    pub mode: Option<u32>,
}

/// Read the finished archive back with the crate that wrote it.
///
/// The cheap half of proving the bundle: that the archive holds what the
/// directory holds. The expensive half is the two-render comparison in the
/// desktop guest, which is what proves the textures are found.
pub fn read_back(format: Format, archive: &Path) -> Result<Vec<Archived>, String> {
    let file = std::fs::File::open(archive)
        .map_err(|e| format!("cannot reopen {}: {e}", archive.display()))?;
    let mut out = Vec::new();
    match format {
        Format::Zip => {
            let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
                .map_err(|e| format!("{} is not a readable zip: {e}", archive.display()))?;
            for index in 0..zip.len() {
                let entry = zip
                    .by_index(index)
                    .map_err(|e| format!("entry {index} of the zip does not read: {e}"))?;
                if entry.is_dir() {
                    continue;
                }
                let path = entry
                    .name()
                    .map_err(|e| format!("entry {index} of the zip has no readable name: {e}"))?
                    .into_owned();
                out.push(Archived {
                    path,
                    bytes: entry.size(),
                    mode: None,
                });
            }
        }
        Format::TarGz => {
            let decoder = flate2::read::GzDecoder::new(std::io::BufReader::new(file));
            let mut tar = tar::Archive::new(decoder);
            let entries = tar
                .entries()
                .map_err(|e| format!("{} is not a readable tarball: {e}", archive.display()))?;
            for entry in entries {
                let entry =
                    entry.map_err(|e| format!("an entry of the tarball does not read: {e}"))?;
                let header = entry.header();
                if !header.entry_type().is_file() {
                    continue;
                }
                let path = entry
                    .path()
                    .map_err(|e| format!("an entry of the tarball has no readable path: {e}"))?
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push(Archived {
                    path,
                    bytes: header.size().unwrap_or(0),
                    mode: header.mode().ok(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// Every file in the assembled directory, by its path inside it.
pub fn walk(root: &Path) -> Result<Vec<(String, u64)>, String> {
    let mut out = Vec::new();
    collect(root, root, &mut out)?;
    out.sort();
    Ok(out)
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, u64)>) -> Result<(), String> {
    let entries =
        std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(root, &path, out)?;
        } else if let Ok(meta) = std::fs::metadata(&path) {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| format!("{} escaped the bundle", path.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            out.push((relative, meta.len()));
        }
    }
    Ok(())
}

/// Whether the archive holds exactly what the directory holds.
///
/// Names and sizes both: a writer that truncated an entry is the failure this
/// exists for, and an archive missing the textures is a bundle that promises a
/// release and renders a grid.
pub fn verify(
    name: &str,
    assembled: &[(String, u64)],
    archived: &[Archived],
) -> Result<(), String> {
    let expected: Vec<(String, u64)> = assembled
        .iter()
        .map(|(path, bytes)| (format!("{name}/{path}"), *bytes))
        .collect();
    let found: Vec<(String, u64)> = archived
        .iter()
        .map(|entry| (entry.path.clone(), entry.bytes))
        .collect();
    if expected == found {
        return Ok(());
    }
    let missing: Vec<&str> = expected
        .iter()
        .filter(|(path, _)| !found.iter().any(|(other, _)| other == path))
        .map(|(path, _)| path.as_str())
        .collect();
    let extra: Vec<&str> = found
        .iter()
        .filter(|(path, _)| !expected.iter().any(|(other, _)| other == path))
        .map(|(path, _)| path.as_str())
        .collect();
    let resized: Vec<String> = expected
        .iter()
        .filter_map(|(path, bytes)| {
            found
                .iter()
                .find(|(other, _)| other == path)
                .filter(|(_, other)| other != bytes)
                .map(|(_, other)| {
                    format!("{path} is {other} bytes in the archive and {bytes} on disk")
                })
        })
        .collect();
    Err(format!(
        "the archive does not hold what was assembled: {} missing, {} unexpected, {} the wrong size{}{}{}",
        missing.len(),
        extra.len(),
        resized.len(),
        list(" missing: ", &missing),
        list(" unexpected: ", &extra),
        if resized.is_empty() {
            String::new()
        } else {
            format!("; {}", resized.join("; "))
        }
    ))
}

fn list(prefix: &str, items: &[&str]) -> String {
    if items.is_empty() {
        String::new()
    } else {
        format!(";{prefix}{}", items.join(", "))
    }
}

/// Whether an archive entry is metadata the archiver added rather than a file
/// the bundle holds.
///
/// `ditto` stores extended attributes and resource forks beside the files they
/// belong to, under `__MACOSX/` and as `._`-prefixed siblings. Dropping them
/// from the read-back is what keeps the comparison exact.
pub fn is_apple_metadata(path: &str) -> bool {
    path.starts_with("__MACOSX/")
        || Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("._"))
}

/// Ad-hoc sign the assembled bundle in place.
pub fn sign(runner: &dyn Runner, app: &Path) -> Result<(), String> {
    let cmd = Cmd::new("codesign").args([
        "--force".to_owned(),
        "--sign".to_owned(),
        "-".to_owned(),
        app.to_string_lossy().into_owned(),
    ]);
    tool(runner, &cmd).map(|_| ())
}

/// Zip the directory holding the `.app` with Apple's own archiver, which is
/// what preserves the signature, the permissions and the symlinks a `.app` may
/// hold.
pub fn ditto_pack(runner: &dyn Runner, dir: &Path, archive: &Path) -> Result<u64, String> {
    let _ = std::fs::remove_file(archive);
    let cmd = Cmd::new("ditto").args([
        "-c".to_owned(),
        "-k".to_owned(),
        // The directory itself is the one top-level entry an unpack produces,
        // rather than its contents scattered into the download folder.
        "--keepParent".to_owned(),
        dir.to_string_lossy().into_owned(),
        archive.to_string_lossy().into_owned(),
    ]);
    tool(runner, &cmd)?;
    std::fs::metadata(archive)
        .map(|meta| meta.len())
        .map_err(|e| format!("ditto left no {}: {e}", archive.display()))
}

/// Unpack a `.app` zip with the tool that wrote it.
pub fn ditto_unpack(runner: &dyn Runner, archive: &Path, into: &Path) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|e| format!("cannot create {}: {e}", into.display()))?;
    let cmd = Cmd::new("ditto").args([
        "-x".to_owned(),
        "-k".to_owned(),
        archive.to_string_lossy().into_owned(),
        into.to_string_lossy().into_owned(),
    ]);
    tool(runner, &cmd).map(|_| ())
}

/// Run one of Apple's tools and answer with its output.
pub fn tool(runner: &dyn Runner, cmd: &Cmd) -> Result<String, String> {
    let shown = cmd.display();
    let out = runner
        .capture(cmd)
        .map_err(|e| format!("cannot run `{shown}`: {e}"))?;
    if out.success() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "`{shown}` failed: {} {}",
            out.stderr.trim(),
            out.stdout.trim()
        ))
    }
}

/// Unpack an archive into a directory, with the crate that wrote it.
///
/// The tarball's mode field is restored here, without which the binary unpacks
/// at 0644 and the render below fails on permissions. Rendering from the
/// unpacked archive is the point: the archive is what a user is handed.
pub fn unpack(format: Format, archive: &Path, into: &Path) -> Result<(), String> {
    let file = std::fs::File::open(archive)
        .map_err(|e| format!("cannot reopen {}: {e}", archive.display()))?;
    std::fs::create_dir_all(into).map_err(|e| format!("cannot create {}: {e}", into.display()))?;
    match format {
        Format::Zip => zip::ZipArchive::new(std::io::BufReader::new(file))
            .map_err(|e| format!("{} is not a readable zip: {e}", archive.display()))?
            .extract(into)
            .map_err(|e| format!("cannot unpack {}: {e}", archive.display())),
        Format::TarGz => {
            let decoder = flate2::read::GzDecoder::new(std::io::BufReader::new(file));
            tar::Archive::new(decoder)
                .unpack(into)
                .map_err(|e| format!("cannot unpack {}: {e}", archive.display()))
        }
    }
}

#[cfg(test)]
mod tests;
