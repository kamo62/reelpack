#!/usr/bin/env python3
"""Verify a full restore, a selective restore and the archive size of the demo."""

import argparse
from hashlib import sha256
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile


ROOT = Path(__file__).resolve().parents[1]


def manifest(root):
    return {
        path.relative_to(root).as_posix(): sha256(path.read_bytes()).hexdigest()
        for path in sorted(root.rglob("*"))
        if path.is_file()
    }


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def verify(binary, work):
    inputs = work / "snapshots"
    subprocess.run(
        [sys.executable, ROOT / "fixtures/generate.py", inputs], check=True,
    )
    snapshots = sorted(inputs.iterdir())
    before = {snapshot.name: manifest(snapshot) for snapshot in snapshots}
    preview = "renders/teaser.y4m"
    require(
        before["v3"][preview] == sha256((ROOT / "fixtures/teaser.y4m").read_bytes()).hexdigest(),
        "the checked-in preview differs from the generated video",
    )
    require(
        before["v1"]["media/arrival.y4m"] == before["v2"]["media/scene-01.y4m"],
        "the rename fixture should retain identical bytes",
    )
    require(
        before["v1"]["media/angle-b.y4m"] != before["v2"]["media/angle-b.y4m"],
        "the revised camera fixture should have a changed frame",
    )

    def reelpack(*args):
        subprocess.run([binary, *args], check=True)

    archive = work / "production.rpk"
    reelpack("pack", archive, *snapshots)
    reelpack("inspect", archive)
    repeated = work / "repeated.rpk"
    reelpack("pack", repeated, *snapshots)
    require(archive.read_bytes() == repeated.read_bytes(), "identical inputs produced different archives")

    for snapshot in snapshots:
        destination = work / ("restored-" + snapshot.name)
        reelpack("restore", archive, snapshot.name, destination)
        require(manifest(destination) == before[snapshot.name], "full restore differs for " + snapshot.name)
    selected = work / "selected"
    reelpack("restore", archive, "v3", selected, preview)
    require(manifest(selected) == {preview: before["v3"][preview]}, "selective restore differs")

    # The first payload byte belongs to v1's audio cue. The teaser uses other chunks.
    damaged = work / "damaged.rpk"
    corrupt_bytes = bytearray(archive.read_bytes())
    require(corrupt_bytes[:8] == b"REELPK1\0", "unexpected archive header")
    corrupt_bytes[8] ^= 1
    damaged.write_bytes(corrupt_bytes)
    independent = work / "from-damaged"
    reelpack("restore", damaged, "v3", independent, preview)
    require(manifest(independent) == manifest(selected), "selective restore read an unrelated chunk")
    failed_destination = work / "damaged-restore"
    failure = subprocess.run(
        [binary, "restore", damaged, "v1", failed_destination],
        capture_output=True,
        check=False,
    )
    require(failure.returncode != 0, "full restore accepted a damaged payload")
    require(not failed_destination.exists(), "failed restore left a partial destination")

    comparison = work / "production.zip"
    with ZipFile(comparison, "x", compression=ZIP_DEFLATED, compresslevel=6) as output:
        for snapshot in snapshots:
            for relative in before[snapshot.name]:
                output.write(snapshot / relative, f"{snapshot.name}/{relative}")
    with ZipFile(comparison) as reference:
        for snapshot in snapshots:
            for relative, digest in before[snapshot.name].items():
                data = reference.read(f"{snapshot.name}/{relative}")
                require(sha256(data).hexdigest() == digest, "ZIP baseline differs")

    size = archive.stat().st_size
    baseline = comparison.stat().st_size
    require(size < baseline, "the demo archive is larger than the ZIP baseline")
    for snapshot in snapshots:
        require(manifest(snapshot) == before[snapshot.name], "an input snapshot changed")
    print(f"Final archive: {size:,} bytes. ZIP baseline: {baseline:,} bytes.")
    print(f"Size reduction on this fixture: {100 * (1 - size / baseline):.1f}%.")
    print("Determinism, all restores, selective damage isolation, and input preservation passed.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory(prefix="reelpack-verify-") as directory:
        verify(args.binary.resolve(), Path(directory))
