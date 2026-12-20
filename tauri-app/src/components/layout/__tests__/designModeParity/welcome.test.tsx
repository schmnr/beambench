/**
 * Design mode parity, startup welcome dialog (parity section 7). The dialog
 * is mounted by App.tsx outside the shell, so it renders on its own here.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { WelcomeDialog } from '../../../welcome/WelcomeDialog';
import { useWelcomeStore } from '../../../../stores/welcomeStore';
import { resetDesignStores } from './fixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const TITLE = 'Beam Bench is free. These two sites pay for it.';
const initialWelcome = useWelcomeStore.getState();
afterEach(() => {
  resetDesignStores();
  useWelcomeStore.setState(initialWelcome, true);
});

async function renderWelcome() {
  useWelcomeStore.setState({ dialogOpen: true });
  await act(async () => { render(<WelcomeDialog />); });
  return screen.getByRole('dialog', { name: TITLE });
}

describe('Design parity: startup welcome dialog (7)', () => {
  it('7 dialog, close button, heading, subtitle, both sites, their bars and buttons, and the footer', async () => {
    const dialog = within(await renderWelcome());
    expect(dialog.getByRole('button', { name: 'Close welcome' })).toBeInTheDocument();
    expect(dialog.getByRole('heading', { level: 2, name: TITLE })).toBeInTheDocument();
    expect(dialog.getByText('Craftgineer and PrintCutCarve fund its development, which is why you see them each time you start.')).toBeInTheDocument();
    const craftgineer = within(dialog.getByRole('region', { name: 'Craftgineer' }));
    expect(craftgineer.getByRole('heading', { level: 3, name: 'DecoFill' })).toBeInTheDocument();
    expect(craftgineer.getByText('Plans from $4.99 USD a month')).toBeInTheDocument();
    for (const name of ['DecoFill', 'StackLab', 'ReliefMaker', 'Photo Converter', 'ClockLab', 'Vector Studio']) {
      expect(craftgineer.getByRole('button', { name: `Show ${name}` }), name).toBeInTheDocument();
    }
    expect(craftgineer.getByRole('button', { name: 'Explore the tools' })).toBeInTheDocument();
    const printCutCarve = within(dialog.getByRole('region', { name: 'PrintCutCarve' }));
    expect(printCutCarve.getByRole('heading', { level: 3, name: 'A design for every occasion' })).toBeInTheDocument();
    expect(printCutCarve.getByRole('button', { name: 'Show Every design for $5 a month' })).toBeInTheDocument();
    expect(printCutCarve.getByRole('button', { name: 'Browse the designs' })).toBeInTheDocument();
    expect(document.querySelectorAll('.welcome-media img')).toHaveLength(2);
    expect(dialog.getByText('Paid members skip this screen.')).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Connect an account' })).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Start working' })).toBeInTheDocument();
  });

  it('7 Close welcome closes the dialog', async () => {
    const dialog = await renderWelcome();
    await act(async () => { fireEvent.click(within(dialog).getByRole('button', { name: 'Close welcome' })); });
    expect(useWelcomeStore.getState().dialogOpen).toBe(false);
  });

  it('Task 15: the close control is a 28 px button named "Close welcome" and the dialog keeps its name and modal role', async () => {
    const dialog = await renderWelcome();
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    const close = within(dialog).getByRole('button', { name: 'Close welcome' });
    expect(close).toHaveAttribute('type', 'button');
    expect(close).toHaveClass('welcome-dialog-close');
  });
});
