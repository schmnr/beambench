import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { WelcomeDialog } from '../WelcomeDialog';
import { shouldShowWelcome, useWelcomeStore } from '../../../stores/welcomeStore';
import { readFileSync } from 'node:fs';
import type { AppSettings } from '../../../types/commands';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));

const welcomeCss = readFileSync('src/components/welcome/WelcomeDialog.css', 'utf8');

const mockedInvoke = vi.mocked(invoke);
const initialWelcomeState = useWelcomeStore.getState();

beforeEach(() => {
  mockedInvoke.mockClear();
  mockedInvoke.mockResolvedValue(null);
  useWelcomeStore.setState({ dialogOpen: true });
});

afterEach(() => {
  cleanup();
  useWelcomeStore.setState(initialWelcomeState, true);
});

describe('WelcomeDialog', () => {
  it('renders both products with equal billing', () => {
    render(<WelcomeDialog />);
    expect(screen.getByRole('dialog', { name: 'From the makers of Beam Bench' })).toBeDefined();
    expect(screen.getByText('Craftgineer')).toBeDefined();
    expect(screen.getByText('PrintCutCarve')).toBeDefined();
  });

  it('positions Craftgineer around professional results, not free tools', () => {
    render(<WelcomeDialog />);
    expect(screen.getByText('Professional tools. Effortless results.')).toBeDefined();
    expect(screen.getByText('Explore professional tools')).toBeDefined();
    expect(screen.queryByText(/free tools/i)).toBeNull();
  });

  it('shows three animated Craftgineer previews without video playback', () => {
    render(<WelcomeDialog />);
    const previews = [...document.body.querySelectorAll('.welcome-cg-media img')];

    expect(previews).toHaveLength(3);
    previews.forEach((preview) => expect(preview.getAttribute('src')).toContain('-preview.webp'));
    document.body.querySelectorAll('.welcome-cg-media source').forEach((source) => {
      expect(source.getAttribute('media')).toBe('(prefers-reduced-motion: reduce)');
      expect(source.getAttribute('srcset')).toContain('-poster.png');
    });
    expect(document.body.querySelector('video')).toBeNull();
  });

  it('falls back to a static poster when an animated preview cannot decode', () => {
    render(<WelcomeDialog />);
    const preview = document.body.querySelector<HTMLImageElement>('.welcome-cg-media img');
    expect(preview).not.toBeNull();
    fireEvent.error(preview!);
    expect(preview!.getAttribute('src')).toContain('-poster.png');
  });

  it('shows PrintCutCarve examples and the Platinum Club offer', () => {
    render(<WelcomeDialog />);
    expect(document.body.querySelectorAll('.welcome-pcc-gallery img')).toHaveLength(3);
    expect(screen.getByText('Get every design for $5 a month, while you can')).toBeDefined();
    expect(screen.getByText('Platinum Club, billed yearly at $59.99')).toBeDefined();
  });

  it('has no permanent opt-out control', () => {
    render(<WelcomeDialog />);
    expect(screen.queryByRole('checkbox')).toBeNull();
  });

  it('opens each product site without closing the panel', () => {
    render(<WelcomeDialog />);

    fireEvent.click(screen.getByText('Explore professional tools'));
    expect(mockedInvoke).toHaveBeenCalledWith('open_external_url', {
      url: 'https://craftgineer.com',
    });
    expect(useWelcomeStore.getState().dialogOpen).toBe(true);

    fireEvent.click(screen.getByText('Join the Platinum Club'));
    expect(mockedInvoke).toHaveBeenCalledWith('open_external_url', {
      url: 'https://printcutcarve.com',
    });
    expect(useWelcomeStore.getState().dialogOpen).toBe(true);
  });

  it('closes for the session on Escape', () => {
    render(<WelcomeDialog />);
    fireEvent.keyDown(window, { key: 'Escape' });
    expect(useWelcomeStore.getState().dialogOpen).toBe(false);
  });

  it('closes for the session on backdrop click', () => {
    render(<WelcomeDialog />);
    fireEvent.click(screen.getByRole('dialog'));
    expect(useWelcomeStore.getState().dialogOpen).toBe(false);
  });

  it('closes for the session from the close button', () => {
    render(<WelcomeDialog />);
    fireEvent.click(screen.getByRole('button', { name: 'Close welcome' }));
    expect(useWelcomeStore.getState().dialogOpen).toBe(false);
  });

  it('never persists an opt-out when dismissed', () => {
    render(<WelcomeDialog />);
    fireEvent.keyDown(window, { key: 'Escape' });
    const settingsCall = mockedInvoke.mock.calls.find(([cmd]) => cmd === 'update_app_settings');
    expect(settingsCall).toBeUndefined();
  });

  it('lets a click inside the dialog stay open', () => {
    render(<WelcomeDialog />);
    fireEvent.click(screen.getByRole('heading', { level: 2 }));
    fireEvent.click(screen.getByText('Craftgineer'));
    expect(useWelcomeStore.getState().dialogOpen).toBe(true);
  });

  it('closes on Escape pressed inside the dialog', () => {
    render(<WelcomeDialog />);
    fireEvent.keyDown(screen.getByText('Explore professional tools'), { key: 'Escape' });
    expect(useWelcomeStore.getState().dialogOpen).toBe(false);
  });

  it('keeps the same posters for reduced motion on all three previews', () => {
    render(<WelcomeDialog />);
    const sources = document.body.querySelectorAll('.welcome-cg-media source');
    expect(sources).toHaveLength(3);
    sources.forEach((source) => {
      expect(source.getAttribute('media')).toBe('(prefers-reduced-motion: reduce)');
      expect(source.getAttribute('srcset')).toMatch(/-poster\.png$/);
    });
  });

  it('is hidden for an active paid account and shown otherwise (store gate)', () => {
    const future = new Date(Date.now() + 86_400_000).toISOString();
    expect(shouldShowWelcome({} as AppSettings, future, null)).toBe(false);
    expect(shouldShowWelcome({} as AppSettings, null, future)).toBe(false);
    expect(shouldShowWelcome({} as AppSettings, null, null)).toBe(true);
  });

  describe('keyboard focus', () => {
    it('moves focus into the dialog when it opens', () => {
      render(<WelcomeDialog />);
      expect(document.activeElement).toBe(screen.getByRole('dialog'));
    });

    it('keeps Tab inside the dialog, wrapping from the last control to the first', () => {
      render(<WelcomeDialog />);
      const close = screen.getByRole('button', { name: 'Close welcome' });
      const last = screen.getByRole('button', { name: 'Join the Platinum Club' });
      last.focus();
      fireEvent.keyDown(last, { key: 'Tab' });
      expect(document.activeElement).toBe(close);
    });

    it('wraps Shift+Tab from the first control to the last', () => {
      render(<WelcomeDialog />);
      const close = screen.getByRole('button', { name: 'Close welcome' });
      close.focus();
      fireEvent.keyDown(close, { key: 'Tab', shiftKey: true });
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Join the Platinum Club' }));
    });

    it('steps Tab through the controls in order and enters from the dialog itself', () => {
      render(<WelcomeDialog />);
      const dialog = screen.getByRole('dialog');
      fireEvent.keyDown(dialog, { key: 'Tab' });
      const close = screen.getByRole('button', { name: 'Close welcome' });
      expect(document.activeElement).toBe(close);
      fireEvent.keyDown(close, { key: 'Tab' });
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Explore professional tools' }));
    });

    it('returns focus to the element that had it before the dialog opened', () => {
      const opener = document.createElement('button');
      document.body.appendChild(opener);
      opener.focus();
      const { unmount } = render(<WelcomeDialog />);
      expect(document.activeElement).not.toBe(opener);
      unmount();
      expect(document.activeElement).toBe(opener);
      opener.remove();
    });

    it('does not fail when the element that had focus is gone', () => {
      const opener = document.createElement('button');
      document.body.appendChild(opener);
      opener.focus();
      const { unmount } = render(<WelcomeDialog />);
      opener.remove();
      expect(() => unmount()).not.toThrow();
    });

    it('does not let keys typed in the dialog reach shortcut handlers', () => {
      const seen = vi.fn();
      window.addEventListener('keydown', seen);
      render(<WelcomeDialog />);
      fireEvent.keyDown(screen.getByText('Explore professional tools'), { key: 'v' });
      fireEvent.keyDown(screen.getByText('Explore professional tools'), { key: 'Delete' });
      window.removeEventListener('keydown', seen);
      expect(seen).not.toHaveBeenCalled();
    });

    it('lets Ctrl, Cmd and Alt chords reach app shortcuts at launch', () => {
      const seen = vi.fn();
      window.addEventListener('keydown', seen);
      try {
        render(<WelcomeDialog />);
        const inside = screen.getByText('Explore professional tools');
        fireEvent.keyDown(inside, { key: 'o', ctrlKey: true });
        fireEvent.keyDown(inside, { key: 'n', metaKey: true });
        fireEvent.keyDown(inside, { key: 'F4', altKey: true });
        expect(seen).toHaveBeenCalledTimes(3);
        expect(useWelcomeStore.getState().dialogOpen).toBe(true);
      } finally {
        window.removeEventListener('keydown', seen);
      }
    });
  });

  describe('frame styling', () => {
    const brandStart = welcomeCss.indexOf(' * Brand colours.');
    // The frame-level media rules close the file, after the brand palettes.
    const mediaStart = welcomeCss.indexOf('@media', brandStart);
    const frame = welcomeCss.slice(0, brandStart) + welcomeCss.slice(mediaStart);
    const brand = welcomeCss.slice(brandStart, mediaStart);

    const hardCoded = /#[0-9a-fA-F]{3,8}\b|rgba?\(\s*\d[^)]*\)|hsla?\([^)]*\)|(?<![-\w])(?:white|black)(?![-\w])/g;

    it('marks where the fixed brand colours begin and end', () => {
      expect(brandStart).toBeGreaterThan(0);
      expect(mediaStart).toBeGreaterThan(brandStart);
      expect(brand.match(hardCoded)?.length ?? 0).toBeGreaterThan(0);
      expect(welcomeCss.slice(mediaStart)).toContain('prefers-reduced-motion');
    });

    it('draws the frame from theme tokens, with no hard-coded colour except the dim backdrop', () => {
      const colours = frame.match(hardCoded) ?? [];
      expect(colours).toEqual(['rgb(0 0 0 / 0.45)']);
      expect(frame).toContain('rgb(var(--bb-surface-elevated))');
      expect(frame).toContain('var(--bb-shadow-popover)');
    });

    it('draws the close button in the muted text colour of the approved mockup', () => {
      const rule = frame.slice(frame.indexOf('.welcome-dialog-close {'));
      expect(rule.slice(0, rule.indexOf('}'))).toContain('color: rgb(var(--bb-text-muted));');
    });

    it('gives the close button a type so it never submits', () => {
      render(<WelcomeDialog />);
      expect(screen.getByRole('button', { name: 'Close welcome' }).getAttribute('type')).toBe('button');
    });
  });
});
