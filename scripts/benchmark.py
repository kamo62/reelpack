#!/usr/bin/env python3
"""Measure size and one-file restore time on the ReelPack demo footage."""

import argparse
import gzip
from hashlib import sha256
import lzma
import os
from pathlib import Path
import platform
import shutil
from statistics import median, median_low
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
from time import perf_counter
from zipfile import ZIP_DEFLATED, ZipFile
import zlib


ROOT = Path(__file__).resolve().parents[1]
SELECTED = "v3/media/angle-b.y4m"
FORMATS = {
    "rpk": "ReelPack v1",
    "zip": "ZIP DEFLATE level 6",
    "tar.gz": "USTAR + gzip level 6",
    "tar.xz": "USTAR + xz preset 6",
}
BSDTAR_7ZIP_ARGS = (
    "-c", "--format=7zip", "--options", "7zip:compression=lzma2,7zip:compression-level=6",
)


def files(root):
    return {
        path.relative_to(root).as_posix(): path
        for path in sorted(root.rglob("*"))
        if path.is_file()
    }


def snapshots_files(snapshots):
    return {
        f"{snapshot.name}/{relative}": path
        for snapshot in snapshots
        for relative, path in files(snapshot).items()
    }


def digests(entries):
    return {name: sha256(path.read_bytes()).hexdigest() for name, path in entries.items()}


def reelpack(binary, *args):
    subprocess.run([binary, *args], check=True, stdout=subprocess.DEVNULL)


def detect_bsdtar(work):
    probe = work / "capability-probe"
    probe.write_bytes(b"7z benchmark probe")
    for name in ("bsdtar", "tar"):
        command = shutil.which(name)
        if command is None:
            continue
        version = subprocess.run(
            [command, "--version"], capture_output=True, text=True,
        ).stdout.strip()
        if not version.startswith("bsdtar "):
            continue
        archive = work / f"capability-{name}.7z"
        result = subprocess.run(
            [command, *BSDTAR_7ZIP_ARGS, "-f", archive, "-C", work, probe.name],
            capture_output=True,
        )
        if result.returncode == 0 and archive.is_file():
            with archive.open("rb") as stream:
                if stream.read(6) == b"7z\xbc\xaf\x27\x1c":
                    return command, version
    return None, None


def pack(binary, bsdtar, kind, archive, snapshots):
    if kind == "rpk":
        reelpack(binary, "pack", archive, *snapshots)
        return
    entries = snapshots_files(snapshots)
    if kind == "7z":
        subprocess.run(
            [bsdtar, *BSDTAR_7ZIP_ARGS, "-f", archive, "-C", snapshots[0].parent, *entries],
            check=True,
        )
        with archive.open("r+b") as stream:
            os.fsync(stream.fileno())
        return
    with archive.open("xb") as stream:
        if kind == "zip":
            with ZipFile(stream, "w", compression=ZIP_DEFLATED, compresslevel=6) as output:
                for name, source in entries.items():
                    output.write(source, name)
        else:
            if kind == "tar.gz":
                codec = gzip.GzipFile(
                    filename="", mode="wb", compresslevel=6, fileobj=stream, mtime=0,
                )
            else:
                codec = lzma.LZMAFile(stream, "w", preset=6)
            with codec, tarfile.open(fileobj=codec, mode="w|", format=tarfile.USTAR_FORMAT) as output:
                for name, source in entries.items():
                    info = tarfile.TarInfo(name)
                    info.size = source.stat().st_size
                    with source.open("rb") as member:
                        output.addfile(info, member)
        stream.flush()
        os.fsync(stream.fileno())


def write_member(destination, name, stream):
    if any(part in ("", ".", "..") for part in name.split("/")):
        raise ValueError(f"unsafe archive path: {name}")
    target = destination / name
    target.parent.mkdir(parents=True, exist_ok=True)
    with stream, target.open("xb") as output:
        shutil.copyfileobj(stream, output)


def extract(binary, bsdtar, kind, archive, destination, snapshots, selected=None):
    destination.mkdir()
    if kind == "rpk":
        if selected is None:
            for snapshot in snapshots:
                reelpack(binary, "restore", archive, snapshot.name, destination / snapshot.name)
        else:
            snapshot, relative = selected.split("/", 1)
            reelpack(binary, "restore", archive, snapshot, destination / snapshot, relative)
        return
    if kind == "7z":
        args = [bsdtar, "-x", "-f", archive, "-C", destination]
        if selected is not None:
            args.extend(["-q", selected])
        subprocess.run(args, check=True)
        return
    if kind == "zip":
        with ZipFile(archive) as source:
            for name in source.namelist() if selected is None else (selected,):
                write_member(destination, name, source.open(name))
        return
    with tarfile.open(archive, "r|*") as source:
        for member in source:
            if not member.isfile():
                raise ValueError(f"unexpected tar entry: {member.name}")
            if selected is None or member.name == selected:
                write_member(destination, member.name, source.extractfile(member))
                if selected is not None:
                    return
        if selected is not None:
            raise ValueError(f"file missing in tar archive: {selected}")


def timed(operation, *args):
    start = perf_counter()
    operation(*args)
    return (perf_counter() - start) * 1000


def benchmark(binary, bsdtar, work, snapshots, repeats):
    work.mkdir()
    entries = snapshots_files(snapshots)
    expected = digests(entries)
    total_bytes = sum(path.stat().st_size for path in entries.values())
    formats = FORMATS.copy()
    if bsdtar is not None:
        formats["7z"] = "7z LZMA2 level 6 (bsdtar)"
    results = {kind: [] for kind in formats}
    kinds = list(formats)
    for repetition in range(repeats):
        # Start with a different format each round to reduce order effects.
        offset = repetition % len(kinds)
        for kind in kinds[offset:] + kinds[:offset]:
            trial = work / f"round-{repetition}-{kind}"
            trial.mkdir()
            archive = trial / f"archive.{kind}"
            selected = trial / "selected"
            full = trial / "full"
            pack_ms = timed(pack, binary, bsdtar, kind, archive, snapshots)
            extract_ms = timed(extract, binary, bsdtar, kind, archive, selected, snapshots, SELECTED)
            if digests(files(selected)) != {SELECTED: expected[SELECTED]}:
                raise RuntimeError(f"{formats[kind]} did not restore the selected file: {SELECTED}")
            extract(binary, bsdtar, kind, archive, full, snapshots)
            if digests(files(full)) != expected:
                raise RuntimeError(f"{formats[kind]} did not restore all the original paths and bytes")
            results[kind].append((archive.stat().st_size, pack_ms, extract_ms))
            shutil.rmtree(trial)
    if digests(snapshots_files(snapshots)) != expected:
        raise RuntimeError("an input snapshot changed during the benchmark")

    print(f"{work.name}: {total_bytes:,} logical bytes across {len(expected)} files ({repeats} runs)")
    print("| Format | Archive bytes | Median pack (ms) | Median extract one (ms) |")
    print("| --- | ---: | ---: | ---: |")
    for kind, samples in results.items():
        sizes, pack_times, extract_times = zip(*samples)
        print(
            f"| {formats[kind]} | {median_low(sizes):,} | "
            f"{median(pack_times):.2f} | {median(extract_times):.2f} |"
        )
    print()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--repeats", type=int, default=5)
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be at least 1")
    binary = args.binary.resolve()
    if not binary.is_file():
        parser.error(f"ReelPack binary not found: {binary}")
    print(f"{platform.platform()}, Python {platform.python_version()}, zlib {zlib.ZLIB_RUNTIME_VERSION}")
    print(f"Selected file: {SELECTED}\n", flush=True)
    with TemporaryDirectory(prefix="reelpack-benchmark-") as directory:
        work = Path(directory)
        inputs = work / "sources"
        subprocess.run([sys.executable, ROOT / "fixtures/generate.py", inputs], check=True)
        snapshots = sorted(inputs.iterdir())
        bsdtar, version = detect_bsdtar(work)
        print(f"7z baseline: {version or 'skipped (no bsdtar with 7z writing support)'}\n", flush=True)
        benchmark(binary, bsdtar, work / "Three versions", snapshots, args.repeats)
        benchmark(binary, bsdtar, work / "Single-version control", [inputs / "v3"], args.repeats)
    print(
        "All full and one-file restores matched the source paths and SHA-256 digests. "
        "Originals unchanged."
    )


if __name__ == "__main__":
    main()
