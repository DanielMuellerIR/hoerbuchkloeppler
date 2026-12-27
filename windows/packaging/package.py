#!/usr/bin/env python3
"""Baut das Windows-Archiv aus bereits gebauten und geprüften Komponenten."""

import argparse
import hashlib
import os
import json
from pathlib import Path
import re
import struct
import subprocess
from urllib.parse import urlsplit
from zipfile import ZIP_STORED, ZipFile

PACKAGING = Path(__file__).resolve().parent
REPO_VERSION = PACKAGING.parents[1] / "VERSION"
TOOLS = tuple((PACKAGING / "tool-files.txt").read_text(encoding="ascii").splitlines())
HELPERS = ("hbk-cli.exe", "hbk-gui.exe", "hbk-maintenance.exe")


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def require_x64(path):
    with path.open("rb") as file:
        header = file.read(64)
        if len(header) == 64 and header.startswith(b"MZ"):
            offset = struct.unpack_from("<I", header, 60)[0]
            file.seek(offset)
            signature = file.read(6)
            if signature == b"PE\0\0\x64\x86":
                return
    raise SystemExit(f"{path.name} ist keine x64-Programmdatei.")


def check_runtime(path, version):
    # Nur die lokal gebauten Programme prüfen. Versionsproben und der reine
    # Archivbau auf dem Mac müssen auch ohne ausführbare Windows-Umgebung gehen.
    result = subprocess.run([path.resolve(), "--hbk-install-health"], capture_output=True,
                            timeout=35, cwd=path.resolve().parent)
    if result.returncode or result.stdout.rstrip(b"\r\n") != f"HBK-HEALTH {version}".encode("ascii"):
        raise SystemExit(f"{path.name} meldet keine lauffähige Version {version}. "
                         "Werkzeuge, WebView2 und Version in Cargo.toml prüfen.")


def validate_tools(directory, manifest):
    provenance = json.loads(manifest.read_text(encoding="utf-8"))
    if set(provenance) != set(TOOLS):
        raise SystemExit("Herkunft für alle Medienwerkzeuge und Laufzeit-DLLs angeben.")
    for name in TOOLS:
        require_x64(directory / name)
        record = provenance[name]
        url = urlsplit(record["source"])
        if url.scheme != "https" or not url.hostname or url.username or url.password or url.query:
            raise SystemExit(f"Ungültige Quelladresse für {name}.")
        if not record["version"] or digest(directory / name) != record["sha256"]:
            raise SystemExit(f"Versionsangabe oder SHA-256 für {name} stimmt nicht.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version-file", type=Path, default=REPO_VERSION,
                        help="VERSION des Produktstands. Abweichende Datei nur für die Probe.")
    parser.add_argument("--gui", type=Path, required=True)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--tools", type=Path, required=True)
    parser.add_argument("--provenance", type=Path, required=True)
    parser.add_argument("--licenses", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--helpers", type=Path, help="Falls gesetzt, auch NSIS-Installer erzeugen.")
    parser.add_argument("--makensis", default="makensis")
    parser.add_argument("--check-runtime", action="store_true",
                        help="Lokal gebaute GUI und CLI mit benachbartem tools-Ordner auf Windows starten.")
    args = parser.parse_args()
    version = args.version_file.read_text(encoding="ascii").strip()
    if not re.fullmatch(r"(?:0|[1-9][0-9]{0,4})(?:\.(?:0|[1-9][0-9]{0,4})){2}", version):
        raise SystemExit("VERSION muss aus drei ganzzahligen Komponenten bestehen.")
    if any(int(part) > 65535 for part in version.split(".")):
        raise SystemExit("Windows erlaubt höchstens 65535 pro Versionskomponente.")
    require_x64(args.gui)
    require_x64(args.cli)
    validate_tools(args.tools, args.provenance)
    if args.check_runtime:
        if os.name != "nt":
            raise SystemExit("Die Laufzeitprüfung benötigt Windows.")
        check_runtime(args.gui, version)
        check_runtime(args.cli, version)
    licenses = sorted(path for path in args.licenses.iterdir() if path.is_file())
    if not licenses:
        raise SystemExit("Lizenzhinweise zu den gebündelten Dateien fehlen.")
    for license_path in licenses:
        stem = license_path.stem.upper()
        if (not re.fullmatch(r"[a-zA-Z0-9_-]{1,96}\.txt", license_path.name)
                or re.fullmatch(r"CON|PRN|AUX|NUL|COM[0-9]|LPT[0-9]", stem)
                or stem == "TOOLS-PROVENANCE"):
            raise SystemExit(f"Ungültiger Name für Lizenzhinweis {license_path.name}.")
    entries = [(args.gui, "Hoerbuchkloeppler.exe"), (args.cli, "kloeppler.exe")]
    for name in ("WebView2Loader.dll", "libunwind.dll"):
        path = args.gui.with_name(name)
        if path.is_file():
            require_x64(path)
            entries.append((path, name))
    entries.extend((args.tools / name, f"tools/{name}") for name in TOOLS)
    entries.append((args.provenance, "licenses/tools-provenance.txt"))
    # Die Schrift ist als Frontend-Datei im GUI-Programm eingebettet.
    entries.append((PACKAGING.parent / "ui/fonts/Geist-OFL.txt", "licenses/Geist-OFL.txt"))
    entries.extend((path, f"licenses/{path.name}") for path in licenses)
    if len(entries) > 256 or len({name.lower() for _, name in entries}) != len(entries):
        raise SystemExit("Zu viele oder doppelt benannte Paketdateien.")
    if sum(path.stat().st_size for path, _ in entries) > 512 * 1024 * 1024 - 65536:
        raise SystemExit("Paket überschreitet die zulässige Größe.")

    args.output.mkdir(parents=True, exist_ok=True)
    output = args.output.resolve()
    payload = output / f"Hoerbuchkloeppler-{version}-x64.zip"
    with ZipFile(payload, "x", compression=ZIP_STORED) as archive:
        for path, name in entries:
            archive.write(path, name)
    if args.helpers:
        helpers = args.helpers.resolve()
        for name in HELPERS:
            require_x64(helpers / name)
        installer = output / f"Hoerbuchkloeppler-{version}-x64-Setup.exe"
        if installer.exists():
            raise SystemExit("Installer-Ausgabedatei ist bereits belegt.")
        # NSIS verwendet unter Windows /D, auf anderen Hosts -D.
        flags = "/D" if os.name == "nt" else "-D"
        subprocess.run(
            [args.makensis, f"{flags}VERSION={version}", f"{flags}OUTPUT={installer}",
             f"{flags}HELPERS={helpers}", f"{flags}PAYLOAD={payload}",
             str(PACKAGING / "installer.nsi")],
            check=True,
        )


if __name__ == "__main__":
    main()
