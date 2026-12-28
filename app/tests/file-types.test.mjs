import assert from "node:assert/strict";
import { test } from "node:test";
import { fileType } from "../src/file-types.ts";

test("existing filenames get a category and a viewable media type when supported", () => {
  assert.deepEqual(fileType("photo.final.JPG"), { category: "Images", mime: "image/jpeg" });
  assert.deepEqual(fileType("clip.WEBM"), { category: "Videos", mime: "video/webm" });
  assert.deepEqual(fileType("clip.mp4"), { category: "Videos", mime: "video/mp4" });
  assert.deepEqual(fileType("graphic.svg"), { category: "Images", mime: undefined });
  assert.deepEqual(fileType("notes.txt"), { category: "Documents", mime: undefined });
  assert.deepEqual(fileType("files.tar.gz"), { category: "Archives", mime: undefined });
  assert.deepEqual(fileType("README"), { category: "Other", mime: undefined });
});
