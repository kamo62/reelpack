mod archive;
mod codec;

use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use archive::{
    grow_index, invalid, valid_component, valid_path, Entry, Index, Snapshot, BLOCK_SIZE,
};

const USAGE: &str = "Usage:
  reelpack pack ARCHIVE SNAPSHOT_DIR [SNAPSHOT_DIR ...]
  reelpack inspect ARCHIVE
  reelpack restore ARCHIVE SNAPSHOT DEST [RELATIVE_PATH]";

fn main() -> ExitCode {
    match run(env::args_os().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("reelpack: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<OsString>) -> io::Result<()> {
    let command = args.first().and_then(|arg| arg.to_str());
    match (command, &args[..]) {
        (None, []) | (Some("-h" | "--help"), [_]) => {
            println!("{USAGE}");
            Ok(())
        }
        (Some("pack"), [_, archive, directories @ ..]) if !directories.is_empty() => {
            pack(Path::new(archive), directories)
        }
        (Some("inspect"), [_, archive]) => inspect(Path::new(archive)),
        (Some("restore"), [_, archive, name, dest, rest @ ..]) if rest.len() <= 1 => {
            let name = name
                .to_str()
                .ok_or_else(|| invalid("snapshot name must be UTF-8"))?;
            let selected = rest.first().map(|path| {
                path.to_str()
                    .filter(|path| valid_path(path))
                    .ok_or_else(|| invalid("selected path must be relative and UTF-8"))
            });
            restore(
                Path::new(archive),
                name,
                Path::new(dest),
                selected.transpose()?,
            )
        }
        _ => Err(io::Error::new(ErrorKind::InvalidInput, USAGE)),
    }
}

fn local_output(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| invalid("missing output name"))?;
    let parent = path
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let output = parent.canonicalize()?.join(name);
    match output.symlink_metadata() {
        Ok(_) => Err(io::Error::new(
            ErrorKind::AlreadyExists,
            format!("{} already exists", output.display()),
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(output),
        Err(error) => Err(error),
    }
}

struct PendingArchive(PathBuf);

impl PendingArchive {
    fn create(parent: &Path) -> io::Result<(Self, File)> {
        for index in 0..128 {
            let path = parent.join(format!(".reelpack-{}-{index}.tmp", std::process::id()));
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => return Ok((Self(path), file)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "could not reserve a temporary archive",
        ))
    }
}

impl Drop for PendingArchive {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn pack(output: &Path, directories: &[OsString]) -> io::Result<()> {
    let output = local_output(output)?;
    let mut names = HashSet::new();
    let mut roots = Vec::new();
    for dir in directories {
        let dir: PathBuf = Path::new(dir).components().collect();
        if !dir.symlink_metadata()?.is_dir() {
            return Err(invalid(format!(
                "snapshot must be a directory: {}",
                dir.display()
            )));
        }
        let root = dir.canonicalize()?;
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| valid_component(name) && name.len() <= usize::from(u16::MAX))
            .ok_or_else(|| invalid(format!("unsupported snapshot name: {}", dir.display())))?;
        if !names.insert(name.to_owned()) {
            return Err(invalid(format!("duplicate snapshot name: {name}")));
        }
        if output.starts_with(&root) {
            return Err(invalid(
                "archive output must be outside every snapshot directory",
            ));
        }
        roots.push((name.to_owned(), root));
    }

    let parent = output
        .parent()
        .ok_or_else(|| invalid("missing output parent"))?;
    let (pending, mut file) = PendingArchive::create(parent)?;
    archive::write_header(&mut file)?;
    let mut index = Index {
        chunks: Vec::new(),
        snapshots: Vec::new(),
    };
    let mut candidates = HashMap::new();
    let mut index_size = 8;
    let mut block = Vec::with_capacity(BLOCK_SIZE);
    for (name, root) in roots {
        grow_index(&mut index_size, 6 + name.len())?;
        let paths = snapshot_paths(&root, &mut index_size)?;
        let mut entries = Vec::new();
        for path in paths {
            let mut input = File::open(root.join(&path))?;
            let mut chunks = Vec::new();
            loop {
                block.clear();
                (&mut input)
                    .take(BLOCK_SIZE as u64)
                    .read_to_end(&mut block)?;
                if block.is_empty() {
                    break;
                }
                grow_index(&mut index_size, 4)?;
                let id = archive::put_chunk(
                    &mut file,
                    &mut index.chunks,
                    &mut candidates,
                    &mut index_size,
                    &block,
                )?;
                chunks.push(id);
            }
            entries.push(Entry { path, chunks });
        }
        index.snapshots.push(Snapshot {
            name,
            files: entries,
        });
    }
    archive::write_index(&mut file, &index, index_size)?;
    file.sync_all()?;
    drop(file);
    // A hard link on the same filesystem publishes only a completed archive and refuses replacement.
    fs::hard_link(&pending.0, &output)?;
    println!("Packed {}", output.display());
    Ok(())
}

fn snapshot_paths(root: &Path, index_size: &mut usize) -> io::Result<Vec<String>> {
    let mut dirs = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let full = entry.path();
            let relative = full
                .strip_prefix(root)
                .map_err(|_| invalid("entry is outside snapshot"))?;
            let mut parts = Vec::new();
            for part in relative {
                let name = part
                    .to_str()
                    .filter(|name| valid_component(name))
                    .ok_or_else(|| {
                        invalid(format!("unsupported path in snapshot: {}", full.display()))
                    })?;
                parts.push(name);
            }
            let path = parts.join("/");
            if !valid_path(&path) {
                return Err(invalid(format!(
                    "unsupported path in snapshot: {}",
                    full.display()
                )));
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                dirs.push(full);
            } else if kind.is_file() {
                grow_index(index_size, 6 + path.len())?;
                files.push(path);
            } else {
                return Err(invalid(format!(
                    "unsupported entry in snapshot: {}",
                    full.display()
                )));
            }
        }
    }
    files.sort_unstable();
    Ok(files)
}

fn inspect(path: &Path) -> io::Result<()> {
    let (archive, index) = archive::open(path)?;
    let files = index.snapshots.iter().flat_map(|s| &s.files);
    let file_count = files.clone().count();
    let references = files.flat_map(|f| &f.chunks);
    let reference_count = references.clone().count();
    let logical_bytes: u64 = references
        .map(|&id| u64::from(index.chunks[id as usize].raw_len))
        .sum();
    let unique_raw_bytes: u64 = index
        .chunks
        .iter()
        .map(|chunk| u64::from(chunk.raw_len))
        .sum();
    let encoded_bytes: u64 = index
        .chunks
        .iter()
        .map(|chunk| u64::from(chunk.encoded_len))
        .sum();

    println!("Snapshots: {}", index.snapshots.len());
    println!("Files: {file_count}");
    println!("Chunk references: {reference_count}");
    println!("Unique chunks: {}", index.chunks.len());
    println!("Logical bytes: {logical_bytes}");
    println!("Unique raw bytes: {unique_raw_bytes}");
    println!("Encoded payload bytes: {encoded_bytes}");
    println!("Archive bytes: {}", archive.metadata()?.len());
    for snapshot in &index.snapshots {
        println!(
            "Snapshot: {} ({} files)",
            snapshot.name,
            snapshot.files.len()
        );
    }
    Ok(())
}

fn restore(path: &Path, name: &str, destination: &Path, selected: Option<&str>) -> io::Result<()> {
    let (mut archive_file, index) = archive::open(path)?;
    let snapshot = index
        .snapshots
        .iter()
        .find(|snapshot| snapshot.name == name)
        .ok_or_else(|| invalid(format!("snapshot not found: {name}")))?;
    let files = match selected {
        Some(path) => {
            let position = snapshot
                .files
                .binary_search_by(|entry| entry.path.as_str().cmp(path))
                .map_err(|_| invalid(format!("file not found in snapshot {name}: {path}")))?;
            std::slice::from_ref(&snapshot.files[position])
        }
        None => snapshot.files.as_slice(),
    };

    let destination = local_output(destination)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&destination)?;
    if let Err(error) = restore_files(&mut archive_file, &index, files, &destination) {
        if let Err(cleanup) = fs::remove_dir_all(&destination) {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "{error}; could not remove {}: {cleanup}",
                    destination.display()
                ),
            ));
        }
        return Err(error);
    }
    println!(
        "Restored {} file(s) to {}",
        files.len(),
        destination.display()
    );
    Ok(())
}

fn restore_files(
    archive_file: &mut File,
    index: &Index,
    files: &[Entry],
    destination: &Path,
) -> io::Result<()> {
    for entry in files {
        let path = destination.join(&entry.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output = OpenOptions::new().create_new(true).write(true).open(path)?;
        for &id in &entry.chunks {
            let raw = archive::read_chunk(archive_file, index.chunks[id as usize])?;
            output.write_all(&raw)?;
        }
        output.flush()?;
    }
    Ok(())
}
