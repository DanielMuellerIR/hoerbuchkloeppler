let bar;
let controls;
let modalCaption;

// Ein modaler Dialog lässt nur seine eigenen Elemente bedienen.
export function setModalCaption(open) {
  if (controls) (open ? modalCaption : bar).append(controls);
}

// Nur unter Windows ersetzt die Werkzeugleiste den Fensterrahmen.
if (window.__TAURI__ && navigator.userAgent.includes("Windows")) {
  const caption = action => window.__TAURI__.core.invoke("caption", {action});
  bar = document.getElementById("toolbar");
  document.documentElement.classList.add("windowsCaption");
  controls = document.createElement("div");
  controls.id = "captionControls";
  const addButton = (action, label, glyph) => {
    const button = document.createElement("button");
    button.setAttribute("aria-label", label);
    button.title = label;
    button.textContent = glyph;
    button.addEventListener("click", async () => {
      await caption(action);
      if (action === "maximize") await syncMaximized();
    });
    controls.append(button);
    return button;
  };
  addButton("minimize", "Minimieren", "\ue921");
  const maximize = addButton("maximize", "Maximieren", "\ue922");
  addButton("close", "Schließen", "\ue8bb");
  bar.append(controls);
  let request = 0;
  async function syncMaximized() {
    const id = ++request;
    const expanded = await caption("state");
    if (id !== request) return;
    maximize.title = expanded ? "Wiederherstellen" : "Maximieren";
    maximize.setAttribute("aria-label", maximize.title);
    maximize.textContent = expanded ? "\ue923" : "\ue922";
  }
  window.addEventListener("resize", syncMaximized);
  syncMaximized();
  modalCaption = document.createElement("div");
  modalCaption.id = "modalCaption";
  const modalDragSpace = document.createElement("div");
  modalDragSpace.id = "modalDragSpace";
  modalCaption.append(modalDragSpace);
  document.getElementById("dialog").append(modalCaption);
  for (const region of [...bar.querySelectorAll("[data-window-drag-region]"), modalDragSpace]) {
    region.addEventListener("mousedown", event => {
      if (event.button !== 0) return;
      event.preventDefault();
      caption(event.detail === 2 ? "maximize" : "drag");
    });
    region.addEventListener("contextmenu", event => {
      event.preventDefault();
      caption("menu");
    });
  }
}
