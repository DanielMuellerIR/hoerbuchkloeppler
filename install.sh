#!/usr/bin/env bash
#
# install.sh — Hörbuchklöppler als notarisierten Build nach /Applications
# installieren.
#
# Unterschied zu build.sh: build.sh erzeugt einen schnellen, nur ad-hoc
# signierten Entwicklungs-Build im Projekt-Root (./Hörbuchklöppler.app) zum
# Testen. install.sh erzeugt die BEWUSST installierte Fassung: mit Developer ID
# + Hardened Runtime signiert, bei Apple notarisiert, Ticket angeheftet, nach
# /Applications kopiert. Diese Version startet ohne Gatekeeper-Meckern — auch
# auf anderen Macs.
#
# Ablauf: build.sh  →  signieren (innen→außen)  →  notarisieren  →  stapeln  →
#         nach /Applications kopieren  →  verifizieren.
#
# Bei Erfolg lautet die letzte Zeile maschinenlesbar:
#   INSTALL OK: /Applications/Hörbuchklöppler.app (<version>)
#
# Voraussetzungen:
#   - Xcode + Command-Line-Tools (wie bei build.sh).
#   - Ein „Developer ID Application"-Zertifikat im Schlüsselbund (wird
#     automatisch gefunden; per HOERBUCHKLOEPPLER_SIGN_IDENTITY überschreibbar).
#   - Ein notarytool-Keychain-Profil (pro Mac lokal). Name über NOTARY_PROFILE
#     oder clone-lokale Git-Config; siehe notary-profile.sh.
#
# Aufruf:
#   ./install.sh                          # Profil aus NOTARY_PROFILE/Git-Config
#   NOTARY_PROFILE=<profil> ./install.sh  # anderes Keychain-Profil
#   ./install.sh --no-notarize            # nur Developer-ID-signierten Test-Build
#                                         #   im Projekt erzeugen; installiert nie
#                                         #   nach /Applications
#   ./install.sh --no-install             # baut, signiert und notarisiert das
#                                         #   Bundle im Projekt-Root, fasst
#                                         #   /Applications aber nicht an (der
#                                         #   Ausstieg, den release.sh nutzt)
#   ./install.sh --help
#
# GPL-Hinweis: Der installierte Build bündelt ffmpeg (GPL-3.0). Das ist für den
# Eigengebrauch bzw. die eigenen Macs gedacht — dieses Projekt verteilt bewusst
# keine fertigen Binaries öffentlich (siehe README / THIRD-PARTY-NOTICES.md).
#
# Die Installation läuft ohne GUI. Fehlt das Notary-Profil in einer
# nichtinteraktiven Sitzung, endet das Skript mit einer Anleitung. Fehler
# melden einen Exit-Code ungleich null.

set -euo pipefail

APP_NAME="Hörbuchklöppler"
APP="./${APP_NAME}.app"
DEST="${HOERBUCHKLOEPPLER_INSTALL_DEST:-/Applications/${APP_NAME}.app}"
INSTALL_TOOL=""
INSTALL_TARGET=""

case "${1:-}" in
  --workspace-locked)
    if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
      echo "Ungültige interne Option: --workspace-locked" >&2
      exit 64
    fi
    INSTALL_TOOL="$2"
    shift 2
    if [ "${1:-}" = --initial-target ]; then
      if [ "$#" -lt 4 ] || [ -z "${2:-}" ] || [ -z "${3:-}" ] || [ -z "${4:-}" ]; then
        echo "Ungültige interne Option: --initial-target" >&2
        exit 64
      fi
      DEST="$2"
      INITIAL_PARENT="$3"
      INITIAL_DEST="$4"
      shift 4
    fi
    ;;
  --install-target)
    if [ "$#" -lt 3 ] || [ -z "${2:-}" ] || [ -z "${3:-}" ]; then
      echo "Ungültige interne Option: --install-target" >&2
      exit 64
    fi
    INSTALL_TOOL="$2"
    INSTALL_TARGET="$3"
    shift 3
    ;;
esac

NOTARIZE=1
INSTALL=1
for arg in "$@"; do
  case "$arg" in
    --no-notarize) NOTARIZE=0 ;;
    # --no-install liefert genau das, was release.sh braucht: ein fertig
    # signiertes und notarisiertes Bundle im Projekt-Root, ohne /Applications
    # anzufassen.
    --no-install) INSTALL=0 ;;
    -h|--help) sed -n '/^# install\.sh/,/^$/s/^# \{0,1\}//p' "$0"; exit 0 ;;
    *) echo "Unbekannte Option: $arg" >&2
       echo "Aufruf: ./install.sh [--no-notarize] [--no-install] [--help]" >&2; exit 64 ;;
  esac
done
cd "$(dirname "$0")"

log() { printf '\033[1;34m==>\033[0m %s\n' "$1"; }

# shellcheck source=script-helpers.sh
source "./script-helpers.sh"

# Ein benutzerdefiniertes Testziel darf den späteren Staging-Pfad nicht auf ein
# breites oder unerwartetes Dateisystemziel lenken. `--no-install` braucht diese
# Prüfung nicht, weil dieser Modus DEST überhaupt nicht anfasst.
if [ "$INSTALL" -eq 1 ] && [ "$NOTARIZE" -eq 1 ] && [ -z "$INSTALL_TOOL" ]; then
  case "$DEST" in
    /*/*.app) ;;
    *) echo "✗ Installationsziel muss ein absoluter .app-Pfad unterhalb eines Ordners sein: $DEST" >&2
       exit 1 ;;
  esac
  DEST_BASENAME="$(basename "$DEST")"
  DEST_PARENT_INPUT="$(dirname "$DEST")"
  if ! DEST_PARENT="$(cd "$DEST_PARENT_INPUT" 2>/dev/null && pwd -P)"; then
    echo "✗ Elternordner des Installationsziels fehlt: $DEST_PARENT_INPUT" >&2
    exit 1
  fi
  [ "$DEST_PARENT" != "/" ] \
    || { echo "✗ Installation direkt unter / ist nicht erlaubt: $DEST" >&2; exit 1; }
  # Normalisieren, damit spätere dirname-/basename-Aufrufe nicht erneut `..`
  # oder einen Symlink-Elternpfad interpretieren müssen.
  DEST="$DEST_PARENT/$DEST_BASENAME"
  # Schon das Kompilieren des Helfers bietet Zeit für einen zweiten Installationslauf.
  if ! INITIAL_PARENT="$(LC_ALL=C /usr/bin/stat -f '%HT:%d:%i' "$DEST_PARENT")" \
    || [[ "$INITIAL_PARENT" != Directory:* ]]; then
    echo "✗ Elternordner des Installationsziels ist nicht sicher erreichbar: $DEST_PARENT" >&2
    exit 1
  fi
  if INITIAL_DEST="$(LC_ALL=C /usr/bin/stat -f '%HT:%d:%i' "$DEST" 2>/dev/null)"; then
    [[ "$INITIAL_DEST" == Directory:* ]] \
      || { echo "✗ Installationsziel muss ein unverlinkter App-Ordner sein: $DEST" >&2; exit 1; }
  elif [ -e "$DEST" ] || [ -L "$DEST" ]; then
    echo "✗ Installationsziel kann nicht eindeutig gelesen werden: $DEST" >&2
    exit 1
  else
    INITIAL_DEST="missing"
  fi
fi

# ── Notar-Profil VOR dem teuren Build prüfen (schneller Fehlschlag) ──────────
if [ -z "$INSTALL_TOOL" ]; then
  if [ "$NOTARIZE" -eq 1 ]; then
    # shellcheck source=notary-profile.sh
    source "./notary-profile.sh"
    hoerbuchkloeppler_require_notary_profile
    if [ "$INSTALL" -eq 1 ]; then
      hoerbuchkloeppler_run_workspace ./install.sh --initial-target "$DEST" \
        "${INITIAL_PARENT#Directory:}" "${INITIAL_DEST#Directory:}" "$@"
    fi
  fi
  hoerbuchkloeppler_run_workspace ./install.sh "$@"
fi
# Top-Level-Signal-Trap für den gesperrten Arbeitsbaum-Pfad: Bei SIGTERM/SIGINT
# beendet sich die Shell erst, nachdem Subshells (build.sh, notarize_app) ihre
# eigenen EXIT-Cleanups abgeschlossen haben.
hoerbuchkloeppler_exit_on_signal

verify_bundle() {
  local bundle="$1" label="$2" bin="$1/Contents/Resources/HoerbuchkloepplerCore_HoerbuchkloepplerCore.bundle/Contents/Resources/bin"
  codesign --verify --deep --strict "$bundle"
  xcrun stapler validate "$bundle"
  spctl --assess --type execute -vv "$bundle" 2>&1 | sed 's/^/    /'
  "$bin/ffmpeg" -version >/dev/null 2>&1 \
    || { echo "✗ Gebündeltes ffmpeg startet in $label nicht." >&2; exit 1; }
  "$bin/mediainfo" --Version >/dev/null 2>&1 \
    || { echo "✗ Gebündeltes mediainfo startet in $label nicht." >&2; exit 1; }
}

bundle_executable_name() {
  local name
  name="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$APP/Contents/Info.plist" 2>/dev/null || true)"
  case "$name" in
    ""|*/*) echo "✗ Build-Ergebnis enthält keinen sicheren CFBundleExecutable-Namen." >&2; return 1 ;;
  esac
  printf '%s\n' "$name"
}

build_signed_bundle() {
  local sign_identity="${HOERBUCHKLOEPPLER_SIGN_IDENTITY:-}"
  if [ -z "$sign_identity" ]; then
    sign_identity="$(hoerbuchkloeppler_find_sign_identity)"
  fi
  if [ -z "$sign_identity" ]; then
    echo "✗ Kein 'Developer ID Application'-Zertifikat im Schlüsselbund gefunden." >&2
    echo "  Ohne Developer ID kann nicht signiert/notarisiert werden." >&2
    exit 1
  fi
  log "Signatur-Identität: $sign_identity"

  # ── 1. Release-Build (baut Core/CLI/App; App landet ad-hoc im Projekt-Root) ──
  ./build.sh --workspace-locked "$INSTALL_TOOL"
  [ -d "$APP" ] || { echo "✗ Build-Ergebnis fehlt: $APP" >&2; exit 1; }
  bundle_executable_name >/dev/null

  # ── 2. Mit Developer ID + Hardened Runtime signieren (innen→außen) ───────────
  log "Signiere Bundle mit Developer ID + Hardened Runtime (eingebettete Programme → App)…"
  ./sign-bundle.sh "$APP" "$sign_identity"

  # ── 3. Notarisieren (optional): als ZIP hochladen, --wait blockt bis fertig ──
  if [ "$NOTARIZE" -eq 1 ]; then
    log "Notarisiere via Profil '$NOTARY_PROFILE' (wartet auf Apple, ~1–10 Min)…"
    notarize_app() (
      set -euo pipefail
      local temp_dir zip
      temp_dir="$(mktemp -d)"
      zip="$temp_dir/${APP_NAME}.zip"
      trap 'rm -rf "$temp_dir"' EXIT
      hoerbuchkloeppler_exit_on_signal
      ditto -c -k --keepParent "$APP" "$zip"
      xcrun notarytool submit "$zip" --keychain-profile "$NOTARY_PROFILE" --wait
    )
    notarize_app
    # Ticket ans Bundle heften → validiert auch OFFLINE (ohne Netz).
    log "Hefte Notarisierungs-Ticket ans Bundle…"
    xcrun stapler staple "$APP"
  else
    log "⚠ --no-notarize: nur Developer-ID-signierter Test-Build (kein Notary-Ticket)."
  fi

  # Die Signatur des Build-Artefakts immer prüfen. Ohne Notarisierung endet der
  # Schnellpfad HIER: Er darf weder eine laufende App beenden noch unter
  # /Applications löschen oder kopieren.
  if [ "$NOTARIZE" -eq 0 ]; then
    codesign --verify --deep --strict "$APP"
    VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist" 2>/dev/null || echo "?")"
    echo
    echo "TEST BUILD OK: $APP ($VERSION) — nicht installiert"
    exit 0
  fi
}

verify_source_bundle() {
  # Gatekeeper muss das tatsächlich zu installierende Quell-Bundle akzeptieren,
  # bevor der Installationspfad irgendeine Mutation unter /Applications ausführt.
  log "Prüfe Notarisierung und Gatekeeper-Freigabe des Build-Artefakts…"
  # Vor jeder Mutation unter /Applications beide tatsächlich eingebetteten
  # Laufzeitprogramme starten. Ein bloß vorhandenes oder signiertes Binary kann
  # trotzdem durch eine falsche Architektur oder beschädigte Payload unbrauchbar
  # sein.
  verify_bundle "$APP" "der gebauten App"
  log "Gebündelte Laufzeitprogramme im Build-Artefakt sind ausführbar."
}

install_target_bundle() {
  verify_source_bundle
  # ── 4. Nach /Applications installieren (laufende Ziel-Instanz vorher beenden) ─
  install_target() {
    "$INSTALL_TOOL" "$INSTALL_TARGET" "$@"
  }
  install_target require-original
  DEST="$(install_target destination-path)"

  # Nur Prozesse des tatsächlich zu ersetzenden Bundles beenden. Ein pauschales
  # `pkill -x` träfe auch einen Test-Build aus diesem oder einem anderen Worktree.
  DEST_EXECUTABLE_NAME="$(bundle_executable_name)"
  if [ -f "$DEST/Contents/Info.plist" ]; then
    installed_executable_name="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$DEST/Contents/Info.plist" 2>/dev/null || true)"
    case "$installed_executable_name" in
      ""|*/*) ;;
      *) DEST_EXECUTABLE_NAME="$installed_executable_name" ;;
    esac
  fi
  DEST_EXECUTABLE=""
  if [ -d "$DEST/Contents/MacOS" ]; then
    DEST_EXECUTABLE_DIR="$(cd "$DEST/Contents/MacOS" && pwd -P)"
    DEST_EXECUTABLE="$DEST_EXECUTABLE_DIR/$DEST_EXECUTABLE_NAME"
  fi
  destination_pids=()
  destination_identities=()
  process_is_original_destination() {
    hoerbuchkloeppler_process_matches_snapshot "$1" "$2" "$DEST_EXECUTABLE"
  }
  if [ -n "$DEST_EXECUTABLE" ]; then
    process_list="$(hoerbuchkloeppler_ps -A -o pid= -o lstart= -o comm=)"
    while read -r pid candidate; do
      [[ "$pid" =~ ^[1-9][0-9]*$ ]] || continue
      hoerbuchkloeppler_snapshot_targets_executable "$candidate" "$DEST_EXECUTABLE" || continue
      process_snapshot="$(hoerbuchkloeppler_process_snapshot "$pid")"
      if hoerbuchkloeppler_snapshot_targets_executable "$process_snapshot" "$DEST_EXECUTABLE"; then
        destination_pids+=("$pid")
        destination_identities+=("$process_snapshot")
      fi
    done <<< "$process_list"
  fi
  if [ "${#destination_pids[@]}" -gt 0 ]; then
    log "Beende laufende ${APP_NAME}-Instanz aus $DEST"
    for index in "${!destination_pids[@]}"; do
      pid="${destination_pids[$index]}"
      if process_is_original_destination "$pid" "${destination_identities[$index]}"; then
        kill "$pid" 2>/dev/null || true
      fi
    done
    for _ in {1..50}; do
      still_running=0
      for index in "${!destination_pids[@]}"; do
        pid="${destination_pids[$index]}"
        if process_is_original_destination "$pid" "${destination_identities[$index]}"; then
          still_running=1; break
        fi
      done
      [ "$still_running" -eq 0 ] && break
      sleep 0.1
    done
    for index in "${!destination_pids[@]}"; do
      pid="${destination_pids[$index]}"
      if process_is_original_destination "$pid" "${destination_identities[$index]}"; then
        kill -KILL "$pid" 2>/dev/null || true
      fi
    done
    for _ in {1..20}; do
      still_running=0
      for index in "${!destination_pids[@]}"; do
        pid="${destination_pids[$index]}"
        if process_is_original_destination "$pid" "${destination_identities[$index]}"; then
          still_running=1; break
        fi
      done
      [ "$still_running" -eq 0 ] && break
      sleep 0.1
    done
    [ "$still_running" -eq 0 ] \
      || { echo "✗ Laufende Ziel-App konnte nicht beendet werden: $DEST" >&2; exit 1; }
  fi
  STAGED="$(install_target staging-path)"
  STAGED_IDENTITY=""
  REPLACE_STARTED=0

  rollback_install() {
    local status="$?"
    trap - EXIT
    if [ -n "$STAGED_IDENTITY" ]; then
      if [ "$REPLACE_STARTED" -eq 1 ]; then
        install_target rollback "$STAGED_IDENTITY" || true
      fi
      install_target discard "$STAGED_IDENTITY" \
        || echo "⚠ Staging konnte nicht eindeutig zugeordnet werden und bleibt erhalten: $STAGED" >&2
    fi
    exit "$status"
  }
  trap rollback_install EXIT
  hoerbuchkloeppler_exit_on_signal
  STAGED_IDENTITY="$(install_target stage)"
  ditto "$APP" "$STAGED"

  # Die tatsächlich kopierte Staging-App vollständig prüfen. Nur so kann ein
  # Kopierfehler nicht erst auffallen, nachdem die vorige Installation ersetzt ist.
  verify_bundle "$STAGED" "der Staging-Kopie"

  REPLACE_STARTED=1
  install_target replace "$STAGED_IDENTITY"

  # ── 5. Signatur, Ticket, Gatekeeper und Laufzeitprogramme am Ziel prüfen ────
  verify_bundle "$DEST" "der installierten App"
  log "Gebündelte Laufzeitprogramme im installierten Bundle sind ausführbar."

  # Erst nach allen Zielprüfungen ist das alte Bundle entbehrlich.
  install_target require-installed "$STAGED_IDENTITY"
  trap - EXIT
  install_target cleanup "$STAGED_IDENTITY"

  VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$DEST/Contents/Info.plist" 2>/dev/null || echo "?")"
  echo
  echo "INSTALL OK: $DEST ($VERSION)"
}

if [ -n "$INSTALL_TARGET" ]; then
  install_target_bundle
  exit 0
fi

if [ "$INSTALL" -eq 1 ] && [ "$NOTARIZE" -eq 1 ]; then
  INSTALL_TARGET="$("$INSTALL_TOOL" capture "$(dirname "$DEST")" "$(basename "$DEST")" "$$" \
    "$INITIAL_PARENT" "$INITIAL_DEST")"
fi
build_signed_bundle

if [ "$INSTALL" -eq 1 ]; then
  exec "$INSTALL_TOOL" run-locked "$INSTALL_TARGET" "$BASH" ./install.sh \
    --install-target "$INSTALL_TOOL" "$INSTALL_TARGET"
fi

# Ausstieg für release.sh: notarisiert, aber /Applications bleibt unberührt.
verify_source_bundle
VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist" 2>/dev/null || echo "?")"
echo
echo "BUILD OK: $APP ($VERSION) — notarisiert, nicht installiert"
