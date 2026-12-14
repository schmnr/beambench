import { readFileSync } from 'node:fs';
import { describe, expect, it, vi } from 'vitest';
import {
  CANVAS_THEMES,
  DARK_APP_DARK_BED_THEME,
  DARK_APP_WHITE_BED_THEME,
  LIGHT_APP_DARK_BED_THEME,
  LIGHT_APP_WHITE_BED_THEME,
  RULER_FONT,
  selectCanvasTheme,
  type CanvasMarkerTone,
  type CanvasTheme,
} from '../constants';
import { CanvasRenderer, type RenderParams } from '../CanvasRenderer';
import { drawBed, drawRulers } from '../drawWorkspace';
import { drawLaserPositionMarker } from '../drawLaserMarker';
import { worldToScreen } from '../ViewportTransform';
import { makeLayer, makeProjectObject } from '../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

type Entry = { kind: 'call'; name: string; args: unknown[] } | { kind: 'set'; name: string; value: unknown };

/** A 2D context that records every method call and property write, in order. */
function recordingCtx(options: { pixelScale?: number } = {}) {
  const log: Entry[] = [];
  const state: Record<string, unknown> = { shadowBlur: 0, shadowColor: 'transparent', shadowOffsetX: 0, shadowOffsetY: 0 };
  const returns: Record<string, (...args: unknown[]) => unknown> = {
    measureText: () => ({ width: 10 }),
    getTransform: () => ({ a: options.pixelScale ?? 1, b: 0, c: 0, d: options.pixelScale ?? 1, e: 0, f: 0 }),
    createRadialGradient: () => ({ addColorStop: vi.fn() }),
    getImageData: () => ({ data: new Uint8ClampedArray(4) }),
    getLineDash: () => [],
  };
  const canvas = document.createElement('canvas');
  const ctx = new Proxy({} as Record<string, unknown>, {
    get(_target, prop: string) {
      if (prop === 'canvas') return canvas;
      if (prop in state) return state[prop];
      return (...args: unknown[]) => {
        log.push({ kind: 'call', name: prop, args });
        return returns[prop]?.(...args);
      };
    },
    set(_target, prop: string, value) {
      state[prop] = value;
      log.push({ kind: 'set', name: prop, value });
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
  return { ctx, log, state };
}

function luminance(hex: string): number {
  const value = hex.replace('#', '');
  const channels = [0, 2, 4].map((offset) => parseInt(value.slice(offset, offset + 2), 16) / 255);
  const [r, g, b] = channels.map((c) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** Flatten an `rgba(r, g, b, a)` colour over an opaque hex background. */
function composite(rgba: string, background: string): string {
  const [r, g, b, a] = rgba.match(/[\d.]+/g)!.map(Number);
  const bg = [1, 3, 5].map((offset) => parseInt(background.slice(offset, offset + 2), 16));
  return '#' + [r, g, b].map((c, i) => Math.round(a * c + (1 - a) * bg[i]).toString(16).padStart(2, '0')).join('');
}

function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

const ALL_THEMES: CanvasTheme[] = [
  DARK_APP_WHITE_BED_THEME,
  DARK_APP_DARK_BED_THEME,
  LIGHT_APP_WHITE_BED_THEME,
  LIGHT_APP_DARK_BED_THEME,
];

describe('canvas theme objects', () => {
  it('has four looks with one shape and no empty colours', () => {
    expect(Object.keys(CANVAS_THEMES).sort()).toEqual([
      'dark-app-dark-bed',
      'dark-app-white-bed',
      'light-app-dark-bed',
      'light-app-white-bed',
    ]);
    const keys = Object.keys(DARK_APP_WHITE_BED_THEME).sort();
    for (const theme of ALL_THEMES) {
      expect(Object.keys(theme).sort()).toEqual(keys);
      expect(Object.keys(theme.markerColors).sort()).toEqual(['alarm', 'neutral', 'paused', 'ready', 'running']);
      for (const [key, value] of Object.entries(theme)) {
        if (typeof value === 'string') expect(value, key).not.toBe('');
      }
    }
  });

  it.each(ALL_THEMES)('$id: ruler text and grid lines are readable on their backgrounds', (theme) => {
    expect(contrast(theme.rulerText, theme.rulerBg)).toBeGreaterThanOrEqual(4.5);
    const major = contrast(theme.gridLineMajor, theme.bedFill);
    const minor = contrast(theme.gridLine, theme.bedFill);
    expect(major).toBeGreaterThanOrEqual(1.3);
    expect(minor).toBeGreaterThanOrEqual(1.1);
    expect(minor).toBeLessThan(major);
  });

  it('picks the bed from the dark background switch and the surround from the app theme (D2)', () => {
    expect(selectCanvasTheme('light', false)).toBe(LIGHT_APP_WHITE_BED_THEME);
    expect(selectCanvasTheme('light', true)).toBe(LIGHT_APP_DARK_BED_THEME);
    expect(selectCanvasTheme('dark', false)).toBe(DARK_APP_WHITE_BED_THEME);
    expect(selectCanvasTheme('dark', true)).toBe(DARK_APP_DARK_BED_THEME);
    // Bed follows the switch only; surround and rulers follow the app theme only.
    expect(DARK_APP_WHITE_BED_THEME.bedFill).not.toBe(DARK_APP_DARK_BED_THEME.bedFill);
    expect(LIGHT_APP_DARK_BED_THEME.bedFill).toBe(DARK_APP_DARK_BED_THEME.bedFill);
    expect(LIGHT_APP_WHITE_BED_THEME.canvasBg).toBe(LIGHT_APP_DARK_BED_THEME.canvasBg);
    expect(DARK_APP_WHITE_BED_THEME.rulerBg).toBe(DARK_APP_DARK_BED_THEME.rulerBg);
    expect(DARK_APP_WHITE_BED_THEME.canvasBg).not.toBe(LIGHT_APP_WHITE_BED_THEME.canvasBg);
  });

  it('keeps dark artwork visible beside a white bed, and the bed distinct from its surround', () => {
    for (const theme of [DARK_APP_WHITE_BED_THEME, LIGHT_APP_WHITE_BED_THEME]) {
      expect(contrast('#000000', theme.canvasBg), theme.id).toBeGreaterThanOrEqual(3);
      expect(contrast(theme.bedFill, theme.canvasBg), theme.id).toBeGreaterThanOrEqual(1.4);
    }
    expect(contrast(DARK_APP_WHITE_BED_THEME.bedFill, DARK_APP_WHITE_BED_THEME.canvasBg)).toBeGreaterThanOrEqual(4.5);
  });

  it('uses white handles with an accent edge in every look', () => {
    for (const theme of ALL_THEMES) {
      expect(theme.handleFill).toBe('#ffffff');
      expect(theme.handleStroke).toBe(theme.accent);
      expect(theme.selectionStroke).toBe(theme.accent);
      expect(theme.rubberBandStroke).toBe(theme.accent);
    }
  });

  it.each(ALL_THEMES)('$id: every marker tone reads at 3:1 on the bed, also over the running glow', (theme) => {
    for (const [tone, color] of Object.entries(theme.markerColors)) {
      expect(contrast(color, theme.bedFill), tone).toBeGreaterThanOrEqual(3);
    }
    // The glow's strongest point is its centre: the running ring and dot sit on it.
    const glowAt = composite(theme.markerGlow, theme.bedFill);
    expect(contrast(theme.markerColors.running, glowAt)).toBeGreaterThanOrEqual(3);
  });

  it('takes marker colours from the bed tone, using the state token values of the matching theme', () => {
    const css = readFileSync('src/index.css', 'utf8');
    const tokens = (scheme: 'dark' | 'light') => {
      const block = css.slice(css.indexOf(`html[data-theme='${scheme}']`));
      const read = (name: string) => {
        const match = block.match(new RegExp(`${name}:\\s*(\\d+)\\s+(\\d+)\\s+(\\d+)`));
        if (!match) throw new Error(`missing ${name}`);
        return '#' + match.slice(1, 4).map((part) => Number(part).toString(16).padStart(2, '0')).join('');
      };
      return {
        neutral: read('--bb-text-dim'),
        ready: read('--bb-state-ready'),
        running: read('--bb-accent'),
        paused: read('--bb-warning'),
        alarm: read('--bb-error'),
      };
    };
    expect(DARK_APP_WHITE_BED_THEME.markerColors).toEqual(tokens('light'));
    expect(LIGHT_APP_WHITE_BED_THEME.markerColors).toEqual(tokens('light'));
    expect(DARK_APP_DARK_BED_THEME.markerColors).toEqual(tokens('dark'));
    expect(LIGHT_APP_DARK_BED_THEME.markerColors).toEqual(tokens('dark'));
  });
});

describe('bed shadow', () => {
  it('scales the shadow by the device pixel ratio and resets it straight after the bed fill', () => {
    const { ctx, log, state } = recordingCtx({ pixelScale: 2 });
    drawBed(ctx, { bed_width_mm: 100, bed_height_mm: 100, origin: 'top_left' }, { offset: { x: 0, y: 0 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 }, LIGHT_APP_WHITE_BED_THEME);
    const fill = log.findIndex((entry) => entry.kind === 'call' && entry.name === 'fillRect');
    const stroke = log.findIndex((entry) => entry.kind === 'call' && entry.name === 'strokeRect');
    const before = log.slice(0, fill);
    expect(before).toContainEqual({ kind: 'set', name: 'shadowBlur', value: 40 });
    expect(before).toContainEqual({ kind: 'set', name: 'shadowOffsetY', value: 12 });
    expect(before).toContainEqual({ kind: 'set', name: 'shadowColor', value: LIGHT_APP_WHITE_BED_THEME.bedShadowColor });
    const between = log.slice(fill, stroke);
    expect(between).toContainEqual({ kind: 'set', name: 'shadowBlur', value: 0 });
    expect(between).toContainEqual({ kind: 'set', name: 'shadowColor', value: 'transparent' });
    expect(state.shadowOffsetY).toBe(0);
    expect(state.shadowOffsetX).toBe(0);
  });

  it('has no shadow left on when the grid and artwork draw in the base scene', () => {
    const { ctx, log } = recordingCtx({ pixelScale: 2 });
    const renderer = new CanvasRenderer(ctx);
    const layer = makeLayer({ id: 'l1' });
    const object = makeProjectObject({ id: 'o1', layer_id: 'l1', bounds: { min: { x: 10, y: 10 }, max: { x: 50, y: 40 } } });
    const params: RenderParams = {
      workspace: { bed_width_mm: 200, bed_height_mm: 150, origin: 'top_left' },
      objects: [object],
      layers: [layer],
      selectedObjectIds: [],
      vp: { offset: { x: 100, y: 75 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 },
      gridVisible: true,
      gridSpacingMm: 10,
      toolOverlay: { type: 'none' },
      theme: DARK_APP_WHITE_BED_THEME,
    };
    renderer.renderBaseScene(params);

    // Walk the log tracking the shadow state; every draw after the bed fill
    // must happen with the shadow off.
    let blur = 0;
    let color: unknown = 'transparent';
    let bedFilled = false;
    let drawsAfterBed = 0;
    for (const entry of log) {
      if (entry.kind === 'set' && entry.name === 'shadowBlur') blur = entry.value as number;
      if (entry.kind === 'set' && entry.name === 'shadowColor') color = entry.value;
      if (entry.kind !== 'call') continue;
      if (!['fill', 'fillRect', 'stroke', 'strokeRect', 'fillText', 'drawImage'].includes(entry.name)) continue;
      if (blur > 0) {
        // Only the bed fill itself may carry the shadow.
        expect(entry.name).toBe('fillRect');
        expect(bedFilled).toBe(false);
        bedFilled = true;
        continue;
      }
      if (bedFilled) {
        drawsAfterBed += 1;
        expect(color).toBe('transparent');
      }
    }
    expect(bedFilled).toBe(true);
    // Grid lines, artwork and rulers all drew after it.
    expect(drawsAfterBed).toBeGreaterThan(10);
  });
});

describe('rulers', () => {
  it('label in Geist with the app-theme ruler colours', () => {
    const { ctx, log } = recordingCtx();
    drawRulers(ctx, { bed_width_mm: 400, bed_height_mm: 300, origin: 'top_left' }, { offset: { x: 0, y: 0 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 }, 10, LIGHT_APP_DARK_BED_THEME);
    expect(RULER_FONT).toContain('"Geist Variable"');
    expect(log).toContainEqual({ kind: 'set', name: 'font', value: RULER_FONT });
    expect(log).toContainEqual({ kind: 'set', name: 'fillStyle', value: LIGHT_APP_DARK_BED_THEME.rulerBg });
    expect(log).toContainEqual({ kind: 'set', name: 'fillStyle', value: LIGHT_APP_DARK_BED_THEME.rulerText });
    expect(log).toContainEqual({ kind: 'set', name: 'strokeStyle', value: LIGHT_APP_DARK_BED_THEME.rulerTick });
  });
});

describe('laser position marker', () => {
  const tones: CanvasMarkerTone[] = ['neutral', 'ready', 'running', 'paused', 'alarm'];

  it.each(tones)('draws ring, dot and ticks in the %s colour', (tone) => {
    const { ctx, log } = recordingCtx();
    drawLaserPositionMarker(ctx, { x: 100, y: 50 }, DARK_APP_WHITE_BED_THEME, tone);
    const color = DARK_APP_WHITE_BED_THEME.markerColors[tone];
    expect(log).toContainEqual({ kind: 'set', name: 'strokeStyle', value: color });
    expect(log).toContainEqual({ kind: 'set', name: 'fillStyle', value: color });
    const arcs = log.filter((entry) => entry.kind === 'call' && entry.name === 'arc').map((entry) => (entry as { args: unknown[] }).args.slice(0, 3));
    expect(arcs).toContainEqual([100, 50, 6.5]);
    expect(arcs).toContainEqual([100, 50, 2]);
    const moves = log.filter((entry) => entry.kind === 'call' && entry.name === 'moveTo').map((entry) => (entry as { args: unknown[] }).args);
    expect(moves).toEqual([[87, 50], [113, 50], [100, 37], [100, 63]]);
    const glow = log.some((entry) => entry.kind === 'call' && entry.name === 'createRadialGradient');
    expect(glow).toBe(tone === 'running');
  });

  it('is drawn in the base scene at the same spot, coloured by the machine state', () => {
    const { ctx, log } = recordingCtx();
    const renderer = new CanvasRenderer(ctx);
    const vp = { offset: { x: 0, y: 0 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 };
    renderer.renderBaseScene({
      workspace: { bed_width_mm: 200, bed_height_mm: 150, origin: 'top_left' },
      objects: [],
      layers: [],
      selectedObjectIds: [],
      vp,
      gridVisible: false,
      gridSpacingMm: 10,
      toolOverlay: { type: 'none' },
      theme: LIGHT_APP_WHITE_BED_THEME,
      showLastPosition: true,
      laserPosition: { x: 50, y: 25 },
      laserMarkerTone: 'alarm',
    });
    // Same position maths as before: the world point through worldToScreen.
    const at = worldToScreen({ x: 50, y: 25 }, vp);
    const arcs = log.filter((entry) => entry.kind === 'call' && entry.name === 'arc').map((entry) => (entry as { args: unknown[] }).args.slice(0, 3));
    expect(arcs).toContainEqual([at.x, at.y, 6.5]);
    expect(log).toContainEqual({ kind: 'set', name: 'strokeStyle', value: LIGHT_APP_WHITE_BED_THEME.markerColors.alarm });
  });
});
