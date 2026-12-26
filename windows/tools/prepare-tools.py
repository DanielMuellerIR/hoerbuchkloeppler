#!/usr/bin/env python3
"""Bereitet die festgelegten Windows-x64-Medienwerkzeuge für das Paket vor."""

import argparse
import hashlib
from pathlib import Path
import json
import os
import shutil
import stat
import struct
import sys
import tempfile
from urllib.request import urlopen
from zipfile import BadZipFile, ZipFile

REPO = Path(__file__).resolve().parents[2]
FFMPEG_VERSION = "n8.1.4-49-gaa9f7a5289"
FFMPEG_DIRECTORY = f"ffmpeg-{FFMPEG_VERSION}-win64-lgpl-shared-8.1"
MEDIAINFO_VERSION = "26.12"
MEDIAINFO_ARCHIVE = f"MediaInfo_CLI_{MEDIAINFO_VERSION}_Windows_x64.zip"

# Die Hashes und Längen beziehen sich auf die Originalarchive, nicht auf
# Downloads, die der Server unter demselben Namen später austauschen kann.
FFMPEG = (
    "ffmpeg.zip",
    f"https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/"
    f"autobuild-2026-12-26-12-40/{FFMPEG_DIRECTORY}.zip",
    83_278_283,
    "fb5cfaaae79a99030c4f906d8b58b6107213960c9cedafc9a9ab60fc9aeeacab",
)
MEDIAINFO = (
    "media.zip",
    f"https://mediaarea.net/download/binary/mediainfo/{MEDIAINFO_VERSION}/{MEDIAINFO_ARCHIVE}",
    5_318_309,
    "a293fb47f22d1bdb9226ac13217f7862358951fed6da088ce68898e864270f17",
)

FFMPEG_FILES = (
    "ffmpeg.exe", "ffprobe.exe", "avcodec-62.dll", "avdevice-62.dll", "avfilter-11.dll",
    "avformat-62.dll", "avutil-60.dll", "swresample-6.dll", "swscale-9.dll",
)

# COPYING aus curl 8.23.0, der im MediaInfo-Archiv enthaltenen DLL-Version.
CURL_LICENSE = """COPYRIGHT AND PERMISSION NOTICE

Copyright (c) 1996 - 2026, Daniel Stenberg, <daniel@haxx.se>, and many
contributors, see the THANKS file.

All rights reserved.

Permission to use, copy, modify, and distribute this software for any purpose
with or without fee is hereby granted, provided that the above copyright
notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT OF THIRD PARTY RIGHTS. IN
NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.

Except as contained in this notice, the name of a copyright holder shall not
be used in advertising or otherwise to promote the sale, use or other dealings
in this Software without prior written authorization of the copyright holder.
"""


def verify_archive(stream, source, expected_size, expected_hash):
    if os.fstat(stream.fileno()).st_size != expected_size:
        raise ValueError(f"{source}: Archivgröße stimmt nicht.")
    if hashlib.file_digest(stream, "sha256").hexdigest() != expected_hash:
        raise ValueError(f"{source}: SHA-256 des Archivs stimmt nicht.")
    stream.seek(0)


def download(destination, url, expected_size, expected_hash):
    # Die unfertige Datei bleibt privat. Ein paralleler Build kann dieselbe
    # Cache-Datei veröffentlichen, ohne dass wir dessen Ergebnis überschreiben.
    with tempfile.TemporaryDirectory(prefix=".download-", dir=destination.parent) as temp:
        path = Path(temp) / "download.zip"
        with urlopen(url, timeout=60) as response, path.open("x+b") as output:
            if not response.url.startswith("https://"):
                raise ValueError("Werkzeugdownload wurde auf unverschlüsseltes HTTP umgeleitet.")
            remaining = expected_size
            while block := response.read(min(1024 * 1024, remaining + 1)):
                remaining -= len(block)
                if remaining < 0:
                    raise ValueError(f"{destination.name}: Download ist zu groß.")
                output.write(block)
            output.flush()
            output.seek(0)
            verify_archive(output, destination.name, expected_size, expected_hash)
        try:
            os.link(path, destination)
        except FileExistsError:
            pass


def cached_archive(cache, source, offline):
    alias, url, size, sha256 = source
    original = cache / url.rsplit("/", 1)[-1]
    path = original if original.exists() else cache / alias
    if not path.exists():
        if offline:
            raise ValueError(f"Archiv fehlt im Offline-Cache: {path} (alternativ {original.name}).")
        cache.mkdir(parents=True, exist_ok=True)
        print(f"Lade {original.name} ...", file=sys.stderr)
        download(original, url, size, sha256)
        path = original
    return path


def extract_member(archive, member, output):
    # Nur feste Namen kopieren. Pfade, Rechte und Links aus dem ZIP werden
    # nicht an das Dateisystem übergeben.
    info = archive.getinfo(member)
    kind = stat.S_IFMT(info.external_attr >> 16)
    if info.is_dir() or kind not in (0, stat.S_IFREG):
        raise ValueError(f"{member}: Erwartet wird eine reguläre Archivdatei.")
    with archive.open(info) as source, output.open("xb") as target:
        shutil.copyfileobj(source, target)


def inspect_binary(path):
    with path.open("rb") as binary:
        header = binary.read(64)
        if len(header) != 64 or header[:2] != b"MZ":
            raise ValueError(f"{path.name}: DOS-Programmheader fehlt.")
        offset = struct.unpack_from("<I", header, 60)[0]
        binary.seek(offset)
        if binary.read(6) != b"PE\0\0\x64\x86":
            raise ValueError(f"{path.name}: keine Windows-x64-Programmdatei.")
        binary.seek(0)
        return hashlib.file_digest(binary, "sha256").hexdigest()


def extract_tools(cache, source, offline, tools, licenses, mapping, license_member, license_name):
    path = cached_archive(cache, source, offline)
    _, url, size, sha256 = source
    provenance = {}
    with path.open("rb") as stream:
        verify_archive(stream, path, size, sha256)
        with ZipFile(stream) as archive:
            for name, (member, version) in mapping.items():
                target = tools / name
                extract_member(archive, member, target)
                provenance[name] = {"source": url, "version": version, "sha256": inspect_binary(target)}
            extract_member(archive, license_member, licenses / license_name)
    return provenance


def prepare(cache, output, offline):
    package_list = REPO / "windows" / "packaging" / "tool-files.txt"
    ffmpeg = {name: (f"{FFMPEG_DIRECTORY}/bin/{name}", FFMPEG_VERSION) for name in FFMPEG_FILES}
    mediainfo = {
        "mediainfo.exe": ("MediaInfo.exe", MEDIAINFO_VERSION),
        "LIBCURL.DLL": ("LIBCURL.DLL", f"8.23.0 (MediaInfo CLI {MEDIAINFO_VERSION})"),
    }
    expected = package_list.read_text(encoding="ascii").splitlines()
    if sorted(expected) != sorted(ffmpeg.keys() | mediainfo.keys()):
        raise ValueError("Werkzeugliste des Paketierers stimmt nicht mit den festgelegten Archiven überein.")
    if os.path.lexists(output):
        raise ValueError(f"Ausgabeordner ist bereits belegt: {output}")

    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".hbk-tools-", dir=output.parent) as temporary:
        root = Path(temporary)
        tools = root / "tools"
        licenses = root / "licenses"
        tools.mkdir()
        licenses.mkdir()
        provenance = extract_tools(
            cache, FFMPEG, offline, tools, licenses, ffmpeg,
            f"{FFMPEG_DIRECTORY}/LICENSE.txt", "FFmpeg-LGPL-3_0.txt",
        )
        provenance.update(extract_tools(
            cache, MEDIAINFO, offline, tools, licenses, mediainfo, "LICENSE", "MediaInfo-BSD-2-Clause.txt",
        ))
        shutil.copyfile(REPO / "LICENSE", licenses / "Hoerbuchkloeppler.txt")
        shutil.copyfile(REPO / "licenses" / "GPL-3.0.txt", licenses / "GPL-3_0.txt")
        (licenses / "libcurl.txt").write_text(CURL_LICENSE, encoding="utf-8")
        (licenses / "Windows-Quellen.txt").write_text(
            "Hörbuchklöppler startet die Werkzeuge aus diesem privaten Windows-Build "
            "als separate Prozesse. Die FFmpeg-Angaben in der Projekt-Lizenz "
            "beziehen sich auf die Mac-Builds.\n\n"
            f"FFmpeg {FFMPEG_VERSION} (Windows x64, LGPL-3.0, dynamische Bibliotheken)\n"
            f"Binärpaket: {FFMPEG[1]}\n"
            "Build-Rezept: https://github.com/FFmpeg-Builds/FFmpeg-Builds\n"
            "FFmpeg-Quellstand: https://github.com/FFmpeg/FFmpeg/tree/aa9f7a5289\n\n"
            f"MediaInfo CLI {MEDIAINFO_VERSION} (Windows x64, BSD-2-Clause)\n"
            f"Binärpaket: {MEDIAINFO[1]}\n"
            "Quellcode und Abhängigkeiten: https://mediaarea.net/en/MediaInfo/Download/Source\n"
            "Lizenzhinweise einschließlich Abhängigkeiten: https://mediaarea.net/MediaInfo/License\n\n"
            "libcurl 8.23.0 (aus dem MediaInfo-Archiv)\n"
            "Quellcode: https://github.com/curl/curl/tree/curl-8_23_0\n"
            "Lizenz und Rechteinhaber: https://curl.se/docs/copyright.html\n",
            encoding="utf-8",
        )
        manifest = root / "provenance.json"
        manifest.write_text(json.dumps(provenance, indent=2, sort_keys=True) + "\n", encoding="utf-8")

        # Erst nach Prüfung beider Archive erscheint der Ausgabeordner.
        output.mkdir()
        for path in (tools, licenses, manifest):
            path.rename(output / path.name)
    print(output)


def main():
    if sys.version_info < (3, 11):
        raise SystemExit("Python 3.11 oder neuer ist erforderlich.")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, required=True, help="Cache für die geprüften Originalarchive")
    parser.add_argument("--output", type=Path, required=True, help="Neu anzulegender Werkzeugordner")
    parser.add_argument("--offline", action="store_true", help="Nur vorhandene Archive verwenden")
    args = parser.parse_args()
    try:
        # Der Zielname selbst wird nicht aufgelöst. Auch ein leerer Ziel-Link
        # gilt als belegter Ausgabepfad.
        output = args.output.absolute()
        prepare(args.cache.resolve(), output, args.offline)
    except (OSError, ValueError, KeyError, BadZipFile) as error:
        raise SystemExit(f"Werkzeugvorbereitung fehlgeschlagen: {error}") from None


if __name__ == "__main__":
    main()
