export function tauriHost(tauri) {
  return {
    dispatch: request => tauri.core.invoke("dispatch", {request}),
    subscribe: listener => tauri.webviewWindow.getCurrentWebviewWindow().listen("state", event => listener(event.payload)),
    subscribeClose: listener => tauri.webviewWindow.getCurrentWebviewWindow().listen("request-close", () => listener()),
    subscribeDrops: listener => tauri.webview.getCurrentWebview().onDragDropEvent(event => listener(event.payload)),
  };
}

export async function connect(onState, onDrop, onError, onClose) {
  // Das Muster verwendet einen separaten Einstieg und wird in Tauri nie ausgewählt.
  const tauri = window.__TAURI__;
  const host = tauri && tauriHost(tauri);
  if (!host) throw new Error("Die Verbindung zur Desktop-Anwendung fehlt.");
  await Promise.all([host.subscribe(onState), host.subscribeClose(onClose)]);
  host.subscribeDrops(onDrop).catch(error => onError(error));
  return host;
}

export function createStateReconciler() {
  let fullRevision = -Infinity;
  const streams = new Map();
  return next => {
    if (!next || typeof next !== "object") return;
    const revision = Number.isFinite(next.revision) ? next.revision : undefined;
    if (!next.partial) {
      if (revision !== undefined && revision < fullRevision) return;
      if (revision !== undefined) fullRevision = revision;
      const state = {...next};
      for (const [key, stream] of streams) {
        if (revision === undefined || stream.revision <= revision) streams.delete(key);
        else state[key] = stream.value;
      }
      return state;
    }
    if (revision !== undefined && revision <= fullRevision) return;
    const patch = {};
    for (const key of ["playback", "conversion"]) {
      if (!Object.hasOwn(next, key)) continue;
      if (revision !== undefined && revision <= (streams.get(key)?.revision ?? -Infinity)) continue;
      if (revision !== undefined) streams.set(key, {revision, value: next[key]});
      patch[key] = next[key];
    }
    if (Object.keys(patch).length) return {...patch, partial: true};
  };
}
