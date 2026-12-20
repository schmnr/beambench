import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent, act } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { WelcomeDialog, clipHoldMs } from '../WelcomeDialog';
import { shouldShowWelcome, useWelcomeStore } from '../../../stores/welcomeStore';
import { useUiStore } from '../../../stores/uiStore';
import { readFileSync } from 'node:fs';
import type { AppSettings } from '../../../types/commands';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));

const welcomeCss = readFileSync('src/components/welcome/WelcomeDialog.css', 'utf8');

const mockedInvoke = vi.mocked(invoke);
const initialWelcomeState = useWelcomeStore.getState();
const initialUiState = useUiStore.getState();
const TITLE = 'Beam Bench is free. These two sites pay for it.';

beforeEach(() => {
  mockedInvoke.mockClear();
  mockedInvoke.mockResolvedValue(null);
  useWelcomeStore.setState({ dialogOpen: true });
});

afterEach(() => {
  cleanup();
  useWelcomeStore.setState(initialWelcomeState, true);
  useUiStore.setState(initialUiState, true);
});

describe('WelcomeDialog', () => {
  it('says who pays for Beam Bench and shows both sites', () => {
    render(<WelcomeDialog />);
    expect(screen.getByRole('dialog', { name: TITLE })).toBeDefined();
    expect(screen.getByText(
      'Craftgineer and PrintCutCarve fund its development, which is why you see them each time you start.',
    )).toBeDefined();
    expect(screen.getByRole('region', { name: 'Craftgineer' })).toBeDefined();
    expect(screen.getByRole('region', { name: 'PrintCutCarve' })).toBeDefined();
  });

  it('shows the Craftgineer starting price', () => {
    render(<WelcomeDialog />);
    expect(screen.getByText('Plans from $4.99 USD a month')).toBeDefined();
    expect(screen.queryByText(/free tools/i)).toBeNull();
  });

  it('shows one animated preview per site without video playback', () => {
    render(<WelcomeDialog />);
    const previews = [...document.body.querySelectorAll('.welcome-media img')];

    expect(previews).toHaveLength(2);
    previews.forEach((preview) => expect(preview.getAttribute('src')).toContain('-preview.webp'));
    expect(document.body.querySelector('video')).toBeNull();
  });

  it('keeps a still poster for reduced motion on both previews', () => {
    render(<WelcomeDialog />);
    const sources = document.body.querySelectorAll('.welcome-media source');
    expect(sources).toHaveLength(2);
    sources.forEach((source) => {
      expect(source.getAttribute('media')).toBe('(prefers-reduced-motion: reduce)');
      expect(source.getAttribute('srcset')).toMatch(/-poster\.(png|jpg)$/);
    });
  });

  it('falls back to a static poster when an animated preview cannot decode', () => {
    render(<WelcomeDialog />);
    const preview = document.body.querySelector<HTMLImageElement>('.welcome-media img');
    expect(preview).not.toBeNull();
    fireEvent.error(preview!);
    expect(preview!.getAttribute('src')).toContain('-poster.png');
    const observer = new MutationObserver(() => {});
    observer.observe(preview!, { attributes: true, attributeFilter: ['src'] });
    fireEvent.error(preview!);
    expect(observer.takeRecords()).toHaveLength(0);
    observer.disconnect();
  });

  describe('clips', () => {
    const titles = () => screen.getAllByRole('heading', { level: 3 }).map((heading) => heading.textContent);

    beforeEach(() => { vi.useFakeTimers(); });
    afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

    it('keeps a short clip up for whole plays that add up to at least 6.5 seconds', () => {
      expect(clipHoldMs(3984)).toBe(7968);
      expect(clipHoldMs(5478)).toBe(10956);
      expect(clipHoldMs(6972)).toBe(6972);
      expect(clipHoldMs(10458)).toBe(10458);
    });

    it('starts on DecoFill and the occasion clip, with one bar per clip', () => {
      render(<WelcomeDialog />);
      expect(titles()).toEqual(['DecoFill', 'A design for every occasion']);
      expect(screen.getByText('Fill any outline with decorative artwork.')).toBeDefined();
      expect(screen.getByText('10,000+ machine-tested designs with a commercial license.')).toBeDefined();
      const bars = screen.getAllByRole('button', { name: /^Show / }).map((bar) => bar.getAttribute('aria-label'));
      expect(bars).toEqual([
        'Show DecoFill', 'Show StackLab', 'Show ReliefMaker', 'Show Photo Converter', 'Show ClockLab',
        'Show Vector Studio', 'Show A design for every occasion', 'Show Every design for $5 a month',
      ]);
    });

    it('moves to the next clip by itself, each site at its own pace', () => {
      render(<WelcomeDialog />);
      act(() => { vi.advanceTimersByTime(10457); });
      expect(titles()).toEqual(['DecoFill', 'A design for every occasion']);
      act(() => { vi.advanceTimersByTime(1); });
      expect(titles()).toEqual(['DecoFill', 'Every design for $5 a month']);
      expect(screen.getByText('The Platinum Club, billed yearly at $59.99.')).toBeDefined();
      act(() => { vi.advanceTimersByTime(498); });
      expect(titles()).toEqual(['StackLab', 'Every design for $5 a month']);
      expect(document.body.querySelector('.welcome-cg .welcome-media img')!.getAttribute('src')).toContain('stacklab');
    });

    it('keeps both preview timers on schedule across startup re-renders', () => {
      const { rerender } = render(<WelcomeDialog />);
      act(() => { vi.advanceTimersByTime(10_000); });
      rerender(<WelcomeDialog />);
      act(() => { vi.advanceTimersByTime(458); });
      expect(titles()).toEqual(['DecoFill', 'Every design for $5 a month']);
      rerender(<WelcomeDialog />);
      act(() => { vi.advanceTimersByTime(498); });
      expect(titles()).toEqual(['StackLab', 'Every design for $5 a month']);
    });

    it('returns to the first clip after the last', () => {
      render(<WelcomeDialog />);
      act(() => { vi.advanceTimersByTime(10458); });
      act(() => { vi.advanceTimersByTime(8466); });
      expect(titles()[1]).toBe('A design for every occasion');
    });

    it('jumps to a clip from its bar and marks it as the current one', () => {
      render(<WelcomeDialog />);
      const bar = screen.getByRole('button', { name: 'Show ReliefMaker' });
      fireEvent.click(bar);
      expect(titles()[0]).toBe('ReliefMaker');
      expect(bar.getAttribute('aria-current')).toBe('true');
      expect(bar.getAttribute('data-state')).toBe('current');
      expect(screen.getByRole('button', { name: 'Show DecoFill' }).getAttribute('data-state')).toBe('done');
      expect(screen.getByRole('button', { name: 'Show ClockLab' }).getAttribute('data-state')).toBe('next');
      act(() => { vi.advanceTimersByTime(7968); });
      expect(titles()[0]).toBe('Photo Converter');
    });

    it('holds still with reduced motion, and the bars still pick a clip', () => {
      vi.stubGlobal('matchMedia', (query: string) => ({ matches: query.includes('reduce') }));
      render(<WelcomeDialog />);
      act(() => { vi.advanceTimersByTime(60_000); });
      expect(titles()).toEqual(['DecoFill', 'A design for every occasion']);
      fireEvent.click(screen.getByRole('button', { name: 'Show Vector Studio' }));
      expect(titles()[0]).toBe('Vector Studio');
    });
  });

  it('tells paid members how to turn the screen off', () => {
    render(<WelcomeDialog />);
    expect(screen.getByText('Paid members skip this screen.')).toBeDefined();
    expect(screen.getByText(/Connect your account in the Library to turn it off\./)).toBeDefined();
  });

  it('closes for the session from Start working', () => {
    render(<WelcomeDialog />);
    fireEvent.click(screen.getByRole('button', { name: 'Start working' }));
    expect(useWelcomeStore.getState().dialogOpen).toBe(false);
    expect(mockedInvoke.mock.calls.find(([cmd]) => cmd === 'update_app_settings')).toBeUndefined();
  });

  it('opens the Library on its connections page from Connect an account', () => {
    render(<WelcomeDialog />);
    fireEvent.click(screen.getByRole('button', { name: 'Connect an account' }));
    expect(useUiStore.getState().libraryDrawerOpen).toBe(true);
    expect(useUiStore.getState().libraryDrawerTab).toBe('connections');
    expect(useWelcomeStore.getState().dialogOpen).toBe(false);
  });

  it('leaves an open Library open and switches a Run workspace to Design to show it', () => {
    useUiStore.setState({ workspaceMode: 'run', libraryDrawerOpen: false });
    render(<WelcomeDialog />);
    fireEvent.click(screen.getByRole('button', { name: 'Connect an account' }));
    expect(useUiStore.getState().workspaceMode).toBe('design');
    expect(useUiStore.getState().libraryDrawerOpen).toBe(true);
    cleanup();

    useWelcomeStore.setState({ dialogOpen: true });
    render(<WelcomeDialog />);
    fireEvent.click(screen.getByRole('button', { name: 'Connect an account' }));
    expect(useUiStore.getState().libraryDrawerOpen).toBe(true);
  });

  it('has no permanent opt-out control', () => {
    render(<WelcomeDialog />);
    expect(screen.queryByRole('checkbox')).toBeNull();
  });

  it('opens each product site without closing the panel', () => {
    render(<WelcomeDialog />);

    fireEvent.click(screen.getByText('Explore the tools'));
    expect(mockedInvoke).toHaveBeenCalledWith('open_external_url', {
      url: 'https://craftgineer.com',
    });
    expect(useWelcomeStore.getState().dialogOpen).toBe(true);

    fireEvent.click(screen.getByText('Browse the designs'));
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
    fireEvent.click(document.body.querySelector('.welcome-media')!);
    expect(useWelcomeStore.getState().dialogOpen).toBe(true);
  });

  it('closes on Escape pressed inside the dialog', () => {
    render(<WelcomeDialog />);
    fireEvent.keyDown(screen.getByText('Explore the tools'), { key: 'Escape' });
    expect(useWelcomeStore.getState().dialogOpen).toBe(false);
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
      const last = screen.getByRole('button', { name: 'Start working' });
      last.focus();
      fireEvent.keyDown(last, { key: 'Tab' });
      expect(document.activeElement).toBe(close);
    });

    it('wraps Shift+Tab from the first control to the last', () => {
      render(<WelcomeDialog />);
      const close = screen.getByRole('button', { name: 'Close welcome' });
      close.focus();
      fireEvent.keyDown(close, { key: 'Tab', shiftKey: true });
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Start working' }));
    });

    it('steps Tab through the controls in order and enters from the dialog itself', () => {
      render(<WelcomeDialog />);
      const dialog = screen.getByRole('dialog');
      fireEvent.keyDown(dialog, { key: 'Tab' });
      const close = screen.getByRole('button', { name: 'Close welcome' });
      expect(document.activeElement).toBe(close);
      fireEvent.keyDown(close, { key: 'Tab' });
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Show DecoFill' }));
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
      fireEvent.keyDown(screen.getByText('Explore the tools'), { key: 'v' });
      fireEvent.keyDown(screen.getByText('Explore the tools'), { key: 'Delete' });
      window.removeEventListener('keydown', seen);
      expect(seen).not.toHaveBeenCalled();
    });

    it('lets Ctrl, Cmd and Alt chords reach app shortcuts at launch', () => {
      const seen = vi.fn();
      window.addEventListener('keydown', seen);
      try {
        render(<WelcomeDialog />);
        const inside = screen.getByText('Explore the tools');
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
      expect(frame).toContain('rgb(var(--bb-bg-alt))');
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
