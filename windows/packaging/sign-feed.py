#!/usr/bin/env python3
"""Erzeugt einen signierten privaten Testfeed mit einem separaten Minisign-Testschlüssel."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile
from urllib.parse import urlsplit


def sign(minisign, key_file, file, target):
    subprocess.run(
        [minisign, "-S", "-s", str(key_file), "-m", str(file), "-x", str(target)],
        check=True,
    )
    return target.read_text(encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--key-file", type=Path, required=True)
    parser.add_argument("--payload", type=Path, required=True)
    parser.add_argument("--feed-url", required=True)
    parser.add_argument("--notes", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--minisign", default="minisign")
    args = parser.parse_args()
    feed = urlsplit(args.feed_url)
    match = re.fullmatch(r"Hoerbuchkloeppler-((?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2})-x64\.zip",
                         args.payload.name)
    if not match or feed.scheme != "https" or not feed.hostname or not feed.path.endswith(".json"):
        raise SystemExit("Paketname und private HTTPS-Feedadresse prüfen.")
    if feed.username or feed.password or feed.query or feed.fragment or "%" in feed.path:
        raise SystemExit("Die Feedadresse darf keine Zugangsdaten oder Umleitungen enthalten.")
    notes = args.notes.read_text(encoding="utf-8")
    size = args.payload.stat().st_size
    if not 0 < size <= 512 * 1024 * 1024 or len(notes.encode("utf-8")) > 16 * 1024:
        raise SystemExit("Paket oder Versionshinweise haben eine unzulässige Größe.")
    with args.payload.open("rb") as archive:
        sha256 = hashlib.file_digest(archive, "sha256").hexdigest()
    with tempfile.TemporaryDirectory(dir=args.output.resolve().parent) as directory:
        tmp = Path(directory)
        signature = sign(args.minisign, args.key_file, args.payload, tmp / "package.minisig")
        metadata = dict(schema=1, product="hoerbuchkloeppler", channel="private-test",
                        arch="x86_64", package="zip", version=match.group(1),
                        url=args.feed_url.rsplit("/", 1)[0] + "/" + args.payload.name,
                        size=size, sha256=sha256, signature=signature, notes=notes)
        payload = json.dumps(metadata, ensure_ascii=False, separators=(",", ":"), sort_keys=True)
        message = tmp / "manifest.json"
        message.write_bytes(payload.encode("utf-8"))
        signature = sign(args.minisign, args.key_file, message, tmp / "manifest.minisig")
        with args.output.open("x", encoding="utf-8") as output:
            json.dump(dict(payload=payload, signature=signature), output, ensure_ascii=False)


if __name__ == "__main__":
    main()
