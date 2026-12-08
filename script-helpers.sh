#!/usr/bin/env bash

# Gemeinsame Funktionen der Build-, Installations- und
# Release-Skripte. Diese Datei wird nur eingebunden und nicht direkt ausgeführt.

hoerbuchkloeppler_read_version() {
  local version_file="${1:-VERSION}" version
  if [[ ! -r "$version_file" ]]; then
    echo "Fehler: VERSION-Datei fehlt oder ist nicht lesbar: $version_file" >&2
    return 1
  fi
  version="$(<"$version_file")"
  if [[ ! "$version" =~ ^[0-9]+(\.[0-9]+){1,2}$ ]]; then
    echo "Fehler: ungültige App-Version in $version_file: '$version'" >&2
    return 1
  fi
  printf '%s\n' "$version"
}

hoerbuchkloeppler_find_sign_identity() {
  security find-identity -v -p codesigning \
    | awk -F'"' '/Developer ID Application/ && !found { print $2; found = 1 }'
}

hoerbuchkloeppler_run_workspace() {
  local script="$1" package="./tools/InstallBundle" tool
  shift
  swift build --package-path "$package" --product install-bundle >&2
  tool="$(swift build --package-path "$package" --show-bin-path)/install-bundle"
  exec "$tool" run-workspace "$(pwd -P)" "$BASH" "$script" --workspace-locked "$tool" "$@"
}

# Bash führt die EXIT-Bereinigung auch bei weitergeleiteten Abbruchsignalen aus.
hoerbuchkloeppler_exit_on_signal() {
  trap 'exit 130' INT
  trap 'exit 143' TERM
  trap 'exit 129' HUP
  trap 'exit 131' QUIT
}

hoerbuchkloeppler_mount_is_active() {
  local mount_dir="$1" mount_info entry
  # Rückgabe: 0 aktiv, 1 sicher inaktiv, 2 Status unbekannt. Ein fehlgeschlagener
  # Statusabruf darf keine Löschung eines möglicherweise aktiven Mounts erlauben.
  [[ "$mount_dir" == /* && "$mount_dir" != *$'\n'* ]] || return 2
  mount_info="$(hdiutil info)" || return 2
  # Gerätezeilen enthalten zwei tabgetrennte Felder vor dem vollständigen Pfad.
  while IFS= read -r entry; do
    case "$entry" in
      /dev/disk*$'\t'*$'\t'*)
        entry="${entry#*$'\t'}"
        if [[ "${entry#*$'\t'}" == "$mount_dir" ]]; then
          return 0
        fi
        ;;
    esac
  done <<< "$mount_info"
  return 1
}

# Die Startzeit braucht das C-Format, das Kommando bleibt dabei UTF-8.
hoerbuchkloeppler_ps() {
  LC_ALL= LC_TIME=C LC_CTYPE=en_US.UTF-8 ps -ww "$@"
}

# Startzeit und Programmname aus argv[0] stammen aus demselben ps-Snapshot.
# Zwei getrennte Abfragen könnten bei einer wiederverwendeten PID verschiedene
# Prozesse beobachten und damit die spätere TERM/KILL-Prüfung falsch binden.
hoerbuchkloeppler_process_snapshot() {
  local pid="$1"
  hoerbuchkloeppler_ps -p "$pid" -o lstart= -o comm= 2>/dev/null || true
}

hoerbuchkloeppler_snapshot_command() {
  local snapshot="$1" command_part
  # macOS ps formatiert lstart immer als 24 Zeichen, gefolgt vom Kommando.
  [ "${#snapshot}" -gt 24 ] || return 1
  command_part="${snapshot:24}"
  command_part="${command_part#"${command_part%%[![:space:]]*}"}"
  [ -n "$command_part" ] || return 1
  printf '%s\n' "$command_part"
}

hoerbuchkloeppler_snapshot_targets_executable() {
  local snapshot="$1" expected_executable="$2" process_command
  process_command="$(hoerbuchkloeppler_snapshot_command "$snapshot")" || return 1
  [ "$process_command" = "$expected_executable" ]
}

hoerbuchkloeppler_process_matches_snapshot() {
  local pid="$1" expected_snapshot="$2" expected_executable="$3" current
  current="$(hoerbuchkloeppler_process_snapshot "$pid")"
  [ -n "$current" ] \
    && [ "$current" = "$expected_snapshot" ] \
    && hoerbuchkloeppler_snapshot_targets_executable "$current" "$expected_executable"
}
