import { invoke } from "@tauri-apps/api/core";
import { icon } from "./icons";
import { hex, type ProfileInfo } from "./profiles";

export interface VaultLink {
  id: number[];
  name: string;
  url: string;
}

export async function editLink(profiles: ProfileInfo[], active?: ProfileInfo, link?: VaultLink) {
  const dialog = document.querySelector<HTMLDialogElement>("#link-editor")!;
  const form = dialog.querySelector("form")!;
  const fields = form.querySelector("fieldset")!;
  const name = form.querySelector<HTMLInputElement>("#link-name")!;
  const url = form.querySelector<HTMLInputElement>("#link-url")!;
  const group = form.querySelector<HTMLFieldSetElement>("#link-profiles")!;
  const list = group.querySelector("div")!;
  const error = form.querySelector<HTMLElement>("[role=alert]")!;
  const idHex = link ? hex(link.id) : null;
  const controller = new AbortController();
  const { signal } = controller;
  let saved = false;

  form.querySelector("#link-title span")!.textContent = link ? "Edit link" : "Add link";
  name.value = link?.name ?? "";
  url.value = link?.url ?? "";
  group.hidden = profiles.length === 0;
  form.querySelector("#link-hint")!.textContent = link && profiles.length
    ? "Edits apply everywhere. Uncheck a profile to remove the link from it."
    : "Saved in Links on this device.";
  const ordered = [...profiles].sort((a, b) => a.name.localeCompare(b.name));
  for (const profile of ordered) {
    const label = document.createElement("label");
    const input = document.createElement("input");
    input.type = "checkbox";
    input.value = hex(profile.id);
    input.checked = link ? profile.link_ids.some(id => hex(id) === idHex) : profile === active;
    label.append(input, profile.name);
    list.append(label);
  }
  const closed = new Promise<void>(resolve => dialog.addEventListener("close", () => {
    controller.abort();
    form.reset();
    list.replaceChildren();
    error.textContent = "";
    resolve();
  }, { once: true }));
  form.querySelector("[value=cancel]")!.addEventListener("click", () => dialog.close(), { signal });
  dialog.addEventListener("cancel", event => {
    if (fields.disabled) event.preventDefault();
  }, { signal });
  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (fields.disabled) return;
    if (!name.value.trim()) {
      error.textContent = "Enter a display name.";
      name.focus();
      return;
    }
    if (!/^https?:\/\/[^/\s]/i.test(url.value.trim())) {
      error.textContent = "Enter a URL starting with https:// or http://.";
      url.focus();
      return;
    }
    const profileIdsHex = Array.from(list.querySelectorAll<HTMLInputElement>("input:checked"), item => item.value);
    fields.disabled = true;
    try {
      await invoke("vault_save_link", { idHex, name: name.value, url: url.value, profileIdsHex });
      saved = true;
      dialog.close();
    } catch (e) {
      error.textContent = (e as { message?: string })?.message ?? "Couldn't save this link.";
    } finally {
      fields.disabled = false;
    }
  }, { signal });
  dialog.showModal();
  list.scrollTop = 0;
  await closed;
  return saved;
}

export function linkCard(
  link: VaultLink,
  notify: (message: string) => void,
  edit: () => void,
  remove?: () => void,
) {
  const card = document.createElement("li");
  card.dataset.name = link.name + " " + link.url;
  card.dataset.kind = "link";
  const text = document.createElement("div");
  const name = document.createElement("strong");
  name.textContent = name.title = link.name;
  const address = document.createElement("span");
  address.textContent = address.title = link.url;
  address.dir = "ltr";
  text.append(name, address);

  const copy = document.createElement("button");
  copy.type = "button";
  copy.className = "copy-link";
  copy.append(icon("copy"), "Copy");
  copy.setAttribute("aria-label", "Copy URL for " + link.name);
  copy.onclick = async () => {
    try {
      await navigator.clipboard.writeText(link.url);
      if (card.isConnected) notify("Link copied.");
    } catch {
      if (!card.isConnected) return;
      const range = document.createRange();
      range.selectNodeContents(address);
      const selection = window.getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
      notify("Clipboard unavailable. Press Ctrl+C to copy the selected URL.");
    }
  };
  const actions = document.createElement("div");
  actions.className = "actions";
  actions.append(copy);
  function action(label: string, symbol: "edit" | "trash", handler: () => void) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = symbol === "trash" ? "round danger" : "round";
    button.title = label;
    button.setAttribute("aria-label", label + ": " + link.name);
    button.append(icon(symbol));
    button.onclick = handler;
    actions.append(button);
  }
  action("Edit link", "edit", edit);
  if (remove) action("Delete link", "trash", remove);
  card.append(icon("Links"), text, actions);
  return card;
}
