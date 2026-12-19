import { Profiler } from 'react';
import { act, cleanup, fireEvent, render } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { Canvas } from '../Canvas';
import { makeAppSettings, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import { useCameraStore } from '../../../stores/cameraStore';
import { useUiStore } from '../../../stores/uiStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useResolvedUiThemeStore } from '../../../theme';
import {
  DARK_APP_DARK_BED_THEME,
  DARK_APP_WHITE_BED_THEME,
  LIGHT_APP_WHITE_BED_THEME,
  RULER_FONT,
  type CanvasTheme,
} from '../../../canvas/constants';
import type { RenderParams } from '../../../canvas/CanvasRenderer';

const baseRenders: RenderParams[] = [];
const overlayRenders: RenderParams[] = [];
const invalidations = { count: 0 };

vi.mock('../../../hooks/useCanvasSize', () => ({ useCanvasSize: () => ({ width: 800, height: 600 }) }));
vi.mock('../../../canvas/CanvasRenderer', () => ({
  CanvasRenderer: class {
    invalidateBaseScene() { invalidations.count += 1; }
    renderBaseScene(params: RenderParams) { baseRenders.push(params); }
    renderToolOverlay(params: RenderParams) { overlayRenders.push(params); }
    setRenderCallback() {}
    ensureCameraOverlayImage() {}
    clearPreviewBitmapCache() {}
    clearImageCache() {}
    dispose() {}
  },
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (path: string) => path }));

const initialUi = useUiStore.getState();
const initialProject = useProjectStore.getState();
const initialApp = useAppStore.getState();
const initialCamera = useCameraStore.getState();
const initialMachine = useMachineStore.getState();
const initialTheme = useResolvedUiThemeStore.getState();

beforeEach(() => {
  baseRenders.length = 0;
  overlayRenders.length = 0;
  invalidations.count = 0;
  vi.stubGlobal('requestAnimationFrame', () => 0);
  vi.stubGlobal('cancelAnimationFrame', () => {});
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(new Proxy({}, { get: () => vi.fn() }) as CanvasRenderingContext2D);
  useUiStore.setState({ activeTool: 'select', workspaceMode: 'design' });
  useProjectStore.setState({ project: makeProject(), selectedObjectIds: [] });
  useAppStore.setState({ settings: makeAppSettings({ dark_mode: false }) });
  useResolvedUiThemeStore.setState({ resolved: 'dark' });
});

afterEach(() => {
  cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals();
  useUiStore.setState(initialUi, true);
  useProjectStore.setState(initialProject, true);
  useAppStore.setState(initialApp, true);
  useMachineStore.setState(initialMachine, true);
  useCameraStore.setState(initialCamera, true);
  useResolvedUiThemeStore.setState(initialTheme, true);
});

const lastTheme = (): CanvasTheme | undefined => baseRenders[baseRenders.length - 1]?.theme;

it('repaints the base scene once when the resolved app theme changes', () => {
  render(<Canvas />);
  expect(lastTheme()?.id).toBe(DARK_APP_WHITE_BED_THEME.id);
  const before = baseRenders.length;

  act(() => useResolvedUiThemeStore.setState({ resolved: 'light' }));

  expect(baseRenders.length).toBe(before + 1);
  expect(lastTheme()?.id).toBe(LIGHT_APP_WHITE_BED_THEME.id);
});

it('previews the solved camera placement only on its own frame and restores the saved one', () => {
  const saved = {
    transform: { translation_x: 3, translation_y: 7, scale: 1, rotation_deg: 0 },
    quality_score: 0.6, rmse_mm: 0.65, solved_at: '',
  };
  const frame = { handle_id: 'photo', file_path: '', width_px: 640, height_px: 480, media_type: 'image/png', captured_at: '' };
  useCameraStore.setState({
    refreshOverlayState: vi.fn(), overlayVisible: true,
    overlayState: { frame, alignment: saved, selected_camera_id: 'cam', calibration: null, overlay_ready: true },
  });
  render(<Canvas />);
  const scale = () => baseRenders[baseRenders.length - 1]?.cameraOverlay?.transform.scale;
  expect(scale()).toBe(1);
  const alignment = { ...saved, transform: { ...saved.transform, scale: 0.5 } };
  act(() => useCameraStore.setState({ alignmentPreview: { frameId: 'other', alignment } }));
  expect(scale()).toBe(1);
  act(() => useCameraStore.setState({ alignmentPreview: { frameId: 'photo', alignment } }));
  expect(scale()).toBe(0.5);
  act(() => useCameraStore.setState({ alignmentPreview: null }));
  expect(scale()).toBe(1);
});

it('suppresses mismatched alignment image_warp and renders preview-fit draft transform on dimension mismatch', () => {
  const savedFor3264 = {
    transform: { translation_x: 15, translation_y: 25, scale: 0.05, rotation_deg: 2 },
    image_width_px: 3264,
    image_height_px: 2448,
    image_warp: {
      output_width_px: 2000,
      output_height_px: 1500,
      homography: [1, 0, 0, 0, 1, 0, 0, 0, 1] as [number, number, number, number, number, number, number, number, number],
      radial_coefficient: 0,
      pinhole_lens: {
        focal_px: [2400, 2400] as [number, number],
        center_px: [1684, 1222] as [number, number],
        distortion: [0, 0, 0, 0, 0] as [number, number, number, number, number],
      },
    },
    quality_score: 0.99,
    rmse_mm: 0.1,
    solved_at: '2026-12-19T10:00:00Z',
  };
  const draftFit = { translation_x: 0, translation_y: 37.5, scale: 0.3125, rotation_deg: 0 };
  const mismatchedFrame = {
    handle_id: 'photo-1280',
    file_path: '',
    width_px: 1280,
    height_px: 720,
    media_type: 'image/png',
    captured_at: '2026-12-19T10:01:00Z',
  };
  useCameraStore.setState({
    refreshOverlayState: vi.fn(),
    overlayVisible: true,
    alignment: savedFor3264,
    draftOverlayTransform: draftFit,
    overlayAdjustMode: false,
    overlayDraftDirty: false,
    overlayState: {
      frame: mismatchedFrame,
      alignment: savedFor3264,
      selected_camera_id: 'cam',
      calibration: null,
      overlay_ready: false,
    },
  });

  render(<Canvas />);

  const overlay = baseRenders[baseRenders.length - 1]?.cameraOverlay;
  expect(overlay).toBeDefined();
  expect(overlay?.imageWarp).toBeNull();
  expect(overlay?.widthPx).toBe(1280);
  expect(overlay?.heightPx).toBe(720);
  expect(overlay?.transform).toEqual(draftFit);
});

it('takes the bed from the dark workspace background switch', () => {
  render(<Canvas />);
  const before = baseRenders.length;
  act(() => useAppStore.setState({ settings: makeAppSettings({ dark_mode: true }) }));
  expect(baseRenders.length).toBeGreaterThan(before);
  expect(lastTheme()?.id).toBe(DARK_APP_DARK_BED_THEME.id);
});

it('does not re-render or repaint for a machine state change while the position marker is hidden', () => {
  useUiStore.setState({ showLastPosition: false });
  let commits = 0;
  render(<Profiler id="canvas" onRender={() => { commits += 1; }}><Canvas /></Profiler>);
  const before = baseRenders.length;
  const commitsBefore = commits;
  act(() => useMachineStore.setState({ sessionState: 'alarm' }));
  act(() => useMachineStore.setState({ sessionState: 'running' }));
  expect(commits).toBe(commitsBefore);
  expect(baseRenders.length).toBe(before);
  expect(baseRenders[baseRenders.length - 1]?.laserMarkerTone).toBeUndefined();
});

it('colours a shown position marker by the machine state', () => {
  useUiStore.setState({ showLastPosition: true });
  useMachineStore.setState({ sessionState: 'ready' });
  render(<Canvas />);
  expect(baseRenders[baseRenders.length - 1]?.laserMarkerTone).toBe('ready');
  act(() => useMachineStore.setState({ sessionState: 'running' }));
  expect(baseRenders[baseRenders.length - 1]?.laserMarkerTone).toBe('running');
  act(() => useMachineStore.setState({ sessionState: 'connecting' }));
  expect(baseRenders[baseRenders.length - 1]?.laserMarkerTone).toBe('neutral');
});

it('loads the ruler font and repaints the base scene once it is available', async () => {
  let resolveLoad: (() => void) | null = null;
  const load = vi.fn(() => new Promise<void>((resolve) => { resolveLoad = resolve; }));
  Object.defineProperty(document, 'fonts', { value: { load }, configurable: true });
  const raf = vi.fn(() => 0);
  vi.stubGlobal('requestAnimationFrame', raf);
  try {
    render(<Canvas />);
    expect(load).toHaveBeenCalledWith(RULER_FONT);
    const before = baseRenders.length;
    const invalidated = invalidations.count;
    const framesBefore = raf.mock.calls.length;
    await act(async () => { resolveLoad?.(); });
    expect(invalidations.count).toBe(invalidated + 1);
    // One repaint is requested for the next frame (frames never fire in this test).
    expect(raf.mock.calls.length).toBe(framesBefore + 1);
    expect(baseRenders.length).toBe(before);
  } finally {
    delete (document as { fonts?: unknown }).fonts;
  }
});

it('tolerates a document without the font loading API', () => {
  expect('fonts' in document).toBe(false);
  expect(() => render(<Canvas />)).not.toThrow();
});

it('coalesces selection animation and continuous pointer hover to at most one overlay draw per frame', () => {
  let id = 0;
  const pending = new Map<number, FrameRequestCallback>();
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    pending.set(++id, cb);
    return id;
  });
  vi.stubGlobal('cancelAnimationFrame', (n: number) => {
    pending.delete(n);
  });
  const stepFrame = (ms: number) => {
    overlayRenders.length = 0;
    for (const [n, cb] of [...pending]) {
      if (pending.delete(n)) cb(ms);
    }
    return [...overlayRenders];
  };

  Object.defineProperty(document, 'hidden', { configurable: true, value: false });
  vi.spyOn(document, 'hasFocus').mockReturnValue(true);
  useProjectStore.setState({
    project: makeProject({ objects: [makeProjectObject({ id: 'selected' })] }),
    selectedObjectIds: ['selected'],
  });
  render(<Canvas />);
  act(() => useUiStore.setState({ viewportOffset: { x: 0, y: 0 }, zoom: 100 }));

  const counts: number[] = [];
  const dashOffsets: number[] = [];
  const overlayCanvas = document.querySelectorAll('canvas')[1];
  for (let i = 1; i <= 60; i++) {
    const event = new MouseEvent('pointermove', { bubbles: true, buttons: 0, clientX: 400 + (i % 16), clientY: 300 });
    Object.defineProperty(event, 'pointerId', { value: 1 });
    fireEvent(overlayCanvas, event);
    act(() => {
      const draws = stepFrame((i * 1000) / 60);
      counts.push(draws.length);
      for (const draw of draws) dashOffsets.push(draw.selectionDashOffset ?? 0);
    });
  }

  expect(Math.max(...counts)).toBeLessThanOrEqual(1);
  // Continuous hover updates must still be delivered (not starved by animation).
  expect(counts.reduce((sum, n) => sum + n, 0)).toBeGreaterThanOrEqual(45);
  // Selection dashes still advance across frames.
  expect(dashOffsets.some((offset) => offset > 0)).toBe(true);
});

it('keeps selection animation paused when a blurred window becomes visible again without focus', () => {
  let id = 0;
  const pending = new Map<number, FrameRequestCallback>();
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    pending.set(++id, cb);
    return id;
  });
  vi.stubGlobal('cancelAnimationFrame', (n: number) => {
    pending.delete(n);
  });
  const stepFrame = (ms: number) => {
    overlayRenders.length = 0;
    for (const [n, cb] of [...pending]) {
      if (pending.delete(n)) cb(ms);
    }
    return overlayRenders.map((draw) => draw.selectionDashOffset ?? 0);
  };

  Object.defineProperty(document, 'hidden', { configurable: true, value: false });
  vi.spyOn(document, 'hasFocus').mockReturnValue(false);
  useProjectStore.setState({
    project: makeProject({ objects: [makeProjectObject({ id: 'selected' })] }),
    selectedObjectIds: ['selected'],
  });
  render(<Canvas />);
  act(() => window.dispatchEvent(new Event('blur')));
  Object.defineProperty(document, 'hidden', { configurable: true, value: true });
  act(() => document.dispatchEvent(new Event('visibilitychange')));
  Object.defineProperty(document, 'hidden', { configurable: true, value: false });
  act(() => document.dispatchEvent(new Event('visibilitychange')));

  const offsets: number[] = [];
  for (let i = 1; i <= 60; i++) {
    act(() => {
      offsets.push(...stepFrame((i * 1000) / 60));
    });
  }
  expect(offsets.filter((offset) => offset > 0)).toHaveLength(0);
});

it('coalesces Measure tool hover and scene repaints to at most one overlay draw per frame', () => {
  let id = 0;
  const pending = new Map<number, FrameRequestCallback>();
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    pending.set(++id, cb);
    return id;
  });
  vi.stubGlobal('cancelAnimationFrame', (n: number) => {
    pending.delete(n);
  });
  const stepFrame = (ms: number) => {
    overlayRenders.length = 0;
    for (const [n, cb] of [...pending]) {
      if (pending.delete(n)) cb(ms);
    }
    return [...overlayRenders];
  };
  Object.defineProperty(document, 'hidden', { configurable: true, value: false });
  vi.spyOn(document, 'hasFocus').mockReturnValue(true);
  useUiStore.setState({ activeTool: 'measure', workspaceMode: 'design' });
  useProjectStore.setState({
    project: makeProject({ objects: [makeProjectObject({ id: 'selected' })] }),
    selectedObjectIds: ['selected'],
  });
  render(<Canvas />);
  act(() => useUiStore.setState({ viewportOffset: { x: 0, y: 0 }, zoom: 100 }));

  const counts: number[] = [];
  for (let i = 1; i <= 60; i++) {
    const event = new MouseEvent('pointermove', {
      bubbles: true,
      buttons: 0,
      clientX: 400 + (i % 16),
      clientY: 300,
    });
    Object.defineProperty(event, 'pointerId', { value: 1 });
    fireEvent(document.querySelectorAll('canvas')[1], event);
    act(() => {
      counts.push(stepFrame((i * 1000) / 60).length);
    });
  }

  expect(Math.max(...counts)).toBeLessThanOrEqual(1);
  expect(counts.reduce((a, b) => a + b, 0)).toBeGreaterThanOrEqual(45);
});
