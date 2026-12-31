import assert from "node:assert/strict";
import { test } from "node:test";
import { isProfilePhoto, profileInitials, matchesProfileTab } from "../src/profiles.ts";

test("profile tabs partition mixed content", () => {
  const names = ["a.pdf", "b.zip", "c.mp3", "README", "x.jpg", "y.mp4"];
  const inTab = tab => names.filter(n => matchesProfileTab(n, tab));
  assert.deepEqual(inTab("All"), names);
  assert.deepEqual(inTab("Files"), ["a.pdf", "b.zip", "c.mp3", "README"]);
  assert.deepEqual(inTab("Images"), ["x.jpg"]);
  assert.deepEqual(inTab("Videos"), ["y.mp4"]);
});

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
