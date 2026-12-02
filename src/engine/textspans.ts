// Canonical character-span helpers for the text recipe (ADR-051).
// Mirrors rust/guazzo-core/src/textspans.rs. Offsets at the DOM/PSD boundary
// are UTF-16; recipe segments carry no offsets, so helpers work on JSON-shaped
// line arrays and snap to scalar boundaries when converting.

function asArray(value: any, name: string): any[] {
  if (!Array.isArray(value)) throw new Error(`textspans: ${name} must be an array`);
  return value;
}

function segObject(seg: any): Record<string, any> {
  if (seg === null || typeof seg !== "object" || Array.isArray(seg)) {
    throw new Error("textspans: segment must be an object");
  }
  return seg as Record<string, any>;
}

function segText(seg: any): string {
  const text = segObject(seg).text;
  if (typeof text !== "string") throw new Error("textspans: segment text must be a string");
  return text;
}

function withText(seg: any, text: string): any {
  return { ...segObject(seg), text };
}

export function utf16Len(text: string): number {
  let n = 0;
  for (const ch of text) n += ch.length;
  return n;
}

export function charToUtf16Offset(text: string, charIndex: number): number {
  let used = 0;
  let index = 0;
  for (const ch of text) {
    if (index >= charIndex) break;
    used += ch.length;
    index++;
  }
  return used;
}

export function utf16ToCharIndex(text: string, utf16Offset: number): number {
  let used = 0;
  let index = 0;
  for (const ch of text) {
    const width = ch.length;
    if (used + width > utf16Offset) return index;
    used += width;
    index++;
  }
  return index;
}

export function splitLine(segments: any, charIndex: number): [any[], any[]] {
  const left: any[] = [];
  const right: any[] = [];
  let position = 0;
  for (const seg of asArray(segments, "line")) {
    const text = segText(seg);
    const count = Array.from(text).length;
    if (charIndex <= position) {
      right.push(seg);
    } else if (charIndex >= position + count) {
      left.push(seg);
    } else {
      const cut = charIndex - position;
      const chars = Array.from(text);
      const prefix = chars.slice(0, cut).join("");
      const suffix = chars.slice(cut).join("");
      if (prefix) left.push(withText(seg, prefix));
      if (suffix) right.push(withText(seg, suffix));
    }
    position += count;
  }
  return [left, right];
}

function styleOf(seg: any): Record<string, any> {
  const style = { ...segObject(seg) };
  delete style.text;
  return style;
}

export function coalesceLine(segments: any): any[] {
  const out: any[] = [];
  for (const seg of asArray(segments, "line")) {
    const style = styleOf(seg);
    const last = out[out.length - 1];
    if (last && JSON.stringify(styleOf(last)) === JSON.stringify(style)) {
      out[out.length - 1] = withText(last, segText(last) + segText(seg));
      continue;
    }
    out.push(seg);
  }
  return out;
}

export function coalesceLines(lines: any): any[] {
  return asArray(lines, "lines").map((line: any) => coalesceLine(line));
}

export function restyleRange(lines: any, line: number, start: number, end: number, patch: any): any[] {
  if (start > end) throw new Error("textspans: start must not exceed end");
  const list = asArray(lines, "lines");
  const target = list[line];
  if (target === undefined) throw new Error(`textspans: line ${line} out of range`);
  const patchObj = segObject(patch);
  const [left, rest] = splitLine(target, start);
  const [middle, right] = splitLine(rest, end - start);
  const styled = coalesceLine(
    asArray(middle, "middle").map((seg: any) => {
      const obj = { ...segObject(seg) };
      for (const key of Object.keys(patchObj)) if (key !== "text") obj[key] = patchObj[key];
      return obj;
    }),
  );
  const merged = coalesceLine([...left, ...styled, ...right]);
  const out = JSON.parse(JSON.stringify(list));
  out[line] = merged;
  return out;
}