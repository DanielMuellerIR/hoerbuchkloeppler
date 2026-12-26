import {button, element, progress, time} from "./dom.js";
import {setModalCaption} from "./caption.js";

const defaults = {
  isMono: true, bitrate: "48k", sampleRate: 32000, importWorkerLimit: 4, workerLimit: null,
  useParallelEncoding: true, analyzeLoudness: false, normalizeLoudness: false,
  maxDurationHours: null, automaticUpdates: false,
};

const profiles = [
  ["Sprache kompakt · Mono, 48k, 32 kHz", true, "48k", 32000],
  ["Sprache detailreich · Mono, 96k, 44,1 kHz", true, "96k", 44100],
  ["Musik und Hörspiel · Stereo, 192k, 48 kHz", false, "192k", 48000],
];

function bytes(value) {
  if (!Number.isFinite(value)) return "unbekannt";
  const exponent = Math.min(4, Math.max(0, Math.floor(Math.log10(Math.max(1, value)) / 3)));
  return `${(value / 1000 ** exponent).toLocaleString("de-DE", {maximumFractionDigits: 1})} ${["B", "kB", "MB", "GB", "TB"][exponent]}`;
}

export function createDialogs(dialog, send) {
  const content = dialog.querySelector("#dialogContent");
  let state = {};
  let current;
  let previousFocus;
  let fileInfoWanted = false;
  let blockedUntilUpdate;
  let conversionUI;

  function close() {
    current = undefined;
    blockedUntilUpdate = undefined;
    conversionUI = undefined;
    dialog.close();
    setModalCaption(false);
    document.body.classList.remove("dialogOpen");
    if (previousFocus?.isConnected && !previousFocus.disabled) previousFocus.focus();
  }

  function show(key, title, width, body, actions, cancel = close, height) {
    if (!dialog.open) previousFocus = document.activeElement;
    current = {key, cancel};
    dialog.style.setProperty("--dialog-width", `${width}px`);
    dialog.style.height = height ? `${height}px` : "";
    content.replaceChildren(element("h1", {id: "dialogTitle"}, title), body,
      element("div", {class: "dialogActions"}, actions));
    if (!dialog.open) {
      document.body.classList.add("dialogOpen");
      setModalCaption(true);
      dialog.showModal();
    } else {
      (content.querySelector("[autofocus]") ?? content.querySelector("button"))?.focus();
    }
  }

  dialog.addEventListener("cancel", event => {
    event.preventDefault();
    current?.cancel?.();
  });

  function body(...nodes) {
    return element("div", {class: "dialogBody"}, ...nodes);
  }

  function text(value, attributes) {
    return element("p", attributes, value);
  }

  function done(label, action, attributes = {}) {
    return button(label, action, {class: "primary", ...attributes});
  }

  async function sendAndClose(action, fields, key) {
    if (await send(action, fields) && current?.key === key) close();
  }

  function confirm(title, callback) {
    show("confirm", title, 400, body(), [
      button("Abbrechen", close, {autofocus: true}),
      done("Löschen", async () => { close(); await callback(); }),
    ]);
  }

  function error(error) {
    const message = typeof error === "string" ? error : error?.message ?? String(error);
    show("error", "Vorgang fehlgeschlagen", 480, body(text(message)), [done("OK", () => { close(); receive(state); })]);
  }

  function settings() {
    const values = {...defaults, ...state.settings};
    const integer = value => value ? Number(value) : null;
    const sequence = count => Array.from({length: count}, (_, index) => String(index + 1));
    let duration = values.maxDurationHours ?? 10;

    function select(label, options, value, update) {
      const field = element("select", {}, options.map(([key, title]) => element("option", {value: key}, title)));
      field.value = value;
      field.addEventListener("change", () => update(field.value));
      return element("label", {}, label, field);
    }

    function checkbox(label, checked, update) {
      const field = element("input", {type: "checkbox", checked});
      field.addEventListener("change", () => update(field.checked));
      return element("label", {}, field, label);
    }

    function pairs(options, suffix = "") {
      return options.map(value => [String(value), `${value}${suffix}`]);
    }

    function group(label, ...nodes) {
      return element("fieldset", {}, element("legend", {}, label), nodes);
    }

    const format = group("Kanal & Qualität");
    function refreshFormat() {
      const bitrates = state.bitrateOptions ?? (values.isMono
        ? ["24k", "32k", "48k", "64k", "96k", "128k"]
        : ["48k", "64k", "96k", "128k", "160k", "192k", "256k"]);
      const rates = state.sampleRateOptions ?? [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000];
      const rateChoices = [...new Set([...rates, values.sampleRate])].sort((a, b) => a - b);
      format.replaceChildren(element("legend", {}, "Kanal & Qualität"),
        select("Modus", [["mono", "Mono"], ["stereo", "Stereo"]], values.isMono ? "mono" : "stereo", value => {
          values.isMono = value === "mono";
          refreshFormat();
          format.querySelector("select").focus();
        }),
        select("Bitrate", pairs([...new Set([values.bitrate, ...bitrates])]), String(values.bitrate), value => { values.bitrate = value; }),
        select("Abtastrate", pairs(rateChoices, " Hz"), String(values.sampleRate), value => { values.sampleRate = Number(value); }));
    }
    refreshFormat();

    const performanceNote = element("small");
    function refreshPerformance() {
      performanceNote.textContent = values.useParallelEncoding
        ? "Eine ganze Datei wird direkt kodiert. Sonst werden Kapitel parallel kodiert und verbunden. AAC-Padding kann Übergänge verschieben."
        : "Eine ganze Datei wird direkt kodiert. Sonst werden Abschnitte als WAV vorbereitet und durchgehend kodiert. Das braucht mehr Speicher.";
    }
    refreshPerformance();

    const durationLabel = element("span", {}, `Max. Länge: ${duration} Std.`);
    const durationInput = element("input", {type: "range", min: 1, max: Math.max(24, duration), step: 1, value: duration});
    const durationRow = element("label", {hidden: values.maxDurationHours == null}, durationLabel, durationInput);
    durationInput.addEventListener("input", () => {
      duration = Number(durationInput.value);
      values.maxDurationHours = duration;
      durationLabel.textContent = `Max. Länge: ${duration} Std.`;
    });

    show("settings", "Audio Kodierung", 450, body(
      group("Qualitätsprofil", select("Profil anwenden", [["", "Bitte auswählen …"], ...profiles.map(([title], index) => [String(index), title])], "", value => {
        if (value === "") return;
        [, values.isMono, values.bitrate, values.sampleRate] = profiles[Number(value)];
        refreshFormat();
      }), element("small", {}, "Profile setzen Kanäle, Bitrate und Abtastrate. Alle Werte bleiben danach einzeln änderbar.")),
      format,
      group("Performance & Optimierung",
        select("Quellanalysen beim Import", pairs(sequence(8)), String(values.importWorkerLimit), value => { values.importWorkerLimit = Number(value); }),
        select("Maximale Prozesse", [["", "Automatisch (höchstens 4)"], ...pairs(sequence(32))], String(values.workerLimit ?? ""), value => { values.workerLimit = integer(value); }),
        checkbox("Paralleles Kodieren und Stream Copy", values.useParallelEncoding, checked => { values.useParallelEncoding = checked; refreshPerformance(); }),
        performanceNote),
      group("Lautheit pro Buch",
        checkbox("Lautheit analysieren", values.analyzeLoudness, checked => { values.analyzeLoudness = checked; }),
        checkbox("Auf −18 LUFS angleichen", values.normalizeLoudness, checked => { values.normalizeLoudness = checked; }),
        element("small", {}, "Die Messung liest das ganze Buch einmal zusätzlich. Bei der Direktkodierung entfallen temporäre WAV-Dateien. Die Angleichung erhält die Dynamik aller Kapitel und Teile. Die Grenze von −1 dBTP kann das Ziel verhindern.")),
      group("Maximale Dauer", checkbox("Unlimitiert", values.maxDurationHours == null, checked => {
        values.maxDurationHours = checked ? null : duration;
        durationRow.hidden = checked;
      }), durationRow),
      ...state.updatesSupported === false ? [] : [group("Updates", checkbox("Automatisch nach Updates suchen", values.automaticUpdates, checked => { values.automaticUpdates = checked; }))],
    ), [button("Abbrechen", close), done("Fertig", () => sendAndClose("setSettings", {settings: values}, "settings"))]);
  }

  function candidates(data) {
    const groups = [["title", "Hörbuch Titel"], ["author", "Autor"]].map(([field, label]) => {
      const input = element("input", {value: state.metadata?.[field] ?? ""});
      input.addEventListener("change", () => send("setMetadata", {field, value: input.value}));
      const items = data[field] ?? [];
      return element("fieldset", {}, element("legend", {}, label), element("label", {}, label, input),
        items.length ? items.map(candidate => element("div", {class: "candidate"},
          element("span", {}, `${candidate.type ? `${candidate.type} · ` : ""}${candidate.key}: ${candidate.value}`),
          button("Wählen", () => {
            input.value = candidate.value;
            return send("setMetadata", {field, value: candidate.value});
          }, {"aria-label": `${label}: ${candidate.value} wählen`}))) : element("small", {}, "Keine passenden Tags gefunden"));
    });
    const finish = () => sendAndClose("dismissCandidates", {}, "candidates");
    show("candidates", "Metadaten vervollständigen", 500, body(
      text("Wählen Sie einen gefundenen Wert oder tragen Sie die Metadaten manuell ein."), groups,
    ), [done("Fertig", finish)], finish, 600);
  }

  function output(preview) {
    const back = () => sendAndClose("dismissOutputPreview", {}, "output");
    show("output", "Ausgabevorschau", 660, body(
      text(`${preview.chapterCount} Kapitel · ${time(preview.duration)}`),
      element("ul", {class: "paths"}, (preview.outputPaths ?? []).map(path => element("li", {}, path))),
      preview.replace?.length ? element("strong", {class: "danger"}, "Vorhandene Dateien ersetzen? " + preview.replace.join(", ")) : null,
      text(`Geschätzter Temp-Bedarf: ${bytes(preview.tempBytes)}${preview.tempVolume ? ` auf ${preview.tempVolume}` : ""}`),
      text(`Geschätzte Ausgaben: ${bytes(preview.targetBytes)}${preview.targetVolume ? ` auf ${preview.targetVolume}` : ""}`),
      preview.availableTempBytes != null ? text(`Temp-Volume frei: ${bytes(preview.availableTempBytes)}`) : null,
      preview.availableTargetBytes != null ? text(`Zielvolume frei: ${bytes(preview.availableTargetBytes)}`) : null,
      preview.sharesVolume ? text("Temp und Ziel teilen sich den freien Speicher. Beide Bedarfe zusammen einplanen.") : null,
      element("small", {}, "Schätzwerte. AAC-Bitrate und Zusatzdaten können die tatsächliche Größe verändern."),
    ), [button("Zurück", back), done(preview.replace?.length ? "Ersetzen und starten" : "Starten", () => sendAndClose("startExport", {confirmed: Boolean(preview.replace?.length)}, "output"))], back);
  }

  function conversion(data) {
    if (current?.key !== "conversion" || !conversionUI) {
      const phase = text("", {role: "status"});
      const bar = progress("Exportfortschritt");
      const log = element("pre", {class: "log", tabindex: "0", "aria-label": "Konvertierungsprotokoll"});
      const outputs = element("div");
      const segments = element("div", {class: "segments"});
      const cancel = button("Vorgang abbrechen", () => send("cancelExport"));
      const dismiss = done("Schließen", () => sendAndClose("dismissConversion", {}, "conversion"));
      const copy = button("Protokoll kopieren", () => send("copyText", {text: log.textContent}));
      conversionUI = {phase, bar, log, outputs, segments, cancel, dismiss};
      show("conversion", "Konvertierungsprotokoll", 800, body(phase, bar, segments, log, outputs),
        [copy, cancel, dismiss], () => { if (!state.conversion?.active) dismiss.click(); });
    }
    const {phase, bar, log, outputs, segments, cancel, dismiss} = conversionUI;
    phase.textContent = data.phase ?? "";
    if (data.progress == null) bar.removeAttribute("value");
    else bar.value = data.progress;
    cancel.hidden = !data.active;
    dismiss.hidden = data.active;
    const logText = (data.logs ?? []).map(line => typeof line === "string" ? line : line.text).join("\n");
    if (log.textContent !== logText) {
      const atBottom = log.scrollTop + log.clientHeight >= log.scrollHeight - 5;
      log.textContent = logText;
      if (atBottom) log.scrollTop = log.scrollHeight;
    }
    segments.replaceChildren(...(data.segments ?? []).map(item =>
      element("div", {class: "segment"}, element("span", {title: item.name}, `CH ${item.index} · ${item.name}`),
        progress(item.name, item.progress), item.progress == null ? "" : `${Math.round(item.progress * 100)} %`)));
    if (!data.active && !outputs.childElementCount) {
      const files = data.outputs ?? [];
      outputs.append(text(data.succeeded === true ? "Alle Ausgaben erfolgreich"
        : files.length ? "Teilerfolg: Einige Ausgaben wurden erstellt" : "Keine erfolgreiche Ausgabe"));
      for (const path of files) {
        const name = path.split(/[\\/]/).at(-1);
        outputs.append(button(`Zielordner öffnen: ${name}`, () => send("revealOutput", {path}), {title: path}));
      }
    }
  }

  function update(data) {
    const closeUpdate = () => sendAndClose("dismissUpdate", {}, "update");
    const next = [button("Später", closeUpdate)];
    const nodes = [];
    let title = "Softwareupdate";
    switch (data.status) {
      case "checking":
        nodes.push(text("Suche nach Updates …", {role: "status"}), progress("Updatesuche"));
        break;
      case "available":
        title = `Version ${data.version} ist verfügbar`;
        if (data.bytes != null) nodes.push(text(`Downloadgröße: ${bytes(data.bytes)}`));
        if (data.notes) nodes.push(element("pre", {class: "log", tabindex: 0, "aria-label": "Versionshinweise"}, data.notes));
        next.push(button("Diese Version überspringen", () => sendAndClose("skipUpdate", {}, "update")),
          done("Jetzt installieren", () => send("installUpdate")));
        break;
      case "downloading":
        nodes.push(text("Update wird heruntergeladen …"), progress("Downloadfortschritt", data.progress));
        break;
      case "ready":
        nodes.push(text("Das Update ist bereit. Jetzt neu starten?"));
        next.push(done("Neu starten", () => send("restartForUpdate")));
        break;
      case "current": nodes.push(text("Sie verwenden die aktuelle Version.")); break;
      case "unconfigured": nodes.push(text("Der Updatekanal ist nicht eingerichtet.")); break;
      case "error": title = "Update fehlgeschlagen"; break;
    }
    if (data.message) nodes.push(text(data.message));
    if (["current", "unconfigured", "error"].includes(data.status)) next[0].textContent = "Schließen";
    show("update", title, 500, body(nodes), next, closeUpdate);
  }

  function receive(next) {
    state = next;
    if (current?.key === "error") return;
    if (state.alert) {
      const {title, message, confirmLabel} = state.alert;
      const key = `alert:${JSON.stringify(state.alert)}`;
      if (current?.key === key) return;
      const cancel = () => sendAndClose("dismissAlert", {confirmed: false}, key);
      const actions = [button(confirmLabel ? "Abbrechen" : "OK", cancel, {autofocus: true})];
      if (confirmLabel) actions.push(done(confirmLabel, () => sendAndClose("dismissAlert", {confirmed: true}, key)));
      return show(key, title ?? "Hörbuchklöppler", 480, body(text(message)), actions, cancel);
    }
    if (state.conversion) return conversion(state.conversion);
    if (current?.key === "settings" || current?.key === "confirm") return;
    if (state.outputPreview) {
      if (current?.key !== "output") output(state.outputPreview);
      return;
    }
    if (state.candidates) {
      if (current?.key !== "candidates") candidates(state.candidates);
      return;
    }
    if (state.fileInfo && fileInfoWanted) {
      const {id, loading, text: raw} = state.fileInfo;
      const key = `fileInfo:${id}:${loading}:${raw}`;
      const dismiss = () => { fileInfoWanted = false; close(); };
      if (current?.key !== key) show(key, "Datei-Details", 700, body(
        loading ? progress("Datei-Details werden geladen") : element("pre", {class: "log", tabindex: 0}, raw ?? ""),
      ), [done("Schließen", dismiss)], dismiss, 500);
      return;
    }
    if (state.update) {
      const fingerprint = JSON.stringify(state.update);
      if (current?.key !== "update" || blockedUntilUpdate !== fingerprint) update(state.update);
      blockedUntilUpdate = fingerprint;
      return;
    }
    if (current) close();
  }

  return {receive, error, confirm, settings, wantFileInfo: () => { fileInfoWanted = true; }};
}
