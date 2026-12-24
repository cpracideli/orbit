import assert from "node:assert/strict";
import test from "node:test";

import { announcedSize, gridFor, nextFit, sameSize } from "../fit.js";

test("the grid follows the screen and stays within the protocol limits", () => {
  assert.deepEqual(gridFor({ width: 358, height: 610, cellWidth: 7.5, cellHeight: 20 }), { cols: 47, rows: 30 });
  assert.deepEqual(gridFor({ width: 60, height: 40, cellWidth: 12, cellHeight: 20 }), { cols: 20, rows: 5 });
  assert.deepEqual(gridFor({ width: 99999, height: 99999, cellWidth: 7, cellHeight: 20 }), { cols: 500, rows: 200 });
  assert.equal(gridFor({ width: 0, height: 600, cellWidth: 7.5, cellHeight: 20 }), null);
  assert.equal(gridFor({ width: 358, height: 600, cellWidth: 0, cellHeight: 20 }), null);
});

test("the keyboard does not make the terminal shorter, turning the phone changes it", () => {
  const upright = { cols: 47, rows: 30 };
  assert.deepEqual(nextFit(null, upright), upright);
  assert.equal(nextFit(upright, { cols: 47, rows: 14 }), upright);
  assert.deepEqual(nextFit({ cols: 47, rows: 14 }, upright), upright);
  assert.deepEqual(nextFit(upright, { cols: 98, rows: 12 }), { cols: 98, rows: 12 });
  assert.equal(nextFit(upright, null), upright);
});

test("the size the host announces is read only at the start of a chunk", () => {
  assert.deepEqual(announcedSize("\x1b[8;36;115thello"), { cols: 115, rows: 36 });
  assert.equal(announcedSize("hello\x1b[8;36;115t"), null);
  assert.equal(announcedSize("\x1b[8;36t"), null);
  assert.ok(sameSize({ cols: 1, rows: 2 }, { cols: 1, rows: 2 }));
  assert.ok(!sameSize(null, { cols: 1, rows: 2 }));
});
