const paths = {
  Links: "M10 13a5 5 0 0 0 7 .1l3-3a5 5 0 0 0-7-7l-1.7 1.7M14 11a5 5 0 0 0-7-.1l-3 3a5 5 0 0 0 7 7l1.7-1.7",
  copy: "M10 8h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2ZM5 16a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2",
  edit: "m15 5 4 4M4 16 17 3a2 2 0 0 1 3 0l1 1a2 2 0 0 1 0 3L8 20l-5 1Z",
  lock: "M7 10V7a5 5 0 0 1 10 0v3 M6 10h12q2 0 2 2v8q0 2-2 2H6q-2 0-2-2v-8q0-2 2-2Z M12 15v2",
  key: "M13 5a6 6 0 1 1 2 10L8 22H2v-5l7-7a6 6 0 0 1 4-5Z M16.5 8.5h.1 M6 18l2 2",
  shield: "M12 2C9 4 6 5 4 5v6c0 5 3.5 9 8 11 4.5-2 8-6 8-11V5c-2 0-5-1-8-3Z M8.5 12l2.5 2.5 5-5",
  arrow: "M4 12h16m-7-7 7 7-7 7",
  eye: "M2 12Q12-3 22 12Q12 27 2 12Z M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
  hidden: "M3 3l18 18 M9 5.5Q16 3 22 12a21 21 0 0 1-3 3.5M6 7.5A23 23 0 0 0 2 12q6 9 13 6.5 M10 10a3 3 0 0 0 4 4",
  moon: "M20.8 14A9.2 9.2 0 0 1 10 3.2 9 9 0 1 0 20.8 14Z",
  sun: "M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0Z M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19m0-14-1.5 1.5m-11 11L5 19",
  profile: "M15.8 8a3.8 3.8 0 1 1-7.6 0 3.8 3.8 0 0 1 7.6 0ZM4 20c0-8 16-8 16 0Z",
  close: "M6 6l12 12M6 18 18 6",
  vault: "M5 3h14q2 0 2 2v14q0 2-2 2H5q-2 0-2-2V5q0-2 2-2Z M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0Z M12 11v2M2 8h2m-2 8h2",
  folder: "M2 7V5q0-2 2-2h5l3 3h8q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7Z M2 9h20",
  newFolder: "M2 7V5q0-2 2-2h5l3 3h8q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V7Z M12 10v6m-3-3h6",
  plus: "M12 4v16M4 12h16",
  minus: "M4 12h16",
  info: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0Z M12 7.5h.01M11 11h1v5h1",
  fullscreen: "M3 9V4h5m8 0h5v5m0 6v5h-5m-8 0H3v-5",
  restore: "M8 4v5H3m18 0h-5V4m0 16v-5h5M3 15h5v5",
  fit: "M6 4H3v16h3m12 0h3V4h-3M7 8h10v8H7Z",
  rotateLeft: "M3 4v6h6M3.5 10a9 9 0 1 1 1.2 7",
  rotateRight: "M21 4v6h-6m5.5 0a9 9 0 1 0-1.2 7",
  previous: "M15 5l-7 7 7 7",
  next: "M9 5l7 7-7 7",
  down: "M6 9l6 6 6-6",
  search: "M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0ZM16 16l5 5",
  grid: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
  list: "M4 6h.5M4 12h.5M4 18h.5M9 6h11M9 12h11M9 18h11",
  Images: "M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2Z M3 17l5-5 4 4 4-5 5 5M11 9a1 1 0 1 1-2 0 1 1 0 1 1 2 0Z",
  Videos: "M5 5h9q2 0 2 2v10q0 2-2 2H5q-3 0-3-3V8q0-3 3-3Z M16 10l6-4v12l-6-4",
  Audio: "M9 17V6l11-3v12M9 10l11-3 M9 17a3 2.5 0 1 1-6 0 3 2.5 0 1 1 6 0ZM20 15a3 2.5 0 1 1-6 0 3 2.5 0 1 1 6 0Z",
  Documents: "M6 2h8l5 5v13q0 2-2 2H6q-2 0-2-2V4q0-2 2-2Z M13 2v6h6M8 12h7m-7 4h5",
  Archives: "M2 4h20v5H2zM4 9v11h16V9m-10 4h4",
  Other: "M3 7l9-5 9 5v10l-9 5-9-5Z M3 7l9 5 9-5m-9 5v10",
  save: "M12 3v12m-5-5 5 5 5-5 M4 15v4q0 2 2 2h12q2 0 2-2v-4",
  trash: "M3 6h18M9 6V3h6v3M5 6l1 14q0 1 2 1h8q2 0 2-1l1-14m-9 4v7m4-7v7",
  more: "M5 12h.1M12 12h.1M19 12h.1",
  device: "M4 17V5h16v12M2 19h20",
  warning: "M10 4q2-3.5 4 0l8 14q1 2-2 2H4q-3 0-2-2Z M12 9v4m0 3v.2",
};

export type IconName = keyof typeof paths;

export function icon(name: IconName) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  const path = document.createElementNS(ns, "path");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.classList.add("icon");
  path.setAttribute("d", paths[name]);
  if (name === "more") path.setAttribute("stroke-width", "3.2");
  svg.append(path);
  return svg;
}
