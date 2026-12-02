// Cross-engine conformance: build documents with the TypeScript engine,
// serialize them the same way the browser saves, composite through the Rust
// WASM engine, and compare every byte.
//
// This is the recorded-case proof for the WASM boundary: the expected pixels
// are produced by the original implementation, not by the Rust code.

import assert from 'node:assert/strict';
import { Document } from '../../src/engine/document.ts';
import { serializeProject } from '../../src/engine/io.ts';
import { Engine } from './pkg/guazzo_wasm.js';
import { LAYER_BLEND_MODES } from '../../src/engine/blend.ts';
import { defaultAdjustSpec } from '../../src/engine/adjustfn.ts';

const W = 24;
const H = 18;

/** @type {Array<[string, (doc: Document) => void]>} */
const cases = [
  ['white background', (doc) => doc.addBackground()],
  ['normal red pixel', (doc) => {
    doc.addBackground();
    doc.addLayer('red').grid.fillRect(2, 2, 4, 4, [220, 20, 20, 255]);
  }],
  ['half-opacity black', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('black');
    l.grid.fillRect(0, 0, W, H, [0, 0, 0, 255]);
    l.opacity = 0.5;
  }],
  ['multiply over grey', (doc) => {
    const bg = doc.addLayer('bg');
    bg.grid.fillRect(0, 0, W, H, [200, 200, 200, 255]);
    const top = doc.addLayer('top');
    top.grid.fillRect(0, 0, W, H, [128, 255, 64, 255]);
    top.blendMode = 'multiply';
  }],
  ['hidden layer skipped', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('hidden');
    l.grid.fillRect(0, 0, W, H, [10, 200, 10, 255]);
    l.visible = false;
  }],
  ['moved pixels', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('moved');
    l.grid.fillRect(1, 1, 3, 3, [0, 90, 220, 255]);
    l.grid.clearAllocated();
    l.grid.fillRect(10, 7, 6, 5, [0, 90, 220, 255]);
  }],
  ['group with child', (doc) => {
    doc.addBackground();
    const g = doc.addGroup('Group');
    const c = doc.addGroupTo ? doc.addLayerTo(g) : doc.addLayerTo(g);
    c.grid.fillRect(4, 4, 8, 8, [240, 120, 0, 255]);
    g.opacity = 0.75;
  }],
  ['brightness adjustment layer', (doc) => {
    doc.addBackground();
    doc.addAdjustLayer({ kind: 'brightness-contrast', brightness: -40, contrast: 0 });
  }],
  ['solid fill layer', (doc) => {
    doc.addBackground();
    doc.addFillLayer([30, 160, 90], 'Green');
  }],
  ['layer mask hides left half', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('masked');
    l.grid.fillRect(0, 0, W, H, [20, 120, 220, 255]);
    const mask = doc.attachMask(l);
    mask.fillRect(0, 0, 12, H, [0, 0, 0, 255]);
  }],
  ['clipped layer', (doc) => {
    doc.addBackground();
    const base = doc.addLayer('base');
    base.grid.fillRect(4, 4, 8, 8, [20, 40, 200, 255]);
    const clipped = doc.addLayer('clipped');
    clipped.grid.fillRect(0, 0, W, H, [240, 40, 40, 255]);
    clipped.clipToBelow = true;
  }],
  ['pass-through group', (doc) => {
    doc.addBackground();
    const g = doc.addGroup('pass');
    g.passThrough = true;
    const c = doc.addLayerTo(g);
    c.grid.fillRect(2, 2, 10, 10, [120, 220, 40, 255]);
    c.blendMode = 'multiply';
  }],
  ['stroke effect', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('stroke');
    l.grid.fillRect(6, 5, 8, 7, [200, 40, 40, 255]);
    l.effects = {
      stroke: [{
        enabled: true,
        color: { r: 0, g: 0, b: 0 },
        opacity: 1,
        size: 2,
      }],
    };
  }],
  ['outer glow effect', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('glow');
    l.grid.fillRect(6, 5, 8, 7, [200, 40, 40, 255]);
    l.effects = {
      outerGlow: {
        enabled: true,
        color: { r: 255, g: 220, b: 80 },
        opacity: 0.75,
        size: 6,
        choke: 0,
      },
    };
  }],
  ['inner shadow effect', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('inner');
    l.grid.fillRect(4, 3, 12, 10, [200, 200, 220, 255]);
    l.effects = {
      innerShadow: [{
        enabled: true,
        color: { r: 0, g: 0, b: 0 },
        opacity: 0.6,
        angle: 90,
        distance: 3,
        size: 3,
      }],
    };
  }],
  ['bevel effect', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('bevel');
    l.grid.fillRect(4, 3, 12, 10, [180, 180, 180, 255]);
    l.effects = {
      bevel: {
        enabled: true,
        size: 4,
        angle: 120,
        highlightColor: { r: 255, g: 255, b: 255 },
        highlightOpacity: 0.75,
        shadowColor: { r: 0, g: 0, b: 0 },
        shadowOpacity: 0.75,
      },
    };
  }],
  ['drop shadow', (doc) => {
    doc.addBackground();
    const l = doc.addLayer('styled');
    l.grid.fillRect(6, 5, 8, 7, [200, 40, 40, 255]);
    l.effects = {
      dropShadow: [{
        enabled: true,
        color: { r: 0, g: 0, b: 0 },
        opacity: 1,
        angle: 90,
        distance: 4,
        size: 2,
      }],
    };
  }],
];

for (const mode of LAYER_BLEND_MODES) {
  cases.push([`blend mode ${mode}`, (doc) => {
    const bg = doc.addLayer('bg');
    bg.grid.fillRect(0, 0, W, H, [40, 120, 200, 255]);
    const top = doc.addLayer('top');
    top.grid.fillRect(0, 0, W, H, [90, 140, 210, 180]);
    top.blendMode = mode;
  }]);
}

const ADJUST_KINDS = [
  'brightness-contrast', 'levels', 'curves', 'exposure', 'vibrance', 'hue-sat',
  'color-balance', 'black-white', 'photo-filter', 'invert', 'posterize',
  'threshold', 'desaturate', 'gradient-map', 'channel-mixer', 'selective-colour',
  'color-lookup',
];
for (const kind of ADJUST_KINDS) {
  cases.push([`adjustment ${kind}`, (doc) => {
    const bg = doc.addLayer('bg');
    bg.grid.fillRect(0, 0, 12, 9, [40, 120, 200, 255]);
    bg.grid.fillRect(12, 0, 12, 9, [190, 80, 30, 255]);
    const adj = doc.addAdjustLayer(defaultAdjustSpec(kind));
    adj.name = kind;
  }]);
}

const ACTIVE_ADJUST = [
  ['brightness-contrast', { brightness: 23, contrast: -17 }],
  ['levels', { levels: { inBlack: 12, inWhite: 240, gamma: 1.4, outBlack: 8, outWhite: 250 } }],
  ['curves', { curves: { rgb: [{ x: 0, y: 0 }, { x: 64, y: 40 }, { x: 192, y: 220 }, { x: 255, y: 255 }] } }],
  ['exposure', { stops: 0.7 }],
  ['vibrance', { amount: 30 }],
  ['hue-sat', { hue: 40, saturation: 20, lightness: -10 }],
  ['color-balance', { colorBalance: {
    shadows: { r: 10, g: -5, b: 8 }, midtones: { r: -6, g: 12, b: -4 },
    highlights: { r: 4, g: -8, b: 6 }, preserveLuminosity: true } }],
  ['black-white', { blackWhite: { r: 30, g: 70, b: 50, c: 60, m: 40, y: 20 },
    blackWhiteTint: [220, 180, 120] }],
  ['photo-filter', { photoFilter: { color: [40, 120, 220], density: 40, preserveLuminosity: false } }],
  ['posterize', { posterizeLevels: 5 }],
  ['threshold', { thresholdLevel: 96 }],
  ['gradient-map', { map: [
    { pos: 0, color: [20, 0, 40] }, { pos: 0.4, color: [200, 60, 20] },
    { pos: 1, color: [250, 240, 200] }] }],
  ['channel-mixer', { mixer: {
    red: { r: 80, g: 30, b: -10, constant: 0 },
    green: { r: -20, g: 120, b: 10, constant: 0 },
    blue: { r: 10, g: -10, b: 90, constant: 0 } } }],
  ['selective-colour', { selective: { mode: 'relative', ranges: [
    { c: 20, m: -10, y: 0, k: 0 }, { c: 0, m: 15, y: 0, k: 0 },
    { c: -20, m: 0, y: 10, k: 0 }, { c: 0, m: 0, y: -20, k: 0 },
    { c: 10, m: 0, y: 0, k: -10 }, { c: 0, m: 20, y: 0, k: 0 },
    { c: 0, m: 0, y: 20, k: 0 }, { c: -10, m: 0, y: 0, k: 10 },
    { c: 0, m: -20, y: 0, k: 0 }] } }],
];
for (const [kind, extra] of ACTIVE_ADJUST) {
  cases.push([`active adjustment ${kind}`, (doc) => {
    const bg = doc.addLayer('bg');
    bg.grid.fillRect(0, 0, 12, 9, [40, 120, 200, 255]);
    bg.grid.fillRect(12, 0, 12, 9, [190, 80, 30, 255]);
    const adj = doc.addAdjustLayer({ kind, ...extra });
    adj.name = kind;
  }]);
}

cases.push(['group mask, opacity and blend', (doc) => {
  doc.addBackground();
  const group = doc.addGroup('group');
  const child = doc.addLayerTo(group, 'child');
  child.grid.fillRect(4, 4, 12, 8, [220, 60, 40, 220]);
  group.opacity = 0.6;
  group.blendMode = 'multiply';
  group.mask = doc.attachMask(group);
  group.mask.fillRect(0, 0, 8, H, [0, 0, 0, 255]);
}]);
cases.push(['clipped child over masked base', (doc) => {
  doc.addBackground();
  const base = doc.addLayer('base');
  base.grid.fillRect(0, 0, W, H, [50, 130, 210, 255]);
  base.mask = doc.attachMask(base);
  base.mask.fillRect(0, 0, W, 5, [0, 0, 0, 255]);
  const clip = doc.addLayer('clip');
  clip.grid.fillRect(0, 6, W, 6, [240, 180, 20, 220]);
  clip.clipToBelow = true;
}]);
cases.push(['group effects and adjustment', (doc) => {
  doc.addBackground();
  const group = doc.addGroup('group');
  const a = doc.addLayerTo(group, 'a');
  a.grid.fillRect(3, 3, 9, 7, [200, 40, 40, 255]);
  doc.addAdjustLayer({ kind: 'invert' });
  group.effects = { dropShadow: [{ enabled: true, color: { r: 0, g: 0, b: 0 }, opacity: 0.5, angle: 45, distance: 3, size: 2 }] };
}]);
cases.push(['smart layer pixels', (doc) => {
  doc.addBackground();
  const s = doc.addLayer('smart');
  s.grid.fillRect(4, 4, 8, 8, [80, 160, 240, 255]);
  s.smart = { width: 8, height: 8, data: new Uint8Array(8 * 8 * 4).map((_, i) => [80, 160, 240, 255][i % 4]) };
}]);

function wasmComposite(json) {
  const engine = Engine.from_project_json(json);
  try {
    const out = new Uint8Array(W * H * 4);
    const written = engine.composite_into(out);
    assert.equal(written, out.length, 'composite byte count');
    return out;
  } finally {
    engine.free();
  }
}

let passed = 0;
for (const [name, build] of cases) {
  const doc = new Document(W, H);
  build(doc);
  const expected = doc.composite();
  const actual = wasmComposite(JSON.stringify(serializeProject(doc, name)));
  let mismatch = 0;
  for (let i = 0; i < expected.length; i++) {
    if (expected[i] !== actual[i]) mismatch++;
  }
  if (mismatch !== 0) {
    console.error(`FAIL ${name}: ${mismatch} differing bytes of ${expected.length}`);
    process.exitCode = 1;
  } else {
    passed++;
    console.log(`ok ${passed}/${cases.length} ${name}`);
  }
}

if (process.exitCode) process.exit(process.exitCode);
console.log(`wasm conformance: ${passed}/${cases.length} cases byte-identical`);
