#!/usr/bin/env python3
"""Fetch and verify the current CALC_ID's public-<calc>.msp pack for CI releases.

Usage:
  python3 packaging/fetch_public.py --out-dir artifacts
  python3 packaging/fetch_public.py --out-dir . --upload-tag v2.0.0
"""

import argparse
import json
import os
import pathlib
import re
import subprocess
import sys


def parse_calc_id() -> str:
    src = pathlib.Path("crates/ms-calc/src/lib.rs").read_text(encoding="utf-8")
    m = re.search(r'pub const CALC_ID:\s*&str\s*=\s*"([0-9a-f]+)";', src)
    if not m:
        sys.exit("Could not parse CALC_ID from crates/ms-calc/src/lib.rs")
    return m.group(1)


def find_asset_url(repo: str, calc_id: str, asset_name: str) -> str:
    url = None
    try:
        out = subprocess.check_output(
            ["gh", "api", f"repos/{repo}/releases?per_page=30"],
            text=True,
        )
        for rel in json.loads(out):
            for asset in rel.get("assets", []):
                if asset.get("name") == asset_name:
                    url = asset.get("browser_download_url")
                    break
            if url:
                break
    except Exception as exc:
        print(f"Warning: failed querying existing {repo} releases: {exc}", flush=True)

    # One-time bootstrap seed if no OsuLens release carries public-722a47eeb209.msp yet.
    if not url and calc_id == "722a47eeb209":
        url = f"https://github.com/robby250/maniascope/releases/download/v1.23.0/{asset_name}"

    if not url:
        sys.exit(
            f"No existing release asset {asset_name} found in {repo}; "
            "build it with `cargo run --release -p ms-tools --bin release_public` and attach it once."
        )
    return url


def main() -> None:
    parser = argparse.ArgumentParser(description="Fetch and verify public-<calc>.msp")
    parser.add_argument("--out-dir", default="artifacts", help="Directory to write public-<calc>.msp into")
    parser.add_argument("--upload-tag", default="", help="Optional existing release tag to upload the pack to")
    args = parser.parse_args()

    repo = os.environ["REPO"]
    calc_id = parse_calc_id()
    asset_name = f"public-{calc_id}.msp"
    dest = pathlib.Path(args.out_dir) / asset_name
    dest.parent.mkdir(parents=True, exist_ok=True)

    url = find_asset_url(repo, calc_id, asset_name)
    print(f"Downloading {asset_name} from {url} ...", flush=True)
    subprocess.check_call(["curl", "-fL", "--retry", "3", "-o", str(dest), url])

    with dest.open("rb") as f:
        magic = f.read(8)
    size = dest.stat().st_size
    if magic != b"MSPUB001" or size < 1_000_000:
        sys.exit(f"Downloaded {asset_name} failed MSPUB001 header/size check (magic={magic!r}, size={size})")
    print(f"Verified {dest} ({size} bytes)", flush=True)

    tag = args.upload_tag.strip()
    if tag:
        print(f"Uploading {asset_name} to {repo} release {tag} ...", flush=True)
        subprocess.check_call(["gh", "release", "upload", tag, str(dest), "--repo", repo, "--clobber"])


if __name__ == "__main__":
    main()
