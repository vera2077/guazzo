import assert from "node:assert/strict";
import { test } from "node:test";
import {
  beginComposition,
  endComposition,
  isComposingText,
  shouldSuppressCommit,
  shouldSuppressBlurCommit,
} from "../textedit.ts";

test("a composing keydown suppresses commit", () => {
  endComposition();
  assert.equal(shouldSuppressCommit({ isComposing: true, keyCode: 13 }), true);
});

test("keyCode 229 suppresses commit", () => {
  endComposition();
  assert.equal(shouldSuppressCommit({ isComposing: false, keyCode: 229 }), true);
});

test("the module flag suppresses commit and blur", () => {
  endComposition();
  beginComposition();
  assert.equal(isComposingText(), true);
  assert.equal(shouldSuppressCommit({ isComposing: false, keyCode: 13 }), true);
  assert.equal(shouldSuppressBlurCommit(null), true);
  endComposition();
  assert.equal(isComposingText(), false);
  assert.equal(shouldSuppressCommit({ isComposing: false, keyCode: 13 }), false);
});