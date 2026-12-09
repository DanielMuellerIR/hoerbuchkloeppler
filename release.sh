#!/usr/bin/env bash
#
# release.sh — notarisiertes DMG für die EIGENEN Macs bauen.
#
# ⚠ WICHTIG — dieses DMG wird NIE veröffentlicht.
# Der Build bündelt ffmpeg unter der GPL-3.0. Wer ein solches Binary weitergibt,
# muss den vollständigen entsprechenden Quelltext mitliefern und die Weitergabe
# unter GPL-Bedingungen stellen. Dieses Projekt tut das bewusst nicht (siehe
# README und THIRD-PARTY-NOTICES.md). Das DMG hier ist ausschließlich der bequeme
# Weg, denselben notarisierten Stand auf einen weiteren eigenen Mac zu bringen.
# Deshalb gibt es hier bewusst KEINEN --publish-Pfad, keinen GitHub-Upload und
# keinen Tag. Bitte auch keinen nachrüsten.
#
# Die drei Einstiegspunkte des Projekts trennen bewusst:
#   ./build.sh     schneller ad-hoc signierter Entwicklungs-Build im Projekt-Root
#   ./install.sh   baut, signiert, notarisiert und installiert nach /Applications
#   ./release.sh   baut, signiert, notarisiert und packt das DMG — installiert nie
#
# Zuerst bekommt die App ihr eigenes Notary-Ticket, dann das DMG. Nur so startet
# sie auch dann sauber, wenn jemand sie aus dem Image herauszieht — ein Ticket
# allein am DMG reicht dafür nicht.
#
# Voraussetzungen: wie install.sh (Developer-ID-Zertifikat, notarytool-Profil
# über NOTARY_PROFILE oder clone-lokale Git-Config; siehe notary-profile.sh).
#
# Aufruf:
#   ./release.sh                     # vollständiger Lauf
#   ./release.sh --no-finder-layout  # ohne Finder-Fensterlayout (headless)
#
# Bei Erfolg lautet die letzte Zeile maschinenlesbar:
#   RELEASE OK: <pfad-zum-dmg> (<version>)
set -euo pipefail

INSTALL_TOOL=""
if [ "${1:-}" = --workspace-locked ]; then
  if [ "$#" -lt 2 ] || [ -z "${2:-}" ]; then
    echo "Ungültige interne Option: --workspace-locked" >&2
    exit 64
  fi
  INSTALL_TOOL="$2"
  shift 2
fi
FINDER_LAYOUT=1
for arg in "$@"; do
  case "$arg" in
    --no-finder-layout) FINDER_LAYOUT=0 ;;
    -h|--help) sed -n '/^# release\.sh/,/^$/s/^# \{0,1\}//p' "$0"; exit 0 ;;
    *) echo "Unbekannte Option: $arg" >&2
       echo "Aufruf: ./release.sh [--no-finder-layout] [--help]" >&2; exit 64 ;;
  esac
done
cd "$(dirname "$0")"

APP_NAME="Hörbuchklöppler"
APP="./${APP_NAME}.app"
VOLNAME="$APP_NAME"
# shellcheck source=script-helpers.sh
source "./script-helpers.sh"
VERSION="$(hoerbuchkloeppler_read_version)"
if [ -z "$INSTALL_TOOL" ]; then
  # Die interaktive Einrichtung braucht den Vordergrund des Terminals.
  # shellcheck source=notary-profile.sh
  source "./notary-profile.sh"
  hoerbuchkloeppler_require_notary_profile
  hoerbuchkloeppler_run_workspace ./release.sh "$@"
fi
# build.sh leert build/ bei jedem App-Build. Fertige Images liegen in dist/
# und tragen die Zielarchitektur im Namen (passend zum gebündelten FFmpeg).
DIST="dist"
ARCH="$(uname -m)"
DMG="$DIST/${APP_NAME}-${VERSION}-${ARCH}.dmg"
# Unfertige Zwischenstände tragen eigene Namen; der endgültige DMG-Pfad
# entsteht erst nach bestandener Signatur-/Notary-/Gatekeeper-Prüfung durch
# atomares Umbenennen. So bleibt ein früheres gutes DMG bei einem Fehlversuch
# erhalten, und unter dem Erfolgsnamen liegt nie ein ungeprüftes Image.

log() { printf '\033[1;34m==>\033[0m %s\n' "$1"; }

mkdir -p "$DIST"
# Jeder Versuch besitzt eigene Images. Ein wegen unbekanntem Mount-Status
# erhaltener früherer Lauf darf beim Wiederholen nicht überschrieben werden.
MOUNT_ROOT="$(mktemp -d "$DIST/.release-work.XXXXXX")"
# `hdiutil info` meldet macOS-Symlinks kanonisch (`/private/var/...` statt
# `/var/...`). Derselbe kanonische Pfad ist deshalb Voraussetzung dafür, einen
# aktiven Mount im Cleanup zuverlässig zu erkennen.
MOUNT_ROOT="$(cd "$MOUNT_ROOT" && pwd -P)"
MOUNT_DIR="$MOUNT_ROOT/volume"
STAGING_DMG="$MOUNT_ROOT/unverified.dmg"
RW_DMG="$MOUNT_ROOT/working.dmg"

mount_is_active() {
  hoerbuchkloeppler_mount_is_active "$MOUNT_DIR"
}

cleanup() {
  local mount_state=0
  # Der private Mountpoint gehört eindeutig diesem Lauf. Solange er noch aktiv
  # ist, dürfen weder sein Verzeichnis noch das zugrunde liegende RW-DMG
  # gelöscht werden.
  mount_is_active || mount_state=$?
  if [ "$mount_state" -eq 0 ]; then
    hdiutil detach "$MOUNT_DIR" -force >/dev/null 2>&1 || true
  fi
  mount_state=0
  mount_is_active || mount_state=$?
  if [ "$mount_state" -ne 1 ]; then
    echo "Warnung: DMG ist eingehängt oder sein Status unbekannt; temporäre Daten bleiben erhalten: $MOUNT_ROOT" >&2
    return
  fi
  rm -f "$RW_DMG" "$STAGING_DMG"
  rm -rf "$MOUNT_ROOT"
}
trap cleanup EXIT
hoerbuchkloeppler_exit_on_signal

# ── 1. Bauen, signieren, App notarisieren — ohne zu installieren ─────────────
# install.sh ist der geprüfte Weg dorthin; --no-install steigt genau vor dem
# Kopieren nach /Applications aus.
log "Baue, signiere und notarisiere die App (install.sh --no-install)…"
./install.sh --workspace-locked "$INSTALL_TOOL" --no-install

xcrun stapler validate "$APP"

# ── 2. DMG packen ───────────────────────────────────────────────────────────
log "Packe DMG…"
# Ein vorhandenes fertiges "$DMG" bleibt bis zum atomaren Austausch erhalten.

SIZE=$(( $(du -sm "$APP" | cut -f1) + 60 ))
hdiutil create -srcfolder "$APP" -volname "$VOLNAME" -fs HFS+ \
  -fsargs "-c c=64,a=16,e=16" -format UDRW -size "${SIZE}m" "$RW_DMG"
mkdir -p "$MOUNT_DIR"
hdiutil attach "$RW_DMG" -mountpoint "$MOUNT_DIR" -nobrowse -noverify \
  -noautoopen >/dev/null

ln -s /Applications "$MOUNT_DIR/Applications"
# Die GPL-Hinweise reisen mit: Wer das Image auf einem anderen eigenen Mac
# öffnet, findet die Lizenzlage direkt daneben. Der Kopiervorgang ist
# verpflichtend — ein DMG ohne die zugesagten Lizenzhinweise darf kein
# RELEASE OK melden (set -e bricht bei cp-Fehler ab).
cp THIRD-PARTY-NOTICES.md "$MOUNT_DIR/THIRD-PARTY-NOTICES.md"

# Icon-Positionen setzen. --no-finder-layout überspringt das: Der Schritt öffnet
# ein echtes Finder-Fenster und reißt den Fokus an sich, was headless-Läufe (und
# Läufe neben laufender Arbeit) stört.
if [ "$FINDER_LAYOUT" -eq 1 ]; then
osascript <<APPLESCRIPT
tell application "Finder"
  set targetFolder to POSIX file "$MOUNT_DIR" as alias
  open targetFolder
  set targetWindow to container window of targetFolder
  set current view of targetWindow to icon view
  set toolbar visible of targetWindow to false
  set statusbar visible of targetWindow to false
  set the bounds of targetWindow to {200, 120, 800, 520}
  set theViewOptions to the icon view options of targetWindow
    set arrangement of theViewOptions to not arranged
    set icon size of theViewOptions to 128
    set position of item "${APP_NAME}.app" of targetFolder to {150, 190}
    set position of item "Applications" of targetFolder to {450, 190}
    try
      set position of item "THIRD-PARTY-NOTICES.md" of targetFolder to {300, 340}
    end try
  update targetFolder without registering applications
  close targetWindow
end tell
APPLESCRIPT
else
  log "Finder-Layout übersprungen (--no-finder-layout)"
fi

# Vor dem Aushängen sicherstellen, dass die Lizenzhinweise wirklich im Image
# liegen (z.B. gegen ein versehentliches Entfernen im Finder-Layout-Schritt).
[ -f "$MOUNT_DIR/THIRD-PARTY-NOTICES.md" ] \
  || { echo "Fehler: THIRD-PARTY-NOTICES.md fehlt im DMG." >&2; exit 1; }

sync; sleep 2                       # Race: DS_Store-Schreibpuffer vs. detach
if ! hdiutil detach "$MOUNT_DIR"; then
  hdiutil detach "$MOUNT_DIR" -force
fi
mount_state=0
mount_is_active || mount_state=$?
if [ "$mount_state" -ne 1 ]; then
  echo "Fehler: privates DMG ist eingehängt oder sein Status unbekannt." >&2
  exit 1
fi

hdiutil convert "$RW_DMG" -format UDZO -imagekey zlib-level=9 -o "$STAGING_DMG"
rm -f "$RW_DMG"

# ── 3. DMG signieren, notarisieren, stapeln ─────────────────────────────────
SIGN_IDENTITY="${HOERBUCHKLOEPPLER_SIGN_IDENTITY:-}"
if [ -z "$SIGN_IDENTITY" ]; then
  SIGN_IDENTITY="$(hoerbuchkloeppler_find_sign_identity)"
fi
log "Signiere und notarisiere das DMG…"
codesign --force --timestamp --sign "$SIGN_IDENTITY" "$STAGING_DMG"

xcrun notarytool submit "$STAGING_DMG" --keychain-profile "$NOTARY_PROFILE" --wait
xcrun stapler staple "$STAGING_DMG"
xcrun stapler validate "$STAGING_DMG"
spctl --assess --type open --context context:primary-signature -v "$STAGING_DMG" 2>&1 | sed 's/^/    /'

# Alle Prüfungen bestanden — erst jetzt bekommt das Image den endgültigen
# Namen. Ein Fehler weiter oben lässt höchstens die .unverified-Datei zurück
# (die der EXIT-Cleanup entfernt), nie ein ungeprüftes "$DMG".
mv -f "$STAGING_DMG" "$DMG"

echo
echo "⚠ Nur für eigene Macs — nicht weitergeben (gebündeltes ffmpeg ist GPL-3.0)."
echo "RELEASE OK: $PWD/$DMG ($VERSION)"
