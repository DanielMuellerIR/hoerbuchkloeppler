import {start} from "./app.js";

const mockChapters = [
  {id: "a", title: "Die Abreise", name: "01 – Lesung.flac", duration: 188, canMergeNext: true},
  {id: "b", title: "Die erste Nacht", name: "01 – Lesung.flac", duration: 413},
  {id: "c", title: "Am nächsten Morgen – ein besonders langer Kapiteltitel", name: "02 – Lesung.flac", duration: 517},
];
const outputPath = "C:\\Hörbücher\\Die Reise.m4b";
const fresh = () => ({
  revision: 0, chapters: [], metadata: {}, canOpenCLI: true,
  tools: {
    ffmpeg: {available: true, text: "verfügbar"},
    ffprobe: {available: true, text: "verfügbar"},
    mediaInfo: {available: true, text: "verfügbar"},
  },
});
let state = fresh();
if (location.search === "?filled") {
  state.chapters = structuredClone(mockChapters);
  state.metadata = {title: "Die Reise", author: "Saskia Brandt", genre: "Roman", language: "de"};
}

let publish;
const prior = [];
const future = [];

function saveChapterEdit() {
  prior.push(structuredClone(state.chapters));
  future.length = 0;
  state.dirty = true;
}

function mutate(request) {
  const {action, id, ids = [], title, position, beforeId} = request;
  const selected = new Set(ids);
  const target = state.chapters.find(chapter => chapter.id === id);
  switch (action) {
    case "openProject":
    case "importPaths":
    case "importFiles":
    case "importFolders":
      state.chapters = structuredClone(mockChapters);
      state.candidates = {title: [{type: "FLAC", key: "ALBUM", value: "Die Reise"}], author: []};
      state.dirty = true;
      break;
    case "saveProject":
    case "saveProjectAs": state.dirty = false; break;
    case "setMetadata":
      state.metadata[request.field] = request.value;
      state.dirty = true;
      break;
    case "dismissCandidates": state.candidates = null; break;
    case "setSettings": state.settings = {...request.settings}; break;
    case "setChapterTitle": saveChapterEdit(); target.title = title; break;
    case "numberChapters": {
      saveChapterEdit();
      let number = 0;
      for (const chapter of state.chapters) {
        if (selected.has(chapter.id)) chapter.title = `${request.prefix} ${++number}`;
      }
      break;
    }
    case "deleteChapters":
      saveChapterEdit();
      state.chapters = state.chapters.filter(chapter => !selected.has(chapter.id));
      if (selected.has(state.playback?.id)) state.playback = null;
      break;
    case "moveChapters": {
      const index = state.chapters.findIndex(chapter => chapter.id === ids[0]);
      const next = index + request.direction;
      if (index >= 0 && next >= 0 && next < state.chapters.length) {
        saveChapterEdit();
        const [chapter] = state.chapters.splice(index, 1);
        state.chapters.splice(next, 0, chapter);
      }
      break;
    }
    case "reorderChapters": {
      saveChapterEdit();
      const moved = state.chapters.filter(chapter => selected.has(chapter.id));
      const remaining = state.chapters.filter(chapter => !selected.has(chapter.id));
      const insertion = beforeId ? remaining.findIndex(chapter => chapter.id === beforeId) : remaining.length;
      remaining.splice(Math.max(0, insertion), 0, ...moved);
      state.chapters = remaining;
      break;
    }
    case "undo":
      if (prior.length) {
        future.push(state.chapters);
        state.chapters = prior.pop();
      }
      break;
    case "redo":
      if (future.length) {
        prior.push(state.chapters);
        state.chapters = future.pop();
      }
      break;
    case "togglePlayback":
      state.playback = state.playback?.id === id
        ? {...state.playback, playing: !state.playback.playing}
        : {id, position: 0, playing: true};
      break;
    case "seekPlayback": state.playback.position = position; break;
    case "splitChapter":
      saveChapterEdit();
      state.chapters.splice(state.chapters.indexOf(target) + 1, 0, {
        ...target, id: crypto.randomUUID(), title: `${target.title} (2)`, duration: target.duration - position,
      });
      target.duration = position;
      target.canMergeNext = true;
      state.playback = null;
      break;
    case "mergeChapters": {
      const index = state.chapters.findIndex(chapter => chapter.id === ids[0]);
      if (state.chapters[index]?.canMergeNext && state.chapters[index + 1]) {
        saveChapterEdit();
        const [next] = state.chapters.splice(index + 1, 1);
        state.chapters[index].duration += next.duration;
        state.chapters[index].canMergeNext = next.canMergeNext;
        state.playback = null;
      }
      break;
    }
    case "showFileInfo":
      state.fileInfo = {id, text: `Dateiname: ${target.name}\nDauer: ${target.duration} Sekunden`};
      break;
    case "prepareExport":
      state.outputPreview = {
        chapterCount: state.chapters.length,
        duration: state.chapters.reduce((sum, chapter) => sum + chapter.duration, 0),
        outputPaths: [outputPath], targetBytes: 1230000, tempBytes: 14104000,
        tempVolume: "C:", targetVolume: "C:", availableTempBytes: 120000000000, sharesVolume: true,
      };
      break;
    case "dismissOutputPreview": state.outputPreview = null; break;
    case "startExport":
      state.outputPreview = null;
      state.conversion = {active: true, progress: .35, phase: "Kodierung", logs: [{text: "Quelle wird vorbereitet."}], outputs: []};
      setTimeout(() => {
        if (!state.conversion?.active) return;
        state.conversion = {...state.conversion, active: false, succeeded: true, progress: 1, phase: "Fertig", outputs: [outputPath]};
        publish(snapshot());
      }, 700);
      break;
    case "cancelExport":
      state.conversion = {...state.conversion, active: false, succeeded: false, phase: "Abgebrochen"};
      break;
    case "dismissConversion": state.conversion = null; break;
    case "checkUpdates":
      state.update = {status: "available", version: "2.0.0", bytes: 19000000,
        notes: "Diese Version dient dem lokalen Oberflächenmuster."};
      break;
    case "installUpdate": state.update = {status: "ready"}; break;
    case "skipUpdate":
    case "restartForUpdate":
    case "dismissUpdate": state.update = null; break;
    case "chooseCover":
    case "setCoverPath":
      state.cover = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 140 140'%3E%3Crect width='140' height='140' fill='%2325506e'/%3E%3Ctext x='70' y='78' text-anchor='middle' fill='white'%3EDie Reise%3C/text%3E%3C/svg%3E";
      break;
    case "removeCover": state.cover = null; break;
  }
}

function snapshot() {
  state.revision++;
  state.canUndo = Boolean(prior.length);
  state.canRedo = Boolean(future.length);
  return structuredClone(state);
}

await start(async listener => {
  publish = listener;
  return {dispatch: async request => { mutate(request); return snapshot(); }};
});

setInterval(() => {
  if (!state.playback?.playing) return;
  const chapter = state.chapters.find(item => item.id === state.playback.id);
  if (!chapter || state.playback.position >= chapter.duration) state.playback = null;
  else state.playback.position += .25;
  publish(snapshot());
}, 250);
