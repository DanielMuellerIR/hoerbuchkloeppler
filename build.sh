#!/usr/bin/env bash
#
# build.sh — Hörbuchklöppler bauen.
#
# Lädt die externen Binaries (ffmpeg, mediainfo) von ihren Anbietern — sie
# liegen bewusst NICHT im Repo (Lizenz und Größe, siehe docs/dependencies.md)
# — und baut anschließend Core/CLI (Swift Package) sowie die SwiftUI-App. Die
# fertige `.app` landet zum bequemen Testen im Repo-Root.
#
# Aufruf:
#   ./build.sh                 # Binaries holen (falls fehlen) + CLI + App bauen
#   ./build.sh --cli-only      # nur Binaries + Core/CLI (kein Xcode/App-Build)
#   ./build.sh --deps-only     # nur die Binaries herunterladen
#   ./build.sh --force-deps    # Binaries neu laden, auch wenn schon vorhanden
#
# Läuft ohne GUI. Ein Fehler ergibt einen Exit-Code ungleich null.

set -euo pipefail

BIN_DIR="HoerbuchkloepplerCore/Sources/HoerbuchkloepplerCore/Resources/bin"
MEDIAINFO_VERSION="26.05"   # bei Bedarf mit URL + beiden Prüfsummen zusammen aktualisieren
MEDIAINFO_URL="https://mediaarea.net/download/binary/mediainfo/${MEDIAINFO_VERSION}/MediaInfo_CLI_${MEDIAINFO_VERSION}_Mac.dmg"
MEDIAINFO_ARCHIVE_SHA256="507605a7c8f1054a6996d99a4ef5b5a0711cfbf2f8ca2ef5161d6ee701ea8015"
MEDIAINFO_BINARY_SHA256="d070140e4d60b3f49aae1cab752d77dc3611aac451b6109b9d2b1812b602b17e"

WORKSPACE_LOCKED=0
if [ "${1:-}" = --workspace-locked ]; then
    if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
        echo "Ungültige interne Option: --workspace-locked" >&2
        exit 64
    fi
    WORKSPACE_LOCKED=1
    shift 2
fi
CLI_ONLY=0; DEPS_ONLY=0; FORCE_DEPS=0
for arg in "$@"; do
    case "$arg" in
        --cli-only)   CLI_ONLY=1 ;;
        --deps-only)  DEPS_ONLY=1 ;;
        --force-deps) FORCE_DEPS=1 ;;
        -h|--help)    sed -n '/^# build\.sh/,/^$/s/^# \{0,1\}//p' "$0"; exit 0 ;;
        *) echo "Unbekannte Option: $arg" >&2; exit 64 ;;
    esac
done
cd "$(dirname "$0")"

log() { printf '\033[1;34m==>\033[0m %s\n' "$1"; }

# shellcheck source=script-helpers.sh
source "./script-helpers.sh"

verify_sha256() {
    local file="$1" expected="$2" label="$3" actual
    actual="$(shasum -a 256 "$file" | awk '{print $1}')"
    if [[ "$actual" != "$expected" ]]; then
        echo "Fehler: SHA-256-Prüfung für $label fehlgeschlagen." >&2
        echo "  erwartet: $expected" >&2
        echo "  erhalten: $actual" >&2
        return 1
    fi
}

binary_matches_sha256() {
    local file="$1" expected="$2"
    [[ -f "$file" && -x "$file" ]] \
        && [[ "$(shasum -a 256 "$file" | awk '{print $1}')" == "$expected" ]]
}

select_ffmpeg_archive() {
    FFMPEG_ARCH="$(uname -m)"
    case "$FFMPEG_ARCH" in
        arm64)
            FFMPEG_VERSION="9.1"
            FFMPEG_URL="https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_${FFMPEG_VERSION}/ffmpeg.zip"
            FFMPEG_ARCHIVE_SHA256="1f66e9a690a7f1c9e60b012379f8869c11818d1797f45b21dbb2f2564ba61ae1"
            FFMPEG_BINARY_SHA256="bc18dd239c4e699e080f0d92d3707004a160da54e12f8d4946e4145080143d40"
            ;;
        x86_64)
            FFMPEG_VERSION="8.1.2"
            FFMPEG_URL="https://evermeet.cx/ffmpeg/ffmpeg-${FFMPEG_VERSION}.zip"
            FFMPEG_ARCHIVE_SHA256="e91df72a1ee7c26606f90dd2dd4dcccc6a75140ff9ea6fdd50faae828b82ba69"
            FFMPEG_BINARY_SHA256="60725ea0467ccaf900bf294d3567c302a802dc661f03bdde6aa7ecc9ccf05c4f"
            ;;
        *)
            echo "Fehler: Keine FFmpeg-Version für die Build-Architektur $FFMPEG_ARCH." >&2
            return 1
            ;;
    esac
}

fetch_ffmpeg() (
    set -euo pipefail
    log "Lade ffmpeg ${FFMPEG_VERSION} (${FFMPEG_ARCH}) …"
    local tmp
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    hoerbuchkloeppler_exit_on_signal
    curl -fSL --retry 3 --max-time 300 "$FFMPEG_URL" -o "$tmp/ffmpeg.zip"
    verify_sha256 "$tmp/ffmpeg.zip" "$FFMPEG_ARCHIVE_SHA256" "ffmpeg-Archiv"
    unzip -q -o "$tmp/ffmpeg.zip" -d "$tmp"
    verify_sha256 "$tmp/ffmpeg" "$FFMPEG_BINARY_SHA256" "ffmpeg-Binary"
    # Apples lipo liest nach -verify_arch alle weiteren Argumente als Architekturen.
    if ! lipo "$tmp/ffmpeg" -verify_arch "$FFMPEG_ARCH"; then
        echo "Fehler: Das geprüfte ffmpeg-Binary enthält keinen Code für $FFMPEG_ARCH." >&2
        exit 1
    fi
    mv "$tmp/ffmpeg" "$BIN_DIR/ffmpeg"
    chmod +x "$BIN_DIR/ffmpeg"
)

fetch_mediainfo() (
    set -euo pipefail
    log "Lade mediainfo CLI ${MEDIAINFO_VERSION} (mediaarea, universal) …"
    local tmp mnt mount_state
    tmp="$(mktemp -d)"
    tmp="$(cd "$tmp" && pwd -P)"
    mnt="$tmp/mnt"
    cleanup_mediainfo_download() {
        local state=0
        # Auch attach kann nach dem Einhängen fehlschlagen. Daher den wirklichen
        # Zustand prüfen, statt nur einen Erfolgsmarker des Aufrufs zu verwenden.
        hoerbuchkloeppler_mount_is_active "$mnt" || state=$?
        if [[ "$state" == 0 ]]; then
            hdiutil detach "$mnt" -force >/dev/null 2>&1 || true
        fi
        state=0
        hoerbuchkloeppler_mount_is_active "$mnt" || state=$?
        if [[ "$state" != 1 ]]; then
            echo "Warnung: MediaInfo-DMG ist eingehängt oder sein Status unbekannt; temporäre Daten bleiben erhalten: $tmp" >&2
            return
        fi
        rm -rf "$tmp"
    }
    trap cleanup_mediainfo_download EXIT
    hoerbuchkloeppler_exit_on_signal
    curl -fSL --retry 3 --max-time 300 "$MEDIAINFO_URL" -o "$tmp/mediainfo.dmg"
    verify_sha256 "$tmp/mediainfo.dmg" "$MEDIAINFO_ARCHIVE_SHA256" "MediaInfo-Archiv"
    hdiutil attach "$tmp/mediainfo.dmg" -nobrowse -readonly -mountpoint "$mnt" >/dev/null
    # Das DMG enthält keinen losen Binary, sondern einen Installer 'mediainfo.pkg'.
    # Payload entpacken (ohne zu installieren) und die Binary herausziehen.
    local pkg; pkg="$(find "$mnt" -maxdepth 1 -name '*.pkg' -print -quit)"
    if [[ -z "$pkg" ]]; then
        echo "Fehler: kein .pkg im mediainfo-DMG gefunden." >&2; exit 1
    fi
    pkgutil --expand-full "$pkg" "$tmp/expanded" >/dev/null
    hdiutil detach "$mnt" >/dev/null
    mount_state=0
    hoerbuchkloeppler_mount_is_active "$mnt" || mount_state=$?
    if [[ "$mount_state" != 1 ]]; then
        echo "Fehler: MediaInfo-DMG ist eingehängt oder sein Status unbekannt." >&2
        exit 1
    fi
    local found; found="$(find "$tmp/expanded" -type f -name mediainfo -print -quit)"
    if [[ -z "$found" ]]; then
        echo "Fehler: 'mediainfo'-Binary im pkg-Payload nicht gefunden." >&2; exit 1
    fi
    verify_sha256 "$found" "$MEDIAINFO_BINARY_SHA256" "MediaInfo-Binary"
    cp "$found" "$BIN_DIR/mediainfo"
    chmod +x "$BIN_DIR/mediainfo"
)

ensure_deps() {
    select_ffmpeg_archive
    mkdir -p "$BIN_DIR"
    if [[ "$FORCE_DEPS" == 1 ]] || ! binary_matches_sha256 "$BIN_DIR/ffmpeg" "$FFMPEG_BINARY_SHA256"; then
        fetch_ffmpeg
    else
        log "ffmpeg ${FFMPEG_VERSION} (${FFMPEG_ARCH}) schon vorhanden und geprüft."
    fi
    if [[ "$FORCE_DEPS" == 1 ]] || ! binary_matches_sha256 "$BIN_DIR/mediainfo" "$MEDIAINFO_BINARY_SHA256"; then
        fetch_mediainfo
    else
        log "mediainfo ${MEDIAINFO_VERSION} schon vorhanden und geprüft."
    fi

    local ffmpeg_version mediainfo_version
    if ! ffmpeg_version="$("$BIN_DIR/ffmpeg" -version 2>/dev/null)" || [[ -z "$ffmpeg_version" ]]; then
        echo "Fehler: Das geprüfte ffmpeg-Binary startet nicht." >&2
        return 1
    fi
    if ! mediainfo_version="$("$BIN_DIR/mediainfo" --Version 2>/dev/null)" || [[ -z "$mediainfo_version" ]]; then
        echo "Fehler: Das geprüfte MediaInfo-Binary startet nicht." >&2
        return 1
    fi
    log "ffmpeg:    ${ffmpeg_version%%$'\n'*}"
    log "mediainfo: ${mediainfo_version//$'\n'/ }"
}

build_cli() {
    log "Baue Core + CLI (swift build -c release) …"
    ( cd HoerbuchkloepplerCore && swift build -c release )
    log "CLI gebaut: HoerbuchkloepplerCore/.build/release/kloeppler"
}

build_app() {
    # VERSION-Datei ist die einzige Quelle der Wahrheit — stempelt die App-Version.
    local version
    version="$(hoerbuchkloeppler_read_version)"
    log "Baue App (xcodebuild, Release, macOS) — Version ${version} …"
    # Festes App-Scheme (nicht das Library-Scheme 'HoerbuchkloepplerCore' oder das
    # CLI-Scheme 'kloeppler') + macOS-Destination, sonst rät xcodebuild iOS-Simulatoren.
    # Die gebündelte App wird passend zum geladenen FFmpeg für genau eine
    # Architektur gebaut, damit kein Universal-Bundle ein Single-Arch-FFmpeg trägt.
    rm -rf build
    xcodebuild -project "Hörbuchklöppler.xcodeproj" -scheme "Hörbuchklöppler" \
        -destination 'platform=macOS' \
        -configuration Release -derivedDataPath build \
        ARCHS="$FFMPEG_ARCH" ONLY_ACTIVE_ARCH=YES \
        MARKETING_VERSION="$version" \
        CODE_SIGNING_ALLOWED=NO build >/dev/null
    local app; app="$(find build/Build/Products -maxdepth 2 -name '*.app' -print -quit)"
    if [[ -z "$app" ]]; then echo "Fehler: gebaute .app nicht gefunden." >&2; exit 1; fi
    rm -rf "./$(basename "$app")"
    cp -R "$app" "./$(basename "$app")"
    # Xcode erzeugt bei deaktiviertem Signing nur eine linker-signierte
    # Programmdatei, aber kein versiegeltes Bundle. Für den lokalen Test-Build
    # alle verschachtelten Programme und die App korrekt ad-hoc signieren.
    ./sign-bundle.sh "./$(basename "$app")" -
    log "App gebaut: ./$(basename "$app")  (zum Testen: open \"./$(basename "$app")\")"
}

if [ "$WORKSPACE_LOCKED" -eq 0 ]; then
    hoerbuchkloeppler_run_workspace ./build.sh "$@"
fi
# Signal-Trap auf Top-Level: Bei SIGTERM/SIGINT wartet diese Shell erst auf
# laufende Subshells (z. B. MediaInfo-DMG-Cleanup), bevor die Sperre fällt.
hoerbuchkloeppler_exit_on_signal
ensure_deps
[[ "$DEPS_ONLY" == 1 ]] && { log "Fertig (nur Binaries)."; exit 0; }
build_cli
[[ "$CLI_ONLY" == 1 ]] && { log "Fertig (CLI). App-Build übersprungen."; exit 0; }
build_app
log "Fertig."
