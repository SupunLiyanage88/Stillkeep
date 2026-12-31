import assert from "node:assert/strict";
import { test } from "node:test";
import { isProfilePhoto, profileInitials } from "../src/profiles.ts";

test("profile photos require previewable images", () => {
  assert.equal(isProfilePhoto("a.JPG"), true);
  for (const name of ["clip.mp4", "notes.pdf", "drawing.svg", "image"]) {
    assert.equal(isProfilePhoto(name), false);
  }
});

test("profile placeholders use the first and last initials", () => {
  assert.equal(profileInitials("Alex"), "A");
  assert.equal(profileInitials("sam de winter"), "SW");
  assert.equal(profileInitials("🐈 Cat"), "🐈C");
});
