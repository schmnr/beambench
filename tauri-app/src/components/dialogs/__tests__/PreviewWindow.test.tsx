import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, cleanup, act } from '@testing-library/react';
import { projectSheets } from '../../../canvas/sheetPreview';
import { sourceColors } from '../../../canvas/previewSources';
import { PreviewWindow } from '../PreviewWindow';
import { makeAppSettings, makeLayer, makeWorkspace } from '../../../test-utils/projectFixtures';
import { useAppStore } from '../../../stores/appStore';
import { useResolvedUiThemeStore } from '../../../theme';
import { selectCanvasTheme, type CanvasTheme } from '../../../canvas/constants';
import type { PreviewData } from '../../../types/preview';
import {
  chooseOptionByValueSync,
  optionLabels,
  optionValues,
  selectedOptionLabel,
} from '../../../test-utils/selectHelpers';

// The playback speed control: the shared Select, named "Playback speed".
const SPEED = 'Playback speed';
function speedSelect(): HTMLElement {
  return screen.getByRole('combobox', { name: SPEED });
}
function speedOptionLabels(): string[] {
  return optionLabels(SPEED);
}
function speedOptionValues(): string[] {
  return optionValues(SPEED);
}
function currentSpeedLabel(): string {
  return selectedOptionLabel(SPEED);
}
function pickSpeed(value: string): void {
  chooseOptionByValueSync(SPEED, value);
}

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

class MockResizeObserver {
  observe = vi.fn();
  unobserve = vi.fn();
  disconnect = vi.fn();
}

globalThis.ResizeObserver = MockResizeObserver as unknown as typeof ResizeObserver;

HTMLCanvasElement.prototype.getContext = vi.fn().mockReturnValue({
  clearRect: vi.fn(),
  fillRect: vi.fn(),
  strokeRect: vi.fn(),
  drawImage: vi.fn(),
  beginPath: vi.fn(),
  moveTo: vi.fn(),
  lineTo: vi.fn(),
  arc: vi.fn(),
  stroke: vi.fn(),
  fill: vi.fn(),
  save: vi.fn(),
  restore: vi.fn(),
  translate: vi.fn(),
  scale: vi.fn(),
  rotate: vi.fn(),
  setLineDash: vi.fn(),
  setTransform: vi.fn(),
  clip: vi.fn(),
  rect: vi.fn(),
  fillStyle: '',
  strokeStyle: '',
  lineWidth: 1,
}) as never;

// return the full typed PreviewData so schema drift surfaces at compile time.
function buildPreviewData(
  planId: string,
  durationSecs: number,
  overrides: Partial<PreviewData> = {},
): PreviewData {
  return {
    plan_id: planId,
    revision_hash: `${planId}-rev`,
    bounds: { min: { x: 0, y: 0 }, max: { x: durationSecs, y: 10 } },
    layers: [
      {
        layer_id: 'layer-1',
        vector_paths: [
          {
            points: [
              { x: 0, y: 0 },
              { x: durationSecs, y: 0 },
            ],
            closed: false,
            power_percent: 50,
            speed_mm_min: 60,
            sequence: 1,
          },
        ],
        raster_regions: [],
      },
    ],
    travel_moves: [],
    frame: null,
    stats: {
      total_distance_mm: durationSecs,
      travel_distance_mm: 0,
      burn_distance_mm: durationSecs,
      estimated_duration_secs: durationSecs,
      segment_count: 1,
      raster_line_count: 0,
    },
    warnings: [],
    failed_entries: [],
    ...overrides,
  };
}

describe('PreviewWindow', () => {
  beforeEach(() => {
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation(() => 1);
    vi.spyOn(window, 'cancelAnimationFrame').mockImplementation(() => undefined);
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('limits projection work and preserves vector layer IDs through depth sorting', () => {
    const data = buildPreviewData('many', 10);
    const layer = data.layers[0];
    const options = {mode: 'upright' as const, azimuth: 180, gap: 10, bend: 90};
    data.layers = [{ ...layer, vector_paths: [] }, layer, { ...layer, layer_id: 'other' }];
    const scene = projectSheets(data, options);
    expect(typeof scene !== 'string' && scene.sheets.map(s => s.index)).toEqual([2, 1]);
    data.layers = Array(65).fill(layer);
    expect(projectSheets(data, options)).toBe('sheet_limit');
    data.layers = [];
    expect(projectSheets(data, options)).toBe('no_vectors');
    data.layers = [{ ...layer, vector_paths: [{...layer.vector_paths[0], points: Array(100001).fill({x:0,y:0})}] }];
    expect(projectSheets(data, options)).toBe('sheet_limit');
  });

  it('opens a separate sheet view and bends the vector drawing without changing the job', () => {
    const data = buildPreviewData('sheets', 10);
    const original = JSON.stringify(data);
    render(<PreviewWindow data={data} previewState="current" layers={[makeLayer()]} workspace={null} onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: '3D sheet preview' }));
    const drawing = screen.getByRole('img', { name: '3D sheet preview' });
    const originalPath = drawing.querySelector('path')!.getAttribute('d');
    fireEvent.click(screen.getByRole('button', { name: 'Upright' }));
    expect(drawing.querySelector('path')!.getAttribute('d')).not.toEqual(originalPath);
    fireEvent.click(screen.getByRole('button', { name: 'Bent' }));
    expect(screen.getByRole('slider', { name: /Bend angle/ })).toBeTruthy();
    expect(drawing.querySelector('path')!.getAttribute('d')!.length).toBeGreaterThan(originalPath!.length);
    expect(JSON.stringify(data)).toBe(original);
  });

  it('shows the planned part and hole offsets even on split contours', () => {
    const data = buildPreviewData('kerf', 10);
    const path = data.layers[0].vector_paths[0];
    data.layers[0].vector_paths = [
      { ...path, sequence: 1, kerf: [0.15, false] },
      { ...path, sequence: 2, kerf: [-0.15, true] },
    ];
    render(<PreviewWindow data={data} previewState="current" layers={[makeLayer()]} workspace={null} onClose={vi.fn()} />);
    const option = screen.getByLabelText('Show kerf offsets');
    fireEvent.click(option);
    expect(screen.getByText(/Part · Outside 0.15 mm/)).toBeTruthy();
    expect(screen.getByText(/Hole · Inside 0.15 mm/)).toBeTruthy();
    fireEvent.click(option);
    expect(screen.queryByText(/Hole · Inside/)).toBeNull();
  });

  it('colors overlapping strokes by cut entry and isolates either source offline', () => {
    const layer = makeLayer();
    const entry = layer.entries[0];
    layer.entries = ['fiber', 'diode'].map(id => ({ ...entry, id, galvo: { source_id: id } }));
    const data = buildPreviewData('mixed', 10);
    const path = data.layers[0].vector_paths[0];
    data.layers[0].vector_paths = layer.entries.map(({ id }, sequence) => ({
      ...path, sequence, cut_entry_id: id,
    }));
    const ctx = document.createElement('canvas').getContext('2d')!;
    const strokes: Array<typeof ctx.strokeStyle> = [];
    vi.spyOn(ctx, 'stroke').mockImplementation(() => { strokes.push(ctx.strokeStyle); });
    render(<PreviewWindow data={data} previewState="current" layers={[layer]} workspace={null} onClose={vi.fn()} />);
    fireEvent.click(screen.getByLabelText('Color by laser source'));
    expect(strokes).toContain(sourceColors.fiber);
    expect(strokes).toContain(sourceColors.diode);
    strokes.length = 0;
    fireEvent.click(screen.getByRole('button', { name: 'Diode' }));
    expect(strokes).toContain(sourceColors.diode);
    expect(strokes).not.toContain(sourceColors.fiber);
    fireEvent.click(screen.getByRole('button', { name: 'Diode' }));
    expect(strokes).toContain(sourceColors.fiber);
  });

  it('offers the source color view only when the machine or the project uses galvo sources', () => {
    const plain = makeLayer();
    const { unmount } = render(
      <PreviewWindow data={buildPreviewData('plain', 10)} previewState="current" layers={[plain]} workspace={null} onClose={vi.fn()} />,
    );
    expect(screen.queryByLabelText('Color by laser source')).toBeNull();
    unmount();

    const assigned = makeLayer();
    assigned.entries[0] = { ...assigned.entries[0], galvo: { source_id: 'fiber' } };
    render(
      <PreviewWindow data={buildPreviewData('assigned', 10)} previewState="current" layers={[assigned]} workspace={null} onClose={vi.fn()} />,
    );
    expect(screen.getByLabelText('Color by laser source')).toBeDefined();
  });

  it('uses the color of the layer each path is on when an earlier layer has no output', () => {
    const layers = [
      makeLayer({ id: 'layer-off', color_tag: '#ff0000' }),
      makeLayer({ id: 'layer-1', color_tag: '#00ff00' }),
    ];
    const data = buildPreviewData('skipped', 10);
    data.layers[0].vector_paths = [];
    data.layers[0].raster_regions = [{
      bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } },
      line_interval_mm: 5,
      scan_axis: 'horizontal',
      overscan_mm: 0,
      sequence: 1,
      outlines: [],
      run_extents: [],
    } as unknown as PreviewData['layers'][number]['raster_regions'][number]];
    const ctx = document.createElement('canvas').getContext('2d')!;
    const painted: string[] = [];
    const record = () => { painted.push(String(ctx.fillStyle), String(ctx.strokeStyle)); };
    for (const method of ['fill', 'fillRect', 'stroke'] as const) vi.spyOn(ctx, method).mockImplementation(record);
    render(<PreviewWindow data={data} previewState="current" layers={layers} workspace={null} onClose={vi.fn()} />);

    expect(painted).toContain('#00ff00');
    expect(painted).not.toContain('#ff0000');
  });

  it('opens new preview data at the completed state', () => {
    const onClose = vi.fn();
    // use typed builders. `layers` needs the full Layer shape;
    // `workspace` needs the Workspace shape. PreviewWindow only reads a handful
    // of layer fields but typechecks against the full `Layer[]` interface.
    const layers = [makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })];
    const workspace = makeWorkspace();

    const { rerender } = render(
      <PreviewWindow
        data={buildPreviewData('plan-1', 10)}
        previewState="current"
        layers={layers}
        workspace={workspace}
        onClose={onClose}
      />,
    );

    expect(screen.getByTestId('preview-window-drag-handle')).toBeDefined();
    expect(screen.getByTestId('preview-window-resize-se')).toBeDefined();
    expect(screen.getByTestId('preview-options-help').textContent).toContain('Travel is laser-off motion');
    expect(screen.getByText('Playback: 0:10 / 0:10')).toBeDefined();

    fireEvent.click(screen.getByRole('button', { name: 'Play' }));
    expect(screen.getByRole('button', { name: 'Pause' })).toBeDefined();

    rerender(
      <PreviewWindow
        data={buildPreviewData('plan-2', 20)}
        previewState="current"
        layers={layers}
        workspace={workspace}
        onClose={onClose}
      />,
    );

    expect(screen.getByText('Playback: 0:20 / 0:20')).toBeDefined();
    expect(screen.getByRole('button', { name: 'Play' })).toBeDefined();
  });

  it('stops playback immediately from the primary pause control', () => {
    render(
      <PreviewWindow
        data={buildPreviewData('pause-plan', 10)}
        previewState="current"
        layers={[makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })]}
        workspace={makeWorkspace()}
        onClose={vi.fn()}
      />,
    );

    const transport = screen.getByTestId('preview-play-pause');
    fireEvent.click(transport);
    expect(transport.getAttribute('aria-label')).toBe('Pause');
    expect(transport.getAttribute('aria-pressed')).toBe('true');

    fireEvent.click(transport);
    expect(transport.getAttribute('aria-label')).toBe('Play');
    expect(transport.getAttribute('aria-pressed')).toBe('false');
    expect(window.cancelAnimationFrame).toHaveBeenCalled();
  });

  it('toggles playback with Space without hijacking form controls', () => {
    render(
      <PreviewWindow
        data={buildPreviewData('keyboard-plan', 10)}
        previewState="current"
        layers={[makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })]}
        workspace={makeWorkspace()}
        onClose={vi.fn()}
      />,
    );

    fireEvent.keyDown(window, { key: ' ', code: 'Space' });
    expect(screen.getByTestId('preview-play-pause').getAttribute('aria-label')).toBe('Pause');

    fireEvent.keyDown(window, { key: ' ', code: 'Space' });
    expect(screen.getByTestId('preview-play-pause').getAttribute('aria-label')).toBe('Play');

    fireEvent.keyDown(speedSelect(), { key: ' ', code: 'Space' });
    expect(screen.getByTestId('preview-play-pause').getAttribute('aria-label')).toBe('Play');
  });

  it('formats long preview totals and playback positions as hours', () => {
    const layers = [makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })];
    render(
      <PreviewWindow
        data={buildPreviewData('long-plan', 4 * 3600 + 5 * 60 + 6)}
        previewState="current"
        layers={layers}
        workspace={makeWorkspace()}
        onClose={vi.fn()}
      />,
    );

    expect(screen.getByText('Duration: 4:05:06')).toBeDefined();
    expect(screen.getByText('Playback: 4:05:06 / 4:05:06')).toBeDefined();
  });

  it('keeps the job duration and scrubber position when travel visibility changes', () => {
    const onClose = vi.fn();
    const layers = [makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })];
    const workspace = makeWorkspace();
    const data = buildPreviewData('plan-with-travel', 70, {
      travel_moves: [
        {
          from: { x: 0, y: 0 },
          to: { x: 10000, y: 0 },
          sequence: 0,
        },
      ],
      layers: [
        {
          layer_id: 'layer-1',
          vector_paths: [
            {
              points: [
                { x: 0, y: 0 },
                { x: 10, y: 0 },
              ],
              closed: false,
              power_percent: 50,
              speed_mm_min: 60,
              sequence: 1,
            },
          ],
          raster_regions: [],
        },
      ],
    });

    render(
      <PreviewWindow
        data={data}
        previewState="current"
        layers={layers}
        workspace={workspace}
        onClose={onClose}
      />,
    );

    expect(screen.getByText('Playback: 1:10 / 1:10')).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'Go to start' }));
    expect(screen.getByText('Playback: 0:00 / 1:10')).toBeDefined();

    fireEvent.click(screen.getByLabelText('Show Travel'));

    expect(screen.getByText('Playback: 0:00 / 1:10')).toBeDefined();
  });

  it('suppresses the local generating overlay when the global offset-fill dialog is visible', () => {
    const onClose = vi.fn();
    const layers = [makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })];
    const workspace = makeWorkspace();

    const { rerender } = render(
      <PreviewWindow
        data={null}
        previewState="generating"
        layers={layers}
        workspace={workspace}
        onClose={onClose}
      />,
    );

    expect(screen.getByText('Generating preview...')).toBeDefined();

    rerender(
      <PreviewWindow
        data={null}
        previewState="generating"
        previewGenerationDialogVisible
        layers={layers}
        workspace={workspace}
        onClose={onClose}
      />,
    );

    expect(screen.queryByText('Generating preview...')).toBeNull();
  });

  describe('stage 4 parity: every control, readout and gate', () => {
    afterEach(() => {
      cleanup();
      useAppStore.setState({ settings: null });
    });

    function twoPaths(planId = 'parity-plan') {
      const data = buildPreviewData(planId, 10);
      const path = data.layers[0].vector_paths[0];
      data.layers[0].vector_paths = [
        { ...path, sequence: 1 },
        { ...path, sequence: 2 },
      ];
      data.stats = { ...data.stats, estimated_duration_secs: 20 };
      return data;
    }

    function renderPreview(props: Partial<React.ComponentProps<typeof PreviewWindow>> = {}) {
      const onClose = vi.fn();
      const utils = render(
        <PreviewWindow
          data={twoPaths()}
          previewState="current"
          layers={[makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })]}
          workspace={makeWorkspace()}
          onClose={onClose}
          {...props}
        />,
      );
      return { onClose, ...utils };
    }

    it('pans the bed to the release point without an intermediate mousemove', () => {
      const ctx = document.createElement('canvas').getContext('2d')!;
      const bed = vi.spyOn(ctx, 'strokeRect');
      renderPreview();
      const canvas = document.querySelector('canvas')!;
      const [startX, startY] = bed.mock.calls[bed.mock.calls.length - 1];
      fireEvent.mouseDown(canvas, { button: 0, clientX: 100, clientY: 100 });
      fireEvent.mouseUp(canvas, { button: 0, clientX: 140, clientY: 100 });
      expect(bed.mock.calls[bed.mock.calls.length - 1][0]).toBeCloseTo(startX + 40);
      expect(bed.mock.calls[bed.mock.calls.length - 1][1]).toBeCloseTo(startY);
    });

    describe('fitting the view', () => {
      const bedRect = (spy: { mock: { calls: number[][] } }) => {
        const [x, y, w, h] = spy.mock.calls[spy.mock.calls.length - 1];
        return { x, y, w, h };
      };

      /** Where a spot on the bed (machine mm) is drawn, read off the bed outline. */
      function onScreen(bed: ReturnType<typeof bedRect>, origin: string, x: number, y: number) {
        const fx = x / 400;
        const fy = y / 300;
        return {
          x: bed.x + (origin === 'top_right' ? 1 - fx : fx) * bed.w,
          y: bed.y + (origin === 'bottom_left' ? 1 - fy : fy) * bed.h,
        };
      }

      it.each(['top_left', 'bottom_left', 'top_right'] as const)(
        'Fit Artwork centers the design and fills the view (%s)',
        (origin) => {
          const ctx = document.createElement('canvas').getContext('2d')!;
          const bed = vi.spyOn(ctx, 'strokeRect');
          const data = twoPaths();
          // The whole job also takes in the laser-off move back to the corner.
          data.bounds = { min: { x: 0, y: 0 }, max: { x: 340, y: 60 } };
          data.artwork_bounds = { min: { x: 300, y: 40 }, max: { x: 340, y: 60 } };
          renderPreview({
            data,
            workspace: makeWorkspace({ bed_width_mm: 400, bed_height_mm: 300, origin }),
          });
          const whole = bedRect(bed as never);
          fireEvent.click(screen.getByRole('button', { name: 'Fit Artwork' }));
          const zoomed = bedRect(bed as never);
          expect(zoomed.w).toBeGreaterThan(whole.w * 4);
          const middle = onScreen(zoomed, origin, 320, 50);
          expect(middle.x).toBeCloseTo(whole.x + whole.w / 2, 3);
          expect(middle.y).toBeCloseTo(whole.y + whole.h / 2, 3);

          fireEvent.click(screen.getByRole('button', { name: 'Fit Page' }));
          expect(bedRect(bed as never)).toEqual(whole);
        },
      );

      it('Fit Artwork works on a design that is one straight line', () => {
        const ctx = document.createElement('canvas').getContext('2d')!;
        const bed = vi.spyOn(ctx, 'strokeRect');
        const data = twoPaths();
        data.artwork_bounds = { min: { x: 100, y: 50 }, max: { x: 300, y: 50 } };
        renderPreview({ data, workspace: makeWorkspace({ bed_width_mm: 1000, bed_height_mm: 700 }) });
        fireEvent.click(screen.getByRole('button', { name: 'Fit Artwork' }));
        // The 200 mm line spans the 800 px view less a 30 px margin each side.
        expect((bedRect(bed as never).w / 1000) * 200).toBeCloseTo(740, 3);
      });

      it('has nothing to fit before there is a preview', () => {
        renderPreview({ data: null, previewState: 'idle' });
        expect((screen.getByRole('button', { name: 'Fit Artwork' }) as HTMLButtonElement).disabled).toBe(true);
      });
    });

    const playback = () => screen.getByText(/^Playback: /).textContent;
    const playButton = () => screen.getByTestId('preview-play-pause');
    const isPlaying = () => playButton().getAttribute('aria-pressed') === 'true';
    // The speed control, found the way the current markup allows.
    const speedControl = () => speedSelect();

    it('has every transport button by name, and steps through segments', () => {
      renderPreview();
      for (const name of ['Go to start', 'Previous segment', 'Play', 'Next segment', 'Go to end']) {
        expect(screen.getByRole('button', { name })).toBeDefined();
      }
      expect(playback()).toBe('Playback: 0:20 / 0:20');
      fireEvent.click(screen.getByRole('button', { name: 'Go to start' }));
      expect(playback()).toBe('Playback: 0:00 / 0:20');
      fireEvent.click(screen.getByRole('button', { name: 'Next segment' }));
      expect(playback()).toBe('Playback: 0:10 / 0:20');
      fireEvent.click(screen.getByRole('button', { name: 'Next segment' }));
      expect(playback()).toBe('Playback: 0:20 / 0:20');
      fireEvent.click(screen.getByRole('button', { name: 'Previous segment' }));
      expect(playback()).toBe('Playback: 0:10 / 0:20');
      fireEvent.click(screen.getByRole('button', { name: 'Previous segment' }));
      expect(playback()).toBe('Playback: 0:00 / 0:20');
      fireEvent.click(screen.getByRole('button', { name: 'Go to end' }));
      expect(playback()).toBe('Playback: 0:20 / 0:20');
    });

    it('play from the end restarts at zero, and every transport step pauses', () => {
      renderPreview();
      fireEvent.click(screen.getByRole('button', { name: 'Play' }));
      expect(isPlaying()).toBe(true);
      expect(playback()).toBe('Playback: 0:00 / 0:20');
      expect(screen.getByRole('button', { name: 'Pause' })).toBe(playButton());
      for (const name of ['Go to start', 'Previous segment', 'Next segment', 'Go to end']) {
        if (!isPlaying()) fireEvent.click(playButton());
        expect(isPlaying()).toBe(true);
        fireEvent.click(screen.getByRole('button', { name }));
        expect(isPlaying()).toBe(false);
      }
    });

    it('disables the transport and scrubber without preview data', () => {
      renderPreview({ data: null, previewState: 'idle' });
      for (const name of ['Go to start', 'Previous segment', 'Play', 'Next segment', 'Go to end']) {
        expect((screen.getByRole('button', { name }) as HTMLButtonElement).disabled).toBe(true);
      }
      expect((screen.getByRole('slider') as HTMLInputElement).disabled).toBe(true);
      expect(screen.getByText('No preview data. Add objects to generate a preview.')).toBeDefined();
      expect(playback()).toBe('Playback: 0:00 / 0:00');
    });

    it('scrubs to a time and pauses playback while scrubbing', () => {
      renderPreview();
      fireEvent.click(playButton());
      expect(isPlaying()).toBe(true);
      const slider = screen.getByRole('slider') as HTMLInputElement;
      expect(slider.min).toBe('0');
      expect(slider.max).toBe('20');
      expect(slider.step).toBe('0.01');
      fireEvent.change(slider, { target: { value: '7.5' } });
      expect(isPlaying()).toBe(false);
      expect(playback()).toBe('Playback: 0:08 / 0:20');
      fireEvent.click(playButton());
      expect(isPlaying()).toBe(true);
      fireEvent.pointerDown(slider);
      expect(isPlaying()).toBe(false);
    });

    it('offers the same playback speeds, defaults to 1x, and plays at the chosen speed', () => {
      let frame: FrameRequestCallback | null = null;
      vi.mocked(window.requestAnimationFrame).mockImplementation((cb) => {
        frame = cb;
        return 1;
      });
      vi.spyOn(performance, 'now').mockReturnValue(0);
      renderPreview();
      expect(speedOptionLabels()).toEqual(['0.1x', '0.25x', '0.5x', '1x', '2x', '4x', '8x', '16x', '24x', '40x']);
      expect(speedOptionValues()).toEqual(['0.1', '0.25', '0.5', '1', '2', '4', '8', '16', '24', '40']);
      expect(currentSpeedLabel()).toBe('1x');
      pickSpeed('4');
      expect(currentSpeedLabel()).toBe('4x');
      fireEvent.click(screen.getByRole('button', { name: 'Go to start' }));
      fireEvent.click(playButton());
      expect(frame).not.toBeNull();
      act(() => frame!(1000));
      expect(playback()).toBe('Playback: 0:04 / 0:20');
      expect(isPlaying()).toBe(true);
    });

    it('re-picking the current speed keeps playing from the same time', () => {
      let frame: FrameRequestCallback | null = null;
      vi.mocked(window.requestAnimationFrame).mockImplementation((cb) => {
        frame = cb;
        return 1;
      });
      vi.spyOn(performance, 'now').mockReturnValue(0);
      renderPreview();
      fireEvent.click(screen.getByRole('button', { name: 'Go to start' }));
      fireEvent.click(playButton());
      act(() => frame!(3000));
      expect(playback()).toBe('Playback: 0:03 / 0:20');
      pickSpeed('1');
      expect(isPlaying()).toBe(true);
      expect(playback()).toBe('Playback: 0:03 / 0:20');
      expect(currentSpeedLabel()).toBe('1x');
    });

    it('has every display option as a checkbox with its default, and each one toggles', () => {
      renderPreview();
      const defaults: Array<[string, boolean]> = [
        ['Show Travel', true],
        ['Show Progress', true],
        ['Show Overscan', true],
        ['Shade by Power', false],
        ['Invert', false],
      ];
      for (const [name, checked] of defaults) {
        const box = screen.getByRole('checkbox', { name }) as HTMLInputElement;
        expect(box.checked, name).toBe(checked);
        fireEvent.click(box);
        expect(box.checked, name).toBe(!checked);
      }
      expect(screen.queryByRole('checkbox', { name: 'Color by laser source' })).toBeNull();
      expect(screen.getByTestId('preview-options-help').textContent).toBe(
        'Travel is laser-off motion. Progress shows completed burn. Overscan shows raster acceleration beyond the artwork. Shade by Power and Invert affect only this display.',
      );
    });

    it('shows the time, segment, burn, travel and raster readouts in mm', () => {
      useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm' }) });
      renderPreview({
        data: buildPreviewData('stats-plan', 10, {
          stats: {
            total_distance_mm: 1284.8,
            travel_distance_mm: 50.8,
            burn_distance_mm: 1234,
            estimated_duration_secs: 125,
            segment_count: 3,
            raster_line_count: 7,
          },
        }),
      });
      expect(screen.getByText('Duration: 2:05')).toBeDefined();
      expect(screen.getByText('Segments: 3')).toBeDefined();
      expect(screen.getByText('Burn: 1.2m')).toBeDefined();
      expect(screen.getByText('Travel: 51mm')).toBeDefined();
      expect(screen.getByText('Raster lines: 7')).toBeDefined();
    });

    it('shows the burn and travel readouts in inches, and hides raster lines when there are none', () => {
      useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
      renderPreview({
        data: buildPreviewData('stats-plan-in', 10, {
          stats: {
            total_distance_mm: 1284.8,
            travel_distance_mm: 50.8,
            burn_distance_mm: 1234,
            estimated_duration_secs: 125,
            segment_count: 3,
            raster_line_count: 0,
          },
        }),
      });
      expect(screen.getByText('Duration: 2:05')).toBeDefined();
      expect(screen.getByText('Burn: 48.6in')).toBeDefined();
      expect(screen.getByText('Travel: 2.0in')).toBeDefined();
      expect(screen.queryByText(/^Raster lines:/)).toBeNull();
    });

    it('shows placeholder readouts without data', () => {
      renderPreview({ data: null, previewState: 'idle' });
      expect(screen.getByText('Duration: --:--')).toBeDefined();
      expect(screen.getByText('Segments: -')).toBeDefined();
      expect(screen.getByText('Burn: -')).toBeDefined();
      expect(screen.getByText('Travel: -')).toBeDefined();
    });

    it('lists warnings and failed entries', () => {
      renderPreview({
        data: buildPreviewData('warn-plan', 10, {
          warnings: ['First warning', 'Second warning'],
          failed_entries: ['Entry A failed'],
        }),
      });
      expect(screen.getByText('First warning')).toBeDefined();
      expect(screen.getByText('Second warning')).toBeDefined();
      expect(screen.getByText('Entry A failed')).toBeDefined();
    });

    it('shows the stale notice and Refresh only when stale, and Refresh calls its handler', () => {
      const onRefresh = vi.fn();
      const { rerender, onClose } = renderPreview({ onRefresh });
      expect(screen.queryByText('Stale')).toBeNull();
      expect(screen.queryByRole('button', { name: 'Refresh' })).toBeNull();
      const props = {
        data: twoPaths(),
        layers: [makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })],
        workspace: makeWorkspace(),
        onClose,
      };
      rerender(<PreviewWindow {...props} previewState="stale" onRefresh={onRefresh} />);
      expect(screen.getByText('Stale')).toBeDefined();
      fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
      expect(onRefresh).toHaveBeenCalledTimes(1);
      rerender(<PreviewWindow {...props} previewState="stale" manualRefreshRequired onRefresh={onRefresh} />);
      expect(screen.getByText('Stale - refresh required')).toBeDefined();
      rerender(<PreviewWindow {...props} previewState="stale" />);
      expect(screen.getByText('Stale')).toBeDefined();
      expect(screen.queryByRole('button', { name: 'Refresh' })).toBeNull();
    });

    it('offers Cancel while generating and shows the failure message', () => {
      const onCancelGeneration = vi.fn();
      const { rerender, onClose } = renderPreview({ data: null, previewState: 'generating', onCancelGeneration });
      fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
      expect(onCancelGeneration).toHaveBeenCalledTimes(1);
      rerender(
        <PreviewWindow data={null} previewState="generating" layers={[]} workspace={null} onClose={onClose} />,
      );
      expect(screen.getByText('Generating preview...')).toBeDefined();
      expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull();
      rerender(<PreviewWindow data={null} previewState="error" layers={[]} workspace={null} onClose={onClose} />);
      expect(screen.getByText('Preview generation failed')).toBeDefined();
    });

    it('is a dialog named by its title, and closes from the close button, Escape and the backdrop', () => {
      const { onClose } = renderPreview();
      expect(screen.getByRole('dialog', { name: 'Preview Window' })).toBeDefined();
      fireEvent.click(screen.getByRole('button', { name: 'Close' }));
      expect(onClose).toHaveBeenCalledTimes(1);
      fireEvent.keyDown(document, { key: 'Escape' });
      expect(onClose).toHaveBeenCalledTimes(2);
      fireEvent.click(screen.getByTestId('preview-window-backdrop'));
      expect(onClose).toHaveBeenCalledTimes(3);
      fireEvent.click(screen.getByRole('dialog'));
      expect(onClose).toHaveBeenCalledTimes(3);
    });

    it('Space inside the dialog toggles play (the dialog frame lets plain Space through)', () => {
      renderPreview();
      const canvas = screen.getByTestId('preview-window').querySelector('canvas')!;
      fireEvent.keyDown(canvas, { key: ' ', code: 'Space' });
      expect(isPlaying()).toBe(true);
      fireEvent.keyDown(screen.getByTestId('preview-window-backdrop'), { key: ' ', code: 'Space' });
      expect(isPlaying()).toBe(false);
    });

    it('Space on a focused button, checkbox, slider or the speed control never reaches the play shortcut', () => {
      renderPreview();
      const targets: HTMLElement[] = [
        screen.getByRole('button', { name: 'Go to start' }),
        playButton(),
        screen.getByRole('button', { name: 'Close' }),
        screen.getByRole('checkbox', { name: 'Show Travel' }),
        screen.getByRole('slider'),
        speedControl(),
      ];
      for (const target of targets) {
        act(() => target.focus());
        fireEvent.keyDown(target, { key: ' ', code: 'Space' });
        expect(isPlaying(), target.outerHTML.slice(0, 60)).toBe(false);
      }
    });
  });

  describe('canvas theme (D4)', () => {
    const originalResolved = useResolvedUiThemeStore.getState().resolved;
    afterEach(() => {
      cleanup();
      useAppStore.setState({ settings: null });
      useResolvedUiThemeStore.setState({ resolved: originalResolved });
    });

    /** Records what the preview paints for its chrome: surround fill, bed fill, bed outline. */
    function recordChrome() {
      const ctx = document.createElement('canvas').getContext('2d')!;
      let fills: string[] = [];
      let strokes: string[] = [];
      const burnStrokes: string[] = [];
      vi.spyOn(ctx, 'clearRect').mockImplementation(() => {
        fills = [];
        strokes = [];
      });
      vi.spyOn(ctx, 'fillRect').mockImplementation(() => { fills.push(String(ctx.fillStyle)); });
      vi.spyOn(ctx, 'strokeRect').mockImplementation(() => { strokes.push(String(ctx.strokeStyle)); });
      vi.spyOn(ctx, 'stroke').mockImplementation(() => { burnStrokes.push(String(ctx.strokeStyle)); });
      return {
        chrome: () => ({ surround: fills[0], bed: fills[1], bedStroke: strokes[0] }),
        burnStrokes,
      };
    }

    function expectTheme(chrome: { surround: string; bed: string; bedStroke: string }, theme: CanvasTheme) {
      expect(chrome).toEqual({ surround: theme.canvasBg, bed: theme.bedFill, bedStroke: theme.bedStroke });
    }

    function renderThemed() {
      return render(
        <PreviewWindow
          data={buildPreviewData('theme-plan', 10)}
          previewState="current"
          layers={[makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })]}
          workspace={makeWorkspace()}
          onClose={vi.fn()}
        />,
      );
    }

    const combos: Array<['light' | 'dark', boolean]> = [
      ['light', false],
      ['light', true],
      ['dark', false],
      ['dark', true],
    ];

    for (const [appTheme, darkBed] of combos) {
      it(`paints the ${appTheme} app, ${darkBed ? 'dark' : 'white'} bed colours of the canvas theme`, () => {
        useResolvedUiThemeStore.setState({ resolved: appTheme });
        useAppStore.setState({ settings: makeAppSettings({ dark_mode: darkBed }) });
        const rec = recordChrome();
        renderThemed();
        expectTheme(rec.chrome(), selectCanvasTheme(appTheme, darkBed));
      });
    }

    it('follows an app theme or bed setting change without reopening', () => {
      useResolvedUiThemeStore.setState({ resolved: 'dark' });
      useAppStore.setState({ settings: makeAppSettings({ dark_mode: false }) });
      const rec = recordChrome();
      renderThemed();
      expectTheme(rec.chrome(), selectCanvasTheme('dark', false));
      act(() => useResolvedUiThemeStore.setState({ resolved: 'light' }));
      expectTheme(rec.chrome(), selectCanvasTheme('light', false));
      act(() => useAppStore.setState({ settings: makeAppSettings({ dark_mode: true }) }));
      expectTheme(rec.chrome(), selectCanvasTheme('light', true));
    });

    it('Invert shows the other bed tone and draws the job as it does on that tone', () => {
      useResolvedUiThemeStore.setState({ resolved: 'light' });
      useAppStore.setState({ settings: makeAppSettings({ dark_mode: false }) });
      const rec = recordChrome();
      renderThemed();
      expect(rec.burnStrokes).toContain('#000000');
      expect(rec.burnStrokes).not.toContain('#ffffff');
      rec.burnStrokes.length = 0;
      fireEvent.click(screen.getByRole('checkbox', { name: 'Invert' }));
      expectTheme(rec.chrome(), selectCanvasTheme('light', true));
      expect(rec.burnStrokes).toContain('#ffffff');
      rec.burnStrokes.length = 0;
      // On the dark bed setting the plain view is the dark one, and Invert gives the white bed.
      act(() => useAppStore.setState({ settings: makeAppSettings({ dark_mode: true }) }));
      expectTheme(rec.chrome(), selectCanvasTheme('light', false));
      expect(rec.burnStrokes).toContain('#000000');
      fireEvent.click(screen.getByRole('checkbox', { name: 'Invert' }));
      expectTheme(rec.chrome(), selectCanvasTheme('light', true));
    });
  });

  describe('continue mode', () => {
    function twoPartData() {
      const data = buildPreviewData('continue-plan', 10);
      const path = data.layers[0].vector_paths[0];
      data.layers[0].vector_paths = [
        { ...path, sequence: 1 },
        { ...path, sequence: 2 },
      ];
      data.stats = { ...data.stats, estimated_duration_secs: 20 };
      return data;
    }

    function renderContinue(overrides: Partial<{
      selected: number;
      onSelect: (i: number) => void;
      onStartHere: () => void;
      onFrame: () => void;
      starting: boolean;
      onClose: () => void;
    }> = {}) {
      const { onClose = vi.fn(), ...rest } = overrides;
      const continueMode = {
        restartTimes: [0, 10, 15],
        selected: 2,
        onSelect: vi.fn(),
        onStartHere: vi.fn(),
        starting: false,
        ...rest,
      };
      render(
        <PreviewWindow
          title="Coaster"
          data={twoPartData()}
          previewState="current"
          layers={[makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })]}
          workspace={makeWorkspace()}
          onClose={onClose}
          continueMode={continueMode}
        />,
      );
      return { continueMode, onClose };
    }

    it('continue_mode_opens_at_selected_restart_time', () => {
      renderContinue();
      expect(screen.getByText('Playback: 0:15 / 0:20')).toBeDefined();
      expect(screen.getByText('Coaster')).toBeDefined();
      expect(screen.getByText("Check that the material hasn't moved.")).toBeDefined();
      expect(screen.getByTestId('continue-restart-marker')).toBeDefined();
    });

    it('continue_mode_slider_snaps_to_earlier_restart_point', () => {
      const { continueMode } = renderContinue();
      const slider = screen.getByRole('slider');
      fireEvent.change(slider, { target: { value: '12' } });
      expect(continueMode.onSelect).toHaveBeenLastCalledWith(1);
      fireEvent.change(slider, { target: { value: '3' } });
      expect(continueMode.onSelect).toHaveBeenLastCalledWith(0);
    });

    it('continue_mode_snaps_without_assuming_sorted_times', () => {
      const onSelect = vi.fn();
      const { continueMode } = renderContinue({ onSelect });
      expect(continueMode.restartTimes).toEqual([0, 10, 15]);
      cleanup();
      render(
        <PreviewWindow
          data={twoPartData()}
          previewState="current"
          layers={[makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })]}
          workspace={makeWorkspace()}
          onClose={vi.fn()}
          continueMode={{ restartTimes: [10, 0, 15], selected: 0, onSelect, onStartHere: vi.fn(), starting: false }}
        />,
      );
      fireEvent.change(screen.getByRole('slider'), { target: { value: '12' } });
      // Index 0 (time 10) is the last point at or before 12; index 1 (time 0) is earlier in time.
      expect(onSelect).toHaveBeenLastCalledWith(0);
    });

    it('continue_mode_start_here_calls_handler', () => {
      const { continueMode } = renderContinue();
      fireEvent.click(screen.getByRole('button', { name: 'Start Here' }));
      expect(continueMode.onStartHere).toHaveBeenCalledTimes(1);
    });

    it('continue_mode_start_here_is_disabled_while_starting', () => {
      const { continueMode } = renderContinue({ starting: true });
      const button = screen.getByRole('button', { name: 'Start Here' }) as HTMLButtonElement;
      expect(button.disabled).toBe(true);
      fireEvent.click(button);
      expect(continueMode.onStartHere).not.toHaveBeenCalled();
    });

    it('continue_mode_shows_frame_only_when_wired', () => {
      renderContinue();
      expect(screen.queryByRole('button', { name: 'Frame' })).toBeNull();
      cleanup();
      const onFrame = vi.fn();
      renderContinue({ onFrame });
      fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
      expect(onFrame).toHaveBeenCalledTimes(1);
    });

    it('continue_mode_close_button_calls_on_close', () => {
      const { onClose } = renderContinue();
      fireEvent.click(screen.getByLabelText('Close'));
      expect(onClose).toHaveBeenCalled();
    });

    it('preview_without_continue_mode_is_unchanged', () => {
      render(
        <PreviewWindow
          data={twoPartData()}
          previewState="current"
          layers={[makeLayer({ id: 'layer-1', operation: 'cut', color_tag: '#ff0000' })]}
          workspace={makeWorkspace()}
          onClose={vi.fn()}
        />,
      );
      expect(screen.getByText('Playback: 0:20 / 0:20')).toBeDefined();
      expect(screen.queryByRole('button', { name: 'Start Here' })).toBeNull();
      expect(screen.queryByTestId('continue-restart-marker')).toBeNull();
      expect(screen.queryByText("Check that the material hasn't moved.")).toBeNull();
    });
  });
});
