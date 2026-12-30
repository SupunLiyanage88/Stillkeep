import assert from "node:assert/strict";
import { test } from "node:test";
import { PhotoView } from "../src/photo-view.ts";

test("fit recalculates for portrait rotation and viewport resize", () => {
  const view = new PhotoView(1600, 800);
  view.resize(800, 600);
  assert.equal(view.scale, 0.5);
  view.rotate(-1);
  assert.equal(view.scale, 0.375);
  view.resize(1200, 1200);
  assert.equal(view.scale, 0.75);
  view.zoom(1);
  view.resize(800, 600);
  assert.equal(view.scale, 1);
  assert.equal(view.fitting, false);
});

test("zoom at the pointer preserves the pixel under it, even after panning", () => {
  const view = new PhotoView(2000, 1600);
  view.resize(1000, 800);
  view.zoom(1, 250, -100);
  assert.deepEqual([view.x, view.y], [-250, 100]);
  view.pan(30, -40);
  view.zoom(2, 250, -100);
  assert.deepEqual([view.x, view.y], [-190, 20]);
  view.fit();
  assert.deepEqual([view.scale, view.x, view.y], [0.5, 0, 0]);
});

test("pan stops at the image edges and follows rotation", () => {
  const view = new PhotoView(1200, 800);
  view.resize(800, 600);
  view.zoom(1);
  view.pan(800, -500);
  assert.deepEqual([view.x, view.y], [200, -100]);
  view.rotate(1);
  assert.deepEqual([view.angle, view.x, view.y], [90, 0, 200]);
  view.rotate(-1);
  assert.deepEqual([view.angle, view.x], [0, 200]);
  assert.ok(view.y === 0);
});

test("extreme aspect ratios can still fit, and zoom is bounded", () => {
  const view = new PhotoView(50000, 200);
  view.resize(500, 400);
  view.zoom(0);
  assert.equal(view.scale, 0.01);
  view.zoom(500);
  assert.equal(view.scale, view.maxScale);
  view.zoom(1);
  assert.equal(view.scale, 1);
});
