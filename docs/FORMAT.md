# ReelPack file format v1

A ReelPack file stores the regular files in one or more snapshots. A snapshot is a named directory tree with each file represented by an ordered list of block IDs. Identical blocks across file paths and snapshots share one payload. The writer uses a checksum to find possible matches and compares the underlying bytes before sharing a block.

## Layout

All integer fields are unsigned and little-endian. Blocks and index entries are zero-based. Strings are UTF-8 bytes preceded by a `u16` byte length, with no terminator.

| Section | Contents |
| --- | --- |
| Header | The eight bytes `REELPK1\0`. |
| Payload | Each unique block's stored bytes, concatenated in first-use order. |
| Index | Chunk records followed by snapshot records. |
| Footer | `u64` index offset from the first file byte, `u64` index checksum, and eight bytes `RPKIDX1\0`. |

The index starts with a `u32` chunk count. Each chunk record is a `u32` raw length, a `u32` encoded length and a `u64` checksum of the decoded bytes. Payload offsets follow from the encoded lengths and the eight-byte header. The original block length is at most 32 KiB.

A `u32` snapshot count follows the chunk records. Each snapshot has an ID string and a `u32` file count. Each file record has a relative path string, a `u32` block-reference count and that many `u32` IDs in file order. Empty files have zero references. Snapshot IDs and file paths are represented separately. The same path can refer to different content in different snapshots.

## Block encoding and integrity

A block with equal encoded and raw lengths is stored verbatim. Otherwise the encoding is a list of two-byte pairs `(run length, byte value)`. Each run length is 1 through 255. Repeat the byte for that many positions and require the result to match the declared raw length. The writer uses this encoding only when the result is smaller than the original block.

The block and index checksums use 64-bit FNV-1a. Start at `14695981039346656037`. For each byte, XOR it into the current value and multiply by `1099511628211` modulo 2⁶⁴. The index checksum covers the exact index bytes. These checks detect accidental corruption. Matching block checksums alone are insufficient to deduplicate data.

The final footer locates the index. To restore a single file, read that file's reference list, seek straight to its blocks, decode them and check their contents. Each block can be read independently. The index is capped at 64 MiB.

## Scope

This format is specific to ReelPack. It records regular file contents and relative paths. Empty directories, timestamps, permissions, links and filesystem-specific metadata have no representation. Fixed-size chunking keeps the first format simple, but shifting bytes can change chunk boundaries and reduce reuse. The pack command preserves inputs, so the source and new archive both need space during this MVP workflow.
