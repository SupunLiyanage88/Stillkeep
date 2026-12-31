import { invoke } from "@tauri-apps/api/core";
import { fileType } from "./file-types";
import { icon } from "./icons";
import { loadMedia, showThumbnails, type Thumbnail } from "./media";
import { folderScope, hex, isProfilePhoto, profileInitials, type PhotoCrop, type ProfileFolder, type ProfileInfo } from "./profiles";
import { cropPhoto, framePhoto } from "./profile-crop";

export type VaultChoices = Map<string, { name: string; path: string; parent: string | null }>;

function node<T extends HTMLElement = HTMLElement>(id: string) {
  return document.getElementById(id) as T;
}

function photoTarget(kind: "cover" | "avatar", name: string) {
  const target = document.createElement("span");
  target.className = "profile-" + kind;
  target.setAttribute("aria-hidden", "true");
  if (kind === "avatar") target.textContent = profileInitials(name);
  return target;
}

function identity(profile: ProfileInfo) {
  const label = document.createElement("strong");
  label.textContent = profile.name;
  const count = document.createElement("small");
  const n = profile.file_ids.length + profile.link_ids.length;
  count.textContent = n.toLocaleString() + (n === 1 ? " item" : " items");
  return [label, count];
}

export function profileCards(profiles: ProfileInfo[], choices: VaultChoices, jobs: Thumbnail[], open: (id: string) => void) {
  return [...profiles].sort((a, b) => a.name.localeCompare(b.name)).map(profile => {
    const item = document.createElement("li");
    item.dataset.name = profile.name;
    const button = document.createElement("button");
    button.type = "button";
    button.onclick = () => open(hex(profile.id));
    for (const kind of ["cover", "avatar"] as const) {
      const target = photoTarget(kind, profile.name);
      const id = profile[kind === "avatar" ? "avatar_id" : "cover_id"];
      const idHex = id && hex(id);
      const file = idHex && choices.get(idHex);
      if (file && isProfilePhoto(file.name)) {
        const crop = kind === "avatar" ? profile.avatar_crop : profile.cover_crop;
        jobs.push({ target, idHex, mime: fileType(file.name).mime!,
          renderFullFrame: canvas => framePhoto(target, canvas, crop) });
      }
      button.append(target);
    }
    button.append(...identity(profile));
    item.append(button);
    return item;
  });
}

async function renderPhoto(target: HTMLElement, id: string, crop: PhotoCrop | null, choices: VaultChoices, signal: AbortSignal) {
  const name = choices.get(id)?.name;
  if (!name || !isProfilePhoto(name)) return;
  try {
    const media = await loadMedia(id, fileType(name).mime!, signal);
    if (signal.aborted) return media.close();
    signal.addEventListener("abort", media.close, { once: true });
    framePhoto(target, media.element, crop);
  } catch {
    // Keep the neutral cover or initials if the original cannot be decoded.
  }
}

export function renderProfileHeader(profile: ProfileInfo, choices: VaultChoices, signal: AbortSignal) {
  const cover = photoTarget("cover", profile.name);
  const avatar = photoTarget("avatar", profile.name);
  node("profile-art").replaceChildren(cover, avatar);
  node("profile-identity").replaceChildren(...identity(profile));
  if (profile.cover_id) void renderPhoto(cover, hex(profile.cover_id), profile.cover_crop, choices, signal);
  if (profile.avatar_id) void renderPhoto(avatar, hex(profile.avatar_id), profile.avatar_crop, choices, signal);
}

// Each opening owns its event handlers, media and pending decodes.
function modal(dialog: HTMLDialogElement) {
  const controller = new AbortController();
  const signal = controller.signal;
  const closed = new Promise<void>(resolve => dialog.addEventListener("close", () => {
    controller.abort();
    dialog.querySelector("form")!.reset();
    const error = dialog.querySelector("[role=alert]");
    if (error) error.textContent = "";
    resolve();
  }, { once: true }));
  dialog.querySelector("button[value=cancel]")!.addEventListener("click", () => dialog.close(), { signal });
  return { signal, closed };
}

interface FolderSource {
  folder: ProfileFolder;
  path: string;
  scope: Set<string>;
}

// Undefined cancels creation. Null starts a manual profile.
export async function chooseProfileSource(folders: Map<string, ProfileFolder>, pathFor: (folder: ProfileFolder) => string) {
  const dialog = node<HTMLDialogElement>("profile-source");
  const { signal, closed } = modal(dialog);
  const browser = node("source-browser");
  const options = node("source-options");
  const list = node("source-list");
  const back = node("source-back");
  const search = dialog.querySelector("input")!;
  let result: FolderSource | null | undefined;
  function showBrowser(show: boolean) {
    browser.hidden = back.hidden = !show;
    options.hidden = show;
    node("source-title").textContent = show ? "Choose a vault folder" : "New profile";
    if (show) search.focus();
    else node("source-manual").focus();
  }
  function filter() {
    const query = search.value.trim().toLocaleLowerCase();
    let count = 0;
    for (const button of list.querySelectorAll("button")) {
      button.hidden = !button.textContent?.toLocaleLowerCase().includes(query);
      if (!button.hidden) count++;
    }
    const empty = node("source-empty");
    empty.hidden = count > 0;
    empty.textContent = folders.size ? "No matching folders." : "No folders in your vault yet. Go back to start manually.";
  }
  node("source-manual").addEventListener("click", () => { result = null; dialog.close(); }, { signal });
  node("source-folder").addEventListener("click", () => {
    if (!list.childElementCount) {
      const rows = [...folders.values()].map(folder => ({ folder, path: pathFor(folder) }));
      rows.sort((a, b) => a.path.localeCompare(b.path));
      for (const { folder, path } of rows) {
        const button = document.createElement("button");
        button.type = "button";
        button.append(icon("folder"), path);
        button.onclick = () => {
          result = { folder, path, scope: folderScope(folders.values(), folder.id) };
          dialog.close();
        };
        list.append(button);
      }
    }
    filter();
    showBrowser(true);
  }, { signal });
  back.addEventListener("click", () => showBrowser(false), { signal });
  search.addEventListener("input", filter, { signal });
  dialog.addEventListener("submit", event => event.preventDefault(), { signal });
  showBrowser(false);
  dialog.showModal();
  await closed;
  list.replaceChildren();
  return result;
}

export async function pickVaultFiles(choices: VaultChoices, existing?: Set<string>): Promise<string[]> {
  const dialog = node<HTMLDialogElement>("vault-picker");
  const { signal, closed } = modal(dialog);
  const photosOnly = !existing;
  const search = dialog.querySelector("input")!;
  const submit = dialog.querySelector<HTMLButtonElement>("button[type=submit]")!;
  const items = node("picker-items");
  const empty = node("picker-empty");
  node("picker-title").textContent = photosOnly ? "Choose a photo" : "Add from vault";
  const jobs: Thumbnail[] = [];
  const selected = new Set<string>();
  let result: string[] = [];
  function update() {
    submit.disabled = !selected.size;
    submit.textContent = photosOnly ? "Next" : "Add selected (" + selected.size + ")";
  }
  const rows: HTMLLabelElement[] = [];
  for (const [idHex, { name, path }] of choices) {
    if (photosOnly && !isProfilePhoto(name)) continue;
    const row = document.createElement("label");
    const check = document.createElement("input");
    check.type = photosOnly ? "radio" : "checkbox";
    check.name = "vault-choice";
    check.disabled = existing?.has(idHex) ?? false;
    check.checked = check.disabled;
    const thumb = document.createElement("span");
    thumb.className = "thumbnail";
    const type = fileType(name);
    thumb.append(icon(type.category));
    if (type.mime) jobs.push({ target: thumb, idHex, mime: type.mime });
    const detail = document.createElement("span");
    detail.textContent = name;
    const location = document.createElement("small");
    location.textContent = path + (check.disabled ? " · Already added" : "");
    detail.append(location);
    row.append(check, thumb, detail);
    row.dataset.search = (name + " " + path).toLocaleLowerCase();
    check.onchange = () => {
      if (photosOnly) selected.clear();
      if (check.checked) selected.add(idHex);
      else selected.delete(idHex);
      update();
    };
    rows.push(row);
  }
  items.replaceChildren(...rows);
  function filter() {
    const query = search.value.trim().toLocaleLowerCase();
    let matches = 0;
    for (const row of rows) {
      row.hidden = !row.dataset.search!.includes(query);
      if (!row.hidden) matches++;
    }
    empty.hidden = matches > 0;
    empty.textContent = rows.length ? "No results" : !choices.size ? "No files in your vault yet" : "No supported photos in your vault.";
  }
  search.addEventListener("input", filter, { signal });
  dialog.addEventListener("submit", event => {
    event.preventDefault();
    if (!selected.size) return;
    result = [...selected];
    dialog.close();
  }, { signal });
  filter();
  update();
  dialog.showModal();
  items.scrollTop = 0;
  showThumbnails(jobs, signal);
  await closed;
  items.replaceChildren();
  return result;
}

export async function editProfile(profile: ProfileInfo | null, vault: VaultChoices, source: FolderSource | null) {
  const dialog = node<HTMLDialogElement>("profile-editor");
  const { signal, closed } = modal(dialog);
  const fields = dialog.querySelector("fieldset")!;
  const input = node<HTMLInputElement>("profile-name");
  const error = dialog.querySelector<HTMLElement>("[role=alert]")!;
  node("editor-title").textContent = profile ? "Edit profile" : "New profile";
  const choices = source ? new Map([...vault].filter(([, file]) => file.parent && source.scope.has(file.parent))) : vault;
  input.value = profile?.name ?? source?.folder.name ?? "";
  const summary = node("source-summary");
  summary.hidden = !source;
  summary.textContent = source ? source.path + " · " + choices.size + (choices.size === 1 ? " item" : " items") +
    " including subfolders. Later changes won’t sync." : "";
  node("photo-hint").textContent = source
    ? "Choose optional photos from this folder or its subfolders."
    : "Choose optional photos from your vault.";
  signal.addEventListener("abort", () => { summary.textContent = ""; }, { once: true });
  let saved: string | undefined;
  const photos = {
    avatar: profile?.avatar_id ? hex(profile.avatar_id) : null,
    cover: profile?.cover_id ? hex(profile.cover_id) : null,
  };
  const crops = { avatar: profile?.avatar_crop ?? null, cover: profile?.cover_crop ?? null };
  for (const slot of ["avatar", "cover"] as const) {
    const preview = node(slot + "-preview");
    const clear = node<HTMLButtonElement>("clear-" + slot);
    const adjust = node<HTMLButtonElement>("crop-" + slot);
    let current: AbortController | undefined;
    function setPhoto(id: string | null, crop: PhotoCrop | null) {
      current?.abort();
      photos[slot] = id;
      crops[slot] = crop;
      preview.replaceChildren(icon(slot === "avatar" ? "profile" : "Images"));
      clear.hidden = adjust.hidden = !id;
      if (id) {
        current = new AbortController();
        void renderPhoto(preview, id, crop, choices, current.signal);
      }
    }
    async function adjustPhoto(id: string) {
      const file = choices.get(id);
      if (!file || signal.aborted || !isProfilePhoto(file.name)) return;
      const crop = await cropPhoto(slot, id, fileType(file.name).mime!, photos[slot] === id ? crops[slot] : null);
      if (crop && !signal.aborted) setPhoto(id, crop);
    }
    setPhoto(photos[slot], crops[slot]);
    adjust.addEventListener("click", () => {
      const id = photos[slot];
      if (id) void adjustPhoto(id);
    }, { signal });
    node("choose-" + slot).addEventListener("click", async () => {
      const [id] = await pickVaultFiles(choices);
      if (id) await adjustPhoto(id);
    }, { signal });
    clear.addEventListener("click", () => setPhoto(null, null), { signal });
    signal.addEventListener("abort", () => {
      current?.abort();
      preview.replaceChildren();
    }, { once: true });
  }
  dialog.addEventListener("cancel", event => {
    if (fields.disabled) event.preventDefault();
  }, { signal });
  dialog.addEventListener("submit", async event => {
    event.preventDefault();
    if (fields.disabled) return;
    fields.disabled = true;
    try {
      saved = await invoke<string>("vault_save_profile", {
        idHex: profile ? hex(profile.id) : null, name: input.value,
        avatarIdHex: photos.avatar, coverIdHex: photos.cover,
        folderIdHex: source?.folder.id ?? null, avatarCrop: crops.avatar, coverCrop: crops.cover,
      });
      dialog.close();
    } catch (e) {
      error.textContent = (e as { message?: string })?.message ?? "Couldn't save this profile.";
    } finally {
      fields.disabled = false;
    }
  }, { signal });
  dialog.showModal();
  await closed;
  return saved;
}
