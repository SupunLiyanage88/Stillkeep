import assert from "node:assert/strict";
import { test } from "node:test";
import { mockIPC, clearMocks } from "@tauri-apps/api/mocks";
import { emit, TauriEvent } from "@tauri-apps/api/event";
import { installDragDrop } from "../src/drag-drop.ts";

test("dragging over Profiles cancels the folder hint and never imports into the current folder", async t => {
  const classes = new Set();
  const imports = [];
  const workspace = {
    classList: { add: name => classes.add(name), remove: name => classes.delete(name) },
    addEventListener() {},
  };
  const sidebarChild = { closest: selector => selector === "[data-no-import]" ? {} : null };
  globalThis.window = { crypto: globalThis.crypto, devicePixelRatio: 2 };
  globalThis.isTauri = true;
  globalThis.document = {
    body: { append() {} },
    createElement: () => ({}),
    elementFromPoint: x => x < 100 ? sidebarChild : workspace,
  };
  workspace.closest = () => null;
  mockIPC(() => {}, { shouldMockEvents: true });
  t.after(() => {
    clearMocks();
    delete globalThis.document;
    delete globalThis.window;
    delete globalThis.isTauri;
  });
  installDragDrop(workspace, {
    available: () => true,
    current: () => ({ id: null, name: "My vault" }),
    importDrop: (id, folder) => imports.push([id, folder]),
    notify: assert.fail,
  });
  const hover = x => emit(TauriEvent.DRAG_OVER, { position: { x, y: 100 } });
  await hover(600);
  assert.ok(classes.has("receiving"));
  await hover(150);
  assert.ok(!classes.has("receiving"));
  await emit("vault-drop", [1, 150, 100]);
  await emit("vault-drop", [2, 600, 100]);
  assert.deepEqual(imports, [[2, null]]);
});
