use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::codec;

const HEADER: &[u8; 8] = b"REELPK1\0";
const FOOTER: &[u8; 8] = b"RPKIDX1\0";
const FOOTER_LEN: u64 = 24;
const MAX_INDEX_SIZE: usize = 64 * 1024 * 1024;
pub const BLOCK_SIZE: usize = 32 * 1024;
pub const CHUNK_INDEX_BYTES: usize = 16;

pub fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message.into())
}

pub fn valid_component(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

pub fn valid_path(path: &str) -> bool {
    path.len() <= usize::from(u16::MAX) && path.split('/').all(valid_component)
}

#[derive(Clone, Copy)]
pub struct Chunk {
    offset: u64,
    pub raw_len: u32,
    pub encoded_len: u32,
    checksum: u64,
}

pub struct Entry {
    pub path: String,
    pub chunks: Vec<u32>,
}

pub struct Snapshot {
    pub name: String,
    pub files: Vec<Entry>,
}

pub struct Index {
    pub chunks: Vec<Chunk>,
    pub snapshots: Vec<Snapshot>,
}

pub fn grow_index(index_size: &mut usize, bytes: usize) -> io::Result<()> {
    *index_size += bytes;
    if *index_size > MAX_INDEX_SIZE {
        return Err(invalid("the archive index exceeds 64 MiB"));
    }
    Ok(())
}

pub fn write_header(file: &mut File) -> io::Result<()> {
    file.write_all(HEADER)
}

pub fn put_chunk(
    file: &mut File,
    chunks: &mut Vec<Chunk>,
    candidates: &mut HashMap<u64, Vec<u32>>,
    index_size: &mut usize,
    raw: &[u8],
) -> io::Result<u32> {
    let checksum = codec::checksum(raw);
    let matches = candidates.entry(checksum).or_default();
    for &id in matches.iter() {
        let existing = chunks[id as usize];
        if existing.raw_len as usize == raw.len() && read_chunk(file, existing)? == raw {
            return Ok(id);
        }
    }
    grow_index(index_size, CHUNK_INDEX_BYTES)?;
    let encoded = codec::encode(raw);
    let payload = encoded.as_deref().unwrap_or(raw);
    let offset = file.seek(SeekFrom::End(0))?;
    file.write_all(payload)?;
    let id = chunks.len() as u32;
    chunks.push(Chunk {
        offset,
        raw_len: raw.len() as u32,
        encoded_len: payload.len() as u32,
        checksum,
    });
    matches.push(id);
    Ok(id)
}

pub fn read_chunk(file: &mut File, chunk: Chunk) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(chunk.offset))?;
    let mut payload = vec![0; chunk.encoded_len as usize];
    file.read_exact(&mut payload)?;
    let data = if chunk.encoded_len == chunk.raw_len {
        payload
    } else {
        codec::decode(&payload, chunk.raw_len as usize)?
    };
    if codec::checksum(&data) != chunk.checksum {
        return Err(invalid("archive chunk checksum mismatch"));
    }
    Ok(data)
}

pub fn open(path: &Path) -> io::Result<(File, Index)> {
    if !path.symlink_metadata()?.is_file() {
        return Err(invalid(format!(
            "archive must be a regular file: {}",
            path.display()
        )));
    }
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut header = [0; HEADER.len()];
    file.read_exact(&mut header)?;
    if &header != HEADER || len < HEADER.len() as u64 + FOOTER_LEN {
        return Err(invalid("invalid ReelPack header or truncated archive"));
    }
    let footer_offset = len - FOOTER_LEN;
    file.seek(SeekFrom::Start(footer_offset))?;
    let mut footer = [0; FOOTER_LEN as usize];
    file.read_exact(&mut footer)?;
    let mut fields = &footer[..];
    let index_offset = u64::from_le_bytes(take(&mut fields)?);
    let expected_checksum = u64::from_le_bytes(take(&mut fields)?);
    if fields != FOOTER || !(HEADER.len() as u64..=footer_offset).contains(&index_offset) {
        return Err(invalid("invalid ReelPack footer or index offset"));
    }
    let index_len = footer_offset - index_offset;
    if index_len > MAX_INDEX_SIZE as u64 {
        return Err(invalid("the archive index exceeds 64 MiB"));
    }
    file.seek(SeekFrom::Start(index_offset))?;
    let mut index_bytes = vec![0; index_len as usize];
    file.read_exact(&mut index_bytes)?;
    if codec::checksum(&index_bytes) != expected_checksum {
        return Err(invalid("archive index checksum mismatch"));
    }
    let index = read_index(&index_bytes, index_offset)?;
    Ok((file, index))
}

pub fn write_index(file: &mut File, index: &Index, index_size: usize) -> io::Result<()> {
    let mut bytes = Vec::with_capacity(index_size);
    write_count(&mut bytes, index.chunks.len());
    for chunk in &index.chunks {
        bytes.extend(chunk.raw_len.to_le_bytes());
        bytes.extend(chunk.encoded_len.to_le_bytes());
        bytes.extend(chunk.checksum.to_le_bytes());
    }
    write_count(&mut bytes, index.snapshots.len());
    for snapshot in &index.snapshots {
        write_string(&mut bytes, &snapshot.name);
        write_count(&mut bytes, snapshot.files.len());
        for file in &snapshot.files {
            write_string(&mut bytes, &file.path);
            write_count(&mut bytes, file.chunks.len());
            for id in &file.chunks {
                bytes.extend(id.to_le_bytes());
            }
        }
    }
    debug_assert_eq!(bytes.len(), index_size);
    let index_offset = file.seek(SeekFrom::End(0))?;
    file.write_all(&bytes)?;
    file.write_all(&index_offset.to_le_bytes())?;
    file.write_all(&codec::checksum(&bytes).to_le_bytes())?;
    file.write_all(FOOTER)
}

fn write_count(bytes: &mut Vec<u8>, count: usize) {
    bytes.extend((count as u32).to_le_bytes());
}

fn write_string(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend((value.len() as u16).to_le_bytes());
    bytes.extend(value.as_bytes());
}

fn take<const N: usize>(bytes: &mut &[u8]) -> io::Result<[u8; N]> {
    if bytes.len() < N {
        return Err(invalid("truncated archive index"));
    }
    let mut number = [0; N];
    number.copy_from_slice(&bytes[..N]);
    *bytes = &bytes[N..];
    Ok(number)
}

fn read_count(bytes: &mut &[u8], min_size: usize) -> io::Result<usize> {
    let count = u32::from_le_bytes(take(bytes)?) as usize;
    if count > bytes.len() / min_size {
        return Err(invalid("archive index count exceeds remaining bytes"));
    }
    Ok(count)
}

fn read_string(bytes: &mut &[u8]) -> io::Result<String> {
    let len = u16::from_le_bytes(take(bytes)?) as usize;
    if len > bytes.len() {
        return Err(invalid("truncated path or snapshot name"));
    }
    let (encoded, remaining) = bytes.split_at(len);
    *bytes = remaining;
    let value = std::str::from_utf8(encoded).map_err(|_| invalid("archive path is not UTF-8"))?;
    Ok(value.to_owned())
}

fn read_index(mut bytes: &[u8], index_offset: u64) -> io::Result<Index> {
    let chunk_count = read_count(&mut bytes, CHUNK_INDEX_BYTES)?;
    let mut chunks = Vec::new();
    let mut offset = HEADER.len() as u64;
    for _ in 0..chunk_count {
        let raw_len = u32::from_le_bytes(take(&mut bytes)?);
        let encoded_len = u32::from_le_bytes(take(&mut bytes)?);
        let checksum = u64::from_le_bytes(take(&mut bytes)?);
        if raw_len == 0
            || raw_len as usize > BLOCK_SIZE
            || encoded_len == 0
            || encoded_len > raw_len
            || (encoded_len < raw_len && encoded_len % 2 != 0)
            || u64::from(encoded_len) > index_offset - offset
        {
            return Err(invalid("invalid archive chunk lengths"));
        }
        chunks.push(Chunk {
            offset,
            raw_len,
            encoded_len,
            checksum,
        });
        offset += u64::from(encoded_len);
    }
    if offset != index_offset {
        return Err(invalid("chunk payloads do not fill the archive body"));
    }

    let snapshot_count = read_count(&mut bytes, 7)?;
    if snapshot_count == 0 {
        return Err(invalid("archive has no snapshots"));
    }
    let mut snapshots = Vec::new();
    let mut names = HashSet::new();
    for _ in 0..snapshot_count {
        let name = read_string(&mut bytes)?;
        if !valid_component(&name) || !names.insert(name.clone()) {
            return Err(invalid("invalid or duplicate snapshot name"));
        }
        snapshots.push(Snapshot {
            name,
            files: read_files(&mut bytes, &chunks)?,
        });
    }
    if !bytes.is_empty() {
        return Err(invalid("unexpected data after archive index"));
    }
    Ok(Index { chunks, snapshots })
}

fn read_files(bytes: &mut &[u8], chunks: &[Chunk]) -> io::Result<Vec<Entry>> {
    let file_count = read_count(bytes, 7)?;
    let mut files: Vec<Entry> = Vec::new();
    for _ in 0..file_count {
        let path = read_string(bytes)?;
        if !valid_path(&path) || files.last().is_some_and(|f| f.path >= path) {
            return Err(invalid("invalid, duplicate or unsorted archive file path"));
        }
        for (prefix_len, _) in path.match_indices('/') {
            if files
                .binary_search_by(|f| f.path.as_str().cmp(&path[..prefix_len]))
                .is_ok()
            {
                return Err(invalid("an archive file path is also used as a directory"));
            }
        }
        let block_count = read_count(bytes, 4)?;
        let mut ids = Vec::new();
        for index in 0..block_count {
            let id = u32::from_le_bytes(take(bytes)?);
            let chunk = chunks
                .get(id as usize)
                .ok_or_else(|| invalid("archive chunk ID out of range"))?;
            if index + 1 < block_count && chunk.raw_len as usize != BLOCK_SIZE {
                return Err(invalid("short archive chunk precedes the end of a file"));
            }
            ids.push(id);
        }
        files.push(Entry { path, chunks: ids });
    }
    Ok(files)
}
