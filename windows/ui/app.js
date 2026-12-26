import {byId, button, element, icon, time, updateText, updateValue} from "./dom.js";
import {connect} from "./host.js";
import {createDialogs} from "./dialogs.js";

export async function start(connectHost = connect) {
  const fields = [
    ["title", "Titel", "text"], ["author", "Autor", "person"], ["genre", "Genre", "note"],
    ["narrator", "Sprecher", "mic"], ["series", "Reihe", "books"], ["volumeNumber", "Bandnummer", "hash"],
    ["language", "Sprache", "globe", "z. B. de"],
  ];
  let state = {chapters: []};
  let host;
  let revision = -1;
  let selected = new Set();
  let activeChapter;
  let anchor;
  let dragged;
  let dropRow;
  const rows = new Map();
  const inputs = new Map();
  let coverSource;
  let pending = Promise.resolve();
  let commandsPending = 0;
  let seeking = false;
  const optimisticInputs = new Map();

  async function send(action, fields = {}) {
    if (!host) return false;
    commandsPending++;
    const run = pending.then(async () => {
      try {
        receive(await host.dispatch({action, ...fields}));
        return true;
      } catch (error) {
        dialogs.error(error);
        return false;
      }
    });
    pending = run.finally(() => {
      commandsPending--;
      render();
    });
    return run;
  }

  // Auch ohne Fokuswechsel, z. B. beim Schließen über die Titelleiste,
  // sind noch nicht bestätigte Texte bereits ungespeicherte Arbeit.
  document.addEventListener("input", event => {
    if (!state.dirty && event.target.matches("#metadata input, .chapter .title, .candidate input")) {
      state.dirty = true;
      void send("markDirty");
    }
  });

  const dialogs = createDialogs(byId("dialog"), send);

  async function commitInput(input, action, fields) {
    const draft = {value: input.value};
    optimisticInputs.set(input, draft);
    await send(action, {...fields, [action === "setMetadata" ? "value" : "title"]: draft.value});
    if (optimisticInputs.get(input) === draft) optimisticInputs.delete(input);
    render();
  }

  function renderInput(input, value) {
    if (document.activeElement === input && !optimisticInputs.has(input)) return;
    updateValue(input, optimisticInputs.get(input)?.value ?? value ?? "");
  }

  for (const [field, label, glyph, placeholder] of fields) {
    const input = element("input", {placeholder, onchange: () => void commitInput(input, "setMetadata", {field})});
    inputs.set(field, input);
    byId("metadata").append(element("label", {}, element("span", {}, icon(glyph), label), input));
  }
  byId("settings").append(icon("gear"), " Einstellungen");
  document.querySelector(".emptyIcon").append(icon("note"));

  function receive(next) {
    if (!next || typeof next !== "object") return;
    if (Number.isFinite(next.revision)) {
      if (next.revision < revision) return;
      revision = next.revision;
    }
    if (next.partial) {
      state = {...state, ...next};
      if ("playback" in next && state.playback) {
        updateSplit();
        if (!seeking) byId("seek").value = state.playback.position ?? 0;
        byId("time").value = time(byId("seek").value);
      } else if (next.conversion) dialogs.receive(state);
      else render();
      return;
    }
    state = {...next, chapters: next.chapters ?? []};
    render();
  }

  function selectedIds() {
    return state.chapters.filter(chapter => selected.has(chapter.id)).map(chapter => chapter.id);
  }

  function select(id, event = {}) {
    const ids = state.chapters.map(chapter => chapter.id);
    if (event.shiftKey && ids.includes(anchor)) {
      const first = ids.indexOf(anchor);
      const last = ids.indexOf(id);
      const range = ids.slice(Math.min(first, last), Math.max(first, last) + 1);
      selected = new Set(event.ctrlKey ? [...selected, ...range] : range);
    } else {
      anchor = id;
      if (event.ctrlKey) {
        if (selected.has(id)) selected.delete(id);
        else selected.add(id);
      } else selected = new Set([id]);
    }
    activeChapter = id;
    renderSelection();
  }

  function renderSelection() {
    const ids = selectedIds();
    for (const [id, row] of rows) {
      row.node.classList.toggle("selected", selected.has(id));
      row.node.tabIndex = id === activeChapter ? 0 : -1;
      row.node.setAttribute("aria-current", id === activeChapter ? "true" : "false");
      row.node.setAttribute("aria-description", selected.has(id) ? "Ausgewählt" : "");
    }
    const index = state.chapters.findIndex(chapter => chapter.id === ids[0]);
    const busy = workActive();
    byId("number").disabled = busy || !ids.length;
    byId("up").disabled = busy || ids.length !== 1 || index <= 0;
    byId("down").disabled = busy || ids.length !== 1 || index >= state.chapters.length - 1;
    byId("merge").disabled = busy || ids.length !== 1 || !state.chapters[index]?.canMergeNext;
    updateSplit();
  }

  function updateSplit() {
    const playingChapter = state.chapters.find(chapter => chapter.id === state.playback?.id);
    const position = state.playback?.position;
    byId("split").disabled = workActive() || !playingChapter || !(position > 0.01 && position < playingChapter.duration - 0.01);
  }

  function workActive() {
    return !host || Boolean(state.import?.active || state.conversion?.active || state.busy);
  }

  function rowButton(name, label, action, className = "") {
    return button(icon(name), action, {class: `rowAction flat ${className}`, "aria-label": label, title: label});
  }

  function createRow(id) {
    const title = element("input", {class: "title", "aria-label": "Kapiteltitel", placeholder: "Kapiteltitel"});
    title.addEventListener("change", () => void commitInput(title, "setChapterTitle", {id}));
    title.addEventListener("keydown", event => {
      if (event.key === "Enter") title.blur();
      if (event.key === "Escape") {
        title.value = state.chapters.find(chapter => chapter.id === id)?.title ?? "";
        title.blur();
      }
    });
    const length = element("span", {class: "duration", title: "Kapiteldauer"});
    const name = element("div", {class: "filename"});
    const play = rowButton("play", "Kapitel anhören", () => send("togglePlayback", {id}), "play");
    const info = rowButton("info", "Datei-Details", () => {
      dialogs.wantFileInfo();
      return send("showFileInfo", {id});
    }, "info");
    const remove = rowButton("trash", "Kapitel löschen", () => send("deleteChapters", {ids: [id]}), "danger");
    const glyph = element("span", {class: "chapterGlyph", draggable: "false", title: "Zum Sortieren ziehen"}, icon("note"));
    const node = element("div", {class: "chapter", role: "listitem", "data-id": id, tabindex: "-1"},
      element("div", {class: "chapterMain"}, glyph, title, length, play, info, remove), name);
    node.addEventListener("click", event => {
      if (event.target.closest("button")) return;
      select(id, event);
      if (event.target !== title) node.focus();
    });
    // Tauri fängt unter Windows HTML-Drag & Drop für externe Dateien ab.
    // Interne Sortierung benutzt deshalb die Zeigerposition im eigenen Fenster.
    glyph.style.touchAction = "none";
    glyph.addEventListener("pointerdown", event => {
      if (event.button !== 0 || workActive()) return;
      event.preventDefault();
      glyph.setPointerCapture(event.pointerId);
      if (!selected.has(id)) select(id);
      dragged = selectedIds();
    });
    glyph.addEventListener("pointermove", event => {
      if (!dragged || !glyph.hasPointerCapture(event.pointerId)) return;
      const bounds = list.getBoundingClientRect();
      if (event.clientY < bounds.top + 16) list.scrollTop -= 12;
      if (event.clientY > bounds.bottom - 16) list.scrollTop += 12;
      const next = document.elementFromPoint(event.clientX, event.clientY)?.closest(".chapter");
      if (next === dropRow) return;
      dropRow?.classList.remove("dropBefore");
      dropRow = next;
      dropRow?.classList.add("dropBefore");
    });
    glyph.addEventListener("pointerup", event => {
      const hit = document.elementFromPoint(event.clientX, event.clientY);
      const beforeId = hit?.closest(".chapter")?.dataset.id ?? null;
      if (dragged && list.contains(hit) && !dragged.includes(beforeId))
        void send("reorderChapters", {ids: dragged, beforeId});
      clearReorder();
    });
    glyph.addEventListener("lostpointercapture", clearReorder);
    return {node, title, length, name, play, info, remove};
  }

  function clearReorder() {
    dropRow?.classList.remove("dropBefore");
    dropRow = undefined;
    dragged = undefined;
  }

  const list = byId("chapters");
  list.addEventListener("keydown", event => {
    if (event.target.closest("input,button") || workActive()) return;
    const chapters = state.chapters;
    const index = chapters.findIndex(chapter => chapter.id === activeChapter);
    let next;
    switch (event.key) {
      case "ArrowUp": next = chapters[Math.max(0, index - 1)]; break;
      case "ArrowDown": next = chapters[Math.min(chapters.length - 1, index + 1)]; break;
      case "Home": next = chapters[0]; break;
      case "End": next = chapters.at(-1); break;
      case " ":
        if (activeChapter) select(activeChapter, {ctrlKey: true});
        break;
      case "Delete":
        if (selected.size) void send("deleteChapters", {ids: selectedIds()});
        break;
      case "a":
        if (!event.ctrlKey || event.altKey) return;
        selected = new Set(chapters.map(chapter => chapter.id));
        renderSelection();
        break;
      default: return;
    }
    event.preventDefault();
    if (next) {
      if (event.ctrlKey && !event.shiftKey) {
        activeChapter = next.id;
        renderSelection();
      } else select(next.id, event);
      rows.get(next.id).node.focus();
    }
  });

  function renderChapters() {
    const ids = new Set(state.chapters.map(chapter => chapter.id));
    const focusedRow = document.activeElement?.closest(".chapter");
    const restoreRowFocus = focusedRow && !ids.has(focusedRow.dataset.id);
    for (const [id, row] of rows) {
      if (!ids.has(id)) {
        rows.delete(id);
        row.node.remove();
        selected.delete(id);
      }
    }
    if (!ids.has(activeChapter)) activeChapter = state.chapters[0]?.id;
    let sibling = list.firstElementChild;
    for (const chapter of state.chapters) {
      const {id, title, duration, name} = chapter;
      if (!rows.has(id)) rows.set(id, createRow(id));
      const row = rows.get(id);
      if (sibling !== row.node) {
        if (row.node.parentNode === list && typeof list.moveBefore === "function") list.moveBefore(row.node, sibling);
        else list.insertBefore(row.node, sibling);
      }
      sibling = row.node.nextElementSibling;
      const isPlaying = state.playback?.id === id && state.playback?.playing;
      const playLabel = isPlaying ? "Wiedergabe anhalten" : "Kapitel anhören";
      if (row.play.title !== playLabel) {
        row.play.title = playLabel;
        row.play.setAttribute("aria-label", playLabel);
        row.play.replaceChildren(icon(isPlaying ? "pause" : "play"));
      }
      row.title.disabled = row.play.disabled = row.info.disabled = row.remove.disabled = workActive();
      renderInput(row.title, title);
      updateText(row.name, name ?? "");
      if (row.name.title !== (name ?? "")) row.name.title = name ?? "";
      updateText(row.length, time(duration));
    }
    byId("empty").hidden = Boolean(ids.size);
    byId("chapterPane").hidden = !ids.size;
    if (restoreRowFocus) (rows.get(activeChapter)?.node ?? byId("importButton")).focus();
    renderSelection();
    const chapter = state.chapters.find(item => item.id === state.playback?.id);
    byId("playback").hidden = !chapter;
    if (chapter) {
      byId("seek").max = chapter.duration;
      if (!seeking) byId("seek").value = state.playback.position ?? 0;
      byId("time").value = time(byId("seek").value);
    }
  }

  function render() {
    const active = workActive();
    const title = state.dirty ? "Hörbuchklöppler • Ungespeichert" : "Hörbuchklöppler";
    if (document.title !== title) document.title = title;
    for (const id of ["open", "save", "saveAs", "importButton", "importFiles", "importFolders", "settings", "cover", "removeCover", "checkUpdates"]) byId(id).disabled = active;
    byId("undo").disabled = active || !state.canUndo;
    byId("redo").disabled = active || !state.canRedo;
    for (const [key, input] of inputs) {
      renderInput(input, state.metadata?.[key]);
      input.disabled = active;
    }
    const cover = state.cover ?? null;
    if (coverSource !== cover) {
      coverSource = cover;
      const contents = cover
        ? [element("img", {src: cover, alt: "Hörbuchcover"})]
        : [icon("image"), element("span", {}, "Cover hierherziehen")];
      byId("cover").replaceChildren(...contents);
    }
    byId("removeCover").hidden = !cover;
    const toolNodes = [["FFmpeg", "ffmpeg"], ["MediaInfo", "mediaInfo"]].map(([label, key]) => {
      const tool = state.tools?.[key];
      return element("div", {class: tool?.available === false ? "danger" : ""}, `${label}: ${tool?.text ?? "Wird geprüft …"}`);
    });
    const toolStatus = byId("toolStatus");
    const buttonStatus = toolNodes.map(node => node.textContent + node.className).join("\n");
    if (toolStatus.dataset.status !== buttonStatus) {
      toolStatus.dataset.status = buttonStatus;
      toolStatus.replaceChildren(element("strong", {}, "System-Check"), ...toolNodes);
    }
    renderChapters();
    byId("deleteAll").disabled = active;
    byId("export").disabled = active || !state.chapters.length || state.canExport === false || commandsPending > 0;
    byId("cli").disabled = active || !state.canOpenCLI;
    byId("cli").title = state.cliHelp ?? "CLI öffnen";
    byId("busy").hidden = !state.busy;
    byId("busy").querySelector("span").textContent = state.busy ?? "";
    byId("export").hidden = Boolean(state.busy);
    const importing = state.import;
    const issues = importing?.issues ?? [];
    byId("importStatus").hidden = !importing?.active && !issues.length;
    const status = byId("importProgress");
    status.hidden = !importing?.active;
    const bar = status.querySelector("progress");
    if (importing?.total > 0) {
      bar.max = importing.total;
      bar.value = importing.completed ?? 0;
    } else bar.removeAttribute("value");
    status.querySelector("span").textContent = importing?.active
      ? `${importing.completed ?? 0} / ${importing.total ?? 0}: ${importing.detail ?? ""}` : "";
    byId("importIssues").replaceChildren(...issues.map(issue => element("li", {}, `${issue.reason}: ${issue.path}`)));
    dialogs.receive(state);
  }

  function setImport(open) {
    byId("importButton").setAttribute("aria-expanded", String(open));
    byId("importMenu").hidden = !open;
    if (open) byId("importFiles").focus();
  }

  function setMenu(open) {
    byId("menuButton").setAttribute("aria-expanded", String(open));
    byId("appMenu").hidden = !open;
    if (open) (byId("appMenu").querySelector("button:not(:disabled)") ?? byId("menuButton")).focus();
  }

  const commands = {
    newWindow: "newWindow", open: "openProject", save: "saveProject", saveAs: "saveProjectAs", undo: "undo", redo: "redo",
    importFiles: "importFiles", importFolders: "importFolders", cancelImport: "cancelImport",
    cover: "chooseCover", removeCover: "removeCover", export: "prepareExport", cli: "openCLI",
    cancelWork: "cancelWork", checkUpdates: "checkUpdates",
  };
  for (const [id, action] of Object.entries(commands)) {
    byId(id).addEventListener("click", () => {
      if (!byId("appMenu").hidden) { setMenu(false); byId("menuButton").focus(); }
      if (!byId("importMenu").hidden) { setImport(false); byId("importButton").focus(); }
      void send(action);
    });
  }
  byId("importButton").addEventListener("click", () => setImport(byId("importMenu").hidden));
  byId("menuButton").addEventListener("click", () => setMenu(byId("appMenu").hidden));
  document.addEventListener("click", event => {
    if (!byId("importMenu").hidden && !event.target.closest("#importButton,#importMenu")) setImport(false);
    if (!byId("appMenu").hidden && !event.target.closest("#menuButton,#appMenu")) setMenu(false);
  });
  byId("settings").addEventListener("click", () => dialogs.settings());
  byId("deleteAll").addEventListener("click", () => dialogs.confirm("Alle Kapitel löschen?", () => send("deleteChapters", {ids: state.chapters.map(chapter => chapter.id)})));
  byId("number").addEventListener("click", () => send("numberChapters", {ids: selectedIds(), prefix: byId("prefix").value}));
  for (const [id, direction] of [["up", -1], ["down", 1]]) {
    byId(id).addEventListener("click", () => send("moveChapters", {ids: selectedIds(), direction}));
  }
  byId("split").addEventListener("click", () => send("splitChapter", {id: state.playback.id, position: state.playback.position}));
  byId("merge").addEventListener("click", () => send("mergeChapters", {ids: selectedIds()}));
  byId("seek").addEventListener("input", () => {
    seeking = true;
    byId("time").value = time(byId("seek").value);
  });
  byId("seek").addEventListener("blur", () => { seeking = false; });
  byId("seek").addEventListener("change", async () => {
    if (state.playback) await send("seekPlayback", {id: state.playback.id, position: Number(byId("seek").value)});
    seeking = false;
    renderChapters();
  });
  document.addEventListener("keydown", event => {
    if (event.key === "Escape" && !byId("importMenu").hidden) {
      setImport(false);
      byId("importButton").focus();
      return;
    }
    if (event.key === "Escape" && !byId("appMenu").hidden) {
      setMenu(false);
      byId("menuButton").focus();
      return;
    }
    if (byId("dialog").open || !event.ctrlKey || event.altKey || event.isComposing) return;
    const editing = event.target.closest?.("input,select,textarea,[contenteditable=true]");
    const key = event.key.toLowerCase();
    const action = {n: "newWindow", o: event.shiftKey ? "open" : "importFiles", s: event.shiftKey ? "saveAs" : "save",
      r: "export", z: event.shiftKey ? "redo" : "undo", y: "redo"}[key];
    if (!action || (editing && (key === "z" || key === "y"))) return;
    event.preventDefault();
    if (!event.repeat && !byId(action).disabled) {
      if (editing) event.target.blur();
      byId(action).click();
    }
  });

  function dropEvent(event) {
    const {type, position, paths} = event;
    const cover = byId("cover");
    const main = document.querySelector("main");
    cover.classList.remove("dropTarget");
    main.classList.remove("dropTarget");
    if (!position || workActive() || byId("dialog").open) return;
    const scale = window.devicePixelRatio || 1;
    const overCover = document.elementFromPoint(position.x / scale, position.y / scale)?.closest("#cover");
    if (type === "enter" || type === "over") (overCover ? cover : main).classList.add("dropTarget");
    if (type !== "drop" || !paths?.length) return;
    if (overCover) void send("setCoverPath", {path: paths[0]});
    else if (paths.length === 1 && /\.hkproject$/i.test(paths[0])) void send("openProject", {path: paths[0]});
    else void send("importPaths", {paths});
  }

  function connectionError(error) {
    byId("connection").textContent = typeof error === "string" ? error : error.message ?? String(error);
    byId("connection").hidden = false;
  }

  render();
  try {
    host = await connectHost(receive, dropEvent, connectionError);
    await send("getState");
  } catch (error) {
    connectionError(error);
  }
  return {receive};
}

if (!document.documentElement.hasAttribute("data-preview")) void start();
