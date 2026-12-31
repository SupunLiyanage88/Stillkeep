import assert from "node:assert/strict";
import { test } from "node:test";
import { isProfilePhoto, profileInitials, matchesProfileTab } from "../src/profiles.ts";
import { folderScope, panCrop, centeredCrop, cropStyle } from "../src/profiles.ts";

test("choosing a folder includes descendants but excludes same-name siblings", () => {
  const folders = [
    { id: "a", parentId: null, name: "Travel" },
    { id: "b", parentId: "a", name: "Photos" },
    { id: "c", parentId: "b", name: "May" },
    { id: "d", parentId: null, name: "Photos" },
  ];
  assert.deepEqual([...folderScope(folders, "b")], ["b", "c"]);
  assert.deepEqual([...folderScope(folders, "c")], ["c"]);
});

test("photo panning clamps to the actual overflow and handles both frame shapes", () => {
  const center = centeredCrop();
  assert.deepEqual(panCrop(center, 2, 200, 200, 100, 40), { ...center, x: 0 });
  assert.deepEqual(panCrop(center, 2, 400, 100, 40, -200), { ...center, y: 1 });
  assert.deepEqual(panCrop({ ...center, zoom: 2 }, 1, 200, 200, 50, -50),
    { ...center, zoom: 2, x: .25, y: .75 });
  const fit = { ...center, fit: true };
  assert.deepEqual(panCrop(fit, 1, 200, 200, 20, 20), fit);
  assert.equal(cropStyle(fit, false, 1).objectFit, "contain");
  assert.equal(cropStyle(center, true, 2).objectFit, "cover");
  assert.equal(cropStyle({ ...center, zoom: 3, x: 1 }, false, 1).left, "-200%");
});

test("profile tabs partition mixed content", () => {
  const names = ["a.pdf", "b.zip", "c.mp3", "README", "x.jpg", "y.mp4"];
  const inTab = tab => names.filter(n => matchesProfileTab(n, tab));
  assert.deepEqual(inTab("All"), names);
  assert.deepEqual(inTab("Files"), ["a.pdf", "b.zip", "c.mp3", "README"]);
  assert.deepEqual(inTab("Images"), ["x.jpg"]);
  assert.deepEqual(inTab("Videos"), ["y.mp4"]);
  assert.deepEqual(inTab("Links"), []);
});

test("a link with a file-like display name is only in All and Links", () => {
  for (const tab of ["All", "Links", "Images", "Videos", "Files"]) {
    assert.equal(matchesProfileTab("holiday.jpg", tab, true), tab === "All" || tab === "Links");
  }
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
