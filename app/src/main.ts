import { invoke, isTauri } from "@tauri-apps/api/core";
import { categories, fileType } from "./file-types";
import { loadMedia, showThumbnails, type Thumbnail } from "./media";
import { icon, type IconName } from "./icons";
import { installDragDrop } from "./drag-drop";
import { createPhotoViewer, type Photo } from "./photo-viewer";
import { importBatch } from "./import-progress";
import { editLink, linkCard, type VaultLink } from "./link-ui";
import { hex, matchesProfileTab, profileTabs, type ProfileInfo, type ProfileTab, type ProfileView } from "./profiles";
import { chooseProfileSource, editProfile, pickVaultFiles, profileCards, renderProfileHeader, type VaultChoices } from "./profile-ui";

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
  links: VaultLink[];
  folders: { id: number[]; parent_id: number[] | null; name: string }[];
  profiles: ProfileInfo[];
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
const accessStatus = element("access-status");
const vaultState = element("vault-state");
const lockButton = element<HTMLButtonElement>("lock");
const retry = element<HTMLButtonElement>("retry");
const access = element("access");
const accessForm = element<HTMLFormElement>("access-form");
const accessControls = element<HTMLFieldSetElement>("access-controls");
const submitLabel = element("submit-label");
const passphrase = element<HTMLInputElement>("passphrase");
const confirm = element<HTMLInputElement>("confirm");
const workspace = element("workspace");
const vaultControls = element<HTMLFieldSetElement>("vault-controls");
const files = element("files");
const empty = element("empty");
const filesTitle = element("files-title");
const folderPath = element("folder-path");
const folderList = element("folders");
const search = element<HTMLInputElement>("search");
const library = element("library");
const fileActions = element("file-actions");
const contentsPanel = element("contents");
const deleteFolderButton = element<HTMLButtonElement>("delete-folder");
const moveFolderButton = element<HTMLButtonElement>("move-folder");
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
const photoViewer = createPhotoViewer();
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
type Category = (typeof categories)[number] | "Links";
let categoryFilter: Category | null = null;
let profileView: ProfileView = null;
const newProfile = element<HTMLButtonElement>("new-profile");
const editProfileButton = element<HTMLButtonElement>("edit-profile");
const deleteProfileButton = element<HTMLButtonElement>("delete-profile");
const profileGrid = element("profile-cards");
const profileHeader = element("profile-header");
const addToProfile = element<HTMLButtonElement>("add-to-profile");
const tabGroup = element("profile-tabs");
const addLink = element<HTMLButtonElement>("add-link");
const linkList = element("link-list");
let profileTab: ProfileTab = "All";

for (const node of document.querySelectorAll<HTMLElement>("[data-icon]")) {
  node.prepend(icon(node.dataset.icon as IconName));
}

const appearance = element("appearance");
appearance.addEventListener("click", () => {
  const dark = document.documentElement.classList.toggle("dark");
  appearance.replaceChildren(icon(dark ? "sun" : "moon"));
  appearance.title = dark ? "Use light appearance" : "Use dark appearance";
  appearance.setAttribute("aria-label", appearance.title);
});

element("guide-open").addEventListener("click", () => element<HTMLDialogElement>("guide").showModal());

// Reset visibility with the form so the next session always starts masked.
for (const input of document.querySelectorAll<HTMLInputElement>('input[type="password"]')) {
  input.spellcheck = false;
  input.autocapitalize = "off";
  input.setAttribute("autocorrect", "off");
  const field = document.createElement("div");
  field.className = "secret";
  const toggle = document.createElement("button");
  toggle.type = "button";
  const setVisible = (visible: boolean) => {
    input.type = visible ? "text" : "password";
    toggle.title = visible ? "Hide passphrase" : "Show passphrase";
    toggle.setAttribute("aria-label", toggle.title);
    toggle.replaceChildren(icon(visible ? "hidden" : "eye"));
  };
  input.before(field);
  field.append(icon("key"), input, toggle);
  toggle.addEventListener("click", () => setVisible(input.type === "password"));
  input.form?.addEventListener("reset", () => setVisible(false));
  setVisible(false);
}

for (const view of ["grid", "list"]) {
  element(view).addEventListener("click", () => {
    contentsPanel.classList.toggle("list", view === "list");
    element("grid").setAttribute("aria-pressed", String(view === "grid"));
    element("list").setAttribute("aria-pressed", String(view === "list"));
    fileActions.hidePopover();
  });
}

function clearLibrary() {
  resetDrag();
  resetProfileView();
  for (const id of ["profile-crop", "vault-picker", "profile-editor", "profile-source", "link-editor"]) {
    const dialog = element<HTMLDialogElement>(id);
    if (dialog.open) dialog.close();
  }
  thumbnails?.abort();
  thumbnails = undefined;
  fileActions.hidePopover();
  fileActions.replaceChildren();
  search.value = "";
  categoryFilter = null;
  library.replaceChildren();
  element("storage-size").textContent = "";
  filesTitle.textContent = "My vault";
  files.replaceChildren();
  folderList.replaceChildren();
  folderPath.replaceChildren();
  deleteFolderButton.hidden = true;
  deleteFolderButton.onclick = null;
  moveFolderButton.onclick = null;
  moveFolderButton.hidden = true;
  currentFolder = null;
}

let messageTimer: number | undefined;
function showMessage(message: string) {
  window.clearTimeout(messageTimer);
  status.removeAttribute("data-error");
  status.textContent = message;
  messageTimer = window.setTimeout(() => { status.textContent = ""; }, 5500);
}

element("dismiss").addEventListener("click", () => {
  status.textContent = "";
  filesTitle.focus();
});

function setBusy(value: boolean) {
  busy = value;
  for (const control of [accessControls, vaultControls, profileControls, retry, profileOpen, lockButton]) {
    control.disabled = value;
  }
}

async function run(action: () => Promise<void>, progress: string, output: HTMLElement = status): Promise<boolean> {
  if (busy) return false;
  setBusy(true);
  window.clearTimeout(messageTimer);
  output.removeAttribute("data-error");
  if (output !== status) status.textContent = "";
  output.setAttribute("data-loading", "");
  output.textContent = progress;
  try {
    await action();
    if (output.textContent === progress) output.textContent = "";
    return true;
  } catch (error) {
    output.setAttribute("data-error", "");
    const details = error as { kind?: string; message?: string } | null;
    output.textContent = details?.kind === "cancelled"
      ? ""
      : details?.message ?? (typeof error === "string" ? error : "The vault operation failed.");
    return false;
  } finally {
    output.removeAttribute("data-loading");
    setBusy(false);
  }
}

function resetProfile() {
  changePassphraseForm.reset();
  profileStatus.textContent = "";
}

function showAccess(exists: boolean) {
  creating = !exists;
  profileOpen.hidden = true;
  lockButton.hidden = true;
  vaultState.hidden = false;
  if (profile.open) profile.close();
  resetProfile();
  workspace.hidden = true;
  clearLibrary();
  if (preview.open) preview.close();
  photoViewer.close();
  clearPreview();
  accessForm.reset();
  accessForm.hidden = false;
  access.hidden = false;
  element("access-title").textContent = creating ? "Create your vault" : "Unlock your vault";
  element("setup-help").textContent = creating
    ? "Choose a passphrase and keep it safe. If you lose it, you’ll lose access to your files."
    : "Enter your passphrase to access your files.";
  element("confirmation").hidden = !creating;
  confirm.disabled = !creating;
  confirm.required = creating;
  passphrase.autocomplete = creating ? "new-password" : "current-password";
  submitLabel.textContent = creating ? "Create vault" : "Unlock vault";
  vaultState.replaceChildren(icon(creating ? "shield" : "lock"), creating ? "Setup" : "Locked");
}

function showWorkspace() {
  access.hidden = true;
  workspace.hidden = false;
  profileOpen.hidden = false;
  lockButton.hidden = false;
  vaultState.hidden = true;
  accessStatus.textContent = "";
}

async function connect() {
  if (!isTauri()) {
    status.removeAttribute("data-loading");
    status.textContent = "";
    vaultState.replaceChildren(icon("device"), "Desktop app");
    access.hidden = false;
    element("guide-open").hidden = false;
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

function fileButton(label: string, symbol: IconName, file: VaultFile, action: () => void) {
  const button = document.createElement("button");
  button.type = "button";
  button.append(icon(symbol), label);
  button.setAttribute("aria-label", label + ": " + file.name);
  button.addEventListener("click", () => {
    fileActions.hidePopover();
    action();
  });
  return button;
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

async function navigate(folderId: string | null, category: Category | null = null) {
  const opened = await run(() => loadFiles(folderId, category), category === "Links" ? "Opening links…" : "Opening folder…");
  if (opened) filesTitle.focus();
}

function folderButton(name: string, id: string | null) {
  const button = document.createElement("button");
  button.type = "button";
  button.textContent = name;
  button.dataset.destination = id ?? "";
  button.dataset.destinationName = name;
  button.addEventListener("click", () => void navigate(id));
  return button;
}

function renderFolders(folders: Map<string, Folder>, selected: Folder | undefined) {
  filesTitle.textContent = categoryFilter ?? selected?.name ?? "My vault";
  newFolderButton.hidden = !!categoryFilter;
  importButton.title = categoryFilter ? "Import files into My vault" : "Import files or drop files and folders here";
  search.placeholder = categoryFilter ? "Search files" : "Search folder";
  search.setAttribute("aria-label", categoryFilter ? "Search " + categoryFilter.toLowerCase() : "Search this folder");
  const path = [{ id: null, name: "Vault" }, ...ancestors(selected, folders)];
  folderPath.replaceChildren(...(selected ? path : []).map(({ id, name }) => {
    if (id !== currentFolder) return folderButton(name, id);
    const current = document.createElement("span");
    current.setAttribute("aria-current", "page");
    current.textContent = name;
    return current;
  }));
  const children = Array.from(folders.values()).filter((folder) => !categoryFilter && folder.parentId === currentFolder);
  children.sort((a, b) => a.name.localeCompare(b.name));
  folderList.replaceChildren(...children.map((folder) => {
    const item = document.createElement("li");
    const button = folderButton(folder.name, folder.id);
    button.dataset.kind = "folder";
    button.dataset.item = folder.id;
    button.dataset.parent = currentFolder ?? "";
    button.prepend(icon("folder"));
    item.dataset.name = folder.name;
    item.append(button);
    return item;
  }));
  deleteFolderButton.hidden = !selected;
  moveFolderButton.hidden = !selected;
  moveFolderButton.onclick = selected
    ? () => void chooseMove("folder", selected.id, selected.name, folders, selected.parentId, moveFolderButton)
    : null;
  deleteFolderButton.onclick = selected
    ? () => void deleteItem("folder", selected.id, selected.name, deleteFolderButton, selected.parentId)
    : null;
}

function formatSize(bytes: number) {
  const units = ["bytes", "KB", "MB", "GB", "TB"];
  const unit = Math.min(units.length - 1, Math.floor(Math.log10(Math.max(1, bytes)) / 3));
  return (bytes / 1000 ** unit).toLocaleString(undefined, { maximumFractionDigits: 1 }) + " " + units[unit];
}

function renderLibrary(listing: VaultList) {
  const counts = new Map<Category, number>();
  counts.set("Links", listing.links.length);
  let bytes = 0;
  for (const file of listing.files) {
    bytes += file.stored_size;
    const { category } = fileType(file.name);
    counts.set(category, (counts.get(category) ?? 0) + 1);
  }
  element("storage-size").textContent = formatSize(bytes) + " in vault";
  library.replaceChildren();
  for (const category of [null, "Links", ...categories] as const) {
    const button = document.createElement("button");
    const count = document.createElement("small");
    button.type = "button";
    count.textContent = numberFormat.format(category ? counts.get(category) ?? 0 : listing.files.length);
    button.append(icon(category ?? "vault"), category ?? "My vault", count);
    if (category === "Links") button.dataset.noImport = "";
    if (!category) {
      button.dataset.destination = "";
      button.dataset.destinationName = "My vault";
    }
    if (!profileView && category === categoryFilter) button.setAttribute("aria-current", "page");
    button.addEventListener("click", () => void navigate(null, category));
    library.append(button);
    if (!category) {
      const profiles = document.createElement("button");
      profiles.type = "button";
      profiles.dataset.noImport = "";
      const total = document.createElement("small");
      total.textContent = numberFormat.format(listing.profiles.length);
      profiles.append(icon("profile"), "Profiles", total);
      if (profileView) profiles.setAttribute("aria-current", "page");
      profiles.onclick = () => void navigateProfiles();
      library.append(profiles);
    }
  }
}

function filterContents() {
  const query = search.value.trim().toLocaleLowerCase();
  const onlyLinks = categoryFilter === "Links" || profileTab === "Links";
  addLink.classList.toggle("primary", onlyLinks);
  addToProfile.hidden = profileView?.kind !== "profile" || onlyLinks;
  let matches = 0;
  for (const item of contentsPanel.querySelectorAll<HTMLElement>("[data-name]")) {
    const name = item.dataset.name ?? "";
    item.hidden = !name.toLocaleLowerCase().includes(query) || !matchesProfileTab(name, profileTab, item.dataset.kind === "link");
    if (!item.hidden) matches++;
  }
  empty.hidden = matches > 0;
  const overview = profileView?.kind === "profiles";
  const filtered = profileTab !== "All" && (files.childElementCount > 0 || linkList.childElementCount > 0);
  element("empty-title").textContent = query ? "No results" : overview ? "No profiles yet"
    : onlyLinks ? "No links yet"
    : filtered ? "No items in this tab"
    : profileView ? "This profile is empty" : categoryFilter ? "No files in this category"
    : currentFolder ? "This folder is empty" : "Your vault is empty";
  element("empty-detail").textContent = query ? "Try a different name."
    : overview ? "Choose New profile to create your first profile."
    : onlyLinks ? "Choose Add link to save a URL and display name."
    : profileView && profileTab === "All" ? "Add a link or choose items from your vault."
    : profileView ? "Choose Add from vault to add items."
    : "Drop files or folders here, or choose Import. Originals stay where they are.";
  contentsPanel.scrollTop = 0;
}

search.addEventListener("input", filterContents);

function openActions(opener: HTMLButtonElement, actions: HTMLButtonElement[]) {
  fileActions.setAttribute("aria-label", opener.title);
  fileActions.replaceChildren(...actions);
  fileActions.showPopover({ source: opener });
  const anchor = opener.getBoundingClientRect();
  const { width, height } = fileActions.getBoundingClientRect();
  fileActions.style.left = Math.max(8, anchor.right - width) + "px";
  const top = anchor.bottom + height + 12 < window.innerHeight ? anchor.bottom + 4 : anchor.top - height - 4;
  fileActions.style.top = Math.max(8, top) + "px";
  actions[0].focus();
}

contentsPanel.addEventListener("scroll", () => fileActions.hidePopover());
window.addEventListener("resize", () => fileActions.hidePopover());

async function navigateProfiles(idHex?: string) {
  const view: ProfileView = idHex ? { kind: "profile", idHex } : { kind: "profiles" };
  const opened = await run(() => loadFiles(null, null, view), "Opening profiles…");
  if (opened) filesTitle.focus();
}

function resetProfileView() {
  addLink.hidden = true;
  addLink.onclick = null;
  linkList.replaceChildren();
  profileView = null;
  profileTab = "All";
  addToProfile.hidden = tabGroup.hidden = true;
  addToProfile.onclick = null;
  tabGroup.replaceChildren();
  profileGrid.hidden = profileHeader.hidden = newProfile.hidden = true;
  newProfile.onclick = editProfileButton.onclick = deleteProfileButton.onclick = null;
  profileGrid.replaceChildren();
  element("profile-art").replaceChildren();
  element("profile-identity").replaceChildren();
  element("import-actions").hidden = false;
  folderPath.setAttribute("aria-label", "Current folder");
}

async function deleteProfile(info: ProfileInfo) {
  element("delete-title").textContent = "Delete this profile?";
  element("delete-submit").textContent = "Delete profile";
  const description = element("delete-description");
  description.textContent = "All files and links will stay in your vault.";
  const accepted = await dialogAccepted(deleteConfirm);
  description.textContent = "";
  if (!accepted) return;
  const deleted = await run(async () => {
    await invoke("vault_delete_profile", { idHex: hex(info.id) });
    await loadFiles(null, null, { kind: "profiles" });
    showMessage("Profile deleted. Your files are still in the vault.");
  }, "Deleting profile…");
  (deleted ? filesTitle : deleteProfileButton).focus();
}

async function changeProfileItems(idHex: string, fileIdsHex: string[], add: boolean) {
  const updated = await run(async () => {
    await invoke("vault_set_profile_items", { idHex, fileIdsHex, add });
    await loadFiles(null, null, { kind: "profile", idHex });
    showMessage(add ? "Added to profile." : "Removed from profile. The file is still in your vault.");
  }, "Updating profile…");
  if (updated) addToProfile.focus();
}

function showProfiles(listing: VaultList, folders: Map<string, Folder>, selected: ProfileInfo | undefined, jobs: Thumbnail[], signal: AbortSignal) {
  const choices: VaultChoices = new Map();
  const paths = new Map<string, string>();
  for (const file of listing.files) {
    const parent = file.folder_id && hex(file.folder_id);
    if (parent && !paths.has(parent)) {
      paths.set(parent, ancestors(folders.get(parent), folders).map(folder => folder.name).join(" / "));
    }
    choices.set(hex(file.id), { name: file.name, parent, path: parent ? paths.get(parent)! : "My vault" });
  }
  const openEditor = async () => {
    const source = selected ? null : await chooseProfileSource(folders, folder =>
      ancestors(folder, folders).map(entry => entry.name).join(" / "));
    if (source === undefined || signal.aborted) return;
    const id = await editProfile(selected ?? null, choices, source);
    if (id && !signal.aborted) await navigateProfiles(id);
  };
  element("import-actions").hidden = newFolderButton.hidden = true;
  deleteFolderButton.hidden = moveFolderButton.hidden = true;
  deleteFolderButton.onclick = moveFolderButton.onclick = null;
  folderList.replaceChildren();
  folderPath.replaceChildren();
  folderPath.setAttribute("aria-label", "Current profile");
  filesTitle.textContent = selected ? "Profile" : "All profiles";
  search.placeholder = selected ? "Search this profile" : "Search profiles";
  search.setAttribute("aria-label", search.placeholder);
  if (!selected) {
    newProfile.hidden = profileGrid.hidden = false;
    newProfile.onclick = openEditor;
    profileGrid.replaceChildren(...profileCards(listing.profiles, choices, jobs, navigateProfiles));
    return;
  }
  const back = document.createElement("button");
  back.type = "button";
  back.textContent = "Profiles";
  back.onclick = () => void navigateProfiles();
  const current = document.createElement("span");
  current.textContent = selected.name;
  current.setAttribute("aria-current", "page");
  folderPath.append(back, current);
  profileHeader.hidden = false;
  renderProfileHeader(selected, choices, signal);
  addToProfile.hidden = tabGroup.hidden = false;
  addToProfile.disabled = !choices.size;
  addToProfile.onclick = async () => {
    const ids = await pickVaultFiles(choices, new Set(selected.file_ids.map(hex)));
    if (ids.length && !signal.aborted) await changeProfileItems(hex(selected.id), ids, true);
  };
  for (const tab of profileTabs) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = tab;
    button.setAttribute("aria-pressed", String(profileTab === tab));
    button.onclick = () => {
      profileTab = tab;
      for (const item of tabGroup.children) item.setAttribute("aria-pressed", String(item === button));
      filterContents();
    };
    tabGroup.append(button);
  }
  editProfileButton.onclick = openEditor;
  deleteProfileButton.onclick = () => void deleteProfile(selected);
}

function showLinks(listing: VaultList, active: ProfileInfo | undefined, signal: AbortSignal) {
  const members = active && new Set(active.link_ids.map(hex));
  const view = profileView;
  const category = categoryFilter;
  if (!active) {
    element("import-actions").hidden = true;
    search.placeholder = "Search links";
    search.setAttribute("aria-label", search.placeholder);
  }
  addLink.hidden = false;
  async function edit(link?: VaultLink) {
    const saved = await editLink(listing.profiles, active, link);
    if (!saved || signal.aborted) return;
    if (!link) {
      search.value = "";
      if (active && profileTab !== "All") profileTab = "Links";
    }
    const refreshed = await run(async () => {
      await loadFiles(null, category, view);
      showMessage("Link saved.");
    }, "Refreshing links…");
    if (refreshed) addLink.focus();
  }
  async function remove(link: VaultLink) {
    element("delete-title").textContent = "Delete link?";
    element("delete-submit").textContent = "Delete link";
    const description = element("delete-description");
    description.textContent = "“" + link.name + "” will be removed from Links and every profile.";
    const accepted = await dialogAccepted(deleteConfirm);
    description.textContent = "";
    if (!accepted || signal.aborted) return;
    await run(async () => {
      await invoke("vault_delete_link", { idHex: hex(link.id) });
      await loadFiles(null, "Links");
      showMessage("Link deleted.");
    }, "Deleting link…");
    addLink.focus();
  }
  addLink.onclick = () => void edit();
  for (const link of listing.links) {
    if (members && !members.has(hex(link.id))) continue;
    linkList.append(linkCard(link, showMessage, () => void edit(link), active ? undefined : () => void remove(link)));
  }
}

async function loadFiles(folderId = currentFolder, category: Category | null = categoryFilter, view: ProfileView = null) {
  const listing = await invoke<VaultList>("vault_list");
  const sameProfile = view?.kind === "profile" && profileView?.kind === "profile" && view.idHex === profileView.idHex;
  const sameLinks = category === "Links" && categoryFilter === "Links";
  const tab = profileTab;
  thumbnails?.abort();
  thumbnails = new AbortController();
  resetProfileView();
  const active = view?.kind === "profile" ? listing.profiles.find(p => hex(p.id) === view.idHex) : undefined;
  profileView = view?.kind === "profile" && !active ? { kind: "profiles" } : view;
  if (active && sameProfile) profileTab = tab;
  else if (!sameLinks) search.value = "";
  const folders = new Map<string, Folder>();
  for (const folder of listing.folders) {
    const id = hex(folder.id);
    folders.set(id, { id, parentId: folder.parent_id ? hex(folder.parent_id) : null, name: folder.name });
  }
  const selected = folderId ? folders.get(folderId) : undefined;
  currentFolder = selected?.id ?? null;
  categoryFilter = category;
  renderLibrary(listing);
  const cards = document.createDocumentFragment();
  const jobs: Thumbnail[] = [];
  if (profileView) showProfiles(listing, folders, active, jobs, thumbnails.signal);
  else renderFolders(folders, selected);
  if (active || category === "Links") showLinks(listing, active, thumbnails.signal);
  const gallery: (Photo & { card: HTMLElement })[] = [];
  const members = new Set(active?.file_ids.map(hex));
  const contents = listing.files.filter(file => {
    if (profileView) return !!active && members.has(hex(file.id));
    if (categoryFilter) return fileType(file.name).category === categoryFilter;
    return (file.folder_id ? hex(file.folder_id) : null) === currentFolder;
  });
  for (const file of contents) {
    const type = fileType(file.name);
    const card = document.createElement("li");
    const thumbnail = document.createElement("div");
    const placeholder = document.createElement("span");
    const details = document.createElement("div");
    const name = document.createElement("strong");
    const size = document.createElement("small");
    const view = document.createElement("button");
    const more = document.createElement("button");
    card.dataset.name = file.name;
    card.dataset.category = type.category;
    thumbnail.className = "thumbnail";
    thumbnail.setAttribute("aria-hidden", "true");
    const dot = file.name.lastIndexOf(".");
    const extension = dot > 0 ? file.name.slice(dot + 1) : "";
    placeholder.textContent = /^[a-z0-9]{1,5}$/i.test(extension) ? extension.toUpperCase() : "File";
    thumbnail.append(icon(type.category), placeholder);
    name.textContent = file.name;
    const parent = file.folder_id ? hex(file.folder_id) : null;
    const location = (categoryFilter || active) && parent ? folders.get(parent)?.name : null;
    size.textContent = formatSize(file.stored_size) + (location ? " · " + location : "");
    size.title = numberFormat.format(file.stored_size) + " bytes";
    const idHex = hex(file.id);
    if (type.mime) jobs.push({ target: thumbnail, idHex, mime: type.mime });
    const photo = type.mime?.startsWith("image/")
      ? { idHex, mime: type.mime, name: file.name, size: formatSize(file.stored_size), card }
      : undefined;
    if (photo) gallery.push(photo);
    const open = (opener: HTMLButtonElement) => {
      if (photo) {
        opener.focus();
        photoViewer.open(gallery.filter((item) => !item.card.hidden), photo);
      } else {
        void openPreview(file, type, idHex, opener);
      }
    };
    view.type = more.type = "button";
    view.className = "file";
    view.dataset.kind = "file";
    view.dataset.item = idHex;
    view.dataset.parent = parent ?? "";
    view.title = file.name;
    view.setAttribute("aria-label", "Preview: " + file.name);
    view.onclick = () => open(view);
    more.className = "more round";
    more.title = "File actions";
    more.setAttribute("aria-label", "Actions: " + file.name);
    more.append(icon("more"));
    more.onclick = () => {
      const actions = [
        fileButton("Preview", "eye", file, () => open(more)),
        fileButton("Save a copy", "save", file, () => void saveCopy(idHex, more)),
      ];
      if (active) {
        actions.push(fileButton("Remove from profile", "minus", file, () => void changeProfileItems(hex(active.id), [idHex], false)));
        openActions(more, actions);
        return;
      }
      if (folders.size) actions.push(fileButton("Move", "folder", file, () => void chooseMove("file", idHex, file.name, folders, parent, more)));
      const remove = fileButton("Delete", "trash", file, () => void deleteItem("file", idHex, file.name, more));
      remove.classList.add("danger");
      openActions(more, [...actions, remove]);
    };
    details.append(name, size);
    view.append(thumbnail, details);
    card.append(view, more);
    cards.append(card);
  }
  files.replaceChildren(cards);
  filterContents();
  showThumbnails(jobs, thumbnails.signal);
}

function clearPreview() {
  releasePreview?.();
  releasePreview = undefined;
  previewName.textContent = "";
  previewText.textContent = "";
  previewMedia.replaceChildren();
}

async function openPreview(file: VaultFile, type: ReturnType<typeof fileType>, idHex: string, opener: HTMLButtonElement) {
  const loaded = await run(async () => {
    clearPreview();
    previewText.hidden = Boolean(type.mime);
    if (type.mime) {
      const media = await loadMedia(idHex, type.mime, undefined, previewMedia);
      releasePreview = media.close;
      if (media.element instanceof HTMLVideoElement) {
        media.element.controls = true;
        media.element.setAttribute("aria-label", file.name);
        media.element.addEventListener("error", () => {
          if (releasePreview !== media.close) return;
          previewText.hidden = false;
          previewText.textContent = "Playback failed. The video may be damaged or use an unsupported codec.";
        });
      }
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
    showMessage("Copy saved.");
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
    showMessage("Folder created.");
  }, "Creating folder…");
  newFolderButton.focus();
});

async function chooseMove(kind: "file" | "folder", idHex: string, name: string, folders: Map<string, Folder>, parent: string | null, opener: HTMLButtonElement) {
  const options = Array.from(folders.values())
    .filter((folder) => folder.id !== parent)
    .filter((folder) => kind === "file" || !ancestors(folder, folders).some((entry) => entry.id === idHex))
    .map((folder) => new Option(
      ["Vault", ...ancestors(folder, folders).map((entry) => entry.name)].join(" / "),
      folder.id,
    ));
  options.sort((a, b) => a.text.localeCompare(b.text));
  if (parent) options.unshift(new Option("Vault", ""));
  if (!options.length) {
    showMessage("Create another folder first to move this folder.");
    return;
  }
  const heading = element("move-file-title").lastChild!;
  heading.textContent = "Move “" + name + "”";
  fileMove.querySelector(".primary")!.textContent = "Move " + kind;
  moveDestination.replaceChildren(...options);
  const accepted = await dialogAccepted(fileMove);
  heading.textContent = "Move " + kind;
  const folderIdHex = moveDestination.value || null;
  moveDestination.replaceChildren();
  if (!accepted) return;
  await moveItem(kind, idHex, folderIdHex, name, opener);
}

async function moveItem(kind: "file" | "folder", idHex: string, folderIdHex: string | null, name: string, opener: HTMLElement = filesTitle) {
  const moved = await run(async () => {
    await invoke(kind === "file" ? "vault_move_file" : "vault_move_folder", { idHex, folderIdHex });
    await loadFiles();
    showMessage("Moved “" + name + "”.");
  }, "Moving “" + name + "”…");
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
    showMessage(kind === "file" ? "File deleted." : "Folder deleted.");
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
    showMessage("Passphrase changed. Use the new passphrase next time you unlock.");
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
  }, creating ? "Creating vault…" : "Unlocking vault…", accessStatus);
  if (opened) importButton.focus();
  else if (!access.hidden) passphrase.focus();
  else {
    status.textContent = accessStatus.textContent;
    accessStatus.textContent = "";
    retry.hidden = false;
    retry.focus();
  }
});

async function importItems(folderIdHex: string | null, pickFolder = false, dropId?: number) {
  await run(async () => {
    const summary = await importBatch({ folderIdHex, pickFolder, dropId }, formatSize);
    if (!summary) {
      showMessage("Import canceled. No items were added.");
      return;
    }
    try {
      await loadFiles(folderIdHex, null);
    } catch {
      throw new Error("Import saved. Reopen the folder to refresh its contents.");
    }
    const counts = [];
    if (summary.files) counts.push(summary.files + (summary.files === 1 ? " file" : " files"));
    if (summary.folders) counts.push(summary.folders + (summary.folders === 1 ? " folder" : " folders"));
    const result = counts.length ? "Imported " + counts.join(" and ") + "." : "Nothing imported.";
    showMessage(result + (summary.skipped ? " Skipped " + summary.skipped + " links or unsupported items." : " Originals stayed in place."));
  }, "Importing…");
  importButton.focus();
}

importButton.addEventListener("click", () => void importItems(currentFolder));
const importOptions = element<HTMLButtonElement>("import-options");
importOptions.addEventListener("click", () => {
  const actions = ["Import files", "Import folder"].map((label, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.append(icon(index ? "folder" : "Documents"), label);
    button.onclick = () => {
      fileActions.hidePopover();
      void importItems(currentFolder, index === 1);
    };
    return button;
  });
  openActions(importOptions, actions);
});

lockButton.addEventListener("click", async () => {
  const locked = await run(async () => {
    thumbnails?.abort();
    await invoke("vault_lock");
    retry.hidden = true;
    showAccess(true);
  }, "Locking vault…");
  (locked ? passphrase : element("lock")).focus();
});

const resetDrag = installDragDrop(workspace, {
  available: () => !profileView && categoryFilter !== "Links" && !busy && !workspace.hidden && !document.querySelector("dialog[open]"),
  current: () => ({ id: currentFolder, name: currentFolder ? filesTitle.textContent! : "My vault" }),
  importDrop: (id, folder) => {
    fileActions.hidePopover();
    void importItems(folder, false, id);
  },
  move: (kind, id, folder, name) => void moveItem(kind, id, folder, name),
  notify: showMessage,
});

void connect();
