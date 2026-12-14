// Tab and Shift+Tab step through the artwork only when keyboard focus is on
// the canvas or on nothing. Anywhere else Tab keeps its normal job of moving
// focus between controls.

const CONTROL_SELECTOR = [
  'button',
  'a[href]',
  'input',
  'select',
  'textarea',
  'summary',
  '[contenteditable]:not([contenteditable="false"])',
  '[role="tab"]',
  '[role="switch"]',
  '[role="radio"]',
  '[role="checkbox"]',
  '[role="slider"]',
  '[role="combobox"]',
  '[role="option"]',
  '[role="menuitem"]',
  '[role="treeitem"]',
  '[tabindex]:not([tabindex^="-"])',
  '[role="dialog"]',
  '[role="menu"]',
  '[role="listbox"]',
  '[data-bb-dialog-frame]',
].join(',');

export function shouldCanvasHandleTab(target: EventTarget | null): boolean {
  // A modal dialog owns Tab, whatever has focus (focus can rest on the body).
  if (document.querySelector('[data-bb-dialog-frame]')) return false;
  if (!target) return true;
  // The window or document itself: nothing has focus.
  if (typeof (target as Element).closest !== 'function') return true;
  const el = target as Element;
  if (el === document.body || el === document.documentElement) return true;
  return el.closest(CONTROL_SELECTOR) === null;
}
