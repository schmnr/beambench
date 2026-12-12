import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, cleanup } from '@testing-library/react';
import { sourceColors } from '../../../canvas/previewSources';
import { PreviewWindow } from '../PreviewWindow';
import { makeLayer, makeWorkspace } from '../../../test-utils/projectFixtures';
import type { PreviewData } from '../../../types/preview';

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
    expect(screen.getByTestId('preview-window-resize-handle')).toBeDefined();
    expect(screen.getByTestId('preview-options-help').textContent).toContain('Travel is laser-off motion');
    expect(screen.getByText('Playback: 0:10 / 0:10')).toBeDefined();

    fireEvent.click(screen.getByTitle('Play'));
    expect(screen.getByTitle('Pause')).toBeDefined();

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
    expect(screen.getByTitle('Play')).toBeDefined();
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
    expect(transport.getAttribute('title')).toBe('Pause');
    expect(transport.getAttribute('aria-pressed')).toBe('true');

    fireEvent.click(transport);
    expect(transport.getAttribute('title')).toBe('Play');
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
    expect(screen.getByTestId('preview-play-pause').getAttribute('title')).toBe('Pause');

    fireEvent.keyDown(window, { key: ' ', code: 'Space' });
    expect(screen.getByTestId('preview-play-pause').getAttribute('title')).toBe('Play');

    fireEvent.keyDown(screen.getByRole('combobox'), { key: ' ', code: 'Space' });
    expect(screen.getByTestId('preview-play-pause').getAttribute('title')).toBe('Play');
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
    fireEvent.click(screen.getByTitle('Go to start'));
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
