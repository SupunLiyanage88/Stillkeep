import { invoke, isTauri } from "@tauri-apps/api/core";
import { categories, fileType } from "./file-types";
import { loadMedia, showThumbnails, type Thumbnail } from "./media";

interface VaultStatus {
  exists: boolean;
  locked: boolean;
}

interface VaultFile {
  id: number[];
  name: string;
  folder_id: number[] | null;
  stored_size: number;
}

interface VaultList {
  files: VaultFile[];
  folders: { id: number[]; parent_id: number[] | null; name: string }[];
  media_preview_limit: number;
}

interface Folder {
  id: string;
  parentId: string | null;
  name: string;
}

function element<T extends HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

const status = element("status");
const vaultState = element("vault-state");
const retry = element<HTMLButtonElement>("retry");
const access = element("access");
const accessForm = element<HTMLFormElement>("access-form");
const accessControls = element<HTMLFieldSetElement>("access-controls");
const accessSubmit = element<HTMLButtonElement>("access-submit");
const passphrase = element<HTMLInputElement>("passphrase");
const confirm = element<HTMLInputElement>("confirm");
const workspace = element("workspace");
const vaultControls = element<HTMLFieldSetElement>("vault-controls");
const files = element("files");
const empty = element("empty");
const filesTitle = element("files-title");
const folderPath = element("folder-path");
const folderList = element("folders");
const deleteFolderButton = element<HTMLButtonElement>("delete-folder");
const importButton = element<HTMLButtonElement>("import");
const newFolderButton = element<HTMLButtonElement>("new-folder");
const folderCreate = element<HTMLDialogElement>("folder-create");
const folderName = element<HTMLInputElement>("folder-name");
const fileMove = element<HTMLDialogElement>("file-move");
const moveDestination = element<HTMLSelectElement>("move-destination");
const deleteConfirm = element<HTMLDialogElement>("delete-confirm");
const preview = element<HTMLDialogElement>("preview");
const previewName = element("preview-name");
const previewText = element("preview-text");
const previewMedia = element("preview-media");
const exportConfirm = element<HTMLDialogElement>("export-confirm");
const profileOpen = element<HTMLButtonElement>("profile-open");
const profile = element<HTMLDialogElement>("profile");
const changePassphraseForm = element<HTMLFormElement>("change-passphrase-form");
const profileControls = element<HTMLFieldSetElement>("profile-controls");
const currentPassphrase = element<HTMLInputElement>("current-passphrase");
const newPassphrase = element<HTMLInputElement>("new-passphrase");
const confirmNewPassphrase = element<HTMLInputElement>("confirm-new-passphrase");
const profileStatus = element("profile-status");
const numberFormat = new Intl.NumberFormat();
let creating = false;
let busy = false;
let thumbnails: AbortController | undefined;
let releasePreview: (() => void) | undefined;
let currentFolder: string | null = null;

async function run(action: () => Promise<void>, progress: string, output: HTMLElement = status): Promise<boolean> {
  if (busy) return false;
  busy = accessControls.disabled = vaultControls.disabled = profileControls.disabled = retry.disabled = profileOpen.disabled = true;
  output.setAttribute("data-loading", "");
  output.textContent = progress;
  try {
    await action();
    if (output.textContent === progress) output.textContent = "";
    return true;
  } catch (error) {
    const details = error as { kind?: string; message?: string } | null;
    output.textContent = details?.kind === "cancelled"
      ? ""
      : details?.message ?? (typeof error === "string" ? error : "The vault operation failed.");
    return false;
  } finally {
    output.removeAttribute("data-loading");
    busy = accessControls.disabled = vaultControls.disabled = profileControls.disabled = retry.disabled = profileOpen.disabled = false;
  }
}

function resetProfile() {
  changePassphraseForm.reset();
  profileStatus.textContent = "";
}

function showAccess(exists: boolean) {
  creating = !exists;
  profileOpen.hidden = true;
  if (profile.open) profile.close();
  resetProfile();
  workspace.hidden = true;
  thumbnails?.abort();
  thumbnails = undefined;
  files.replaceChildren();
  folderList.replaceChildren();
  folderPath.replaceChildren();
  deleteFolderButton.hidden = true;
  deleteFolderButton.onclick = null;
  currentFolder = null;
  if (preview.open) preview.close();
  clearPreview();
  accessForm.reset();
  access.hidden = false;
  element("access-title").textContent = creating ? "Create your vault" : "Unlock your vault";
  element("setup-help").hidden = !creating;
  element("confirmation").hidden = !creating;
  confirm.disabled = !creating;
  confirm.required = creating;
  passphrase.autocomplete = creating ? "new-password" : "current-password";
  accessSubmit.textContent = creating ? "Create vault" : "Unlock vault";
  vaultState.textContent = creating ? "Setup" : "Locked";
}

function showWorkspace() {
  access.hidden = true;
  workspace.hidden = false;
  profileOpen.hidden = false;
  vaultState.textContent = "Unlocked";
}

async function connect() {
  if (!isTauri()) {
    status.removeAttribute("data-loading");
    status.textContent = "Open Stillkeep in the desktop app to access your vault.";
    return;
  }
  retry.hidden = true;
  const connected = await run(async () => {
    const { exists, locked } = await invoke<VaultStatus>("vault_status");
    if (locked) {
      showAccess(exists);
    } else {
      showWorkspace();
      await loadFiles();
    }
  }, "Checking vault…");
  retry.hidden = connected;
  if (connected) (access.hidden ? importButton : passphrase).focus();
  else retry.focus();
}

function fileButton(label: string, file: VaultFile, action: () => void) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = label;
  button.setAttribute("aria-label", label + ": " + file.name);
  button.addEventListener("click", action);
  return button;
}

function hex(id: number[]): string {
  return id.map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

function ancestors(folder: Folder | undefined, folders: Map<string, Folder>) {
  const path: Folder[] = [];
  const seen = new Set<string>();
  while (folder && !seen.has(folder.id)) {
    path.unshift(folder);
    seen.add(folder.id);
    folder = folder.parentId ? folders.get(folder.parentId) : undefined;
  }
  return path;
}

async function navigate(folderId: string | null) {
  const opened = await run(() => loadFiles(folderId), "Opening folder…");
  if (opened) filesTitle.focus();
}

function folderButton(name: string, id: string | null) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = name;
  button.addEventListener("click", () => void navigate(id));
  return button;
}

function renderFolders(folders: Map<string, Folder>, selected: Folder | undefined) {
  const path = [{ id: null, name: "Vault" }, ...ancestors(selected, folders)];
  folderPath.replaceChildren(...path.map(({ id, name }) => {
    if (id !== currentFolder) return folderButton(name, id);
    const current = document.createElement("span");
    current.setAttribute("aria-current", "page");
    current.textContent = name;
    return current;
  }));
  const children = Array.from(folders.values()).filter((folder) => folder.parentId === currentFolder);
  children.sort((a, b) => a.name.localeCompare(b.name));
  folderList.replaceChildren(...children.map((folder) => {
    const item = document.createElement("li");
    item.append(folderButton(folder.name, folder.id));
    return item;
  }));
  deleteFolderButton.hidden = !selected;
  deleteFolderButton.onclick = selected
    ? () => void deleteItem("folder", selected.id, selected.name, deleteFolderButton, selected.parentId)
    : null;
}

async function loadFiles(folderId = currentFolder) {
  thumbnails?.abort();
  const listing = await invoke<VaultList>("vault_list");
  const folders = new Map<string, Folder>();
  for (const folder of listing.folders) {
    const id = hex(folder.id);
    folders.set(id, { id, parentId: folder.parent_id ? hex(folder.parent_id) : null, name: folder.name });
  }
  const selected = folderId ? folders.get(folderId) : undefined;
  currentFolder = selected?.id ?? null;
  renderFolders(folders, selected);
  const groups = new Map(categories.map((category) => [category, document.createElement("ul")]));
  const jobs: Thumbnail[] = [];
  const contents = listing.files.filter((file) => (file.folder_id ? hex(file.folder_id) : null) === currentFolder);
  for (const file of contents) {
    const type = fileType(file.name);
    const card = document.createElement("li");
    const thumbnail = document.createElement("div");
    const placeholder = document.createElement("span");
    const details = document.createElement("div");
    const name = document.createElement("strong");
    const size = document.createElement("small");
    const actions = document.createElement("div");
    thumbnail.className = "thumbnail";
    thumbnail.setAttribute("aria-hidden", "true");
    const dot = file.name.lastIndexOf(".");
    const extension = dot > 0 ? file.name.slice(dot + 1) : "";
    placeholder.textContent = /^[a-z0-9]{1,5}$/i.test(extension) ? extension.toUpperCase() : "File";
    thumbnail.append(placeholder);
    actions.className = "actions";
    name.textContent = file.name;
    size.textContent = numberFormat.format(file.stored_size) + " bytes";
    const idHex = hex(file.id);
    const tooLarge = file.stored_size > listing.media_preview_limit;
    if (type.mime && !tooLarge) jobs.push({ target: thumbnail, idHex, mime: type.mime });
    const previewButton = fileButton("Preview", file, () => void openPreview(file, type, idHex, tooLarge, previewButton));
    const saveButton = fileButton("Save a copy", file, () => void saveCopy(idHex, saveButton));
    const moveButton = fileButton("Move", file, () => void moveFile(idHex, folders, moveButton));
    const deleteButton = fileButton("Delete", file, () => void deleteItem("file", idHex, file.name, deleteButton));
    deleteButton.classList.add("danger");
    details.append(name, size);
    actions.append(previewButton, saveButton);
    if (folders.size > 0) actions.append(moveButton);
    actions.append(deleteButton);
    card.append(thumbnail, details, actions);
    groups.get(type.category)?.append(card);
  }
  const sections = [];
  for (const [category, list] of groups) {
    if (!list.childElementCount) continue;
    const section = document.createElement("section");
    const heading = document.createElement("h2");
    heading.textContent = category;
    heading.id = "files-" + category.toLowerCase();
    section.setAttribute("aria-labelledby", heading.id);
    section.append(heading, list);
    sections.push(section);
  }
  files.replaceChildren(...sections);
  empty.hidden = contents.length > 0 || folderList.childElementCount > 0;
  empty.textContent = currentFolder
    ? "This folder is empty."
    : "Import a file to get started. The original stays where it is.";
  thumbnails = new AbortController();
  showThumbnails(jobs, thumbnails.signal);
}

function clearPreview() {
  releasePreview?.();
  releasePreview = undefined;
  previewName.textContent = "";
  previewText.textContent = "";
  previewMedia.replaceChildren();
}

async function openPreview(file: VaultFile, type: ReturnType<typeof fileType>, idHex: string, tooLarge: boolean, opener: HTMLButtonElement) {
  const loaded = await run(async () => {
    clearPreview();
    previewText.hidden = Boolean(type.mime);
    if (type.mime) {
      if (tooLarge) throw new Error("This file is too large for an in-app preview. Use Save a copy to view it.");
      const media = await loadMedia(idHex, type.mime);
      releasePreview = media.close;
      if (media.element instanceof HTMLVideoElement) {
        media.element.controls = true;
        media.element.setAttribute("aria-label", file.name);
      } else {
        media.element.alt = file.name;
      }
      previewMedia.append(media.element);
    } else {
      if (type.category === "Images" || type.category === "Videos") {
        throw new Error("This format does not have an in-app preview. Use Save a copy to view it.");
      }
      const { text } = await invoke<{ text: string }>("vault_preview", { idHex });
      previewText.textContent = text;
    }
    previewName.textContent = file.name;
  }, "Loading preview…");
  opener.focus();
  if (loaded) preview.showModal();
}

async function saveCopy(idHex: string, opener: HTMLButtonElement) {
  if (!await dialogAccepted(exportConfirm, "save")) return;
  await run(async () => {
    await invoke("vault_export", { idHex });
    status.textContent = "Copy saved.";
  }, "Saving a copy…");
  opener.focus();
}

function dialogAccepted(dialog: HTMLDialogElement, value = "confirm") {
  return new Promise<boolean>((resolve) => {
    const listeners = new AbortController();
    const options = { signal: listeners.signal };
    const finish = (accepted: boolean) => {
      listeners.abort();
      dialog.close();
      resolve(accepted);
    };
    dialog.addEventListener("submit", (event) => {
      event.preventDefault();
      finish(event.submitter instanceof HTMLButtonElement && event.submitter.value === value);
    }, options);
    dialog.addEventListener("cancel", (event) => {
      event.preventDefault();
      finish(false);
    }, options);
    dialog.querySelector("button[value=cancel]")?.addEventListener("click", () => finish(false), options);
    dialog.showModal();
  });
}

newFolderButton.addEventListener("click", async () => {
  const accepted = await dialogAccepted(folderCreate);
  const name = folderName.value;
  folderName.value = "";
  if (!accepted) return;
  await run(async () => {
    await invoke("vault_create_folder", { parentIdHex: currentFolder, name });
    await loadFiles();
    status.textContent = "Folder created.";
  }, "Creating folder…");
  newFolderButton.focus();
});

async function moveFile(idHex: string, folders: Map<string, Folder>, opener: HTMLButtonElement) {
  const options = Array.from(folders.values())
    .filter((folder) => folder.id !== currentFolder)
    .map((folder) => new Option(
      ["Vault", ...ancestors(folder, folders).map((entry) => entry.name)].join(" / "),
      folder.id,
    ));
  options.sort((a, b) => a.text.localeCompare(b.text));
  if (currentFolder) options.unshift(new Option("Vault", ""));
  moveDestination.replaceChildren(...options);
  const accepted = await dialogAccepted(fileMove);
  const folderIdHex = moveDestination.value || null;
  moveDestination.replaceChildren();
  if (!accepted) return;
  const moved = await run(async () => {
    await invoke("vault_move_file", { idHex, folderIdHex });
    await loadFiles();
    status.textContent = "File moved.";
  }, "Moving file…");
  (moved ? filesTitle : opener).focus();
}

async function deleteItem(
  kind: "file" | "folder",
  idHex: string,
  name: string,
  opener: HTMLButtonElement,
  parentId: string | null = currentFolder,
) {
  const title = element("delete-title");
  const description = element("delete-description");
  title.textContent = "Delete " + kind + "?";
  element("delete-submit").textContent = "Delete " + kind;
  description.textContent = kind === "file"
    ? `“${name}” will be permanently removed from this vault. Any original or exported copies will remain.`
    : `“${name}” will be permanently removed. Only empty folders can be deleted.`;
  const accepted = await dialogAccepted(deleteConfirm);
  description.textContent = "";
  if (!accepted) return;
  const deleted = await run(async () => {
    await invoke(kind === "file" ? "vault_delete_file" : "vault_delete_folder", { idHex });
    await loadFiles(parentId);
    status.textContent = kind === "file" ? "File deleted." : "Folder deleted.";
  }, "Deleting " + kind + "…");
  (deleted ? filesTitle : opener).focus();
}

retry.addEventListener("click", () => void connect());
preview.addEventListener("close", clearPreview);

profileOpen.addEventListener("click", () => {
  resetProfile();
  profile.showModal();
  currentPassphrase.focus();
});

profile.addEventListener("close", resetProfile);

changePassphraseForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  const oldSecret = currentPassphrase.value;
  const newSecret = newPassphrase.value;
  const confirmation = confirmNewPassphrase.value;
  changePassphraseForm.reset();
  const changed = await run(async () => {
    if (newSecret !== confirmation) throw new Error("The new passphrases do not match.");
    if (!newSecret) throw new Error("The new passphrase must not be empty.");
    await invoke("vault_change_passphrase", {
      oldPassphrase: oldSecret,
      newPassphrase: newSecret,
      confirm: confirmation,
    });
  }, "Changing passphrase…", profileStatus);
  if (changed) {
    profile.close();
    status.textContent = "Passphrase changed. Use the new passphrase next time you unlock.";
    profileOpen.focus();
  } else {
    currentPassphrase.focus();
  }
});

accessForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (busy) return;
  const secret = passphrase.value;
  const confirmation = confirm.value;
  accessForm.reset();
  const opened = await run(async () => {
    if (creating) {
      await invoke("vault_create", { passphrase: secret, confirm: confirmation });
      showAccess(true);
    }
    await invoke("vault_unlock", { passphrase: secret });
    showWorkspace();
    await loadFiles();
  }, creating ? "Creating vault…" : "Unlocking vault…");
  if (opened) importButton.focus();
  else if (!access.hidden) passphrase.focus();
  else {
    retry.hidden = false;
    retry.focus();
  }
});

importButton.addEventListener("click", async () => {
  await run(async () => {
    await invoke("vault_import", { folderIdHex: currentFolder });
    await loadFiles();
    status.textContent = "File imported. The original stays where it is.";
  }, "Importing file…");
  importButton.focus();
});

element("lock").addEventListener("click", async () => {
  const locked = await run(async () => {
    thumbnails?.abort();
    await invoke("vault_lock");
    retry.hidden = true;
    showAccess(true);
  }, "Locking vault…");
  (locked ? passphrase : element("lock")).focus();
});

void connect();
