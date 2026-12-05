#!/usr/bin/env python3
"""Generate three original versions of a simulated video project."""

import argparse
from pathlib import Path
from random import Random
import struct
import wave

FPS = 12


def video(width, height, frames, seed, revised=False):
    header = f"YUV4MPEG2 W{width} H{height} F{FPS}:1 Ip A1:1 C420jpeg\n"
    yield header.encode("ascii")
    rng = Random(seed)
    for frame in range(frames):
        pixels = bytearray()
        ridge = height // 2 + seed % 7
        for row in range(height):
            if row < ridge:
                pixels.extend(bytes([150 + row // 8]) * width)
            else:
                texture = rng.randbytes(width)
                pixels.extend(44 + (byte & 63) + row // 10 for byte in texture)

        # Draw a moving marker and a graphic added to just one frame in the revision.
        size = max(4, width // 13)
        left = width // 8 + frame * (width - width // 3) // frames
        top = ridge - size // 2
        for row in range(top, top + size):
            offset = row * width + left
            pixels[offset:offset + size] = bytes([224]) * size
        if revised and frame == frames // 2:
            for row in range(10, 20):
                offset = row * width + width // 5
                pixels[offset:offset + width // 2] = bytes([42]) * (width // 2)

        chroma_size = width * height // 4
        yield b"FRAME\n"
        yield pixels
        yield bytes([151 - seed % 11]) * chroma_size
        yield bytes([112 + seed % 9]) * chroma_size


def write_video(path, width, height, frames, seed, revised=False):
    with path.open("xb") as stream:
        for part in video(width, height, frames, seed, revised):
            stream.write(part)


def write_cue(path):
    sample_rate = 8000
    samples = []
    for index in range(sample_rate):
        phase = index % 80
        sample = (min(phase, 80 - phase) - 20) * 180
        samples.append(sample if 800 <= index < 3200 else 0)
    with wave.open(str(path), "wb") as stream:
        stream.setparams((1, 2, sample_rate, 0, "NONE", "not compressed"))
        stream.writeframes(struct.pack(f"<{len(samples)}h", *samples))


def generate(root):
    root.mkdir(parents=True)
    for number in range(1, 4):
        snapshot = root / f"v{number}"
        for folder in ("media", "audio", "edit"):
            (snapshot / folder).mkdir(parents=True)
        arrival = "arrival.y4m" if number == 1 else "scene-01.y4m"
        write_video(snapshot / "media" / arrival, 192, 128, 36, 131)
        write_video(snapshot / "media" / "angle-b.y4m", 192, 128, 24, 207, revised=number >= 2)
        write_cue(snapshot / "audio" / "cue.wav")
        (snapshot / "edit" / "cut.txt").write_text(
            f"Salt Flats test shoot\nEdit {number}\nCamera A and B at {FPS} fps\n",
            encoding="utf-8",
            newline="\n",
        )
        if number == 3:
            (snapshot / "renders").mkdir()
            write_video(snapshot / "renders" / "teaser.y4m", 64, 48, 6, 347)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="new directory for v1, v2 and v3")
    generate(parser.parse_args().destination)
