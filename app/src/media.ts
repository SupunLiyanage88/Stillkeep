import { convertFileSrc, invoke } from "@tauri-apps/api/core";

interface MediaInfo {
  token: string;
  size: number;
  mime: string;
  dimensions: [number, number] | null;
}

interface Media {
  element: HTMLImageElement | HTMLCanvasElement | HTMLVideoElement;
  original?: [number, number];
  close: () => void;
}

const MiB = 1024 * 1024;

async function binary(command: string, args: Record<string, unknown>) {
  const data = await invoke<ArrayBuffer | number[]>(command, args);
  return Array.isArray(data) ? Uint8Array.from(data).buffer : data;
}

function parts({ token, size }: MediaInfo, signal: AbortSignal) {
  let offset = 0;
  return new ReadableStream<Uint8Array<ArrayBuffer>>({
    async pull(controller) {
      signal.throwIfAborted();
      const data = await binary("vault_image_part", { token, offset });
      signal.throwIfAborted();
      if (!data.byteLength || data.byteLength > size - offset) throw new Error("Incomplete photo.");
      offset += data.byteLength;
      controller.enqueue(new Uint8Array(data));
      if (offset === size) controller.close();
    },
  });
}

function canvas(width: number, height: number) {
  const surface = document.createElement("canvas");
  surface.width = width;
  surface.height = height;
  const context = surface.getContext("2d");
  if (!context) throw new Error("Photo surface unavailable.");
  return context;
}

function scaledSize(w: number, h: number, thumbnail: boolean) {
  const edge = thumbnail ? 384 : 4096;
  const ratio = Math.min(1, edge / Math.max(w, h), Math.sqrt(8_000_000 / (w * h)));
  return [Math.max(1, Math.round(w * ratio)), Math.max(1, Math.round(h * ratio))] as const;
}

async function decodePhoto(info: MediaInfo, thumbnail: boolean, signal: AbortSignal): Promise<Media> {
  const { token, dimensions, mime, size } = info;
  const [w, h] = dimensions ?? [0, 0];
  const large = size > 8 * MiB || w * h > 16_000_000;
  if ((large || thumbnail) && (mime === "image/png" || mime === "image/bmp")) {
    try {
      const data = await binary("vault_raster", { token, thumbnail });
      signal.throwIfAborted();
      const [originalWidth, originalHeight, width, height] = new Uint32Array(data, 0, 4);
      const context = canvas(width, height);
      context.putImageData(new ImageData(new Uint8ClampedArray(data, 16), width, height), 0, 0);
      const element = context.canvas;
      return { element, original: [originalWidth, originalHeight], close: () => { element.width = 0; } };
    } catch (error) {
      // Animated/interlaced PNG and uncommon BMP variants use the platform decoder.
      if ((error as { kind?: string }).kind !== "preview_unavailable") throw error;
    }
  }
  signal.throwIfAborted();
  if ((large || thumbnail) && typeof ImageDecoder !== "undefined" && await ImageDecoder.isTypeSupported(mime)) {
    signal.throwIfAborted();
    const [desiredWidth, desiredHeight] = scaledSize(w, h, thumbnail);
    const decoder = new ImageDecoder({
      type: mime, data: parts(info, signal), preferAnimation: false,
      ...(w && h ? { desiredWidth, desiredHeight } : {}),
    });
    const stop = () => decoder.close();
    signal.addEventListener("abort", stop, { once: true });
    try {
      const { image } = await decoder.decode({ frameIndex: 0 });
      try {
        // The first frame may be available before the authenticated end record.
        await decoder.completed;
        signal.throwIfAborted();
        const [width, height] = scaledSize(image.displayWidth, image.displayHeight, thumbnail);
        const context = canvas(width, height);
        context.drawImage(image, 0, 0, width, height);
        const element = context.canvas;
        return { element, original: dimensions ?? [image.displayWidth, image.displayHeight], close: () => { element.width = 0; } };
      } finally {
        image.close();
      }
    } finally {
      signal.removeEventListener("abort", stop);
      decoder.close();
    }
  }
  // Small originals retain native animation, color and orientation handling.
  if (size > 32 * MiB || w * h > 48_000_000) throw new Error("No reduced-resolution decoder available.");
  const blob = await new Response(parts(info, signal), { headers: { "Content-Type": mime } }).blob();
  signal.throwIfAborted();
  const url = URL.createObjectURL(blob);
  const element = new Image();
  const close = () => { element.removeAttribute("src"); URL.revokeObjectURL(url); };
  try {
    element.src = url;
    await element.decode();
    signal.throwIfAborted();
    return { element, close };
  } catch (error) {
    close();
    throw error;
  }
}

export async function loadMedia(
  idHex: string, mime: string, signal = new AbortController().signal, videoHost?: HTMLElement,
  thumbnail = false,
): Promise<Media> {
  signal.throwIfAborted();
  const info = await invoke<MediaInfo>("vault_open_media", { idHex, thumbnail });
  let closed = false;
  const release = () => {
    if (closed) return;
    closed = true;
    signal.removeEventListener("abort", release);
    void invoke("vault_close_media", { token: info.token }).catch(() => {});
  };
  signal.addEventListener("abort", release, { once: true });
  try {
    signal.throwIfAborted();
    if (info.mime !== mime) throw new Error("Unexpected media type.");
    if (mime.startsWith("image/")) {
      try {
        return await decodePhoto(info, thumbnail, signal);
      } finally {
        release();
      }
    }
    // WebView2 can reuse buffered ranges within a frame even with no-store.
    // Give every player (including posters) a disposable frame and a unique URL.
    const frame = document.createElement("iframe");
    frame.hidden = thumbnail;
    frame.allowFullscreen = true;
    frame.title = "Video player";
    (videoHost ?? document.body).append(frame);
    const player = frame.contentDocument!;
    player.body.style.cssText = "margin:0;background:black;overflow:hidden";
    const element = document.createElement("video");
    element.style.cssText = "display:block;width:100vw;height:100vh;object-fit:contain";
    element.oncontextmenu = (event) => event.preventDefault();
    player.body.append(element);
    player.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && !player.fullscreenElement) {
        event.preventDefault();
        videoHost?.closest("dialog")?.close();
      }
    });
    element.preload = thumbnail ? "auto" : "metadata";
    element.playsInline = true;
    element.disablePictureInPicture = true;
    element.setAttribute("controlsList", "nodownload noremoteplayback");
    const close = () => {
      element.pause();
      element.removeAttribute("src");
      element.load();
      frame.remove();
      release();
    };
    element.src = convertFileSrc(info.token, "stillmedia");
    if (thumbnail) {
      const ready = AbortSignal.any([signal, AbortSignal.timeout(12_000)]);
      try {
        await new Promise<void>((resolve, reject) => {
          const events = new AbortController();
          const options = { once: true, signal: events.signal };
          const finish = (success: boolean) => {
            events.abort();
            if (success) resolve();
            else reject(new Error("No video thumbnail."));
          };
          ready.addEventListener("abort", () => finish(false), options);
          element.addEventListener("error", () => finish(false), options);
          element.addEventListener("loadeddata", () => finish(true), options);
        });
      } catch (error) {
        close();
        throw error;
      }
    }
    return { element, close };
  } catch (error) {
    release();
    throw error;
  }
}


export interface Thumbnail {
  target: HTMLElement;
  idHex: string;
  mime: string;
  renderFullFrame?: (canvas: HTMLCanvasElement) => void;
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
        const media = await loadMedia(thumbnail.idHex, thumbnail.mime, signal, undefined, true);
        try {
          signal.throwIfAborted();
          const { element } = media;
          const video = element instanceof HTMLVideoElement;
          const width = video ? element.videoWidth : element.width;
          const height = video ? element.videoHeight : element.height;
          if (!width || !height) continue;
          const canvas = document.createElement("canvas");
          if (thumbnail.renderFullFrame) {
            const factor = Math.min(1, 384 / Math.max(width, height));
            canvas.width = Math.max(1, Math.round(width * factor));
            canvas.height = Math.max(1, Math.round(height * factor));
            const context = canvas.getContext("2d");
            if (!context) continue;
            context.drawImage(element, 0, 0, canvas.width, canvas.height);
            thumbnail.renderFullFrame(canvas);
            continue;
          }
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
