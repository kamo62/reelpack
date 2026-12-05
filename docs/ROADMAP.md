# Roadmap

## Working MVP

- Archive multiple immutable folder snapshots and share identical 32 KiB blocks across them.
- Encode runs inside a unique block when the encoded form is strictly smaller.
- Keep a seekable index, validate each block as it is read and restore either one path or an entire snapshot.
- Generate original footage locally and compare complete round trips against the source bytes.

## A project archive for finished productions

1. **Improve compression and reuse.** Add content-defined boundaries so inserting a few bytes near the beginning of a source only changes the nearby chunks. Compare it with the fixed-size baseline on small trims, shifted takes, already-compressed footage, and generated incompressible input. Track logical bytes, archive bytes, packing time and single-clip restore time.
2. **Choose how to group chunks.** Test different compression options on each class of asset. Put a cap on how much unrelated data the decoder must read to restore one clip. Compare the same corpus with a single 7z archive and a standard ZIP.
3. **Pack within a space budget.** Estimate headroom before writing and build a resumable journal. Add an explicit move mode only after validating restart recovery on a constrained temporary volume. After every injected termination, each original must still exist or be independently recoverable and verified from the archive. Measure peak allocated bytes. Test process restart and power-loss behaviour separately.
4. **Share one edit.** Export a snapshot as an ordinary ZIP. Verify it with an independent reader and check each restored path, size and content hash against that snapshot.
