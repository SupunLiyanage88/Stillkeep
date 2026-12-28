import { invoke } from "@tauri-apps/api/core";

interface Media {
  element: HTMLImageElement | HTMLVideoElement;
  close: () => void;
}

export async function loadMedia(idHex: string, mime: string, signal?: AbortSignal): Promise<Media> {
  const bytes = await invoke<ArrayBuffer | number[]>("vault_media", { idHex });
  signal?.throwIfAborted();
  const buffer = Array.isArray(bytes) ? Uint8Array.from(bytes) : bytes;
  const url = URL.createObjectURL(new Blob([buffer], { type: mime }));
  const element = mime.startsWith("video/") ? document.createElement("video") : new Image();
  if (element instanceof HTMLVideoElement) {
    element.preload = "auto";
    element.playsInline = true;
  }
  const close = () => {
    element.removeAttribute("src");
    if (element instanceof HTMLVideoElement) element.load();
    URL.revokeObjectURL(url);
  };
  const deadline = AbortSignal.timeout(10_000);
  const ready = signal ? AbortSignal.any([signal, deadline]) : deadline;
  try {
    await new Promise<void>((resolve, reject) => {
      const listeners = new AbortController();
      const options = { once: true, signal: listeners.signal };
      const finish = (error?: DOMException | Error) => {
        listeners.abort();
        if (error) reject(error);
        else resolve();
      };
      ready.addEventListener("abort", () => finish(ready.reason), options);
      element.addEventListener("error", () => finish(new Error("This media could not be opened. Its format or codec may be unsupported.")), options);
      element.addEventListener(element instanceof HTMLVideoElement ? "loadeddata" : "load", () => finish(), options);
      element.src = url;
    });
    return { element, close };
  } catch (error) {
    close();
    throw error;
  }
}

export interface Thumbnail {
  target: HTMLElement;
  idHex: string;
  mime: string;
}

export function showThumbnails(thumbnails: Thumbnail[], signal: AbortSignal) {
  const pending = new Map(thumbnails.map((thumbnail) => [thumbnail.target, thumbnail]));
  const visible = new Set<HTMLElement>();
  let drawing = false;

  async function drawVisible() {
    if (drawing) return;
    drawing = true;
    for (const target of visible) {
      visible.delete(target);
      const thumbnail = pending.get(target);
      if (!thumbnail) continue;
      pending.delete(target);
      observer.unobserve(target);
      try {
        const media = await loadMedia(thumbnail.idHex, thumbnail.mime, signal);
        try {
          signal.throwIfAborted();
          const { element } = media;
          const video = element instanceof HTMLVideoElement;
          const width = video ? element.videoWidth : element.naturalWidth;
          const height = video ? element.videoHeight : element.naturalHeight;
          if (!width || !height) continue;
          const canvas = document.createElement("canvas");
          canvas.width = 192;
          canvas.height = 128;
          const context = canvas.getContext("2d");
          if (!context) continue;
          const scale = Math.max(canvas.width / width, canvas.height / height);
          const scaledWidth = width * scale;
          const scaledHeight = height * scale;
          context.drawImage(element, (canvas.width - scaledWidth) / 2, (canvas.height - scaledHeight) / 2, scaledWidth, scaledHeight);
          target.replaceChildren(canvas);
        } finally {
          media.close();
        }
      } catch {
        // Keep the file type placeholder when media is unavailable.
      }
    }
    drawing = false;
  }

  const observer = new IntersectionObserver((entries) => {
    if (signal.aborted) return;
    for (const entry of entries) {
      const target = entry.target as HTMLElement;
      if (entry.isIntersecting) visible.add(target);
      else visible.delete(target);
    }
    void drawVisible();
  }, { rootMargin: "96px" });

  for (const target of pending.keys()) observer.observe(target);
  signal.addEventListener("abort", () => {
    observer.disconnect();
    pending.clear();
    visible.clear();
  }, { once: true });
}
