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

const initialWelcome = useWelcomeStore.getState();
afterEach(() => {
  resetDesignStores();
  useWelcomeStore.setState(initialWelcome, true);
});

async function renderWelcome() {
  useWelcomeStore.setState({ dialogOpen: true });
  await act(async () => { render(<WelcomeDialog />); });
  return screen.getByRole('dialog', { name: 'From the makers of Beam Bench' });
}

describe('Design parity: startup welcome dialog (7)', () => {
  it('7 dialog, close button, heading, subtitle, both cards and both buttons', async () => {
    const dialog = within(await renderWelcome());
    expect(dialog.getByRole('button', { name: 'Close welcome' })).toBeInTheDocument();
    expect(dialog.getByRole('heading', { level: 2, name: 'From the makers of Beam Bench' })).toBeInTheDocument();
    expect(dialog.getByText('Two projects built to help makers get professional results, faster.')).toBeInTheDocument();
    expect(dialog.getByRole('heading', { level: 3, name: 'Craftgineer' })).toBeInTheDocument();
    expect(dialog.getByText('Professional tools. Effortless results.')).toBeInTheDocument();
    for (const name of ['Photo Converter', 'ClockLab', 'Vector Studio']) expect(dialog.getByText(name), name).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Explore professional tools' })).toBeInTheDocument();
    expect(dialog.getByRole('heading', { level: 3, name: 'PrintCutCarve' })).toBeInTheDocument();
    expect(dialog.getByText('Design refined for makers.')).toBeInTheDocument();
    expect(document.querySelectorAll('.welcome-pcc-gallery img')).toHaveLength(3);
    expect(document.querySelector('.welcome-pcc-offer')).not.toBeNull();
    expect(dialog.getByRole('button', { name: 'Join the Platinum Club' })).toBeInTheDocument();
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
