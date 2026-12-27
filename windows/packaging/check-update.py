#!/usr/bin/env python3
"""Prüft zwei echte Windows-Pakete über privates Loopback-HTTPS ohne Installation."""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import ssl
import subprocess
import sys
import tempfile
import threading
import time

PACKAGING = Path(__file__).resolve().parent


def run(argv, expected_error=None):
    result = subprocess.run(argv, capture_output=True, timeout=220)
    stdout = result.stdout.decode("utf-8", errors="replace")
    stderr = result.stderr.decode("utf-8", errors="replace")
    if expected_error is None and result.returncode == 0:
        return stdout.strip()
    if expected_error is not None and result.returncode != 0 and expected_error in stderr:
        return stderr.strip()
    program = Path(argv[0]).name
    raise RuntimeError(f"{program} lieferte {result.returncode}: {stdout} {stderr}")


def package(args, workspace, label):
    version = getattr(args, f"{label}_version")
    version_file = workspace / f"version-{label}"
    version_file.write_text(version + "\n", encoding="ascii")
    run([sys.executable, PACKAGING / "package.py", "--gui", getattr(args, f"{label}_gui"),
         "--cli", getattr(args, f"{label}_cli"), "--tools", args.tools,
         "--provenance", args.provenance, "--licenses", args.licenses,
         "--version-file", version_file, "--output", workspace])
    return workspace / f"Hoerbuchkloeppler-{version}-x64.zip"


class FeedHandler(BaseHTTPRequestHandler):
    def log_message(self, _format, *_args):
        pass

    def do_GET(self):
        if self.path == "/feed.json":
            payload = self.server.feed
            if self.server.mode == "manifest":
                envelope = json.loads(payload)
                envelope["payload"] += " "
                payload = json.dumps(envelope).encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
            return
        if self.path != "/" + self.server.package.name:
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Length", str(self.server.package.stat().st_size))
        self.end_headers()
        with self.server.package.open("rb") as file:
            if self.server.mode == "truncated":
                self.wfile.write(file.read(1024))
                return
            if self.server.mode == "package":
                self.wfile.write(bytes([file.read(1)[0] ^ 1]))
            shutil.copyfileobj(file, self.wfile)


def serve(args, package_path):
    server = ThreadingHTTPServer(("127.0.0.1", 0), FeedHandler)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(args.tls_cert, args.tls_key)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    server.package = package_path
    server.mode = None
    return server


def isolated_install(args, workspace):
    root = workspace / "install"
    root.mkdir()
    for source, target in [
        ("hbk-cli.exe", "kloeppler.exe"),
        ("hbk-gui.exe", "Hoerbuchkloeppler.exe"),
        ("hbk-maintenance.exe", "hbk-maintenance.exe"),
    ]:
        shutil.copyfile(args.helpers / source, root / target)
    unwind = args.helpers / "libunwind.dll"
    if unwind.is_file():
        shutil.copyfile(unwind, root / unwind.name)
    # Bootstrap erfasst den mitgelieferten Uninstaller. Diese Probe verwendet
    # dafür eine Platzhalterdatei und ruft sie nie auf.
    (root / "Uninstall.exe").write_text("Platzhalter der isolierten Probe", encoding="utf-8")
    return root


def assert_health(root, version):
    active = json.loads((root / "active.json").read_text(encoding="utf-8"))
    if active["active"] != version:
        raise RuntimeError(f"Erwartet {version}, aktiver Stand ist {active['active']}.")
    for program in ["kloeppler.exe", "Hoerbuchkloeppler.exe"]:
        output = run([root / program, "--hbk-install-health"])
        if output != f"HBK-HEALTH {version}":
            raise RuntimeError(f"Falsche Laufzeitmeldung von {program}: {output!r}")


def assert_busy(maintenance, workspace, apply):
    ready = workspace / "ready"
    release = workspace / "release"
    process = subprocess.Popen([maintenance, "probe-hold", ready, release])
    try:
        until = time.monotonic() + 10
        while not ready.exists():
            if time.monotonic() > until or process.poll() is not None:
                raise RuntimeError("Die Start-Sperre der Probe wurde nicht aktiv.")
            time.sleep(0.05)
        run(apply, expected_error="wird noch verwendet")
    finally:
        release.touch()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def probe(args, workspace):
    a_zip = package(args, workspace, "a")
    b_zip = package(args, workspace, "b")
    public_key = workspace / "probe.pub"
    private_key = workspace / "probe.key"
    run([args.minisign, "-G", "-W", "-p", public_key, "-s", private_key])
    key = public_key.read_text(encoding="ascii").splitlines()[1].strip()
    notes = workspace / "notes.txt"
    notes.write_text("Isolierte Windows-Updateprobe", encoding="utf-8")
    feed_file = workspace / "feed.json"
    server = serve(args, b_zip)
    with server:
        feed_url = f"https://127.0.0.1:{server.server_port}/feed.json"
        run([sys.executable, PACKAGING / "sign-feed.py", "--key-file", private_key,
             "--payload", b_zip, "--feed-url", feed_url, "--notes", notes,
             "--output", feed_file, "--minisign", args.minisign])
        private_key.unlink()
        server.feed = feed_file.read_bytes()
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            root = isolated_install(args, workspace)
            maintenance = root / "hbk-maintenance.exe"
            run([maintenance, "probe-bootstrap", a_zip, args.a_version])
            assert_health(root, args.a_version)
            print("A: GUI und CLI geprüft.", flush=True)
            apply = [maintenance, "probe-apply", feed_url, key, args.tls_cert, args.b_version]
            assert_busy(maintenance, workspace, apply)
            assert_health(root, args.a_version)
            print("Aktive Laufzeitsperre verhindert das Update.", flush=True)
            for mode, expected in [("manifest", "Manifestsignatur"), ("package", "SHA-256"),
                                   ("truncated", "HTTPS-Download fehlgeschlagen")]:
                server.mode = mode
                run(apply, expected_error=expected)
                assert_health(root, args.a_version)
            print("Manipuliertes Manifest und geänderte oder abgebrochene Pakete zurückgewiesen.",
                  flush=True)
            server.mode = None
            run(apply)
            assert_health(root, args.b_version)
            run(apply, expected_error="Kein neueres Update")
            print("A → B: beide Starter geprüft, Wiederholung zurückgewiesen.", flush=True)
            broken = root / "versions" / args.b_version / "Hoerbuchkloeppler.exe"
            broken.rename(broken.with_suffix(".probe-disabled"))
            output = run([root / "Hoerbuchkloeppler.exe", "--hbk-install-health"])
            if output != f"HBK-HEALTH {args.a_version}":
                raise RuntimeError(f"GUI-Starter meldete nach Rückfall: {output!r}")
            assert_health(root, args.a_version)
            print("Rückfall B → A: beide Starter geprüft.", flush=True)
            run(apply)
            assert_health(root, args.b_version)
            print("Wiederholter Wechsel A → B nach Rückfall geprüft.", flush=True)
        finally:
            server.shutdown()
            thread.join()


def main():
    # Windows verwendet bei umgeleiteter Ausgabe sonst oft die ANSI-Codepage.
    # Auch Statusmeldungen mit Pfeilen müssen in SSH- und CI-Läufen ausgeben können.
    if not sys.stdout.isatty():
        sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ["helpers", "a-gui", "a-cli", "b-gui", "b-cli", "tools", "provenance",
                 "licenses", "tls-cert", "tls-key", "work-dir"]:
        parser.add_argument("--" + name, type=lambda s: Path(s).resolve(), required=True)
    parser.add_argument("--a-version", required=True)
    parser.add_argument("--b-version", required=True)
    parser.add_argument("--minisign", required=True)
    args = parser.parse_args()
    if os.name != "nt":
        raise SystemExit("Diese Probe braucht natives Windows.")
    if not args.work_dir.is_dir():
        raise SystemExit("Ein vorhandenes privates Verzeichnis auf NTFS angeben.")
    with tempfile.TemporaryDirectory(prefix="hbk-update-", dir=args.work_dir) as directory:
        probe(args, Path(directory))


if __name__ == "__main__":
    main()
