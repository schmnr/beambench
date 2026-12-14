import '@testing-library/jest-dom/vitest';
import { beforeEach, afterEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { LibraryDrawer } from '../LibraryDrawer';
import { tabButtonClass } from '../../shared/TabBar';
import {
  useConnectedLibraryStore as cg,
  usePrintcutcarveLibraryStore as pcc,
} from '../../../stores/connectedLibraryStore';
import { useUiStore } from '../../../stores/uiStore';
vi.mock('../../panels/CraftgineerPanel', () => ({
  CraftgineerPanel: ({ provider, connections }: { provider: string; connections: boolean }) => (
    <p>
      {provider}:{connections ? 'connections' : 'files'}
    </p>
  ),
}));
vi.mock('../../panels/ArtLibraryPanel', () => ({ ArtLibraryPanel: () => <p>Local art</p> }));
vi.mock('../../machine/MaterialLibrary', () => ({ MaterialLibrary: () => <p>Materials</p> }));
const status = {
  account: { account: { id: 'maker', displayName: 'Maker' }, access: 'active' as const },
  remembered: false,
  walletUnavailable: false,
};
beforeEach(() => {
  useUiStore.setState({ libraryDrawerOpen: true, libraryDrawerTab: 'art' });
  cg.setState({ status });
  pcc.setState({ status });
});
afterEach(cleanup);
it('shows both provider tabs and supports arrow, Home and End navigation', () => {
  render(<LibraryDrawer />);
  const tabs = screen.getAllByRole('tab');
  expect(tabs).toHaveLength(4);
  fireEvent.keyDown(tabs[0], { key: 'End' });
  expect(tabs[3]).toHaveFocus();
  expect(screen.getByText('printcutcarve:files')).toBeTruthy();
  fireEvent.keyDown(tabs[3], { key: 'ArrowLeft' });
  expect(tabs[2]).toHaveFocus();
  expect(screen.getByText('craftgineer:files')).toBeTruthy();
  fireEvent.keyDown(tabs[2], { key: 'Home' });
  expect(tabs[0]).toHaveFocus();
});
it('keeps Craftgineer visible when PrintCutCarve disconnects and offers its connection controls', () => {
  useUiStore.setState({ libraryDrawerTab: 'printcutcarve' });
  render(<LibraryDrawer />);
  act(() => pcc.setState({ status: null }));
  expect(screen.getByRole('tab', { name: 'Craftgineer' })).toBeTruthy();
  expect(screen.getByRole('tab', { name: 'PrintCutCarve' })).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByText('printcutcarve:connections')).toBeTruthy();
  fireEvent.click(screen.getByRole('tab', { name: 'Craftgineer' }));
  expect(screen.getByText('craftgineer:files')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Manage connections' }));
  fireEvent.click(screen.getByRole('button', { name: 'Craftgineer' }));
  expect(screen.getByText('craftgineer:connections')).toBeTruthy();
});
it('keeps both tabs discoverable before login and opens the library after connecting', () => {
  cg.setState({ status: null });
  pcc.setState({ status: null });
  render(<LibraryDrawer />);
  expect(screen.getAllByRole('tab')).toHaveLength(4);
  fireEvent.click(screen.getByRole('tab', { name: 'Craftgineer' }));
  expect(screen.getByText('craftgineer:connections')).toBeTruthy();
  fireEvent.click(screen.getByRole('tab', { name: 'PrintCutCarve' }));
  expect(screen.getByText('printcutcarve:connections')).toBeTruthy();
  act(() => pcc.setState({ status }));
  expect(screen.getByText('printcutcarve:files')).toBeTruthy();
  expect(screen.getByRole('tab', { name: 'PrintCutCarve' })).toHaveAttribute('aria-selected', 'true');
});
it('characterisation: tab ids, panel wiring, persisted tab, wrap-around arrows and Close', () => {
  render(<LibraryDrawer />);
  const tabs = screen.getAllByRole('tab');
  expect(tabs.map((tab) => tab.id)).toEqual(['library-tab-art', 'library-tab-materials', 'library-tab-craftgineer', 'library-tab-printcutcarve']);
  expect(tabs.map((tab) => tab.getAttribute('data-testid'))).toEqual(tabs.map((tab) => tab.id));
  tabs.forEach((tab) => expect(tab).toHaveAttribute('aria-controls', 'library-content'));
  expect(tabs.map((tab) => tab.tabIndex)).toEqual([0, -1, -1, -1]);
  expect(screen.getByRole('tabpanel')).toHaveAttribute('aria-labelledby', 'library-tab-art');
  fireEvent.keyDown(tabs[0], { key: 'ArrowLeft' });
  expect(tabs[3]).toHaveFocus();
  expect(useUiStore.getState().libraryDrawerTab).toBe('printcutcarve');
  fireEvent.keyDown(tabs[3], { key: 'ArrowRight' });
  expect(useUiStore.getState().libraryDrawerTab).toBe('art');
  fireEvent.click(screen.getByRole('tab', { name: 'Material Library' }));
  expect(useUiStore.getState().libraryDrawerTab).toBe('materials');
  expect(screen.getByText('Materials')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Close' }));
  expect(useUiStore.getState().libraryDrawerOpen).toBe(false);
});
it('characterisation: Manage connections names the panel and the provider switch keeps the tab on connections', () => {
  render(<LibraryDrawer />);
  fireEvent.click(screen.getByRole('button', { name: 'Manage connections' }));
  expect(useUiStore.getState().libraryDrawerTab).toBe('connections');
  expect(screen.getByRole('tabpanel', { name: 'Manage connections' })).not.toHaveAttribute('aria-labelledby');
  expect(screen.getAllByRole('tab').map((tab) => tab.tabIndex)).toEqual([0, -1, -1, -1]);
  expect(screen.getAllByRole('tab').every((tab) => tab.getAttribute('aria-selected') === 'false')).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'PrintCutCarve' }));
  expect(screen.getByRole('button', { name: 'PrintCutCarve' })).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByText('printcutcarve:connections')).toBeTruthy();
  expect(useUiStore.getState().libraryDrawerTab).toBe('connections');
});
it('new look: an elevated card with the shared tab look and an icon Close button', () => {
  render(<LibraryDrawer />);
  const drawer = screen.getByTestId('library-drawer');
  expect(drawer.className).toContain('bg-bb-surface-elevated');
  expect(drawer.className).toContain('shadow-bb-popover');
  expect(drawer.className).toContain('rounded-bb-panel');
  expect(screen.getByRole('tab', { name: 'Art Library' }).className).toContain(tabButtonClass(true));
  expect(screen.getByRole('tab', { name: 'Material Library' }).className).toContain(tabButtonClass(false));
  expect(screen.getByRole('button', { name: 'Close' }).querySelector('svg')).not.toBeNull();
  expect(screen.getByRole('tablist').className).toContain('grid-cols-2');
});
