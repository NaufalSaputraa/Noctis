#!/usr/bin/env python3
"""Generate a SHA-256 verified community `registry.json` from a folder of `.petpack` files.

Usage:
    python scripts/generate_registry.py \
        --packs-dir assets/packs \
        --base-url https://raw.githubusercontent.com/NaufalSaputraa/noctis-packs/main/packs \
        --out registry.json
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import zipfile
from pathlib import Path
from typing import Any, Dict, List

if sys.version_info >= (3, 11):
    import tomllib
else:
    raise SystemExit("Python 3.11+ is required (stdlib tomllib)")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def inspect_petpack(path: Path, base_url: str, default_tags: List[str]) -> Dict[str, Any]:
    with zipfile.ZipFile(path, "r") as zf:
        raw = zf.read("manifest.toml")
    data = tomllib.loads(raw.decode("utf-8"))
    pack = data.get("pack", {})
    canvas = data.get("canvas", {})
    states = data.get("states", {})

    unique_bodies = {
        s.get("body")
        for s in states.values()
        if isinstance(s, dict) and s.get("body")
    }
    url = f"{base_url.rstrip('/')}/{path.name}"
    if not url.startswith("https://"):
        raise ValueError(f"download_url must use https:// (got {url})")

    return {
        "id": pack.get("id", path.stem),
        "name": pack.get("name", path.stem),
        "author": pack.get("author", "Community"),
        "version": pack.get("version", "1.0.0"),
        "description": pack.get("description", ""),
        "accent_hex": canvas.get("rim_outline_color", "#6366F1"),
        "tags": default_tags,
        "pose_count": len(unique_bodies) or len(states),
        "size_kb": max(1, round(path.stat().st_size / 1024)),
        "download_url": url,
        "sha256": sha256_file(path),
    }


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate Noctis community registry.json")
    parser.add_argument("--packs-dir", required=True, type=Path, help="Folder containing .petpack files")
    parser.add_argument("--base-url", required=True, help="HTTPS base URL where .petpack files are hosted")
    parser.add_argument("--out", default=Path("registry.json"), type=Path, help="Output JSON path")
    parser.add_argument("--tags", default="", help="Comma-separated default tags (e.g. Cute,Shimeji)")
    args = parser.parse_args()

    default_tags = [t.strip() for t in args.tags.split(",") if t.strip()]
    entries: List[Dict[str, Any]] = []
    for path in sorted(args.packs_dir.glob("*.petpack")):
        entries.append(inspect_petpack(path, args.base_url, default_tags))

    registry = {"schema_version": 1, "packs": entries}
    args.out.write_text(json.dumps(registry, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"[OK] Wrote {args.out} with {len(entries)} pack(s)")


if __name__ == "__main__":
    main()
