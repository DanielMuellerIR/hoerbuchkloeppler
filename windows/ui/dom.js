export const byId = id => document.getElementById(id);

export function element(tag, attributes = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attributes)) {
    if (value === undefined || value === null) continue;
    if (key === "class") node.className = value;
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (typeof value === "boolean") {
      if (value) node.setAttribute(key, "");
    } else node.setAttribute(key, value);
  }
  node.append(...children.flat().filter(child => child !== null && child !== undefined));
  return node;
}

const paths = {
  note: "M9 18V5l11-2v13M9 18c0 3-6 4-6 1s6-4 6-1m11-2c0 3-6 4-6 1s6-4 6-1",
  image: "M4 5h16v14H4zM4 16l5-5 5 5 3-3 3 3M15 8h1",
  text: "M4 5h16M4 10h11M4 15h16M4 20h8",
  person: "M16 8a4 4 0 1 1-8 0 4 4 0 0 1 8 0ZM4 21c0-7 16-7 16 0",
  mic: "M9 5a3 3 0 0 1 6 0v7a3 3 0 0 1-6 0zM5 11v1a7 7 0 0 0 14 0v-1M12 19v3m-3 0h6",
  books: "M4 4h4v16H4zm5 0h4v16H9zm5 1 4-1 4 15-4 1z",
  hash: "M10 3 7 21m10-18-3 18M4 9h16M3 15h16",
  globe: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM2 12h20m-10-10c-6 7-6 13 0 20 6-7 6-13 0-20Z",
  gear: "M9 4l1-2h4l1 2 3 2 2 1 2 3-1 2 1 2-2 3-2 1-3 2-1 2h-4l-1-2-3-2-2-1-2-3 1-2-1-2 2-3 2-1zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
  play: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM10 8l6 4-6 4z",
  pause: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM10 8v8m4-8v8",
  info: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0ZM12 11v6m0-10v.1",
  folder: "M2 18V5a1 1 0 0 1 1-1h6l2 3h8a1 1 0 0 1 1 1v2M2 19l3-8h17l-3 9H3z",
  save: "M4 3h13l4 4v13a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4zM8 3v6h8V3M7 21v-8h10v8M13 5v2",
  undo: "M9 5 3 11l6 6M4 11h10c5 0 7 3 7 8",
  redo: "M15 5l6 6-6 6m5-6H10c-5 0-7 3-7 8",
  plus: "M12 3v18M3 12h18",
  down: "m5 9 7 7 7-7",
  right: "m9 5 7 7-7 7",
  more: "M4 12h.2M12 12h.2M20 12h.2",
  terminal: "m3 5 7 7-7 7m9-1h9",
  check: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M7 12l3.5 3.5 6-7",
  warning: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M12 7v6m0 4h.1",
  trash: "M4 6h16M9 6V3h6v3m3 0-1 15H7L6 6m4 4v7m4-7v7",
  minimize: "M5 12h14",
  maximize: "M5 5h14v14H5z",
  restore: "M4 9h11v11H4zM9 9V4h11v11h-5",
  close: "m6 6 12 12M18 6 6 18",
};

export function icon(name) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(ns, "path");
  path.setAttribute("d", paths[name]);
  if (name === "more") path.setAttribute("stroke-width", "3.5");
  svg.append(path);
  return svg;
}

export function button(text, onclick, attributes = {}) {
  return element("button", {type: "button", onclick, ...attributes}, text);
}

export function updateValue(input, value) {
  if (document.activeElement !== input && input.value !== String(value)) input.value = value;
}

export function updateText(node, value) {
  if (node.textContent !== value) node.textContent = value;
}

export function time(seconds) {
  const total = Math.max(0, Math.round(seconds || 0));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const remainder = String(total % 60).padStart(2, "0");
  return hours ? `${hours}:${String(minutes).padStart(2, "0")}:${remainder}` : `${minutes}:${remainder}`;
}

export function progress(label, value) {
  return element("progress", {"aria-label": label, max: 1, value});
}
