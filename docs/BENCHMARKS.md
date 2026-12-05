# ReelPack archive benchmark

The benchmark packs the same generated Salt Flats project with each format. It reports final file size and the median time to pack or restore one clip. After each timed trial it restores the complete archive and checks every relative path and SHA-256 digest. The selected restore must contain only the requested clip and match its original digest. The script also checks that the input files still match their original paths and digests.

## Run it offline

Use Cargo and Python 3.10 or newer. Run these from the repository root.

```sh
cargo build --release --locked --offline
python3 scripts/benchmark.py target/release/reelpack --repeats 5
```

The script creates footage, archives and restores in a temporary directory and removes them as it runs. Use `--repeats 1` for a quick round-trip smoke check. The 7z row is optional. The script looks for `bsdtar` or a `tar` command that identifies as `bsdtar` and checks that it can write a 7z archive with the benchmark settings. The remaining formats use Python's standard library and work without that command.

## Measured results

Apple M1 Pro, macOS arm64, Rust 1.96.0 release build and Python 3.15.2 with zlib 1.2.12 and liblzma 5.8.4. The 7z row uses bsdtar 3.5.3 with libarchive 3.7.4 and liblzma 5.4.3, a separate implementation from the 7-Zip CLI. Times are wall-clock medians of five runs in milliseconds. Every restore requested `v3/media/angle-b.y4m`, a 884,923-byte clip.

### Three versions

The 13 files contain 6,712,877 logical bytes. The three versions include a renamed camera master, a one-frame graphic change in another master, a shared audio cue and a teaser added to the last edit.

| Format | Archive bytes | Median pack (ms) | Median extract one (ms) |
| --- | ---: | ---: | ---: |
| ReelPack v1 | 1,393,471 | 35.06 | 7.23 |
| ZIP DEFLATE level 6 | 1,605,684 | 53.06 | 1.87 |
| USTAR + gzip level 6 | 1,605,799 | 54.73 | 7.37 |
| USTAR + xz preset 6 | 532,516 | 293.20 | 33.17 |
| 7z LZMA2 level 6 (bsdtar) | 532,551 | 345.15 | 36.21 |

### Single-version control

The five files in `v3` contain 2,256,109 logical bytes. This removes the opportunity to reuse unchanged chunks between versions and keeps the selected clip the same.

| Format | Archive bytes | Median pack (ms) | Median extract one (ms) |
| --- | ---: | ---: | ---: |
| ReelPack v1 | 1,377,902 | 20.34 | 7.93 |
| ZIP DEFLATE level 6 | 539,417 | 19.09 | 1.92 |
| USTAR + gzip level 6 | 539,457 | 19.67 | 1.84 |
| USTAR + xz preset 6 | 531,772 | 168.64 | 12.81 |
| 7z LZMA2 level 6 (bsdtar) | 531,825 | 181.66 | 19.48 |

ReelPack's three-version archive was 212,213 bytes (13.2%) smaller than ZIP, with a faster pack and slower one-clip restore on this run. For one version, ZIP's archive was 838,485 bytes smaller than ReelPack's. Tar.xz and 7z produced the smallest archives for both corpora and took the longest to pack. The footage is small, synthetic and uncompressed, with large flat-colour regions and deliberate reuse across versions. Results on camera originals encoded with modern video codecs remain to be measured.

## What the timing covers

- Each pack includes file discovery, writing, closing and syncing the archive file with `fsync` or Rust's `sync_all`. ReelPack also includes its temporary file and hard-link publication. The benchmark does not measure parent-directory sync or guarantee persistence after power loss.
- Each timed extraction writes one clip to a new local directory. ZIP opens the selected member by name. Tar readers scan the compressed stream up to that member and stop after writing it. ReelPack looks up the selected chunk references and validates the decoded chunks. For 7z, bsdtar receives the selected member name and `-q` to stop after the first match.
- ReelPack and bsdtar timings include process startup. Python's ZIP and tar timings call the standard library in the already running process. Each extraction follows the corresponding pack, so the archive can still be in the OS cache. Format order rotates between runs.
- Fixture generation, hashing and the full round-trip checks are outside the timed sections. The size column reports the median final archive length, using the lower middle result for an even number of runs. The 7z file size can vary slightly with file metadata. Peak disk allocation, restore after a cold cache, and scaling to longer footage are separate measurements.
