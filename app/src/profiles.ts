import { fileType } from "./file-types.ts";

export interface ProfileInfo {
  id: number[];
  name: string;
  avatar_id: number[] | null;
  cover_id: number[] | null;
  file_ids: number[][];
}

export type ProfileView = { kind: "profiles" } | { kind: "profile"; idHex: string } | null;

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
