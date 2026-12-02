import assert from "node:assert/strict";
import { test } from "node:test";
import {
  charToUtf16Offset,
  coalesceLine,
  restyleRange,
  splitLine,
  utf16Len,
  utf16ToCharIndex,
} from "../textspans.ts";

test("utf16 offsets survive surrogate pairs", () => {
  const text = "a😀b";
  assert.equal(Array.from(text).length, 3);
  assert.equal(utf16Len(text), 4);
  assert.equal(charToUtf16Offset(text, 0), 0);
  assert.equal(charToUtf16Offset(text, 1), 1);
  assert.equal(charToUtf16Offset(text, 2), 3);
  assert.equal(utf16ToCharIndex(text, 0), 0);
  assert.equal(utf16ToCharIndex(text, 1), 1);
  assert.equal(utf16ToCharIndex(text, 2), 1);
  assert.equal(utf16ToCharIndex(text, 3), 2);
  assert.equal(utf16ToCharIndex(text, 4), 3);
});

test("split line does not split an emoji", () => {
  const line = [{ text: "a😀b", bold: false }];
  const splitAt = utf16ToCharIndex("a😀b", 2);
  assert.equal(splitAt, 1);
  const [left, right] = splitLine(line, splitAt);
  assert.deepEqual(left, [{ text: "a", bold: false }]);
  assert.deepEqual(right, [{ text: "😀b", bold: false }]);
});

test("restyle range splits and merges", () => {
  const lines = [[{ text: "hello", bold: false }, { text: " world", bold: false }]];
  const out = restyleRange(lines, 0, 1, 4, { bold: true, color: [255, 0, 0] });
  assert.deepEqual(out, [[
    { text: "h", bold: false },
    { text: "ell", bold: true, color: [255, 0, 0] },
    { text: "o world", bold: false },
  ]]);
});

test("coalesce merges equal styles only", () => {
  const line = [
    { text: "a", bold: false },
    { text: "b", bold: false },
    { text: "c", bold: true },
    { text: "d", bold: true },
  ];
  assert.deepEqual(coalesceLine(line), [
    { text: "ab", bold: false },
    { text: "cd", bold: true },
  ]);
});

test("coalesce is idempotent across lines", () => {
  const lines = [
    [{ text: "a", bold: false }, { text: "b", bold: false }],
    [{ text: "世", bold: true }, { text: "界", bold: true }],
  ];
  const once = lines.map(coalesceLine);
  const twice = once.map(coalesceLine);
  assert.deepEqual(twice, once);
});