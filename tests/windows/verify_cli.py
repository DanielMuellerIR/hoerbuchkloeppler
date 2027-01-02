"""Windows-CLI mit selbst erzeugten Audiodateien prüfen (Python 3.10+)."""

import argparse
import ctypes
import hashlib
import json
import math
import os
from pathlib import Path
import queue
import shutil
import signal
import struct
import subprocess
import tempfile
import threading
import time
import uuid
import wave
import zlib


CHAPTERS = [(0.0, 0.600, 'Rückweg #=; "🎧"'), (0.600, 1.300, "Anfang O’Neil")]
FINAL = {"finished", "failed", "cancelled"}


def require(condition, detail):
    if not condition:
        raise AssertionError(detail)


def invoke(executable, *args, expected=0, timeout=60):
    result = subprocess.run(
        [str(executable), *map(str, args)], capture_output=True, timeout=timeout,
        encoding="utf-8", errors="replace",
    )
    require(result.returncode == expected, (args, expected, result.returncode, result.stderr, result.stdout))
    return result


def events(stdout, final, outputs=None):
    records = [json.loads(line) for line in stdout.splitlines()]
    require(records and records[-1]["event"] == final, records)
    require(sum(record["event"] in FINAL for record in records) == 1, records)
    require(all(record["schemaVersion"] == 2 and "success" in record
                and 0 <= record["progress"] <= 1 for record in records), records)
    require(all(record["success"] is None for record in records[:-1]), records)
    require(records[-1]["success"] is (final == "finished"), records)
    if outputs is not None:
        require([Path(path) for path in records[-1]["outputs"]] == outputs, records)
    return records


def tone(path, frequency, seconds=1):
    rate = 32_000
    block = struct.pack("<" + "h" * rate, *(int(8000 * math.sin(2 * math.pi * frequency * i / rate))
                                         for i in range(rate)))
    with wave.open(str(path), "wb") as stream:
        stream.setparams((1, 2, rate, 0, "NONE", "not compressed"))
        for _ in range(seconds):
            stream.writeframesraw(block)


def png(path):
    def chunk(name, data):
        return struct.pack(">I", len(data)) + name + data + struct.pack(">I", zlib.crc32(name + data))

    path.write_bytes(b"\x89PNG\r\n\x1a\n" +
                     chunk(b"IHDR", struct.pack(">IIBBBBB", 8, 8, 8, 2, 0, 0, 0)) +
                     chunk(b"IDAT", zlib.compress((b"\0" + b"\x28\x66\xc8" * 8) * 8)) +
                     chunk(b"IEND", b""))


def write_project(project, sources):
    records = []
    sections = []
    for path, start, duration, title in sources:
        identifier = str(uuid.uuid4())
        relative = {"path": path.relative_to(project.parent).as_posix(), "isRelative": True}
        records.append({"id": identifier, "location": relative, "readLocation": relative,
                        "sha256": hashlib.sha256(path.read_bytes()).hexdigest()})
        sections.append({"id": str(uuid.uuid4()), "sourceID": identifier, "start": start,
                         "duration": duration, "title": title})
    project.write_text(json.dumps({
        "formatVersion": 1, "sources": records, "sections": sections,
        "metadata": {"title": 'Hörbuch „Ö“ 🎧', "author": "O'Neil", "genre": "Hörbuch"},
        "settings": {"sampleRate": 32000, "bitrate": "48k", "isMono": True},
    }, ensure_ascii=False), encoding="utf-8")


def verify_m4b(ffprobe, ffmpeg, output):
    result = invoke(ffprobe, "-v", "error", "-show_chapters", "-show_streams", "-show_format",
                    "-of", "json", output)
    data = json.loads(result.stdout)
    chapters = data["chapters"]
    require(len(chapters) == len(CHAPTERS), chapters)
    for actual, (start, end, title) in zip(chapters, CHAPTERS):
        require(actual["tags"]["title"] == title, actual)
        require(abs(float(actual["start_time"]) - start) <= 0.0011, actual)
        require(abs(float(actual["end_time"]) - end) <= 0.0011, actual)
    require(data["format"]["tags"]["title"] == 'Hörbuch „Ö“ 🎧', data["format"])
    require(data["format"]["tags"]["artist"] == "O'Neil", data["format"])
    require(any(stream.get("disposition", {}).get("attached_pic") == 1 for stream in data["streams"]),
            data["streams"])
    decoded = subprocess.run(
        [str(ffmpeg), "-v", "error", "-xerror", "-i", str(output), "-map", "0:a:0",
         "-f", "s16le", "-ac", "1", "-ar", "32000", "-"],
        capture_output=True, timeout=60, check=True,
    )
    seconds = len(decoded.stdout) / 64_000
    require(abs(seconds - 1.3) <= 0.075, (output, seconds))

    # Ausschließlich Top-Level-Boxen lesen, damit zufällige Bytes in
    # Audiodaten nicht als MP4-Index gelten.
    with output.open("rb") as stream:
        end = output.stat().st_size
        boxes = []
        while stream.tell() < end:
            offset = stream.tell()
            length, name = struct.unpack(">I4s", stream.read(8))
            header = 8
            if length == 1:
                length = struct.unpack(">Q", stream.read(8))[0]
                header = 16
            elif length == 0:
                length = end - offset
            require(header <= length <= end - offset, (offset, name, length))
            boxes.append(name)
            stream.seek(offset + length)
    require(b"moov" in boxes and b"mdat" in boxes and boxes.index(b"moov") < boxes.index(b"mdat"), boxes)


FFMPEG_DLL_PREFIXES = ("avcodec", "avdevice", "avfilter", "avformat", "avutil", "swresample", "swscale")


def copy_tool_libraries(source_dir, tools_dir, copied):
    """Kopiert FFmpeg-/FFprobe-Begleitbibliotheken und meldet Abweichungen."""
    for library in sorted(source_dir.iterdir(), key=lambda path: path.name.casefold()):
        lower = library.name.casefold()
        if not library.is_file() or not lower.endswith(".dll"):
            continue
        if not any(lower.startswith(f"{prefix}-") for prefix in FFMPEG_DLL_PREFIXES):
            continue
        existing = copied.get(lower)
        if existing is not None:
            previous_source, previous_target = existing
            if previous_source.resolve() == library.resolve():
                continue
            if previous_target.read_bytes() == library.read_bytes():
                continue
            raise AssertionError(
                f"Inkompatible Begleitbibliothek {library.name}: "
                f"{previous_source} und {library} weichen voneinander ab"
            )
        target = tools_dir / library.name
        shutil.copy2(library, target)
        copied[lower] = (library, target)


def verify_project_tools(cli, ffmpeg, ffprobe, work):
    """Prüft die echte CLI abseits des Starters und ohne vollständige Installation."""
    active = cli.parent / "active.json"
    if active.is_file():
        version = json.loads(active.read_text(encoding="utf-8"))["active"]
        require(Path(version).name == version and version not in ("", ".", ".."), version)
        cli = cli.parent / "versions" / version / cli.name
    isolated = work / "isoliert" / cli.name
    tools = isolated.parent / "tools"
    tools.mkdir(parents=True)
    shutil.copy2(cli, isolated)
    first, second = work / "eins.wav", work / "zwei.wav"
    tone(first, 440)
    tone(second, 660)
    project = work / "isoliert.hkproject"
    write_project(project, [(second, 0.20, 0.60, CHAPTERS[0][2]), (first, 0.10, 0.70, CHAPTERS[1][2])])
    output = work / "Neuer Ordner" / "isoliert.m4b"
    args = ("--project", project, "--output", output, "--format", "json")
    inspect = json.loads(invoke(isolated, *args, "--inspect").stdout)
    require(not inspect["sourceIssues"] and not output.parent.exists(), inspect)
    shutil.copy2(ffmpeg, tools / ("ffmpeg" + cli.suffix))
    copied_libraries = {}
    # Der Windows-Shared-Build braucht auch im isolierten Negativtest seine Laufzeitbibliotheken.
    if cli.suffix.lower() == ".exe":
        copy_tool_libraries(ffmpeg.parent, tools, copied_libraries)
    probe = tools / ("ffprobe" + cli.suffix)
    for wrong in (False, True):
        if wrong:
            shutil.copy2(ffmpeg, probe)
        result = invoke(isolated, *args, expected=1)
        require("ffprobe" in result.stderr.lower() and not output.parent.exists(), result.stderr)
        events(result.stdout, "failed", [])
    # Unter Windows auf ARM hält der x64-Emulationscache die beendete
    # Testkopie noch kurz gegen Löschen gesperrt. Umbenennen gibt den
    # Werkzeugnamen frei. Der Testordner räumt die Kopie am Ende mit auf.
    probe.rename(isolated.parent / ("falsches-ffprobe" + cli.suffix))
    if cli.suffix.lower() == ".exe":
        copy_tool_libraries(ffprobe.parent, tools, copied_libraries)
    shutil.copy2(ffprobe, probe)
    events(invoke(isolated, *args).stdout, "finished", [output])
    require(output.stat().st_size > 0, output)


def remove_test_tools(directory):
    # Der Windows-Emulationscache kann auch die DLLs noch nach dem letzten
    # Prozessende halten. Nur diese Testkopien und nur bei Sperren erneut löschen.
    deadline = time.monotonic() + 300
    tools = directory / "tools"
    for path in (*directory.glob("*.exe"), *tools.glob("*.exe"), *tools.glob("*.dll")):
        while True:
            try:
                path.unlink(missing_ok=True)
                break
            except PermissionError as error:
                if getattr(error, "winerror", None) not in (5, 32) or time.monotonic() >= deadline:
                    raise
                time.sleep(0.5)


def verify_cli(cli, ffmpeg, ffprobe, work):
    try:
        verify_project_tools(cli, ffmpeg, ffprobe, work)
    finally:
        if os.name == "nt":
            remove_test_tools(work / "isoliert")
    health = invoke(cli, "--hbk-install-health")
    require(health.stdout.strip().startswith("HBK-HEALTH "), health.stdout)
    source = work / "Quellen Ö 🎧"
    source.mkdir()
    first = source / "Teil 2 Café.wav"
    second = source / "Teil 10 O'Neil & Cafe\u0301 🎧.wav"
    tone(first, 440)
    tone(second, 660)
    cover = work / "Bild Ö.png"
    png(cover)

    def json_call(*args, expected=0):
        return invoke(cli, *args, "--format", "json", expected=expected)

    empty = work / "Leer"
    empty.mkdir()
    # Neben den gemeinsamen Syntaxgrenzen die Abtastraten des AAC-Encoders prüfen.
    for args in [
        ("--mono", "--stereo"), ("--workers", "0"), ("--max-duration=-1",),
        ("--language", "xx1"), ("--volume-number", "007"), ("--bitrate", "7k"),
        ("--bitrate", "999k"), ("--bitrate", "48"), ("--samplerate", "7999"),
        ("--samplerate", "40000"), ("--samplerate", "48001"), ("--mode", "bogus"), ("--format", "JSON"),
        ("--max-duration", "-1"), ("--import-workers", "0"), ("--no-cover", "--cover", cover),
        ("--volume-number", "70000"), ("--volume-number", "+5"), ("--volume-number", "0"),
        ("--title", "-Aufzeichnungen"),
    ]:
        invalid = invoke(cli, empty, *args, expected=64)
        require(not invalid.stdout.strip(), invalid.stdout)
    for args in [
        ("--bitrate", "8k"), ("--bitrate", "320k"), ("--samplerate", "8000"),
        ("--samplerate", "48000"), ("--mode", "StAnDaRd"), ("--title=-Aufzeichnungen",),
        ("--mode", "bogus", "--mode", "PARALLEL"),
    ]:
        invoke(cli, empty, *args, expected=1)
    help_text = invoke(cli, "--help").stdout
    require(invoke(cli, "--mode", "bogus", "--format", "bogus", "--help").stdout == help_text,
            "Die Hilfe hat keinen Vorrang vor ungültigen Werten")
    for args, order in [
        ([source], [first, second]),
        (["--file", second, "--file", first], [second, first]),
    ]:
        inspect = json.loads(json_call(*args, "--inspect", "--no-cover").stdout)
        require(inspect["schemaVersion"] == 1, inspect)
        require([Path(item["source"]).name for item in inspect["chapters"]] ==
                [path.name for path in order], inspect)

    project = work / "Buch Ö.hkproject"
    write_project(project, [(second, 0.20, 0.60, CHAPTERS[0][2]), (first, 0.10, 0.70, CHAPTERS[1][2])])
    args = ["--project", project]
    not_created = work / "Fehlender Ordner" / "Buch.m4b"
    inspect = json.loads(json_call(*args, "--inspect", "--output", not_created,
                                  "--author=", "--genre=").stdout)
    require(inspect["metadata"]["author"] == inspect["metadata"]["genre"] == "", inspect)
    require(inspect["sourceIssues"] == [] and [item["title"] for item in inspect["chapters"]] ==
            [item[2] for item in CHAPTERS], inspect)
    require(not not_created.parent.exists(), not_created.parent)

    for mode in ("standard", "parallel"):
        output = work / f"Buch {mode} Ö.m4b"
        exported = json_call(*args, "--mode", mode, "--cover", cover, "--output", output)
        records = events(exported.stdout, "finished", [output])
        require(records[0]["event"] == "started", records)
        verify_m4b(ffprobe, ffmpeg, output)
        reimport = json.loads(json_call("--file", output, "--inspect").stdout)
        require(reimport["hasCover"] and [item["title"] for item in reimport["chapters"]] ==
                [item[2] for item in CHAPTERS], reimport)
        print(f"OK: {mode}, Kapitelmarken, Cover, Tags, Dekodierung und Rückimport", flush=True)

    original = output.read_bytes()
    refused = json_call(*args, "--output", output, expected=1)
    events(refused.stdout, "failed", [])
    require("--force" in refused.stderr and output.read_bytes() == original, refused.stderr)
    with second.open("ab") as stream:
        stream.write(b"changed")
    bad_source = json.loads(json_call(*args, "--inspect", expected=1).stdout)
    require(len(bad_source["sourceIssues"]) == 1, bad_source)
    bad_export = json_call(*args, "--force", "--output", output, expected=1)
    events(bad_export.stdout, "failed", [])
    require(output.read_bytes() == original, "Export mit veränderter Quelle hat den Bestand überschrieben")
    bad_input = json_call("--file", work / "fehlt.wav", "--inspect", expected=1)
    events(bad_input.stdout, "failed", [])
    print("OK: Optionen, Unicode-Reihenfolge, Projektinspektion und Schutz einer vorhandenen Ausgabe", flush=True)


def windows_child_encoders(pid):
    """FFmpeg-Kinder des CLI-Prozesses über Windows Toolhelp ermitteln."""
    from ctypes import wintypes

    class ProcessEntry(ctypes.Structure):
        _fields_ = [
            ("size", wintypes.DWORD), ("usage", wintypes.DWORD), ("pid", wintypes.DWORD),
            ("heap", ctypes.c_size_t), ("module", wintypes.DWORD), ("threads", wintypes.DWORD),
            ("parent", wintypes.DWORD), ("priority", wintypes.LONG), ("flags", wintypes.DWORD),
            ("name", wintypes.WCHAR * 260),
        ]

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    snapshot = kernel.CreateToolhelp32Snapshot
    snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    snapshot.restype = wintypes.HANDLE
    close = kernel.CloseHandle
    close.argtypes = [wintypes.HANDLE]
    close.restype = wintypes.BOOL
    first, following = kernel.Process32FirstW, kernel.Process32NextW
    for function in (first, following):
        function.argtypes = [wintypes.HANDLE, ctypes.POINTER(ProcessEntry)]
        function.restype = wintypes.BOOL
    handle = snapshot(0x00000002, 0)  # TH32CS_SNAPPROCESS
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    entry = ProcessEntry()
    entry.size = ctypes.sizeof(entry)
    processes = []
    try:
        available = first(handle, ctypes.byref(entry))
        while available:
            processes.append((entry.pid, entry.parent, entry.name.casefold()))
            available = following(handle, ctypes.byref(entry))
    finally:
        close(handle)
    # Der installierte Starter wartet auf eine zweite kloeppler.exe.
    owners = {pid} | {child for child, parent, name in processes
                      if parent == pid and name == "kloeppler.exe"}
    return {child for child, parent, name in processes if parent in owners and name == "ffmpeg.exe"}


def cancel_supported():
    if os.name != "nt":
        return True
    from ctypes import wintypes

    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    console = kernel.GetConsoleProcessList
    console.argtypes = [ctypes.POINTER(wintypes.DWORD), wintypes.DWORD]
    console.restype = wintypes.DWORD
    pids = (wintypes.DWORD * 1)()
    return console(pids, 1) != 0


def verify_formats(cli, ffmpeg, work):
    source = work / "Formate"
    source.mkdir()
    tone(source / "1.wav", 730)
    for index, suffix in enumerate(("mp3", "m4a", "m4b", "mp4", "flac"), 2):
        invoke(ffmpeg, "-v", "error", "-i", source / "1.wav", source / f"{index}.{suffix}")
    data = json.loads(invoke(cli, source, "--inspect", "--format", "json").stdout)
    names = [Path(row["source"]).name for row in data["chapters"]]
    require(names == ["1.wav", "2.mp3", "3.m4a", "4.m4b", "5.mp4", "6.flac"], names)
    print("OK: WAV, MP3, M4A, M4B, MP4 und FLAC im selben Ordner", flush=True)


def verify_multipart(cli, ffmpeg, ffprobe, work):
    source = work / "Zweiteiler"
    source.mkdir()
    for number in (1, 2):
        # Zusammen knapp mehr als eine Stunde, mit kurzem Ton je Anfang.
        invoke(ffmpeg, "-v", "error", "-f", "lavfi", "-i",
               f"sine=frequency={number * 440}:sample_rate=16000:duration=1",
               "-af", "apad=whole_dur=1801", source / f"Teil {number}.flac")
    base = work / "Buch.m4b"
    parts = [work / f"Buch-{n:02}.m4b" for n in (1, 2)]
    args = [source, "--format", "json", "--mode", "standard", "--max-duration", "1",
            "--no-cover", "--output", base]
    preview = json.loads(invoke(cli, *args, "--inspect").stdout)
    require([Path(p) for p in preview["outputs"]] == parts, preview["outputs"])
    require(not any(p.exists() for p in [base, *parts]), "Inspektion hat eine Datei angelegt")
    events(invoke(cli, *args, timeout=600).stdout, "finished", parts)
    require(not base.exists(), base)
    for part in parts:
        info = json.loads(invoke(ffprobe, "-v", "error", "-show_chapters", "-show_format",
                                 "-of", "json", part).stdout)
        require(len(info["chapters"]) == 1 and abs(float(info["format"]["duration"]) - 1801) < 0.1,
                (part, info))
        invoke(ffmpeg, "-v", "error", "-xerror", "-i", part, "-map", "0:a", "-f", "null", "-",
               timeout=180)
    print("OK: Zeitlimit, Vorschau, zwei M4B-Teile mit je 1.801 s und vollständige Dekodierung", flush=True)


def verify_scale(cli, work):
    source = work / "Viele Quellen"
    source.mkdir()
    template = work / "Vorlage.wav"
    tone(template, 523)
    previous = 0
    for count in (100, 1000):
        for number in range(previous + 1, count + 1):
            shutil.copyfile(template, source / f"Teil {number}.wav")
        previous = count
        start = time.monotonic()
        data = json.loads(invoke(cli, source, "--inspect", "--format", "json",
                                 "--no-cover", timeout=600).stdout)
        elapsed = time.monotonic() - start
        names = [Path(row["source"]).name for row in data["chapters"]]
        require(names == [f"Teil {n}.wav" for n in range(1, count + 1)], (len(names), names[:12]))
        print(f"OK: {count} WAV-Dateien in natürlicher Reihenfolge, {elapsed:.2f} s", flush=True)


def verify_cancel(cli, work, required, ffmpeg):
    if not cancel_supported():
        detail = "Kein gemeinsam nutzbarer Windows-Konsolenhandle für CTRL_BREAK_EVENT"
        require(not required, detail)
        print(f"ÜBERSPRUNGEN: Abbruch. {detail}.", flush=True)
        return
    source = work / "Lange Quelle Ö.wav"
    tone(source, 523, seconds=240)
    output = work / "Bestand vor Abbruch.m4b"
    original = b"Vorhandene Datei vor der Lautheitsanalyse."
    output.write_bytes(original)
    scratch = work / "Abbruch temporär"
    scratch.mkdir()
    environment = dict(os.environ, TEMP=str(scratch), TMP=str(scratch), TMPDIR=str(scratch))
    # CTRL_BREAK lässt sich gezielt an die CLI-Gruppe senden. CTRL_C würde
    # auch den Python-Prüflauf treffen; die CLI behandelt beide gleich.
    creationflags = subprocess.CREATE_NEW_PROCESS_GROUP if os.name == "nt" else 0
    sig = signal.CTRL_BREAK_EVENT if os.name == "nt" else signal.SIGINT
    # Der zweite Prozess darf beim Abbruch des ersten kein Job-Signal erhalten.
    other = work / "Zweites Buch.m4b"
    with tempfile.TemporaryFile() as errors, tempfile.TemporaryFile() as log, subprocess.Popen(
        [str(cli), "--file", str(source), "--output", str(other), "--no-cover",
         "--format", "json", "--mode", "standard"],
        stdout=log, stderr=subprocess.DEVNULL, creationflags=creationflags,
    ) as sibling:
        with subprocess.Popen(
            [str(cli), "--file", str(source), "--output", str(output), "--force", "--no-cover",
             "--format", "json", "--analyze-loudness", "--mode", "standard"],
            stdout=subprocess.PIPE, stderr=errors, text=True, encoding="utf-8",
            creationflags=creationflags, env=environment,
        ) as child:
            lines = queue.Queue()

            def read_lines():
                try:
                    for line in child.stdout:
                        lines.put(line)
                finally:
                    lines.put(None)

            reader = threading.Thread(target=read_lines, daemon=True)
            reader.start()
            seen = []
            deadline = time.monotonic() + 50
            sent = False
            observed = set()
            try:
                measuring = False
                while time.monotonic() < deadline:
                    if measuring and not sent:
                        if os.name == "nt":
                            observed = windows_child_encoders(child.pid)
                        if observed or os.name != "nt":
                            require(sibling.poll() is None, "Das zweite Buch ist bereits beendet")
                            child.send_signal(sig)
                            sent = True
                    try:
                        line = lines.get(timeout=0.01)
                    except queue.Empty:
                        continue
                    if line is None:
                        break
                    seen.append(line)
                    event = json.loads(line)
                    measuring |= event["event"] == "progress" and event["phase"] == "measuring_loudness"
                child.wait(timeout=5)
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=5)
                reader.join(timeout=5)
            errors.seek(0)
            details = errors.read().decode("utf-8", "replace")
            require(sent and child.returncode == 130, (sent, child.returncode, details, seen))
            events("".join(seen), "cancelled", [])
            require(output.read_bytes() == original, "Abbruch hat die vorhandene Ausgabe verändert")
            require(not any(scratch.iterdir()), f"Temporäre Ausgabefehler: {list(scratch.iterdir())}")
            if observed:
                require(not (observed & windows_child_encoders(child.pid)), "Eigener FFmpeg-Prozess läuft noch")
        require(sibling.wait(timeout=120) == 0, "Das zweite Buch ist fehlgeschlagen")
        log.seek(0)
        events(log.read().decode("utf-8"), "finished", [other])
        invoke(ffmpeg, "-v", "error", "-xerror", "-i", other, "-map", "0:a", "-f", "null", "-")
    print(f"OK: {'CTRL_BREAK_EVENT' if os.name == 'nt' else 'SIGINT'}, Exit 130, Bestand, Bereinigung und zweites Buch", flush=True)


def tool(cli, name, override):
    suffix = ".exe" if os.name == "nt" else ""
    if override is not None:
        return override.resolve(strict=True)
    bundled = cli.parent / "tools" / (name + suffix)
    if bundled.is_file():
        return bundled
    system = shutil.which(name)
    if system is not None:
        return Path(system)
    raise FileNotFoundError(f"{name} nicht in {bundled.parent} oder PATH gefunden")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", required=True, type=Path,
                        help="Pfad zur kloeppler.exe oder zum installierten Starter mit expliziten Werkzeugen")
    parser.add_argument("--ffmpeg", type=Path)
    parser.add_argument("--ffprobe", type=Path)
    parser.add_argument("--work-root", type=Path, help="vorhandener Ordner auf dem zu prüfenden Volume")
    parser.add_argument("--require-cancel", action="store_true", help="fehlende Windows-Konsole als Fehler werten")
    parser.add_argument("--scale", action="store_true", help="zusätzlich 100 und 1.000 WAV-Dateien importieren")
    parser.add_argument("--multipart", action="store_true", help="ein Buch von über einer Stunde aufteilen")
    args = parser.parse_args()
    cli = args.cli.resolve(strict=True)
    ffmpeg = tool(cli, "ffmpeg", args.ffmpeg)
    ffprobe = tool(cli, "ffprobe", args.ffprobe)
    root = args.work_root.resolve(strict=True) if args.work_root else None
    with tempfile.TemporaryDirectory(prefix="hbk-cli-test-", dir=root) as tmp:
        work = Path(tmp).resolve()
        verify_cli(cli, ffmpeg, ffprobe, work)
        verify_formats(cli, ffmpeg, work)
        verify_cancel(cli, work, args.require_cancel, ffmpeg)
        if args.multipart:
            verify_multipart(cli, ffmpeg, ffprobe, work)
        if args.scale:
            verify_scale(cli, work)


if __name__ == "__main__":
    main()
