import { invoke } from "@tauri-apps/api/core";
import { fileType } from "./file-types";
import { icon } from "./icons";
import { loadMedia, showThumbnails, type Thumbnail } from "./media";
import { hex, isProfilePhoto, profileInitials, type ProfileInfo } from "./profiles";

export type VaultChoices = Map<string, { name: string; path: string }>;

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
  const n = profile.file_ids.length;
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
        jobs.push({ target, idHex, mime: fileType(file.name).mime! });
      }
      button.append(target);
    }
    button.append(...identity(profile));
    item.append(button);
    return item;
  });
}

async function renderPhoto(target: HTMLElement, id: string, choices: VaultChoices, signal: AbortSignal) {
  const name = choices.get(id)?.name;
  if (!name || !isProfilePhoto(name)) return;
  try {
    const media = await loadMedia(id, fileType(name).mime!, signal);
    if (signal.aborted) return media.close();
    signal.addEventListener("abort", media.close, { once: true });
    target.replaceChildren(media.element);
  } catch {
    // Keep the neutral cover or initials if the original cannot be decoded.
  }
}

export function renderProfileHeader(profile: ProfileInfo, choices: VaultChoices, signal: AbortSignal) {
  const cover = photoTarget("cover", profile.name);
  const avatar = photoTarget("avatar", profile.name);
  node("profile-art").replaceChildren(cover, avatar);
  node("profile-identity").replaceChildren(...identity(profile));
  if (profile.cover_id) void renderPhoto(cover, hex(profile.cover_id), choices, signal);
  if (profile.avatar_id) void renderPhoto(avatar, hex(profile.avatar_id), choices, signal);
}

// Each opening owns its event handlers, media and pending decodes.
function modal(dialog: HTMLDialogElement) {
  const controller = new AbortController();
  const signal = controller.signal;
  const closed = new Promise<void>(resolve => dialog.addEventListener("close", () => {
    controller.abort();
    dialog.querySelector("form")!.reset();
    dialog.querySelector("[role=alert]")!.textContent = "";
    resolve();
  }, { once: true }));
  dialog.querySelector("button[value=cancel]")!.addEventListener("click", () => dialog.close(), { signal });
  return { signal, closed };
}

export async function pickVaultFiles(choices: VaultChoices, existing?: Set<string>): Promise<string[]> {
  const dialog = node<HTMLDialogElement>("vault-picker");
  const { signal, closed } = modal(dialog);
  const photosOnly = !existing;
  const search = dialog.querySelector("input")!;
  const submit = dialog.querySelector<HTMLButtonElement>("button[type=submit]")!;
  const items = node("picker-items");
  const empty = node("picker-empty");
  const error = dialog.querySelector<HTMLElement>("[role=alert]")!;
  node("picker-title").textContent = photosOnly ? "Choose a photo" : "Add from vault";
  const jobs: Thumbnail[] = [];
  const selected = new Set<string>();
  let result: string[] = [];
  let checking = false;
  function update() {
    submit.disabled = checking || !selected.size;
    submit.textContent = checking ? "Checking…" : photosOnly ? "Choose photo" : "Add selected (" + selected.size + ")";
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
      error.textContent = "";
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
  dialog.addEventListener("submit", async event => {
    event.preventDefault();
    if (checking || !selected.size) return;
    const ids = [...selected];
    if (photosOnly) {
      checking = true;
      update();
      items.inert = true;
      try {
        const photo = await loadMedia(ids[0], fileType(choices.get(ids[0])!.name).mime!, signal);
        photo.close();
      } catch {
        if (!signal.aborted) error.textContent = "This image couldn't be displayed. Choose another photo.";
        return;
      } finally {
        if (!signal.aborted) {
          checking = false;
          items.inert = false;
          update();
        }
      }
    }
    if (signal.aborted) return;
    result = ids;
    dialog.close();
  }, { signal });
  filter();
  update();
  dialog.showModal();
  items.scrollTop = 0;
  showThumbnails(jobs, signal);
  await closed;
  items.inert = false;
  items.replaceChildren();
  return result;
}

export async function editProfile(profile: ProfileInfo | null, choices: VaultChoices) {
  const dialog = node<HTMLDialogElement>("profile-editor");
  const { signal, closed } = modal(dialog);
  const fields = dialog.querySelector("fieldset")!;
  const input = node<HTMLInputElement>("profile-name");
  const error = dialog.querySelector<HTMLElement>("[role=alert]")!;
  node("editor-title").textContent = profile ? "Edit profile" : "New profile";
  input.value = profile?.name ?? "";
  let saved: string | undefined;
  const photos = {
    avatar: profile?.avatar_id ? hex(profile.avatar_id) : null,
    cover: profile?.cover_id ? hex(profile.cover_id) : null,
  };
  for (const slot of ["avatar", "cover"] as const) {
    const preview = node(slot + "-preview");
    const clear = node<HTMLButtonElement>("clear-" + slot);
    let current: AbortController | undefined;
    function setPhoto(id: string | null) {
      current?.abort();
      photos[slot] = id;
      preview.replaceChildren(icon(slot === "avatar" ? "profile" : "Images"));
      clear.hidden = !id;
      if (id) {
        current = new AbortController();
        void renderPhoto(preview, id, choices, current.signal);
      }
    }
    setPhoto(photos[slot]);
    node("choose-" + slot).addEventListener("click", async () => {
      const [id] = await pickVaultFiles(choices);
      if (id && !signal.aborted) setPhoto(id);
    }, { signal });
    clear.addEventListener("click", () => setPhoto(null), { signal });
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
