import '@testing-library/jest-dom/vitest';
import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent, waitFor, within } from '@testing-library/react';
import {
  ContextMenu,
  type ContextMenuEntry,
  type ContextMenuSubmenu,
  type ContextMenuCheckItem,
} from '../ContextMenu';
import { formatHotkeyLabel } from '../../../commands/hotkeyLabel';
import { isMacPlatform } from '../../../utils/platform';

afterEach(cleanup);

function makeItems(): ContextMenuEntry[] {
  return [
    { id: 'cut', label: 'Cut', shortcut: 'Ctrl+X', onClick: vi.fn() },
    { id: 'copy', label: 'Copy', shortcut: 'Ctrl+C', onClick: vi.fn() },
    { type: 'separator' },
    { id: 'paste', label: 'Paste', shortcut: 'Ctrl+V', disabled: true, onClick: vi.fn() },
    { id: 'delete', label: 'Delete', onClick: vi.fn() },
  ];
}

function makeSubmenuItems(): ContextMenuEntry[] {
  const submenu: ContextMenuSubmenu = {
    type: 'submenu',
    id: 'windows',
    label: 'Windows',
    children: [
      { type: 'check', id: 'panel-a', label: 'Panel A', checked: true, onClick: vi.fn() },
      { type: 'check', id: 'panel-b', label: 'Panel B', checked: false, onClick: vi.fn() },
    ],
  };
  return [
    submenu,
    { type: 'separator' },
    { id: 'action', label: 'Action', onClick: vi.fn() },
  ];
}

function makeCheckItems(): ContextMenuEntry[] {
  return [
    { type: 'check', id: 'check-on', label: 'Checked', checked: true, onClick: vi.fn() } as ContextMenuCheckItem,
    { type: 'check', id: 'check-off', label: 'Unchecked', checked: false, onClick: vi.fn() } as ContextMenuCheckItem,
  ];
}

describe('ContextMenu', () => {
  it('renders all items', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    expect(screen.getByTestId('context-menu')).toBeDefined();
    expect(screen.getByText('Cut')).toBeDefined();
    expect(screen.getByText('Copy')).toBeDefined();
    expect(screen.getByText('Paste')).toBeDefined();
    expect(screen.getByText('Delete')).toBeDefined();
  });

  it('renders separator elements', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    const menu = screen.getByTestId('context-menu');
    const separators = menu.querySelectorAll('.border-t');
    expect(separators.length).toBe(1);
  });

  it('renders shortcut labels', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    expect(screen.getByText(formatHotkeyLabel('Ctrl+X', isMacPlatform()))).toBeDefined();
    expect(screen.getByText(formatHotkeyLabel('Ctrl+C', isMacPlatform()))).toBeDefined();
  });

  it('formats raw hotkey specs for display as the menu bar does', () => {
    const items: ContextMenuEntry[] = [{ id: 'grp', label: 'Group', shortcut: 'Ctrl+Shift+c', onClick: vi.fn() }];
    render(<ContextMenu x={100} y={100} items={items} onClose={vi.fn()} />);
    const row = screen.getByTestId('context-menu-item-grp');
    expect(row).toHaveTextContent(formatHotkeyLabel('Ctrl+Shift+c', isMacPlatform()));
    expect(row.textContent).not.toContain('Ctrl+Shift+c');
  });

  it('draws disabled items in readable dim text, not the disabled-control colour', () => {
    render(<ContextMenu x={100} y={100} items={makeItems()} onClose={vi.fn()} />);
    const cls = screen.getByTestId('context-menu-item-paste').className.split(/\s+/);
    expect(cls).toContain('text-bb-text-dim');
    expect(cls).not.toContain('text-bb-text-disabled');
  });

  it('disabled items are not clickable', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    const pasteBtn = screen.getByTestId('context-menu-item-paste');
    fireEvent.click(pasteBtn);

    const pasteItem = items[3] as unknown as { onClick: ReturnType<typeof vi.fn> };
    expect(pasteItem.onClick).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('clicking an enabled item fires onClick and onClose', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    const cutBtn = screen.getByTestId('context-menu-item-cut');
    fireEvent.click(cutBtn);

    const cutItem = items[0] as unknown as { onClick: ReturnType<typeof vi.fn> };
    expect(cutItem.onClick).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('click-outside closes the menu', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    fireEvent.mouseDown(document.body);
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('Escape key closes the menu', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    fireEvent.keyDown(document, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledOnce();
  });
});

describe('ContextMenu submenu', () => {
  it('renders submenu item with arrow indicator', () => {
    const items = makeSubmenuItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    const windowsBtn = screen.getByTestId('context-menu-item-windows');
    expect(windowsBtn).toBeDefined();
    // Arrow indicator (▸)
    expect(windowsBtn.textContent).toContain('\u25B8');
  });

  it('submenu opens on hover and shows children', async () => {
    const items = makeSubmenuItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    const windowsBtn = screen.getByTestId('context-menu-item-windows');
    fireEvent.mouseEnter(windowsBtn.parentElement!);

    await waitFor(() => {
      expect(screen.getByTestId('context-submenu')).toBeDefined();
    });

    expect(screen.getByText('Panel A')).toBeDefined();
    expect(screen.getByText('Panel B')).toBeDefined();
  });
});

describe('ContextMenu check items', () => {
  it('renders checkmark when checked', () => {
    const items = makeCheckItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    const checkedBtn = screen.getByTestId('context-menu-item-check-on');
    expect(checkedBtn.textContent).toContain('\u2713');
  });

  it('renders empty when unchecked', () => {
    const items = makeCheckItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    const uncheckedBtn = screen.getByTestId('context-menu-item-check-off');
    expect(uncheckedBtn.textContent).not.toContain('\u2713');
  });

  it('check item click fires onClick and closes menu', () => {
    const items = makeCheckItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);

    const checkedBtn = screen.getByTestId('context-menu-item-check-on');
    fireEvent.click(checkedBtn);

    const checkItem = items[0] as ContextMenuCheckItem;
    expect(checkItem.onClick).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });
});

describe('ContextMenu keyboard navigation', () => {
  // Keys are fired on the first item; they bubble to the role="menu" container.
  function getKeyTarget() {
    const menu = screen.getByTestId('context-menu');
    return menu.firstElementChild as HTMLElement;
  }

  it('opening focuses the menu itself, with no row highlighted', () => {
    render(<ContextMenu x={100} y={100} items={makeItems()} onClose={vi.fn()} />);
    const menu = screen.getByTestId('context-menu');
    expect(document.activeElement).toBe(menu);
    expect(menu).toHaveAttribute('tabindex', '-1');
    expect(menu.className.split(/\s+/)).toContain('outline-none');
    expect(menu.querySelectorAll('[data-highlighted]')).toHaveLength(0);
    for (const row of within(menu).getAllByRole('menuitem')) {
      expect(row.className.split(/\s+/)).not.toContain('bg-bb-accent/[0.14]');
    }
  });

  it('the first ArrowDown focuses the first enabled item, skipping a disabled first item', () => {
    const items: ContextMenuEntry[] = [
      { id: 'off', label: 'Off', disabled: true, onClick: vi.fn() },
      { id: 'on', label: 'On', onClick: vi.fn() },
    ];
    render(<ContextMenu x={100} y={100} items={items} onClose={vi.fn()} />);
    fireEvent.keyDown(screen.getByTestId('context-menu'), { key: 'ArrowDown' });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-on'));
    expect(screen.getByTestId('context-menu-item-on')).toHaveAttribute('data-highlighted', 'true');
  });

  it('hovering a row highlights it', () => {
    render(<ContextMenu x={100} y={100} items={makeItems()} onClose={vi.fn()} />);
    fireEvent.mouseEnter(screen.getByTestId('context-menu-item-copy'));
    expect(screen.getByTestId('context-menu-item-copy')).toHaveAttribute('data-highlighted', 'true');
  });

  it('Enter or Space with nothing highlighted does nothing', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);
    fireEvent.keyDown(screen.getByTestId('context-menu'), { key: 'Enter' });
    fireEvent.keyDown(screen.getByTestId('context-menu'), { key: ' ' });
    expect((items[0] as unknown as { onClick: ReturnType<typeof vi.fn> }).onClick).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('a re-render with a new but equal items array keeps the focused item', () => {
    const onClose = vi.fn();
    const { rerender } = render(<ContextMenu x={100} y={100} items={makeItems()} onClose={onClose} />);
    const target = getKeyTarget();
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    const paste = screen.getByTestId('context-menu-item-paste');
    expect(document.activeElement).toBe(paste);
    rerender(<ContextMenu x={100} y={100} items={makeItems()} onClose={onClose} />);
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-paste'));
    expect(screen.getByTestId('context-menu-item-cut').className.split(/\s+/)).not.toContain('bg-bb-accent/[0.14]');
  });

  it('ArrowDown moves focus to the next item', () => {
    render(<ContextMenu x={100} y={100} items={makeItems()} onClose={vi.fn()} />);
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowDown' });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-cut'));
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowDown' });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-copy'));
  });

  it('ArrowDown skips separators', () => {
    render(<ContextMenu x={100} y={100} items={makeItems()} onClose={vi.fn()} />);
    const target = getKeyTarget();
    // nothing -> cut -> copy -> past the separator to paste
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-paste'));
  });

  it('ArrowUp wraps to the last item, Home and End jump to the ends', () => {
    render(<ContextMenu x={100} y={100} items={makeItems()} onClose={vi.fn()} />);
    const target = getKeyTarget();
    fireEvent.keyDown(target, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-delete'));
    fireEvent.keyDown(target, { key: 'Home' });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-cut'));
    fireEvent.keyDown(target, { key: 'End' });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-delete'));
  });

  it('typing a letter moves to the next item that starts with it, and does not reach window shortcuts', () => {
    const windowKeys = vi.fn();
    window.addEventListener('keydown', windowKeys);
    try {
      render(<ContextMenu x={100} y={100} items={makeItems()} onClose={vi.fn()} />);
      fireEvent.keyDown(getKeyTarget(), { key: 'd' });
      expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-delete'));
      fireEvent.keyDown(document.activeElement!, { key: 'c' });
      expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-cut'));
      fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' });
      expect(windowKeys).not.toHaveBeenCalled();
    } finally {
      window.removeEventListener('keydown', windowKeys);
    }
  });

  it('keys the menu does not handle stay in it (no delete, reorder or function keys), modifier chords pass', () => {
    const windowKeys = vi.fn();
    window.addEventListener('keydown', windowKeys);
    try {
      const items = makeItems();
      render(<ContextMenu x={100} y={100} items={items} onClose={vi.fn()} />);
      for (const key of ['Delete', 'Backspace', 'PageUp', 'PageDown', 'F2', 'Insert']) {
        fireEvent.keyDown(getKeyTarget(), { key });
      }
      expect(windowKeys).not.toHaveBeenCalled();
      expect(screen.getByTestId('context-menu')).toBeInTheDocument();
      fireEvent.keyDown(getKeyTarget(), { key: 's', ctrlKey: true });
      fireEvent.keyDown(getKeyTarget(), { key: 'z', metaKey: true });
      expect(windowKeys).toHaveBeenCalledTimes(2);
    } finally {
      window.removeEventListener('keydown', windowKeys);
    }
  });

  it('Enter activates the focused item', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowDown' });
    fireEvent.keyDown(getKeyTarget(), { key: 'Enter' });
    const cutItem = items[0] as unknown as { onClick: ReturnType<typeof vi.fn> };
    expect(cutItem.onClick).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('Space activates the focused item', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowDown' });
    fireEvent.keyDown(getKeyTarget(), { key: ' ' });
    expect((items[0] as unknown as { onClick: ReturnType<typeof vi.fn> }).onClick).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('Enter on a disabled item does nothing', () => {
    const items = makeItems();
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={items} onClose={onClose} />);
    const target = getKeyTarget();
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    fireEvent.keyDown(target, { key: 'ArrowDown' });
    fireEvent.keyDown(target, { key: 'Enter' });
    expect((items[3] as unknown as { onClick: ReturnType<typeof vi.fn> }).onClick).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('closing returns focus to the element that had it before the menu opened', () => {
    function Harness({ open }: { open: boolean }) {
      return (
        <>
          <button data-testid="opener">opener</button>
          {open && <ContextMenu x={10} y={10} items={makeItems()} onClose={vi.fn()} />}
        </>
      );
    }
    const { rerender } = render(<Harness open={false} />);
    const opener = screen.getByTestId('opener');
    opener.focus();
    rerender(<Harness open />);
    expect(document.activeElement).toBe(screen.getByTestId('context-menu'));
    rerender(<Harness open={false} />);
    expect(document.activeElement).toBe(opener);
  });

  it('ArrowRight opens submenu on focused submenu item', async () => {
    render(<ContextMenu x={100} y={100} items={makeSubmenuItems()} onClose={vi.fn()} />);
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowDown' });
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowRight' });
    await waitFor(() => {
      expect(screen.getByTestId('context-submenu')).toBeDefined();
    });
  });

  it('ArrowRight into submenu auto-focuses first child', async () => {
    render(<ContextMenu x={100} y={100} items={makeSubmenuItems()} onClose={vi.fn()} />);
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowDown' });
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowRight' });
    await waitFor(() => {
      expect(screen.getByTestId('context-submenu')).toBeDefined();
    });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-panel-a'));
  });

  it('ArrowLeft in submenu closes it and returns focus to parent', async () => {
    render(<ContextMenu x={100} y={100} items={makeSubmenuItems()} onClose={vi.fn()} />);
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowDown' });
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowRight' });
    await waitFor(() => {
      expect(screen.getByTestId('context-submenu')).toBeDefined();
    });
    const submenu = screen.getByTestId('context-submenu');
    fireEvent.keyDown(submenu.firstElementChild as HTMLElement, { key: 'ArrowLeft' });
    await waitFor(() => {
      expect(screen.queryByTestId('context-submenu')).toBeNull();
    });
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-windows'));
  });

  it('Escape in a submenu closes only the submenu and returns focus to its parent', async () => {
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={makeSubmenuItems()} onClose={onClose} />);
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowDown' });
    fireEvent.keyDown(getKeyTarget(), { key: 'ArrowRight' });
    await waitFor(() => {
      expect(screen.getByTestId('context-submenu')).toBeDefined();
    });
    fireEvent.keyDown(screen.getByTestId('context-menu-item-panel-a'), { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByTestId('context-submenu')).toBeNull();
    });
    expect(onClose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(screen.getByTestId('context-menu-item-windows'));
  });

  it('Escape in the root menu closes the menu', () => {
    const onClose = vi.fn();
    render(<ContextMenu x={100} y={100} items={makeItems()} onClose={onClose} />);
    fireEvent.keyDown(getKeyTarget(), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledOnce();
  });
});

describe('ContextMenu roles', () => {
  it('the menu, its items, check items, submenu parents and separators carry menu roles', async () => {
    const items: ContextMenuEntry[] = [
      ...makeSubmenuItems(),
      { type: 'check', id: 'check-on', label: 'Checked', checked: true, onClick: vi.fn() },
      { type: 'check', id: 'check-off', label: 'Unchecked', checked: false, onClick: vi.fn() },
    ];
    render(<ContextMenu x={100} y={100} items={items} onClose={vi.fn()} />);
    const menu = screen.getByTestId('context-menu');
    expect(menu).toHaveAttribute('role', 'menu');
    expect(screen.getByRole('menuitem', { name: 'Action' })).toBe(screen.getByTestId('context-menu-item-action'));
    expect(screen.getByRole('menuitemcheckbox', { name: /Checked/ })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('menuitemcheckbox', { name: /Unchecked/ })).toHaveAttribute('aria-checked', 'false');
    const parent = screen.getByTestId('context-menu-item-windows');
    expect(parent).toHaveAttribute('role', 'menuitem');
    expect(parent).toHaveAttribute('aria-haspopup', 'menu');
    expect(parent).toHaveAttribute('aria-expanded', 'false');
    expect(within(menu).getAllByRole('separator')).toHaveLength(1);

    fireEvent.keyDown(parent, { key: 'ArrowDown' });
    fireEvent.keyDown(parent, { key: 'ArrowRight' });
    await waitFor(() => expect(screen.getByTestId('context-submenu')).toBeDefined());
    expect(parent).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByTestId('context-submenu')).toHaveAttribute('role', 'menu');
    expect(screen.getByRole('menu', { name: 'Windows' })).toBe(screen.getByTestId('context-submenu'));
  });

  it('uses the new look: panel radius, elevated surface, 30 px items with a 6 px radius', () => {
    render(<ContextMenu x={100} y={100} items={makeItems()} onClose={vi.fn()} />);
    const menu = screen.getByTestId('context-menu').className.split(/\s+/);
    expect(menu).toEqual(expect.arrayContaining(['rounded-bb-panel', 'bg-bb-surface-elevated', 'shadow-bb-popover']));
    expect(menu).not.toContain('rounded-[9px]');
    const row = screen.getByTestId('context-menu-item-copy').className.split(/\s+/);
    expect(row).toEqual(expect.arrayContaining(['h-[30px]', 'rounded-[6px]', 'text-label', 'text-bb-text-soft']));
    // The focused row is highlighted with the soft accent, tinted per theme as in the mockup.
    fireEvent.keyDown(screen.getByTestId('context-menu'), { key: 'ArrowDown' });
    const focused = screen.getByTestId('context-menu-item-cut').className.split(/\s+/);
    expect(focused).toEqual(expect.arrayContaining(['bg-bb-accent/[0.14]', "[html[data-theme='light']_&]:bg-bb-accent/10"]));
    expect(screen.getByText(formatHotkeyLabel('Ctrl+X', isMacPlatform())).className).toContain('text-hint');
  });
});

describe('ContextMenu disabled submenu', () => {
  function disabledSubmenu(extra: Partial<ContextMenuSubmenu> = {}): ContextMenuEntry[] {
    return [
      { id: 'first', label: 'First', onClick: vi.fn() },
      {
        type: 'submenu',
        id: 'similar',
        label: 'Similar',
        children: [{ id: 'child', label: 'Child', onClick: vi.fn() }],
        ...extra,
      },
    ];
  }

  it('a disabled submenu parent is disabled and does not open by hover, click or key', async () => {
    render(<ContextMenu x={100} y={100} items={disabledSubmenu({ disabled: true })} onClose={vi.fn()} />);
    const parent = screen.getByTestId('context-menu-item-similar');
    expect(parent).toBeDisabled();
    fireEvent.mouseEnter(parent.parentElement!);
    fireEvent.click(parent);
    fireEvent.keyDown(screen.getByTestId('context-menu-item-first'), { key: 'ArrowDown' });
    fireEvent.keyDown(screen.getByTestId('context-menu-item-first'), { key: 'ArrowDown' });
    fireEvent.keyDown(screen.getByTestId('context-menu-item-first'), { key: 'ArrowRight' });
    fireEvent.keyDown(screen.getByTestId('context-menu-item-first'), { key: 'Enter' });
    await new Promise((r) => setTimeout(r, 150));
    expect(screen.queryByTestId('context-submenu')).toBeNull();
    expect(screen.queryByText('Child')).toBeNull();
  });

  it('a submenu parent whose children are all disabled is disabled', () => {
    render(
      <ContextMenu
        x={100}
        y={100}
        items={disabledSubmenu({ children: [{ id: 'child', label: 'Child', disabled: true, onClick: vi.fn() }] })}
        onClose={vi.fn()}
      />,
    );
    expect(screen.getByTestId('context-menu-item-similar')).toBeDisabled();
  });

  it('an enabled submenu parent opens on click', async () => {
    render(<ContextMenu x={100} y={100} items={disabledSubmenu()} onClose={vi.fn()} />);
    const parent = screen.getByTestId('context-menu-item-similar');
    expect(parent).toBeEnabled();
    fireEvent.click(parent);
    await waitFor(() => expect(screen.getByTestId('context-submenu')).toBeDefined());
  });
});
