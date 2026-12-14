// Visual constants for canvas rendering

/** At 100% zoom, 1mm = this many screen pixels */
export const BASE_PX_PER_MM = 2.0;

// --- Colors ---
// The workspace chrome (surround, bed, grid, rulers, origin, selection,
// handles, marquee, guides, position marker) takes its colours from the
// CanvasTheme objects at the bottom of this file. The constants here are for
// items that are not themed.
export const SHAPE_PREVIEW_STROKE = '#22c0ee';
export const SHAPE_PREVIEW_FILL = 'rgba(34, 192, 238, 0.15)';
export const RASTER_PLACEHOLDER_STROKE = '#707070';

// --- Sizes (screen pixels, constant regardless of zoom) ---
export const HANDLE_SIZE = 8;
export const HANDLE_HIT_SIZE = 12;
export const ROTATION_CORNER_OFFSET = 10;
export const SHEAR_HANDLE_OFFSET = 14;
export const ROTATION_ARC_RADIUS = 12;
export const ROTATION_SNAP_SHIFT_DEG = 15;
export const ROTATION_SNAP_CTRL_DEG = 5;
export const SELECTION_DASH = [4, 3];
/** One full dash cycle (dash + gap, twice), so the marching-ants offset wraps without a jump. */
export const SELECTION_DASH_CYCLE = 2 * (SELECTION_DASH[0] + SELECTION_DASH[1]);
export const SELECTION_LINE_WIDTH = 1.2;
export const HANDLE_STROKE_WIDTH = 1.2;
export const ORIGIN_SIZE = 12;
export const ORIGIN_LINE_WIDTH = 1.5;
export const BED_LINE_WIDTH = 1.5;

// --- Grid ---
export const DEFAULT_GRID_SPACING_MM = 10;
export const MAJOR_GRID_INTERVAL = 5; // every 5th line is major
export const MIN_GRID_SCREEN_PX = 8; // don't draw grid lines closer than this
export const MIN_INCH_GRID_SCREEN_PX = 20; // inch-mode needs a higher threshold so lines are visible

// --- Rulers ---
export const RULER_SIZE = 20;
/** Ruler label font. Geist is bundled under this family name (main.tsx). */
export const RULER_FONT = '9px "Geist Variable", system-ui, sans-serif';

// --- Zoom ---
export const MIN_ZOOM = 10;
export const MAX_ZOOM = 800;
export const ZOOM_FACTOR = 1.1;
export const ZOOM_STEP = 25;

// --- Drag ---
export const DRAG_THRESHOLD_PX = 3;

// --- Snap ---
/** Screen-pixel threshold for object-to-object snapping */
export const SNAP_THRESHOLD_PX = 5;
export const OBJECT_SNAP_PX = SNAP_THRESHOLD_PX;
export const SNAP_GUIDE_COLOR = '#ff4444';
export const SNAP_GUIDE_ALPHA = 0.6;

// --- Node editing ---
export const NODE_SIZE = 7;
export const NODE_HIT_SIZE = 10;
export const NODE_FILL = '#ffffff';
export const NODE_STROKE = '#22c0ee';
export const NODE_SELECTED_FILL = '#22c0ee';
export const NODE_SELECTED_STROKE = '#ffffff';
export const HANDLE_POINT_SIZE = 5;
export const HANDLE_POINT_FILL = '#ffffff';
export const HANDLE_POINT_STROKE = '#888888';
export const HANDLE_LINE_STROKE = '#888888';
export const HANDLE_LINE_WIDTH = 0.75;

// --- Line preview ---
export const LINE_PREVIEW_STROKE = '#22c0ee';

// --- Measure ---
export const MEASURE_LINE_STROKE = '#ffd43b';
export const MEASURE_TEXT_COLOR = '#ffd43b';

// --- Crossing selection ---
export const CROSSING_RUBBER_BAND_FILL = 'rgba(107, 255, 107, 0.1)';
export const CROSSING_RUBBER_BAND_STROKE = '#69db7c';

// --- Theme system ---
/**
 * Decision D2: the bed follows the "Dark workspace background" setting
 * (`dark_mode`), the surround and rulers follow the resolved app theme.
 * That gives four looks, one object each, all with this shape.
 */
export type CanvasAppTheme = 'light' | 'dark';
export type CanvasBedTone = 'white' | 'dark';
export type CanvasThemeId = `${CanvasAppTheme}-app-${CanvasBedTone}-bed`;
/** Machine-state colour of the laser position marker. */
export type CanvasMarkerTone = 'neutral' | 'ready' | 'running' | 'paused' | 'alarm';

export interface CanvasTheme {
  id: CanvasThemeId;
  /** Area around the bed. */
  canvasBg: string;
  bedFill: string;
  bedStroke: string;
  /** Soft drop shadow under the bed, in CSS pixels (scaled by device pixel ratio when drawn). */
  bedShadowColor: string;
  bedShadowBlur: number;
  bedShadowOffsetY: number;
  gridLine: string;
  gridLineMajor: string;
  rulerBg: string;
  rulerText: string;
  rulerTick: string;
  originStroke: string;
  /** Accent for canvas chrome: selection outline, handle edges, rotate arcs, marquee, guides. */
  accent: string;
  selectionStroke: string;
  handleFill: string;
  handleStroke: string;
  rubberBandStroke: string;
  rubberBandFill: string;
  /** Position marker colour per machine state. Replaced by the live `--bb-*` tokens in the app. */
  markerColors: Record<CanvasMarkerTone, string>;
  /** Inner colour of the marker's soft glow while running (fades to transparent). */
  markerGlow: string;
  /** Same colour as markerGlow at zero alpha, so the gradient fades without darkening. */
  markerGlowEdge: string;
}

// Shared chrome values (mockup notes 3.2 to 3.4).
const CANVAS_ACCENT = '#0b9aa3';
const CANVAS_ORIGIN = '#e5484d';
const CANVAS_HANDLE_FILL = '#ffffff';
const CANVAS_RUBBER_BAND_FILL = 'rgba(11, 154, 163, 0.1)';

// Fallback marker colours: the same values as the `--bb-*` tokens in index.css
// (state-ready, accent, warning, error, text-dim) for each app theme.
const DARK_APP_MARKER_COLORS: Record<CanvasMarkerTone, string> = {
  neutral: '#74838a',
  ready: '#3ddc97',
  running: '#2dd4de',
  paused: '#f59e0b',
  alarm: '#dc2626',
};
const LIGHT_APP_MARKER_COLORS: Record<CanvasMarkerTone, string> = {
  neutral: '#54666b',
  ready: '#067647',
  running: '#007394',
  paused: '#b54708',
  alarm: '#d92d20',
};

const DARK_APP_SURROUND = {
  canvasBg: '#090c0d',
  bedShadowColor: 'rgba(0, 0, 0, 0.55)',
  rulerBg: '#111618',
  rulerText: '#8a999e',
  rulerTick: '#3d4a4f',
  markerColors: DARK_APP_MARKER_COLORS,
  markerGlow: 'rgba(45, 212, 222, 0.55)',
  markerGlowEdge: 'rgba(45, 212, 222, 0)',
};
const LIGHT_APP_SURROUND = {
  canvasBg: '#cbd5d7',
  bedShadowColor: 'rgba(24, 33, 43, 0.28)',
  rulerBg: '#e4eaeb',
  rulerText: '#566a6f',
  rulerTick: '#9aa9ac',
  markerColors: LIGHT_APP_MARKER_COLORS,
  markerGlow: 'rgba(0, 115, 148, 0.55)',
  markerGlowEdge: 'rgba(0, 115, 148, 0)',
};
const DARK_BED = {
  bedFill: '#20282b',
  bedStroke: '#3a464b',
  gridLine: '#2c363a',
  gridLineMajor: '#414e53',
};
const SHARED_CHROME = {
  bedShadowBlur: 20,
  bedShadowOffsetY: 6,
  originStroke: CANVAS_ORIGIN,
  accent: CANVAS_ACCENT,
  selectionStroke: CANVAS_ACCENT,
  handleFill: CANVAS_HANDLE_FILL,
  handleStroke: CANVAS_ACCENT,
  rubberBandStroke: CANVAS_ACCENT,
  rubberBandFill: CANVAS_RUBBER_BAND_FILL,
};

export const DARK_APP_WHITE_BED_THEME: CanvasTheme = {
  id: 'dark-app-white-bed',
  ...DARK_APP_SURROUND,
  ...SHARED_CHROME,
  bedFill: '#fafbfc',
  bedStroke: '#c9d1d7',
  gridLine: '#e4e8ec',
  gridLineMajor: '#cfd6dc',
};

export const DARK_APP_DARK_BED_THEME: CanvasTheme = {
  id: 'dark-app-dark-bed',
  ...DARK_APP_SURROUND,
  ...SHARED_CHROME,
  ...DARK_BED,
};

export const LIGHT_APP_WHITE_BED_THEME: CanvasTheme = {
  id: 'light-app-white-bed',
  ...LIGHT_APP_SURROUND,
  ...SHARED_CHROME,
  bedFill: '#ffffff',
  bedStroke: '#c9d1d7',
  gridLine: '#e6e9ed',
  gridLineMajor: '#d0d6dc',
};

export const LIGHT_APP_DARK_BED_THEME: CanvasTheme = {
  id: 'light-app-dark-bed',
  ...LIGHT_APP_SURROUND,
  ...SHARED_CHROME,
  ...DARK_BED,
};

export const CANVAS_THEMES: Record<CanvasThemeId, CanvasTheme> = {
  'dark-app-white-bed': DARK_APP_WHITE_BED_THEME,
  'dark-app-dark-bed': DARK_APP_DARK_BED_THEME,
  'light-app-white-bed': LIGHT_APP_WHITE_BED_THEME,
  'light-app-dark-bed': LIGHT_APP_DARK_BED_THEME,
};

/** Pick the canvas look from the resolved app theme and the "Dark workspace background" switch. */
export function selectCanvasTheme(appTheme: CanvasAppTheme, darkBed: boolean): CanvasTheme {
  return CANVAS_THEMES[`${appTheme}-app-${darkBed ? 'dark' : 'white'}-bed`];
}

/** Fallback when a caller passes no theme (tests and the legacy single-pass render). */
export const DARK_THEME: CanvasTheme = DARK_APP_DARK_BED_THEME;
export const LIGHT_THEME: CanvasTheme = LIGHT_APP_WHITE_BED_THEME;

/** CSS custom property behind each marker tone, as the DOM uses them (stateColors.ts). */
export const MARKER_TONE_TOKENS: Record<CanvasMarkerTone, string> = {
  neutral: '--bb-text-dim',
  ready: '--bb-state-ready',
  running: '--bb-accent',
  paused: '--bb-warning',
  alarm: '--bb-error',
};

function tokenTripleToRgb(value: string | null | undefined): [number, number, number] | null {
  if (!value) return null;
  const parts = value.trim().split(/[\s,]+/).map(Number);
  if (parts.length < 3 || parts.slice(0, 3).some((part) => !Number.isFinite(part))) return null;
  return [parts[0], parts[1], parts[2]];
}

/**
 * Replace the marker colours with the live `--bb-*` token values ("r g b"
 * triples). Call once per theme change, never per frame. Missing tokens keep
 * the theme's fallback.
 */
export function withMachineStateTokens(
  theme: CanvasTheme,
  readToken: (name: string) => string | null | undefined,
): CanvasTheme {
  const markerColors = { ...theme.markerColors };
  let changed = false;
  for (const tone of Object.keys(MARKER_TONE_TOKENS) as CanvasMarkerTone[]) {
    const rgb = tokenTripleToRgb(readToken(MARKER_TONE_TOKENS[tone]));
    if (!rgb) continue;
    markerColors[tone] = `rgb(${rgb[0]}, ${rgb[1]}, ${rgb[2]})`;
    changed = true;
  }
  if (!changed) return theme;
  const running = tokenTripleToRgb(readToken(MARKER_TONE_TOKENS.running));
  return {
    ...theme,
    markerColors,
    markerGlow: running ? `rgba(${running[0]}, ${running[1]}, ${running[2]}, 0.55)` : theme.markerGlow,
    markerGlowEdge: running ? `rgba(${running[0]}, ${running[1]}, ${running[2]}, 0)` : theme.markerGlowEdge,
  };
}
