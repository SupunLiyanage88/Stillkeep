import { fileType } from "./file-types.ts";

export interface ProfileInfo {
  id: number[];
  name: string;
  avatar_id: number[] | null;
  cover_id: number[] | null;
  avatar_crop: PhotoCrop | null;
  cover_crop: PhotoCrop | null;
  file_ids: number[][];
  link_ids: number[][];
}

export interface ProfileFolder {
  id: string;
  name: string;
  parentId: string | null;
}

export function folderScope(folders: Iterable<ProfileFolder>, root: string) {
  const children = new Map<string, string[]>();
  for (const { id, parentId } of folders) {
    if (!parentId) continue;
    const list = children.get(parentId) ?? [];
    list.push(id);
    children.set(parentId, list);
  }
  const scope = new Set([root]);
  for (const id of scope) {
    for (const child of children.get(id) ?? []) scope.add(child);
  }
  return scope;
}

export interface PhotoCrop {
  x: number;
  y: number;
  zoom: number;
  fit: boolean;
}

export function centeredCrop(): PhotoCrop {
  return { x: .5, y: .5, zoom: 1, fit: false };
}

// Positions are fractions of the available overflow, independent of display size.
export function panCrop(crop: PhotoCrop, ratio: number, width: number, height: number, dx: number, dy: number): PhotoCrop {
  if (crop.fit) return crop;
  const scaledWidth = Math.max(width, height * ratio) * crop.zoom;
  const shift = (value: number, delta: number, overflow: number) =>
    overflow < .01 ? value : Math.min(1, Math.max(0, value - delta / overflow));
  return {
    ...crop,
    x: shift(crop.x, dx, scaledWidth - width),
    y: shift(crop.y, dy, scaledWidth / ratio - height),
  };
}

export function cropStyle(crop: PhotoCrop, round: boolean, ratio: number) {
  // A fitted rectangular photo must also clear the circular avatar's corners.
  const scale = crop.fit && round ? Math.max(1, ratio) / Math.hypot(1, ratio) : crop.zoom;
  return {
    width: scale * 100 + "%", height: scale * 100 + "%",
    left: (1 - scale) * crop.x * 100 + "%", top: (1 - scale) * crop.y * 100 + "%",
    objectPosition: crop.x * 100 + "% " + crop.y * 100 + "%",
    objectFit: crop.fit ? "contain" : "cover",
  };
}

export type ProfileView = { kind: "profiles" } | { kind: "profile"; idHex: string } | null;
export const profileTabs = ["All", "Images", "Videos", "Files", "Links"] as const;
export type ProfileTab = typeof profileTabs[number];

export function matchesProfileTab(name: string, tab: ProfileTab, isLink = false) {
  if (tab === "All") return true;
  if (tab === "Links" || isLink) return tab === "Links" && isLink;
  const { category } = fileType(name);
  return tab === "Files" ? category !== "Images" && category !== "Videos" : category === tab;
}

export function isProfilePhoto(name: string) {
  return fileType(name).mime?.startsWith("image/") === true;
}

export function profileInitials(name: string) {
  const words = name.trim().split(/\s+/);
  const initials = [words[0]];
  if (words.length > 1) initials.push(words[words.length - 1]);
  return initials.map(word => Array.from(word)[0]).join("").toLocaleUpperCase();
}

export function hex(id: number[]): string {
  return id.map((byte) => byte.toString(16).padStart(2, "0")).join("");
}
