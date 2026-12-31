import { isTauri } from "@tauri-apps/api/core";
import { listen, TauriEvent } from "@tauri-apps/api/event";

type Destination = string | null;
type Position = { x: number; y: number };
type ItemKind = "file" | "folder";

interface DropHandlers {
  available: () => boolean;
  current: () => { id: Destination; name: string };
  importDrop: (id: number, folder: Destination) => void;
  move: (kind: ItemKind, id: string, folder: Destination, name: string) => void;
  notify: (message: string) => void;
}

export function installDragDrop(workspace: HTMLElement, handlers: DropHandlers) {
  const hint = document.createElement("div");
  hint.className = "drag-hint glass";
  hint.hidden = true;
  document.body.append(hint);
  let highlighted: HTMLElement | null = null;
  let cancelPointer: (() => void) | undefined;

  function highlight(target: HTMLElement | null) {
    if (highlighted === target) return;
    highlighted?.classList.remove("drop-target");
    highlighted = target;
    highlighted?.classList.add("drop-target");
  }

  function reset() {
    highlight(null);
    hint.hidden = true;
    hint.textContent = "";
    workspace.classList.remove("receiving");
    cancelPointer?.();
  }

  function targetAt(x: number, y: number) {
    return document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-destination]") ?? null;
  }

  // Native drop coordinates are physical pixels, unlike PointerEvent.clientX/Y.
  function nativeTarget({ x, y }: Position) {
    const hit = document.elementFromPoint(x / window.devicePixelRatio, y / window.devicePixelRatio);
    // A null destination normally means the open folder. Excluded controls must not fall back to it.
    if (!hit || hit.closest("[data-no-import]")) return "blocked";
    return hit.closest<HTMLElement>("[data-destination]");
  }

  function hover({ payload }: { payload: { position: Position } }) {
    if (!handlers.available()) return;
    const target = nativeTarget(payload.position);
    if (target === "blocked") return reset();
    highlight(target);
    workspace.classList.add("receiving");
    const name = target?.dataset.destinationName ?? handlers.current().name;
    const message = "Drop to import into " + name;
    if (hint.textContent !== message) hint.textContent = message;
    hint.hidden = false;
  }

  if (isTauri()) {
    const options = { target: "main" };
    const busy = () => {
      reset();
      if (handlers.available()) handlers.notify("The vault is busy. Drop your items again in a moment.");
    };
    void Promise.all([
      listen(TauriEvent.DRAG_ENTER, hover, options),
      listen(TauriEvent.DRAG_OVER, hover, options),
      listen(TauriEvent.DRAG_LEAVE, reset, options),
      listen(TauriEvent.DRAG_DROP, reset, options),
      listen("vault-drop-busy", busy, options),
      listen<[number, number, number]>("vault-drop", ({ payload: [id, x, y] }) => {
        reset();
        if (!handlers.available()) return;
        const target = nativeTarget({ x, y });
        if (target === "blocked") return;
        handlers.importDrop(id, target ? target.dataset.destination || null : handlers.current().id);
      }, options),
    ]).catch(() => handlers.notify("Drag and drop is unavailable. Use Import instead."));
  }

  // Native drag/drop belongs to Tauri on Windows. Pointer capture lets vault
  // items move internally without exporting plaintext or creating OS files.
  workspace.addEventListener("pointerdown", (down) => {
    if (!down.isPrimary || down.button !== 0 || !handlers.available()) return;
    const source = (down.target as Element).closest<HTMLElement>("[data-item]");
    if (!source) return;
    const id = source.dataset.item!;
    const kind = source.dataset.kind as ItemKind;
    const name = source.closest<HTMLElement>("[data-name]")!.dataset.name!;
    const events = new AbortController();
    const options = { signal: events.signal };
    let dragging = false;
    let scrollFrame = 0;
    const panel = document.getElementById("contents")!;
    let pointer = down;
    const cleanup = () => {
      events.abort();
      cancelAnimationFrame(scrollFrame);
      source.classList.remove("drag-source");
      if (source.hasPointerCapture(down.pointerId)) source.releasePointerCapture(down.pointerId);
      cancelPointer = undefined;
    };
    cancelPointer = cleanup;

    function destination(event: PointerEvent) {
      const target = targetAt(event.clientX, event.clientY);
      if (!target || target.dataset.destination === id || target.dataset.destination === source!.dataset.parent) return null;
      return target;
    }

    function scrollAtEdge() {
      const rect = panel.getBoundingClientRect();
      if (pointer.clientX >= rect.left && pointer.clientX <= rect.right) {
        if (pointer.clientY < rect.top + 36) panel.scrollTop -= 10;
        else if (pointer.clientY > rect.bottom - 36) panel.scrollTop += 10;
      }
      highlight(destination(pointer));
      scrollFrame = requestAnimationFrame(scrollAtEdge);
    }

    window.addEventListener("pointermove", (event) => {
      if (event.pointerId !== down.pointerId) return;
      pointer = event;
      if (!dragging) {
        if (Math.hypot(event.clientX - down.clientX, event.clientY - down.clientY) < 7) return;
        if (!source.isConnected || !handlers.available()) return reset();
        dragging = true;
        source.setPointerCapture(down.pointerId);
        source.classList.add("drag-source");
        hint.textContent = name;
        hint.hidden = false;
        scrollAtEdge();
      }
      hint.style.left = Math.max(6, Math.min(event.clientX + 12, innerWidth - hint.offsetWidth - 6)) + "px";
      hint.style.top = Math.min(event.clientY + 16, innerHeight - hint.offsetHeight - 6) + "px";
    }, options);

    window.addEventListener("pointerup", (event) => {
      if (event.pointerId !== down.pointerId) return;
      const target = dragging && handlers.available() ? destination(event) : null;
      reset();
      if (dragging) {
        // Consume the click generated on release, including a cancelled move.
        const suppress = (click: MouseEvent) => { click.preventDefault(); click.stopImmediatePropagation(); };
        window.addEventListener("click", suppress, { capture: true, once: true });
        window.setTimeout(() => window.removeEventListener("click", suppress, true), 0);
      }
      if (target) handlers.move(kind, id, target.dataset.destination || null, name);
    }, options);
    window.addEventListener("pointercancel", reset, options);
    window.addEventListener("blur", reset, options);
    window.addEventListener("keydown", (event) => {
      if (event.key === "Escape") reset();
    }, options);
  });
  return reset;
}
