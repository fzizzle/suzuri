#!/usr/bin/env python3
"""Joins recorded double_stroke_film frames with a quiet key-caption band into an H.264 MP4."""

import json
import shutil
import subprocess
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont


def find_font(pattern: str, size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    try:
        out = subprocess.check_output(
            ["fc-match", "-f", "%{file}", pattern], text=True, stderr=subprocess.DEVNULL
        ).strip()
        if out and Path(out).is_file():
            return ImageFont.truetype(out, size)
    except Exception:
        pass
    return ImageFont.load_default()


def caption_at(captions: list[dict], frame: int) -> tuple[str, str]:
    for cap in captions:
        if cap["start_frame"] <= frame < cap["end_frame"]:
            return cap["key"], cap["words"]
    return "", ""


def split_slices(segments: list[dict], captions: list[dict]) -> list[tuple[str, str, str, int]]:
    boundaries = sorted(
        {
            b
            for cap in captions
            for b in (cap["start_frame"], cap["end_frame"])
        }
    )
    slices: list[tuple[str, str, str, int]] = []
    for seg in segments:
        start = seg["start_frame"]
        end = start + seg["frames"]
        cuts = [start] + [b for b in boundaries if start < b < end] + [end]
        for a, b in zip(cuts, cuts[1:]):
            key, words = caption_at(captions, a)
            slices.append((seg["file"], key, words, b - a))
    return slices


def render_frame(
    src_path: Path,
    dst_path: Path,
    key: str,
    words: str,
    band_h: int,
    paper: tuple[int, int, int],
    ink: tuple[int, int, int],
    muted: tuple[int, int, int],
    hairline: tuple[int, int, int],
    font_key: ImageFont.ImageFont,
    font_words: ImageFont.ImageFont,
    hairline_h: int,
) -> None:
    with Image.open(src_path) as raw:
        img = raw.convert("RGB")
        w, h = img.size
        canvas = Image.new("RGB", (w, h + band_h), paper)
        canvas.paste(img, (0, 0))
    draw = ImageDraw.Draw(canvas)
    draw.rectangle([0, h, w - 1, h + hairline_h - 1], fill=hairline)
    if key or words:
        suffix = f": {words}" if key and words else words
        key_box = draw.textbbox((0, 0), key, font=font_key) if key else (0, 0, 0, 0)
        suf_box = draw.textbbox((0, 0), suffix, font=font_words) if suffix else (0, 0, 0, 0)
        key_w = key_box[2] - key_box[0]
        suf_w = suf_box[2] - suf_box[0]
        total_w = key_w + suf_w
        x = (w - total_w) // 2
        y = h + band_h // 2
        if key:
            draw.text((x, y), key, fill=ink, font=font_key, anchor="lm")
        if suffix:
            draw.text((x + key_w, y), suffix, fill=muted, font=font_words, anchor="lm")
    canvas.save(dst_path)


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit(f"usage: {Path(sys.argv[0]).name} FRAMES_DIR OUTPUT_MP4")
    frames_dir = Path(sys.argv[1]).resolve()
    output_mp4 = Path(sys.argv[2]).resolve()
    manifest = json.loads((frames_dir / "manifest.json").read_text())

    fps = int(manifest["fps"])
    total_frames = int(manifest["total_frames"])
    scale = float(manifest.get("scale_factor", 1.0))
    band_h = max(32, int(round(48 * scale)))
    if (int(manifest["height"]) + band_h) % 2 != 0:
        band_h += 1
    hairline_h = max(1, int(round(scale * 0.5)))
    font_size = max(12, int(round(15 * scale)))
    font_key = find_font("Inter:style=Medium", font_size)
    font_words = find_font("Inter:style=Regular", font_size)

    paper = tuple(manifest["paper_rgb"])
    ink = tuple(manifest["ink_rgb"])
    muted = tuple(manifest["muted_rgb"])
    hairline = tuple(manifest["hairline_rgb"])

    work_dir = frames_dir / "_joined"
    if work_dir.exists():
        shutil.rmtree(work_dir)
    seq_dir = work_dir / "seq"
    seq_dir.mkdir(parents=True)
    try:
        cache: dict[tuple[str, str, str], Path] = {}
        frame_no = 0
        for rel_file, key, words, count in split_slices(
            manifest["segments"], manifest["captions"]
        ):
            cache_key = (rel_file, key, words)
            if cache_key not in cache:
                out_png = work_dir / f"c{len(cache) + 1:05d}.png"
                render_frame(
                    frames_dir / rel_file,
                    out_png,
                    key,
                    words,
                    band_h,
                    paper,
                    ink,
                    muted,
                    hairline,
                    font_key,
                    font_words,
                    hairline_h,
                )
                cache[cache_key] = out_png
            img_path = cache[cache_key]
            for _ in range(count):
                frame_no += 1
                (seq_dir / f"{frame_no:06d}.png").symlink_to(img_path)
        if frame_no != total_frames:
            raise RuntimeError(f"slice frame sum {frame_no} != total_frames {total_frames}")

        output_mp4.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [
                "ffmpeg",
                "-y",
                "-loglevel",
                "error",
                "-framerate",
                str(fps),
                "-i",
                str(seq_dir / "%06d.png"),
                "-c:v",
                "libx264",
                "-profile:v",
                "high",
                "-pix_fmt",
                "yuv420p",
                "-crf",
                "16",
                "-preset",
                "medium",
                "-movflags",
                "+faststart",
                str(output_mp4),
            ],
            check=True,
        )
    finally:
        shutil.rmtree(work_dir, ignore_errors=True)

    probe = subprocess.check_output(
        [
            "ffprobe",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height,r_frame_rate,nb_frames,duration",
            "-of",
            "default=noprint_wrappers=1",
            str(output_mp4),
        ],
        text=True,
    ).strip()
    print(f"wrote {output_mp4} ({len(cache)} unique composited frames)\n{probe}")


if __name__ == "__main__":
    main()
