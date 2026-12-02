/**
 * Seed HTML for the live text editor.
 *
 * The editor is seeded by assigning `el.innerHTML`, and every string here comes
 * from a document file — i.e. from wherever the user's `.guazzo.json` came from.
 * So this module is a trust boundary and lives on its own so it can be unit
 * tested: no value may ever be able to close an attribute or open a tag.
 *
 * Two independent defences per field:
 *   1. `safeFontFamily` whitelists the characters a CSS family may contain, and
 *      refuses everything else wholesale (a CSS injection needs `;` or `:` or
 *      `url(` — none survive the whitelist).
 *   2. `escapeAttr` escapes `& < > " '` in every quoted value and in the text.
 */
import type { TextSeg } from "../engine/document.ts";
import { beginComposition, endComposition, shouldSuppressCommit, shouldSuppressBlurCommit } from "./textedit.ts";

if (typeof document !== "undefined") {
  document.addEventListener("compositionstart", () => beginComposition(), true);
  document.addEventListener("compositionupdate", () => beginComposition(), true);
  document.addEventListener("compositionend", () => { queueMicrotask(() => endComposition()); }, true);
  document.addEventListener("keydown", (e) => {
    const ke = e as KeyboardEvent;
    if (shouldSuppressCommit(ke)) { ke.preventDefault(); ke.stopImmediatePropagation(); }
  }, true);
  document.addEventListener("focusout", (e) => {
    if (shouldSuppressBlurCommit((e as FocusEvent).relatedTarget)) (e as Event).stopImmediatePropagation();
  }, true);
}
/** longest family name we will pass through (the longest real ones are ~40) */
const MAX_FONT_NAME = 120;

export function escapeAttr(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

/**
 * A font family that is safe inside a `style="…"` attribute. Anything outside
 * letters, digits, space, `_ - , ' "` is refused (no `;`, no `(`, no `\`), and
 * an over-long or empty name falls back to Arial.
 */
export function safeFontFamily(font: unknown): string {
  if (typeof font !== "string") return "Arial";
  const trimmed = font.trim();
  if (trimmed.length === 0 || trimmed.length > MAX_FONT_NAME) return "Arial";
  return /^[A-Za-z0-9 _,'"-]+$/.test(trimmed) ? trimmed : "Arial";
}

/** Safe inline `font-size` for a per-run size override (1..1000 px only). */
function safeSize(value: unknown): number | null {
  if (typeof value !== "number" || !Number.isFinite(value)) return null;
  if (value < 1 || value > 1000) return null;
  return value;
}

/** Safe inline `color` for a per-run RGB override; refuses anything else. */
function safeColor(value: unknown): string | null {
  if (!Array.isArray(value) || value.length !== 3) return null;
  const parts: number[] = [];
  for (const channel of value) {
    if (typeof channel !== "number" || !Number.isFinite(channel)) return null;
    parts.push(Math.max(0, Math.min(255, Math.round(channel))));
  }
  return `rgb(${parts.join(",")})`;
}
export function segSpanHtml(s: TextSeg): string {
  const family = safeFontFamily(s.font);
  const style: string[] = [`font-family:${family}`];
  if (s.bold) style.push("font-weight:600");
  if (s.italic) style.push("font-style:italic");
  const deco: string[] = [];
  if (s.underline) deco.push("underline");
  if (s.strike) deco.push("line-through");
  if (deco.length) style.push(`text-decoration:${deco.join(" ")}`);
  const size = safeSize((s as any).size);
  if (size !== null) style.push(`font-size:${size}px`);
  const color = safeColor((s as any).color);
  if (color !== null) style.push(`color:${color}`);
  const txt = escapeAttr(s.text ?? "");
  if (!s.bold && !s.italic && !s.underline && !s.strike && size === null && color === null) {
    return txt; // plain run
  }
  return `<span face="${escapeAttr(family)}" style="${escapeAttr(style.join(";"))}">${txt}</span>`;
}

export function buildSeedHtml(lines: TextSeg[][]): string {
  return lines.map(segs => segs.map(segSpanHtml).join("")).join("<br>");
}

/**
 * Does this seed consist of plain runs only (no spans)? The editor's restyle
 * path only needs the spans when a run carries a style.
 */
export function seedHasSpans(lines: TextSeg[][]): boolean {
  for (const segs of lines) {
    for (const s of segs) {
      if (s.bold || s.italic || s.underline || s.strike) return true;
      if ((s as any).size !== undefined || (s as any).color !== undefined) return true;
    }
  }
  return false;
}
