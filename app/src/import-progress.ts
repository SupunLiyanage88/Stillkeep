import { Channel, invoke } from "@tauri-apps/api/core";
import { fileType } from "./file-types";
import { icon } from "./icons";

interface ImportSummary { files: number; folders: number; skipped: number }
type Progress =
  | { phase: "scanning"; found: number }
  | {
    phase: "file"; index: number; total: number; name: string; next: string | null;
    bytes: number; size: number; completed_bytes: number; total_bytes: number;
  }
  | { phase: "saving" };

const dialog = document.querySelector<HTMLDialogElement>("#import-progress")!;
const part = (id: string) => dialog.querySelector<HTMLElement>("#import-" + id)!;
const stage = part("stage");
const percent = part("percent");
const total = part("total") as HTMLProgressElement;
const current = part("current") as HTMLProgressElement;
const next = part("next").querySelector("bdi")!;
const note = part("note");
const cancel = part("cancel") as HTMLButtonElement;

// Don't discard an entire batch on an accidental Escape.
dialog.oncancel = (event) => event.preventDefault();
dialog.onkeydown = (event) => {
  if (event.key === "Escape") event.preventDefault();
};

export async function importBatch(
  selection: { folderIdHex: string | null; pickFolder: boolean; dropId?: number },
  formatSize: (bytes: number) => string,
) {
  let fileIndex = 0;
  let frame = 0;
  let active = true;
  let cancelling = false;
  let latest: Progress | undefined;

  function draw() {
    frame = 0;
    const event = latest;
    if (!event || cancelling) return;
    part("file").hidden = event.phase !== "file";
    cancel.disabled = event.phase === "saving";
    percent.textContent = "";
    note.textContent = "Canceling discards this entire batch. Originals stay in place.";
    if (event.phase === "scanning") {
      stage.textContent = "Preparing import…";
      total.removeAttribute("value");
      if (event.found) percent.textContent = event.found + (event.found === 1 ? " file" : " files");
    } else if (event.phase === "file") {
      if (fileIndex !== event.index) {
        fileIndex = event.index;
        stage.textContent = "Importing file " + event.index + " of " + event.total;
        part("name").textContent = event.name;
        part("kind").replaceChildren(icon(fileType(event.name).category));
        next.textContent = event.next;
        part("next").hidden = !event.next;
      }
      current.value = event.size ? event.bytes / event.size : 1;
      total.value = event.total_bytes
        ? (event.completed_bytes + event.bytes) / event.total_bytes
        : event.index / event.total;
      percent.textContent = Math.floor(total.value * 100) + "%";
      part("file-percent").textContent = Math.floor(current.value * 100) + "%";
      part("bytes").textContent = formatSize(event.bytes) + " of " + formatSize(event.size);
    } else {
      stage.textContent = "Saving to vault…";
      note.textContent = "Finishing the import. Keep Stillkeep open.";
      total.value = 1;
    }
    if (!dialog.open) dialog.showModal();
  }

  // Several small files can finish within one frame. Paint only the latest one.
  const progress = new Channel<Progress>((event) => {
    if (!active) return;
    latest = event;
    if (!frame) frame = requestAnimationFrame(draw);
  });
  cancel.onclick = async () => {
    cancelling = true;
    cancel.disabled = true;
    stage.textContent = "Canceling import…";
    note.textContent = "Waiting for the vault to finish the current operation.";
    try {
      const accepted = await invoke<boolean>("vault_cancel_import", { id: progress.id });
      if (!accepted && active) {
        stage.textContent = "Saving to vault…";
        note.textContent = "The final save has already started.";
      }
    } catch {
      if (!active) return;
      cancelling = false;
      fileIndex = 0;
      draw();
      note.textContent = "Could not cancel the import. Try again.";
    }
  };
  try {
    return await invoke<ImportSummary>("vault_import", { ...selection, progress });
  } catch (error) {
    const details = error as { kind?: string; message?: string };
    if (details?.kind === "cancelled") {
      if (latest) return null;
      throw error; // The native picker was dismissed.
    }
    const context = latest?.phase === "file" ? " while importing “" + latest.name + "”" : "";
    throw new Error("Import failed" + context + ". No items were added. " + (details?.message ?? String(error)));
  } finally {
    active = false;
    cancelAnimationFrame(frame);
    cancel.onclick = null;
    dialog.close();
    part("name").textContent = next.textContent = part("bytes").textContent = stage.textContent = "";
    part("kind").replaceChildren();
    latest = undefined;
  }
}
