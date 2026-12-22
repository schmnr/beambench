/** True when a key press belongs to a form field rather than to the canvas. */
export function isEditableEventTarget(target: EventTarget | null): boolean {
  const element = target as HTMLElement | null;
  if (!element) return false;
  return element.tagName === 'INPUT' || element.tagName === 'TEXTAREA' || element.isContentEditable;
}

/** True while a modal dialog is open, wherever focus rests (it can rest on the body). */
export function isModalDialogOpen(): boolean {
  return document.querySelector('[data-bb-dialog-frame], [role="dialog"][aria-modal="true"]') !== null;
}
