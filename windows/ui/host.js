export function tauriHost(tauri) {
  return {
    dispatch: request => tauri.core.invoke("dispatch", {request}),
    subscribe: listener => tauri.webviewWindow.getCurrentWebviewWindow().listen("state", event => listener(event.payload)),
    subscribeDrops: listener => tauri.webview.getCurrentWebview().onDragDropEvent(event => listener(event.payload)),
  };
}

export async function connect(onState, onDrop, onError) {
  // Das Muster verwendet einen separaten Einstieg und wird in Tauri nie ausgewählt.
  const tauri = window.__TAURI__;
  const host = tauri && tauriHost(tauri);
  if (!host) throw new Error("Die Verbindung zur Desktop-Anwendung fehlt.");
  await host.subscribe(onState);
  host.subscribeDrops(onDrop).catch(error => onError(error));
  return host;
}
