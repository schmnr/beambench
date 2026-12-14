import { afterEach, describe, expect, it } from 'vitest';
import { shouldCanvasHandleTab } from '../canvasTabKey';

function mount(html: string): HTMLElement {
  const host = document.createElement('div');
  host.innerHTML = html;
  document.body.appendChild(host);
  return host;
}

afterEach(() => {
  document.body.innerHTML = '';
});

describe('shouldCanvasHandleTab', () => {
  it('handles Tab when nothing has focus', () => {
    expect(shouldCanvasHandleTab(null)).toBe(true);
    expect(shouldCanvasHandleTab(window)).toBe(true);
    expect(shouldCanvasHandleTab(document)).toBe(true);
    expect(shouldCanvasHandleTab(document.body)).toBe(true);
    expect(shouldCanvasHandleTab(document.documentElement)).toBe(true);
  });

  it('handles Tab on the canvas and its plain wrapper', () => {
    const host = mount('<div id="wrap"><canvas id="c"></canvas></div>');
    expect(shouldCanvasHandleTab(host.querySelector('#c'))).toBe(true);
    expect(shouldCanvasHandleTab(host.querySelector('#wrap'))).toBe(true);
  });

  it.each([
    ['button', '<button id="t">x</button>'],
    ['link', '<a id="t" href="#a">x</a>'],
    ['input', '<input id="t" />'],
    ['select', '<select id="t"></select>'],
    ['textarea', '<textarea id="t"></textarea>'],
    ['contenteditable', '<div id="t" contenteditable="true"></div>'],
    ['tab', '<div id="t" role="tab"></div>'],
    ['switch', '<div id="t" role="switch"></div>'],
    ['radio', '<div id="t" role="radio"></div>'],
    ['checkbox', '<div id="t" role="checkbox"></div>'],
    ['slider', '<div id="t" role="slider"></div>'],
    ['combobox', '<div id="t" role="combobox"></div>'],
    ['option', '<div id="t" role="option"></div>'],
    ['menuitem', '<div id="t" role="menuitem"></div>'],
    ['treeitem', '<div id="t" role="treeitem"></div>'],
    ['tabindex 0', '<div id="t" tabindex="0"></div>'],
    ['icon inside a button', '<button><span id="t">i</span></button>'],
    ['inside a dialog', '<div role="dialog"><div id="t"></div></div>'],
    ['inside a menu', '<div role="menu"><div id="t"></div></div>'],
    ['inside a listbox', '<div role="listbox"><div id="t"></div></div>'],
    ['canvas inside a dialog', '<div role="dialog"><canvas id="t"></canvas></div>'],
  ])('leaves Tab alone on a %s', (_name, html) => {
    const host = mount(html);
    expect(shouldCanvasHandleTab(host.querySelector('#t'))).toBe(false);
  });

  it('leaves Tab alone on a dialog frame backdrop and anything inside it', () => {
    const host = mount(
      '<div id="b" data-bb-dialog-frame tabindex="-1"><div role="dialog"><div id="t"></div></div></div>',
    );
    expect(shouldCanvasHandleTab(host.querySelector('#b'))).toBe(false);
    expect(shouldCanvasHandleTab(host.querySelector('#t'))).toBe(false);
  });

  it('does not count a negative tabindex as a control', () => {
    const host = mount('<div id="t" tabindex="-1"></div>');
    expect(shouldCanvasHandleTab(host.querySelector('#t'))).toBe(true);
  });

  it('never handles Tab while a dialog is open, even with focus on the body', () => {
    mount('<div data-bb-dialog-frame role="dialog"><button>OK</button></div>');
    expect(shouldCanvasHandleTab(document.body)).toBe(false);
    expect(shouldCanvasHandleTab(null)).toBe(false);
  });
});
