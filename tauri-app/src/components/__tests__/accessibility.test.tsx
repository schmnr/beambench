import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, cleanup } from '@testing-library/react';
import { MainToolbar } from '../layout/MainToolbar';
import { CreationToolbar } from '../layout/CreationToolbar';
import { useProjectStore } from '../../stores/projectStore';
import { useUndoStore } from '../../stores/undoStore';
import { useUiStore } from '../../stores/uiStore';
import { useNotificationStore } from '../../stores/notificationStore';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockReturnValue(new Promise(() => {})),
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialUndoState = useUndoStore.getState();
const initialProjectState = useProjectStore.getState();
const initialUiState = useUiStore.getState();
const initialNotificationState = useNotificationStore.getState();

afterEach(() => {
  cleanup();
  useUndoStore.setState(initialUndoState, true);
  useProjectStore.setState(initialProjectState, true);
  useUiStore.setState(initialUiState, true);
  useNotificationStore.setState(initialNotificationState, true);
});

describe('Accessibility: icon buttons have accessible names', () => {
  it('all MainToolbar buttons have aria-label or text content', () => {
    render(<MainToolbar />);
    const buttons = document.querySelectorAll('button');
    for (const btn of buttons) {
      const hasAccessibleName =
        (btn.getAttribute('aria-label') && btn.getAttribute('aria-label')!.length > 0) ||
        (btn.textContent && btn.textContent.trim().length > 0);
      expect(hasAccessibleName, `Button missing accessible name: ${btn.outerHTML.slice(0, 120)}`).toBe(true);
    }
  });

  it('all CreationToolbar buttons have aria-label or text content', () => {
    render(<CreationToolbar />);
    const buttons = document.querySelectorAll('button');
    expect(buttons.length).toBeGreaterThan(0);
    for (const btn of buttons) {
      const hasAccessibleName =
        (btn.getAttribute('aria-label') && btn.getAttribute('aria-label')!.length > 0) ||
        (btn.textContent && btn.textContent.trim().length > 0);
      expect(hasAccessibleName, `Button missing accessible name: ${btn.outerHTML.slice(0, 120)}`).toBe(true);
    }
  });
});
