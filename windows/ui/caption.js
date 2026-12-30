import {icon} from "./dom.js";

let bar;
let controls;
let modalCaption;

// Ein modaler Dialog lässt nur seine eigenen Elemente bedienen.
export function setModalCaption(open) {
  if (controls) (open ? modalCaption : bar).append(controls);
}

const platform = window.hbkCaptionPlatform;
if (window.__TAURI__ && (platform === "windows" || platform === "linux")) {
  const isWindows = platform === "windows";
  const caption = action => window.__TAURI__.core.invoke("caption", {action});
  const setIcon = (button, name, glyph) => {
    button.replaceChildren(isWindows ? glyph : icon(name));
  };
  bar = document.getElementById("toolbar");
  document.documentElement.classList.add("integratedCaption", `${platform}Caption`);
  controls = document.createElement("div");
  controls.id = "captionControls";
  controls.setAttribute("role", "group");
  controls.setAttribute("aria-label", "Fenstersteuerung");
  const addButton = (action, label, glyph) => {
    const button = document.createElement("button");
    button.type = "button";
    button.setAttribute("aria-label", label);
    button.title = label;
    setIcon(button, action, glyph);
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
    setIcon(maximize, expanded ? "restore" : "maximize", expanded ? "\ue923" : "\ue922");
  }
  window.addEventListener("resize", syncMaximized);
  syncMaximized();
  modalCaption = document.createElement("div");
  modalCaption.id = "modalCaption";
  const modalDragSpace = document.createElement("div");
  modalDragSpace.id = "modalDragSpace";
  modalCaption.append(modalDragSpace);
  document.getElementById("dialog").append(modalCaption);
  let dragStart;
  if (!isWindows) {
    const clearDrag = () => { dragStart = undefined; };
    window.addEventListener("mouseup", clearDrag);
    window.addEventListener("blur", clearDrag);
    window.addEventListener("mousemove", event => {
      if (!dragStart) return;
      if (!(event.buttons & 1)) {
        clearDrag();
        return;
      }
      const {x, y} = dragStart;
      if (Math.max(Math.abs(event.clientX - x), Math.abs(event.clientY - y)) >= 4) {
        clearDrag();
        caption("drag");
      }
    });
  }
  for (const region of [...bar.querySelectorAll("[data-window-drag-region]"), modalDragSpace]) {
    region.addEventListener("mousedown", event => {
      if (event.button !== 0) return;
      event.preventDefault();
      if (event.detail === 2 || isWindows) {
        caption(event.detail === 2 ? "maximize" : "drag");
      } else {
        // Der Linux-Fenstermanager übernimmt die Maus beim Ziehen. Ein
        // reiner Klick muss für den Doppelklick in der WebView bleiben.
        dragStart = {x: event.clientX, y: event.clientY};
      }
    });
    if (isWindows) {
      region.addEventListener("contextmenu", event => {
        event.preventDefault();
        caption("menu");
      });
    }
  }
}
