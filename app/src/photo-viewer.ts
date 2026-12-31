import { getCurrentWindow } from "@tauri-apps/api/window";
import { icon } from "./icons";
import { loadMedia } from "./media";
import { PhotoView } from "./photo-view";

export interface Photo {
  idHex: string;
  name: string;
  mime: string;
  size: string;
}

export function createPhotoViewer() {
  const dialog = document.querySelector<HTMLDialogElement>("#photos")!;
  const part = (id: string) => dialog.querySelector<HTMLElement>("#photo-" + id)!;
  const button = (id: string) => part(id) as HTMLButtonElement;
  const stage = part("stage");
  const tools = dialog.querySelector("fieldset")!;
  const info = part("details");
  const full = button("full");
  const message = part("message");
  let photos: Photo[] = [];
  let index = 0;
  let pending: AbortController | undefined;
  let current: { image: HTMLImageElement | HTMLCanvasElement; view: PhotoView; release: () => void } | undefined;
  let drag: { id: number; x: number; y: number } | undefined;
  let idleTimer: number | undefined;
  let fullscreen = false;
  let restoreWindow = false;
  let windowChange = Promise.resolve();

  function wake() {
    window.clearTimeout(idleTimer);
    dialog.classList.remove("idle");
    if (fullscreen && info.hidden && dialog.open) {
      idleTimer = window.setTimeout(() => dialog.classList.add("idle"), 2500);
    }
  }

  function showInfo(visible: boolean) {
    info.hidden = !visible;
    button("info").setAttribute("aria-expanded", String(visible));
    wake();
  }

  function setFullscreen(enabled: boolean) {
    fullscreen = enabled;
    dialog.classList.toggle("fullscreen", enabled);
    full.replaceChildren(icon(enabled ? "restore" : "fullscreen"));
    const label = enabled ? "Exit fullscreen" : "Enter fullscreen";
    full.setAttribute("aria-label", label);
    full.title = label + " (F)";
    wake();
    // Serialize native transitions, including a close while entry is still pending.
    windowChange = windowChange.then(async () => {
      const win = getCurrentWindow();
      if (enabled && !await win.isFullscreen()) {
        await win.setFullscreen(true);
        restoreWindow = true;
      } else if (!enabled && restoreWindow) {
        await win.setFullscreen(false);
        restoreWindow = false;
      }
    }).catch(() => {
      // The edge-to-edge viewer is still usable if native fullscreen is unavailable.
      if (dialog.open) message.textContent = "Could not change window fullscreen mode.";
    });
  }

  function render(animate = false) {
    if (!current) return;
    const { view, image } = current;
    image.classList.toggle("smooth", animate);
    image.style.transform = `translate(-50%, -50%) translate(${view.x}px, ${view.y}px) rotate(${view.angle}deg) scale(${view.scale})`;
    stage.classList.toggle("pannable", !!(view.limitX || view.limitY));
    const percent = view.scale * 100;
    part("zoom").textContent = (percent < 1 ? percent.toFixed(2) : Math.round(percent)) + "%";
    button("in").disabled = view.scale >= view.maxScale;
    button("out").disabled = view.scale <= view.minScale;
    button("fit").setAttribute("aria-pressed", String(view.fitting));
    button("actual").setAttribute("aria-pressed", String(!view.fitting && view.scale === 1));
  }

  function resize() {
    if (!current) return;
    current.view.resize(stage.clientWidth, stage.clientHeight);
    render();
  }
  const observer = new ResizeObserver(resize);

  function stopDrag() {
    if (drag && stage.hasPointerCapture(drag.id)) stage.releasePointerCapture(drag.id);
    drag = undefined;
    stage.classList.remove("dragging");
  }

  function clearImage() {
    stopDrag();
    pending?.abort();
    pending = undefined;
    current?.release();
    current = undefined;
    stage.replaceChildren();
    stage.classList.remove("pannable");
    tools.disabled = true;
    part("zoom").textContent = "—";
    part("dimensions").textContent = "—";
  }

  async function display(position: number) {
    clearImage();
    index = position;
    const photo = photos[index];
    part("name").textContent = part("file").textContent = photo.name;
    part("count").textContent = (index + 1) + " / " + photos.length;
    part("format").textContent = photo.name.slice(photo.name.lastIndexOf(".") + 1).toUpperCase();
    part("size").textContent = photo.size;
    message.textContent = "Loading photo…";
    pending = new AbortController();
    const { signal } = pending;
    try {
      const media = await loadMedia(photo.idHex, photo.mime, signal);
      const image = media.element;
      if (signal.aborted || image instanceof HTMLVideoElement) {
        media.close();
        return;
      }
      image.setAttribute("role", "img");
      image.setAttribute("aria-label", photo.name);
      image.draggable = false;
      const naturalWidth = media.original?.[0] ?? image.width;
      const naturalHeight = media.original?.[1] ?? image.height;
      const scaled = naturalWidth !== image.width || naturalHeight !== image.height;
      part("dimensions").textContent = naturalWidth + " × " + naturalHeight + " px" + (scaled ? " (scaled preview)" : "");
      if (scaled) {
        image.style.width = naturalWidth + "px";
        image.style.height = naturalHeight + "px";
      }
      current = { image, view: new PhotoView(naturalWidth, naturalHeight), release: media.close };
      stage.replaceChildren(image);
      tools.disabled = false;
      message.textContent = "";
      resize();
    } catch {
      if (!signal.aborted) message.textContent = "This photo could not be opened.";
    }
  }

  function close() {
    if (dialog.open) dialog.close();
    observer.disconnect();
    clearImage();
    photos = [];
    if (fullscreen || restoreWindow) setFullscreen(false);
    showInfo(false);
    for (const id of ["name", "file", "format", "size", "message", "count"]) part(id).textContent = "";
  }

  function step(delta: number) {
    if (photos.length > 1) void display((index + delta + photos.length) % photos.length);
  }

  button("close").onclick = close;
  button("prev").onclick = () => step(-1);
  button("next").onclick = () => step(1);
  button("info").onclick = () => showInfo(Boolean(info.hidden));
  full.onclick = () => setFullscreen(!fullscreen);
  dialog.oncancel = (event) => {
    event.preventDefault();
    if (fullscreen) setFullscreen(false);
    else close();
  };

  const edits = {
    in: (view: PhotoView) => view.zoom(view.scale * 1.25),
    out: (view: PhotoView) => view.zoom(view.scale / 1.25),
    fit: (view: PhotoView) => view.fit(),
    actual: (view: PhotoView) => view.zoom(1),
    left: (view: PhotoView) => view.rotate(-1),
    right: (view: PhotoView) => view.rotate(1),
  };
  for (const [id, edit] of Object.entries(edits)) {
    button(id).onclick = (event) => {
      if (!current) return;
      stopDrag();
      edit(current.view);
      render(event.detail > 0);
    };
  }

  dialog.onkeydown = (event) => {
    wake();
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const key = event.key.toLowerCase();
    const shortcuts: Record<string, string> = {
      "+": "in", "=": "in", "-": "out", "0": "fit", "1": "actual",
      r: event.shiftKey ? "left" : "right", i: "info", f: "full",
      arrowleft: "prev", arrowright: "next",
    };
    const id = shortcuts[key];
    if (!id) return;
    event.preventDefault();
    if (!event.repeat || id === "in" || id === "out") button(id).click();
  };

  function zoomAt(event: MouseEvent, scale: number, animate: boolean) {
    const rect = stage.getBoundingClientRect();
    current!.view.zoom(scale, event.clientX - rect.left - rect.width / 2, event.clientY - rect.top - rect.height / 2);
    render(animate);
  }
  stage.addEventListener("wheel", (event) => {
    event.preventDefault();
    wake();
    if (!current || drag || !event.deltaY) return;
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? stage.clientHeight : 1;
    const delta = event.deltaY * unit * (event.ctrlKey ? 0.01 : 0.002);
    zoomAt(event, current.view.scale * Math.exp(-Math.max(-0.5, Math.min(delta, 0.5))), false);
  }, { passive: false });
  stage.ondblclick = (event) => {
    if (!current) return;
    if (current.view.fitting || current.view.scale !== 1) zoomAt(event, 1, true);
    else {
      current.view.fit();
      render(true);
    }
  };
  dialog.addEventListener("pointermove", wake);
  dialog.addEventListener("pointerdown", wake);
  stage.onpointerdown = (event) => {
    if (!event.isPrimary || event.button !== 0 || !current) return;
    const { view } = current;
    if (!view.limitX && !view.limitY) return;
    stage.setPointerCapture(event.pointerId);
    drag = { id: event.pointerId, x: event.clientX - view.x, y: event.clientY - view.y };
    stage.classList.add("dragging");
  };
  stage.onpointermove = (event) => {
    if (!drag || event.pointerId !== drag.id || !current) return;
    current.view.pan(event.clientX - drag.x, event.clientY - drag.y);
    render();
  };
  stage.onlostpointercapture = stopDrag;

  return {
    open(items: Photo[], selected: Photo) {
      photos = items;
      button("prev").hidden = button("next").hidden = photos.length < 2;
      dialog.showModal();
      observer.observe(stage);
      void display(photos.indexOf(selected));
    },
    close,
  };
}
