import { loadMedia } from "./media";
import { centeredCrop, cropStyle, panCrop, type PhotoCrop } from "./profiles";

type Photo = HTMLImageElement | HTMLCanvasElement | HTMLVideoElement;

function aspect(photo: Photo) {
  if (photo instanceof HTMLImageElement) return photo.naturalWidth / photo.naturalHeight;
  return photo.width / photo.height;
}

export function framePhoto(frame: HTMLElement, photo: Photo, crop: PhotoCrop | null) {
  Object.assign(photo.style, cropStyle(crop ?? centeredCrop(), frame.classList.contains("profile-avatar"), aspect(photo)));
  frame.replaceChildren(photo);
}

export async function cropPhoto(slot: "avatar" | "cover", id: string, mime: string, previous: PhotoCrop | null) {
  const dialog = document.querySelector<HTMLDialogElement>("#profile-crop")!;
  const frame = dialog.querySelector<HTMLElement>("#crop-frame")!;
  const zoom = dialog.querySelector<HTMLInputElement>("#crop-zoom")!;
  const fit = dialog.querySelector<HTMLButtonElement>("#crop-fit")!;
  const fill = dialog.querySelector<HTMLButtonElement>("#crop-fill")!;
  const apply = dialog.querySelector<HTMLButtonElement>("button[type=submit]")!;
  const error = dialog.querySelector<HTMLElement>("[role=alert]")!;
  const controller = new AbortController();
  const { signal } = controller;
  let crop = previous ?? centeredCrop();
  let result: PhotoCrop | undefined;
  let media: Awaited<ReturnType<typeof loadMedia>> | undefined;
  let drag: { id: number; x: number; y: number } | null = null;
  const avatar = slot === "avatar";
  dialog.querySelector("h2")!.textContent = avatar ? "Crop profile picture" : "Crop cover photo";
  frame.className = avatar ? "profile-avatar" : "profile-cover";
  frame.textContent = "Loading…";
  error.textContent = "";
  apply.disabled = true;
  const closed = new Promise<void>(resolve => dialog.addEventListener("close", () => {
    controller.abort();
    media?.close();
    frame.replaceChildren();
    resolve();
  }, { once: true }));

  function draw() {
    fit.setAttribute("aria-pressed", String(crop.fit));
    fill.setAttribute("aria-pressed", String(!crop.fit));
    zoom.value = String(crop.zoom);
    dialog.querySelector("output")!.textContent = crop.fit ? "Fit" : Math.round(crop.zoom * 100) + "%";
    frame.classList.toggle("fitted", crop.fit);
    if (media) {
      Object.assign(media.element.style, cropStyle(crop, avatar, aspect(media.element)));
    }
  }
  function move(x: number, y: number) {
    if (!media) return;
    crop = panCrop(crop, aspect(media.element), frame.clientWidth, frame.clientHeight, x, y);
    draw();
  }

  frame.addEventListener("pointerdown", event => {
    if (!media || crop.fit || event.button !== 0 || !event.isPrimary) return;
    frame.setPointerCapture(event.pointerId);
    drag = { id: event.pointerId, x: event.clientX, y: event.clientY };
  }, { signal });
  frame.addEventListener("pointermove", event => {
    if (drag?.id !== event.pointerId) return;
    move(event.clientX - drag.x, event.clientY - drag.y);
    drag.x = event.clientX;
    drag.y = event.clientY;
  }, { signal });
  frame.addEventListener("lostpointercapture", () => { drag = null; }, { signal });
  frame.addEventListener("keydown", event => {
    const step = event.shiftKey ? 20 : 4;
    switch (event.key) {
      case "ArrowLeft": move(-step, 0); break;
      case "ArrowRight": move(step, 0); break;
      case "ArrowUp": move(0, -step); break;
      case "ArrowDown": move(0, step); break;
      default: return;
    }
    event.preventDefault();
  }, { signal });
  zoom.addEventListener("input", () => {
    crop = { ...crop, fit: false, zoom: zoom.valueAsNumber };
    draw();
  }, { signal });
  fit.addEventListener("click", () => { crop = { ...centeredCrop(), fit: true }; draw(); }, { signal });
  fill.addEventListener("click", () => { crop = centeredCrop(); draw(); }, { signal });
  dialog.querySelector("[value=cancel]")!.addEventListener("click", () => dialog.close(), { signal });
  dialog.addEventListener("submit", event => {
    event.preventDefault();
    if (!media) return;
    result = crop;
    dialog.close();
  }, { signal });
  draw();
  dialog.showModal();
  frame.focus();
  void loadMedia(id, mime, signal).then(loaded => {
    if (signal.aborted || !dialog.open) return loaded.close();
    media = loaded;
    framePhoto(frame, loaded.element, crop);
    apply.disabled = false;
  }).catch(() => {
    if (signal.aborted) return;
    frame.replaceChildren();
    error.textContent = "This image couldn't be displayed. Cancel and choose another photo.";
  });
  await closed;
  return result;
}
