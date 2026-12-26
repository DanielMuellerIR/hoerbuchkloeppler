"""Unverändertes Build-Skript mit kontrollierten Downloads und Compilern."""

import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from cli_temp import install_helper_directory

REPO = Path(__file__).resolve().parents[1]
BIN_DIR = Path("HoerbuchkloepplerCore/Sources/HoerbuchkloepplerCore/Resources/bin")
APP_NAME = "Hörbuchklöppler.app"

WRAPPER = r'''#!/usr/bin/env python3
import json, os, sys, tempfile
from pathlib import Path
name, args = Path(sys.argv[0]).name, sys.argv[1:]
if name == "swift" and "--package-path" in args:
    if "--show-bin-path" in args:
        print(os.environ["HK_BUILD_HELPER_DIR"])
    sys.exit(0)
failure = os.environ.get("HK_BUILD_FAIL", "")
state_file = Path(os.environ["HK_BUILD_STATE"])
state = json.loads(state_file.read_text()) if state_file.exists() else {"active": False, "detaches": 0}
with open(os.environ["HK_BUILD_LOG"], "a") as handle:
    handle.write(json.dumps({"tool": name, "args": args, "cwd": str(Path.cwd())}) + "\n")
def fail(step):
    if failure == step:
        sys.exit(27)
def save():
    state_file.write_text(json.dumps(state))
def write_binary(path):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(Path(os.environ["HK_BUILD_WRAPPER"]).read_text())
    path.chmod(0o755)
if name == "mktemp":
    assert args == ["-d"]
    print(tempfile.mkdtemp(prefix="build-download-", dir=os.environ["TMPDIR"]))
elif name == "uname":
    assert args == ["-m"]
    print(os.environ["HK_BUILD_ARCH"])
elif name == "lipo":
    assert args[1:] == ["-verify_arch", os.environ["HK_BUILD_ARCH"]], args
    assert Path(args[0]).name == "ffmpeg" and Path(args[0]).is_file()
    fail("lipo")
elif name == "shasum":
    target = Path(args[-1])
    label = {"ffmpeg.zip": "FFMPEG_ARCHIVE", "mediainfo.dmg": "MEDIAINFO_ARCHIVE",
             "ffmpeg": "FFMPEG_BINARY", "mediainfo": "MEDIAINFO_BINARY"}[target.name]
    hashes = json.loads(os.environ["HK_BUILD_HASHES"])
    digest = hashes[label]
    if failure == "checksum:" + label or target.read_bytes() == b"corrupt":
        digest = "0" * 64
    print(digest + "  " + str(target))
elif name == "curl":
    target = Path(args[args.index("-o") + 1])
    assert "--retry" in args and "--max-time" in args
    assert args[args.index("--max-time") + 1] == "300"
    assert any(arg.startswith("https://") for arg in args)
    fail("curl:" + target.name)
    target.write_bytes(b"controlled-archive")
elif name == "unzip":
    fail("unzip")
    if failure != "missing_ffmpeg":
        write_binary(Path(args[args.index("-d") + 1]) / "ffmpeg")
elif name == "hdiutil":
    if args[0] == "attach":
        fail("attach")
        assert "-nobrowse" in args and "-readonly" in args
        mount = Path(args[args.index("-mountpoint") + 1])
        mount.mkdir()
        if failure != "missing_pkg":
            (mount / "fixture.pkg").write_text("controlled-package")
        state.update(active=True, mount=str(mount.resolve()))
        save()
        if failure in ("terminate_mediainfo", "parallel_build"):
            import time
            Path(os.environ["HK_BUILD_READY"]).touch()
            ready = Path(os.environ["HK_BUILD_READY"])
            for _ in range(750):
                if ready.with_name("signalled").exists():
                    break
                time.sleep(0.02)
            else:
                sys.exit(31)
        fail("attach_partial")
    elif args[0] == "info":
        if failure in ("info", "info_detached") and "mount" in state:
            sys.exit(28)
        if state["active"]:
            print(f"/dev/disk99s1\tApple_HFS\t{state['mount']}")
    elif args[0] == "detach":
        if failure in ("terminate_mediainfo", "parallel_build"):
            import time
            ready = Path(os.environ["HK_BUILD_READY"])
            ready.with_name("cleaning").touch()
            for _ in range(750):
                if ready.with_name("resume").exists():
                    break
                time.sleep(0.02)
            else:
                sys.exit(31)
        state["detaches"] += 1
        save()
        if failure in ("detach", "info"):
            sys.exit(29)
        state["active"] = failure == "detach_lies"
        save()
    else:
        raise RuntimeError(args)
elif name == "pkgutil":
    assert args[0] == "--expand-full"
    fail("pkgutil")
    if failure != "missing_mediainfo":
        write_binary(Path(args[-1]) / "Payload/usr/local/bin/mediainfo")
    else:
        Path(args[-1]).mkdir()
elif name in ("ffmpeg", "mediainfo"):
    fail("runtime:" + name)
    if failure != "empty_runtime:" + name:
        print("Controlled " + name + " version")
elif name == "swift":
    assert args == ["build", "-c", "release"], args
    fail("swift")
    output = Path.cwd() / ".build/release/kloeppler"
    output.parent.mkdir(parents=True)
    output.write_text("controlled CLI")
elif name == "xcodebuild":
    assert "SWIFT_TREAT_WARNINGS_AS_ERRORS=YES" not in args
    assert "MARKETING_VERSION=1.2.3" in args and "CODE_SIGNING_ALLOWED=NO" in args
    assert f"ARCHS={os.environ['HK_BUILD_ARCH']}" in args and "ONLY_ACTIVE_ARCH=YES" in args, args
    assert args[args.index("-destination") + 1] == "platform=macOS"
    fail("xcodebuild")
    output = Path.cwd() / "build/Build/Products/Release"
    output.mkdir(parents=True)
    if failure != "missing_app":
        app = output / "Hörbuchklöppler.app/Contents"
        app.mkdir(parents=True)
        (app / "fixture.txt").write_text("new-app")
elif name == "sign-bundle.sh":
    assert args == ["./Hörbuchklöppler.app", "-"], args
    assert (Path(args[0]) / "Contents/fixture.txt").read_text() == "new-app"
    fail("sign")
else:
    raise RuntimeError("Unbekanntes Fixture-Werkzeug: " + name)
'''


def run_case(root, name, helper_dir, *, arguments=(), failure=None, cached=True, version="1.2.3",
             architecture="arm64", success=True):
    case = root / name
    workspace = case / "workspace"
    workspace.mkdir(parents=True)
    wrappers = case / "wrappers"
    wrappers.mkdir()
    temporary = case / "temporary"
    temporary.mkdir()
    for script in ("build.sh", "script-helpers.sh"):
        shutil.copyfile(REPO / script, workspace / script)
    (workspace / "VERSION").write_text(version + "\n")
    (workspace / "HoerbuchkloepplerCore").mkdir()
    for tool in ("mktemp", "uname", "lipo", "shasum", "curl", "unzip", "hdiutil", "pkgutil", "swift", "xcodebuild", "sign-bundle.sh"):
        path = (workspace if tool == "sign-bundle.sh" else wrappers) / tool
        path.write_text(WRAPPER)
        path.chmod(0o755)
    if cached:
        for tool in ("ffmpeg", "mediainfo"):
            path = workspace / BIN_DIR / tool
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"corrupt" if cached == "corrupt" else WRAPPER.encode())
            path.chmod(0o644 if cached == "nonexecutable" else 0o755)
    old_app = workspace / APP_NAME / "Contents/fixture.txt"
    old_app.parent.mkdir(parents=True)
    old_app.write_text("previous-app")
    log, state_file = case / "calls.jsonl", case / "state.json"
    source = (REPO / "build.sh").read_text()
    ffmpeg_config = re.search(rf"^\s+{architecture}\)\n(.*?)^\s+;;$", source, re.MULTILINE | re.DOTALL)
    assert ffmpeg_config is not None, architecture
    hashes = dict(re.findall(r'(FFMPEG_ARCHIVE|FFMPEG_BINARY)_SHA256="([a-f0-9]+)"', ffmpeg_config[1]))
    hashes.update(re.findall(r'(MEDIAINFO_ARCHIVE|MEDIAINFO_BINARY)_SHA256="([a-f0-9]+)"', source))
    assert len(hashes) == 4
    env = dict(os.environ, PATH=str(wrappers) + os.pathsep + os.environ["PATH"], TMPDIR=str(temporary),
               HK_BUILD_HELPER_DIR=helper_dir,
               HK_BUILD_LOG=str(log), HK_BUILD_STATE=str(state_file), HK_BUILD_HASHES=json.dumps(hashes),
               HK_BUILD_WRAPPER=str(wrappers / "shasum"), HK_BUILD_FAIL=failure or "",
               HK_BUILD_READY=str(case / "ready"), HK_BUILD_ARCH=architecture)
    if failure in ("terminate_mediainfo", "parallel_build"):
        command = ["bash", str(workspace / "build.sh"), *arguments]
        with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              text=True, start_new_session=True) as builder:
            try:
                deadline = time.monotonic() + 15
                while builder.poll() is None and not (case / "ready").exists() and time.monotonic() < deadline:
                    time.sleep(0.02)
                assert (case / "ready").exists(), (name, "MediaInfo-DMG wurde nicht eingehängt")
                if failure == "parallel_build":
                    second_log = case / "calls-second.jsonl"
                    second_env = dict(env, HK_BUILD_LOG=str(second_log), HK_BUILD_FAIL="")
                    second = subprocess.run(command, env=second_env, capture_output=True, text=True, timeout=15)
                    assert second.returncode != 0, (second.stdout, second.stderr)
                    assert "Ein Build-, Installations- oder Release-Lauf" in second.stderr, second.stderr
                    assert "läuft bereits" in second.stderr, second.stderr
                    assert not second_log.exists(), second_log.read_text()
                builder.terminate()
                (case / "signalled").touch()
                deadline = time.monotonic() + 15
                while builder.poll() is None and not (case / "cleaning").exists() and time.monotonic() < deadline:
                    time.sleep(0.02)
                assert (case / "cleaning").exists(), (name, "DMG-Bereinigung wurde nicht erreicht")
                second_log = case / "calls-cleaning.jsonl"
                second_env = dict(env, HK_BUILD_LOG=str(second_log), HK_BUILD_FAIL="")
                second = subprocess.run(command, env=second_env, capture_output=True, text=True, timeout=15)
                assert second.returncode != 0 and "läuft bereits" in second.stderr, second.stderr
                assert not second_log.exists()
                (case / "resume").touch()
                stdout, stderr = builder.communicate(timeout=15)
            finally:
                (case / "signalled").touch()
                (case / "resume").touch()
                if builder.poll() is None:
                    builder.kill()
                    builder.wait(timeout=10)
        result = subprocess.CompletedProcess(command, builder.returncode, stdout, stderr)
        assert result.returncode == 143, (name, stdout, stderr)
        state = json.loads(state_file.read_text()) if state_file.exists() else {}
        assert not state.get("active", False) and state.get("detaches") == 1, (name, state)
        assert not list(temporary.iterdir()), (name, list(temporary.iterdir()))
        print("PASS:", name)
        return
    result = subprocess.run(["bash", str(workspace / "build.sh"), *arguments],
                            env=env, capture_output=True, text=True, timeout=30)
    calls = [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []
    state = json.loads(state_file.read_text()) if state_file.exists() else {}
    assert (result.returncode == 0) == success, (name, result.stdout, result.stderr)
    preserved = failure in ("detach", "detach_lies", "info", "info_detached")
    assert bool(list(temporary.iterdir())) == preserved, (name, result.stderr)
    assert preserved or not state.get("active", False), (name, state)
    if preserved:
        assert "temporäre Daten bleiben erhalten" in result.stderr, (name, result.stderr)
    invoked = [call["tool"] for call in calls]
    if "--help" in arguments or "--unknown" in arguments or (arguments and arguments[0] == "--workspace-locked"):
        assert not calls, name
        assert result.returncode == (0 if success else 64)
    elif success:
        deps_only = "--deps-only" in arguments
        cli_only = "--cli-only" in arguments
        assert ("swift" in invoked) == (not deps_only), name
        assert ("xcodebuild" in invoked) == (not deps_only and not cli_only), name
        assert ("sign-bundle.sh" in invoked) == (not deps_only and not cli_only), name
        assert old_app.read_text() == ("previous-app" if deps_only or cli_only else "new-app"), name
        assert invoked.count("curl") == (2 if cached is not True or "--force-deps" in arguments else 0), name
        if "curl" in invoked:
            ffmpeg_download = next(call for call in calls if call["tool"] == "curl")
            provider = {
                "arm64": "https://ffmpeg.martin-riedl.de/download/macos/arm64/",
                "x86_64": "https://evermeet.cx/ffmpeg/",
            }[architecture]
            assert any(arg.startswith(provider) for arg in ffmpeg_download["args"]), name
            assert invoked.count("lipo") == 1, name
        if not deps_only and not cli_only:
            assert invoked.index("swift") < invoked.index("xcodebuild") < invoked.index("sign-bundle.sh"), name
            assert "App gebaut:" in result.stdout
    else:
        assert "App gebaut:" not in result.stdout and "Fertig." not in result.stdout, name
        if failure != "sign":
            assert old_app.read_text() == "previous-app", name
        if failure not in ("swift", "xcodebuild", "missing_app", "sign") and version == "1.2.3":
            assert "swift" not in invoked and "xcodebuild" not in invoked, name
    print("PASS:", name)


def main():
    helper_dir = install_helper_directory(REPO)
    with tempfile.TemporaryDirectory(prefix="hk-build-fixtures-") as directory:
        root = Path(directory).resolve()
        subprocess.run(
            [str(Path(helper_dir) / "install-bundle"), "run-workspace", str(root), sys.executable, "-c", """
import os
import sys
workspace = os.stat(sys.argv[1])
for descriptor in range(3, 256):
    try:
        candidate = os.fstat(descriptor)
    except OSError:
        continue
    assert not os.path.samestat(candidate, workspace), descriptor
""", str(root)],
            check=True,
            timeout=10,
        )
        print("PASS: Build-Unterprozesse erben den Arbeitsbaum-Deskriptor nicht")
        ready = root / "nohup-ready"
        with subprocess.Popen(
            [str(Path(helper_dir) / "install-bundle"), "run-workspace", str(root), sys.executable, "-c",
             "import pathlib, signal, sys, time; "
             "assert signal.getsignal(signal.SIGHUP) == signal.SIG_IGN; "
             "pathlib.Path(sys.argv[1]).touch(); time.sleep(0.5)", str(ready)],
            preexec_fn=lambda: signal.signal(signal.SIGHUP, signal.SIG_IGN),
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        ) as ignored:
            deadline = time.monotonic() + 10
            while ignored.poll() is None and not ready.exists() and time.monotonic() < deadline:
                time.sleep(0.02)
            assert ready.exists(), "Kindprozess unter ignoriertem SIGHUP nicht bereit"
            ignored.send_signal(signal.SIGHUP)
            out, err = ignored.communicate(timeout=10)
            assert ignored.returncode == 0, (out, err)
        print("PASS: LockedChild bewahrt ignoriertes SIGHUP (nohup)")
        for name, arguments, cached in [("full_cached", (), True), ("deps_only", ("--deps-only",), False),
                                       ("cli_only", ("--cli-only",), True), ("force_deps", ("--force-deps",), True),
                                       ("corrupt_cache", ("--deps-only",), "corrupt"),
                                       ("nonexecutable_cache", ("--deps-only",), "nonexecutable")]:
            run_case(root, name, helper_dir, arguments=arguments, cached=cached)
        run_case(root, "intel_deps", helper_dir, arguments=("--deps-only",), cached=False, architecture="x86_64")
        for failure in ("curl:ffmpeg.zip", "unzip", "missing_ffmpeg", "checksum:FFMPEG_ARCHIVE", "checksum:FFMPEG_BINARY", "lipo",
                        "curl:mediainfo.dmg", "checksum:MEDIAINFO_ARCHIVE", "attach", "attach_partial", "missing_pkg", "pkgutil",
                        "detach", "detach_lies", "info", "info_detached", "missing_mediainfo", "checksum:MEDIAINFO_BINARY",
                        "runtime:ffmpeg", "runtime:mediainfo", "empty_runtime:ffmpeg", "empty_runtime:mediainfo"):
            run_case(root, failure.replace(":", "_"), helper_dir, failure=failure, cached=False, success=False)
        for failure in ("swift", "xcodebuild", "missing_app", "sign"):
            run_case(root, failure, helper_dir, failure=failure, success=False)
        run_case(root, "terminate_mediainfo", helper_dir, arguments=("--deps-only",),
                 failure="terminate_mediainfo", cached=False, success=False)
        run_case(root, "parallel_build", helper_dir, arguments=("--deps-only",),
                 failure="parallel_build", cached=False, success=False)
        run_case(root, "invalid_workspace_locked_missing", helper_dir, arguments=("--workspace-locked",), success=False)
        run_case(root, "invalid_workspace_locked_empty", helper_dir, arguments=("--workspace-locked", ""), success=False)
        run_case(root, "invalid_version", helper_dir, version="../../invalid", success=False)
        run_case(root, "unknown_option", helper_dir, arguments=("--unknown",), success=False)
        run_case(root, "help", helper_dir, arguments=("--help",))


if __name__ == "__main__":
    main()
