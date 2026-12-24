// The terminal at the size of this screen: which size to ask for, and what the computer says
// about it. No DOM access; the measuring is in app.js and the tests in tests/fit.test.mjs.

import { clampRemoteSize } from "./ui.js";

/** Columns and rows that fit in `width` x `height`, for a font with cells of that size. */
export function gridFor({ width, height, cellWidth, cellHeight }) {
  if (!(width > 0 && height > 0 && cellWidth > 0 && cellHeight > 0)) return null;
  return clampRemoteSize(Math.floor(width / cellWidth), Math.floor(height / cellHeight));
}

/** The size to ask for, given the one in use. The on-screen keyboard and the bars that come and
 *  go only take rows away for a moment: the agent does not redraw everything because of them. */
export function nextFit(current, measured) {
  if (!measured) return current;
  if (current && current.cols === measured.cols && current.rows >= measured.rows) return current;
  return measured;
}

export function sameSize(a, b) {
  return Boolean(a && b && a.cols === b.cols && a.rows === b.rows);
}

/** The size the host announces at the start of a chunk (`CSI 8 ; rows ; cols t`). */
export function announcedSize(text) {
  const match = /^\x1b\[8;(\d{1,4});(\d{1,4})t/.exec(text);
  return match ? { cols: Number(match[2]), rows: Number(match[1]) } : null;
}
