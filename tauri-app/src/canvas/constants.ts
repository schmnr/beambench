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

// Trace image preview. These are drawn over the user's picture, so they are
// fixed rather than themed: each must stay visible on any image, light or dark.
// The traced paths themselves use the accent token, read at draw time.
/** Traced paths when the accent token cannot be read. */
export const TRACE_PATH_FALLBACK_STROKE = '#22d3ee';
/** Node markers (Show Points): white fill with a dark outline. */
export const TRACE_NODE_FILL = '#ffffff';
export const TRACE_NODE_OUTLINE = 'rgba(0, 0, 0, 0.75)';
/** Shade over the picture outside a selected trace boundary. */
export const TRACE_BOUNDARY_SHADE = 'rgba(0, 0, 0, 0.45)';
/** Edge of the selected trace boundary. */
export const TRACE_BOUNDARY_STROKE = '#00e5ff';
/** Transparency checkerboard behind the picture: mid greys that read against black and white artwork. */
export const TRACE_CHECKER_DARK = '#808080';
export const TRACE_CHECKER_LIGHT = '#a0a0a0';
/** CSS for the trace preview frame: the checkerboard drawn behind its canvas. */
export const TRACE_CHECKERBOARD_STYLE = {
  backgroundImage: `linear-gradient(45deg, ${TRACE_CHECKER_DARK} 25%, transparent 25%), linear-gradient(-45deg, ${TRACE_CHECKER_DARK} 25%, transparent 25%), linear-gradient(45deg, transparent 75%, ${TRACE_CHECKER_DARK} 75%), linear-gradient(-45deg, transparent 75%, ${TRACE_CHECKER_DARK} 75%)`,
  backgroundSize: '16px 16px',
  backgroundPosition: '0 0, 0 8px, 8px -8px, -8px 0px',
  backgroundColor: TRACE_CHECKER_LIGHT,
} as const;

// --- Sizes (screen pixels, constant regardless of zoom) ---
export const HANDLE_SIZE = 8;
export const HANDLE_HIT_SIZE = 12;
export const CORNER_HANDLE_RADIUS = 4.5;
export const SIDE_HANDLE_LENGTH = 16;
export const SIDE_HANDLE_THICKNESS = 5;
/** Distance from the selection edge to the middle of the slant handles. */
export const SHEAR_HANDLE_OFFSET = 15;
/** Distance from the selection edge to the middle of the rotate knob. */
export const ROTATE_KNOB_OFFSET = 24;
export const ROTATE_KNOB_RADIUS = 9.5;
export const ROTATION_SNAP_SHIFT_DEG = 15;
export const ROTATION_SNAP_CTRL_DEG = 5;
export const SELECTION_LINE_WIDTH = 1.5;
export const HANDLE_STROKE_WIDTH = 1.3;
export const ORIGIN_SIZE = 12;
export const ORIGIN_LINE_WIDTH = 1.5;
export const BED_LINE_WIDTH = 1.5;

// --- Grid ---
export const DEFAULT_GRID_SPACING_MM = 10;
export const MAJOR_GRID_INTERVAL = 5; // every 5th line is major
export const MIN_GRID_SCREEN_PX = 8; // don't draw grid lines closer than this
export const MIN_INCH_LABEL_SCREEN_PX = 20; // don't label inches closer than this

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

// --- Quality-test preview ---
/**
 * Layer colours of a generated Material, Focus or Interval test in its preview
 * window, cycled over the grid's layers. They only tell neighbouring cells
 * apart; what a cell burns (power, speed) never depends on them.
 */
export const QUALITY_TEST_LAYER_COLORS: readonly string[] = [
  '#ff6b6b',
  '#4dabf7',
  '#69db7c',
  '#ffd43b',
  '#9775fa',
  '#f783ac',
];

// --- Job preview ---
/**
 * Burn colours of layers without a colour tag in the Preview window, cycled by
 * layer order (the same values as the main canvas renderer's). They belong to
 * the job drawing, not the chrome, so they do not follow the canvas theme.
 */
export const PREVIEW_DEFAULT_LAYER_COLORS: readonly string[] = [
  '#ff6b6b',
  '#ffa94d',
  '#ffd43b',
  '#69db7c',
  '#4dabf7',
  '#9775fa',
  '#f783ac',
  '#20c997',
];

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
  /** Accent for canvas chrome: selection outline, handle edges, marquee, guides. */
  accent: string;
  selectionStroke: string;
  handleFill: string;
  handleStroke: string;
  rubberBandStroke: string;
  rubberBandFill: string;
  /**
   * Position marker colour per machine state. Follows the BED tone: the light
   * theme's state colours on a white bed, the dark theme's on a dark bed, so
   * the marker stays readable on the surface it sits on.
   */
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

// Marker colours: the same values as the `--bb-*` state tokens in index.css
// (text-dim, state-ready, accent, warning, error). The dark theme's values
// are for the dark bed, the light theme's for the white bed.
const DARK_BED_MARKER_COLORS: Record<CanvasMarkerTone, string> = {
  neutral: '#74838a',
  ready: '#3ddc97',
  running: '#2dd4de',
  paused: '#f59e0b',
  alarm: '#dc2626',
};
const WHITE_BED_MARKER_COLORS: Record<CanvasMarkerTone, string> = {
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
};
const LIGHT_APP_SURROUND = {
  canvasBg: '#cbd5d7',
  bedShadowColor: 'rgba(24, 33, 43, 0.28)',
  rulerBg: '#e4eaeb',
  rulerText: '#566a6f',
  rulerTick: '#9aa9ac',
};
const DARK_BED = {
  bedFill: '#20282b',
  bedStroke: '#3a464b',
  gridLine: '#2c363a',
  gridLineMajor: '#414e53',
  markerColors: DARK_BED_MARKER_COLORS,
  // The glow stays faint enough that the running ring keeps 3:1 against it.
  markerGlow: 'rgba(45, 212, 222, 0.3)',
  markerGlowEdge: 'rgba(45, 212, 222, 0)',
};
const WHITE_BED_MARKER = {
  markerColors: WHITE_BED_MARKER_COLORS,
  markerGlow: 'rgba(0, 115, 148, 0.25)',
  markerGlowEdge: 'rgba(0, 115, 148, 0)',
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
  // Artwork for a white bed is dark. Parked beside the bed it must still show,
  // so this surround is a mid slate, not the near-black of the dark bed look.
  canvasBg: '#5f6c72',
  ...SHARED_CHROME,
  ...WHITE_BED_MARKER,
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
  ...WHITE_BED_MARKER,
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
