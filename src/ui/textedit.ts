// IME guard helpers for the rich text editor (ADR-053). These are safe to
// import from any UI module: Node tests have no document and no side effects.
let composing = false;

export interface CommitLikeEvent {
  isComposing?: boolean;
  keyCode?: number;
}

export function beginComposition(): void { composing = true; }
export function endComposition(): void { composing = false; }
export function isComposingText(): boolean { return composing; }

export function shouldSuppressCommit(e: CommitLikeEvent | null | undefined): boolean {
  if (!e) return composing;
  return composing || e.isComposing === true || e.keyCode === 229;
}

export function shouldSuppressBlurCommit(_relatedTarget: EventTarget | null): boolean {
  return composing;
}