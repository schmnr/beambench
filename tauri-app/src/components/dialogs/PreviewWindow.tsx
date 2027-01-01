import { displayLineInterval, lengthUnitLabel } from '../../utils/lengthUnits';
import { workspaceFrame } from '../../utils/workspaceFrame';
import { draftControls, inRange, agentTransport, agentTransportError, agentPreviewError, agentSpeedError, agentTimeError } from '../../commands/dialogControl';
import { useState, useEffect, useRef, useCallback, useMemo } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import {
  Clock3,
  Flame,
  ListTree,
  Maximize2,
  Pause,
  Play,
  RefreshCw,
  Route,
  Scan,
  ScanLine,
  SkipBack,
  SkipForward,
  StepBack,
  StepForward,
} from '../../icons';
import type { PreviewData } from '../../types/preview';
import type { Layer, Workspace } from '../../types/project';
import { pxPerMm } from '../../canvas/ViewportTransform';
import { buildTimeline, DEFAULT_RAPID_SPEED_MM_MIN } from '../../canvas/previewTimeline';
import type { AnimationTimeline } from '../../canvas/previewTimeline';
import { drawAnimatedPreview, kerfColor } from '../../canvas/drawPreviewAnimated';
import { zoomToFitBounds, worldBoundsToScreenRect } from '../../canvas/ViewportTransform';
import { previewViewportForWorkspace } from '../../canvas/previewViewport';
import { PreviewBitmapCache } from '../../canvas/previewBitmapCache';
import type { PreviewState } from '../../stores/previewStore';
import { SheetPreview } from './SheetPreview';
import { MarkingSummary } from '../machine/MarkingSummary';
import { useMachineStore } from '../../stores/machineStore';
import { previewSourceLookup, projectUsesGalvoSettings, sourceColors, sourceLabels, type PreviewSource } from '../../canvas/previewSources';
import { useAppStore } from '../../stores/appStore';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { Select } from '../shared/Select';
import { DialogNotice } from '../shared/DialogPrimitives';
import { Panel, Section } from '../shared/Panel';
import { rangeTrackBackground } from '../shared/RangeInput';
import { PREVIEW_DEFAULT_LAYER_COLORS, selectCanvasTheme } from '../../canvas/constants';
import { useResolvedUiThemeStore } from '../../theme';

const SPEED_OPTIONS = [0.1, 0.25, 0.5, 1, 2, 4, 8, 16, 24, 40];

interface PreviewWindowProps {
  g3FocusTest?: boolean;
  title?: string;
  data: PreviewData | null;
  previewState: PreviewState;
  manualRefreshRequired?: boolean;
  previewGenerationDialogVisible?: boolean;
  layers: Layer[];
  workspace: Workspace | null;
  onRefresh?: () => void;
  onCancelGeneration?: () => void;
  onClose: () => void;
  /** Greys out the X while onClose would refuse to close. */
  closeDisabled?: boolean;
  /**
   * Continue mode: the frozen preview of a stopped job, opened at a restart
   * point. `restartTimes[i]` is the playback time of restart point `i`.
   */
  continueMode?: ContinueModeProps;
}

export interface ContinueModeProps {
  restartTimes: number[];
  selected: number;
  onSelect: (index: number) => void;
  onStartHere: () => void;
  onFrame?: () => void;
  starting: boolean;
}

/** The restart point at or before `time`; ties go to the later point, and the order of `times` does not matter. */
function restartIndexAtOrBefore(times: number[], time: number): number {
  let best = -1;
  for (let i = 0; i < times.length; i++) {
    if (times[i] <= time + 1e-6 && (best < 0 || times[i] >= times[best])) best = i;
  }
  return Math.max(best, 0);
}

function formatTime(secs: number): string {
  const totalSeconds = Math.max(0, Math.round(secs));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours > 0) {
    return `${hours}:${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`;
  }
  return `${minutes}:${seconds.toString().padStart(2, '0')}`;
}

function formatDistance(mm: number, unit: 'mm' | 'inches' = 'mm'): string {
  if (unit === 'inches') {
    const inches = mm / 25.4;
    return `${inches.toFixed(1)}in`;
  }
  if (mm >= 1000) return `${(mm / 1000).toFixed(1)}m`;
  return `${mm.toFixed(0)}mm`;
}

export function PreviewWindow({
  title,
  data,
  previewState,
  manualRefreshRequired = false,
  previewGenerationDialogVisible = false,
  g3FocusTest = false,
  layers,
  workspace,
  onRefresh,
  onCancelGeneration,
  onClose,
  closeDisabled,
  continueMode,
}: PreviewWindowProps) {
  const { t } = useTranslation();
  const appSettings = useAppStore((s) => s.settings);
  const displayUnit = (appSettings?.display_unit === 'inches' ? 'inches' : 'mm') as 'mm' | 'inches';
  const [sheetPlan, setSheetPlan] = useState<string | null>(null);
  const showSheets = sheetPlan !== null && sheetPlan === data?.plan_id &&
    previewState === 'current' && !continueMode && !g3FocusTest;
  if (sheetPlan !== null && !showSheets) setSheetPlan(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const containerRef = useRef<HTMLDivElement>(null);
  const cancelFrame = useRef<(() => void) | null>(null);
  const lastFrameRef = useRef<number>(0);
  const playingRef = useRef(false);
  const currentTimeRef = useRef(0);
  // PreviewWindow owns its own PreviewBitmapCache, independent from
  // the main canvas renderer's cache, so decoded bitmaps and
  // burned-mask offscreens are scoped to this dialog's lifecycle.
  const bitmapCacheRef = useRef<PreviewBitmapCache | null>(null);
  if (bitmapCacheRef.current === null) {
    bitmapCacheRef.current = new PreviewBitmapCache();
  }

  const [playing, setPlaying] = useState(false);
  const [currentTime, setCurrentTime] = useState(0);
  const lastInitedPlanIdRef = useRef<string | null>(null);

  const setPlaybackTime = useCallback((time: number) => {
    currentTimeRef.current = time;
    setCurrentTime(time);
  }, []);

  const pausePlayback = useCallback(() => {
    playingRef.current = false;
    setPlaying(false);
    if (cancelFrame.current) {
      cancelFrame.current();
      cancelFrame.current = null;
    }
  }, []);

  // --- User-controlled viewport (zoom/pan). `null` means use the
  // default bed-fit viewport. Any wheel-zoom or drag-pan replaces
  // it with an explicit override.
  const [vpOverride, setVpOverride] = useState<{
    offset: { x: number; y: number };
    zoom: number;
  } | null>(null);
  const dragRef = useRef<{
    startX: number;
    startY: number;
    origOffset: { x: number; y: number };
  } | null>(null);
  const [isPanning, setIsPanning] = useState(false);
  const [playbackSpeed, setPlaybackSpeed] = useState(1);
  const [kerfRequested, setShowKerf] = useState(false);
  const [showTravel, setShowTravel] = useState(!g3FocusTest);
  const [showBurnProgress, setShowBurnProgress] = useState(true);
  const [showOverscan, setShowOverscan] = useState(true);
  const [colorBySource, setColorBySource] = useState(false);
  const [soloSource, setSoloSource] = useState<PreviewSource | null>(null);
  const machine = useMachineStore(s => s.profiles.find(p => p.id === s.activeProfileId));
  const galvoProfile = machine?.galvo;
  // The source view is for galvo jobs. Hiding it also turns it off, so a
  // profile switch cannot leave the preview colored with no way to reset it.
  const sourceViewAvailable = Boolean(galvoProfile) || projectUsesGalvoSettings(layers);
  const colorBySourceActive = colorBySource && sourceViewAvailable;
  const [shadeByPower, setShadeByPower] = useState(false);
  const [invertView, setInvertView] = useState(false);
  // D4: the preview bed takes the main canvas look (bed tone from "Dark
  // workspace background", surround from the app theme). Invert shows the
  // other bed tone, and the job is drawn as it is on the tone shown.
  const resolvedAppTheme = useResolvedUiThemeStore((s) => s.resolved);
  const previewDarkBed = (appSettings?.dark_mode === true) !== invertView;
  const canvasTheme = useMemo(
    () => selectCanvasTheme(resolvedAppTheme, previewDarkBed),
    [resolvedAppTheme, previewDarkBed],
  );
  const [canvasSize, setCanvasSize] = useState({ width: 800, height: 400 });

  // One color per layer in the job. The job leaves out layers with no output,
  // so its layers are matched by id, not by position.
  const layerColors = useMemo(() => {
    return (data?.layers ?? []).map((jobLayer, position) => {
      const found = layers.findIndex((layer) => layer.id === jobLayer.layer_id);
      const index = found >= 0 ? found : position;
      return layers[index]?.color_tag
        || PREVIEW_DEFAULT_LAYER_COLORS[index % PREVIEW_DEFAULT_LAYER_COLORS.length];
    });
  }, [data, layers]);

  const layerOperations = useMemo(() => {
    return Object.fromEntries(
      layers.map((layer) => {
        const hasFillEntry = layer.entries.some(
          (entry) => entry.operation === 'fill' || entry.operation === 'offset_fill',
        );
        return [layer.id, hasFillEntry ? 'fill' : (layer.entries[0]?.operation ?? 'line')];
      }),
    );
  }, [layers]);

  // Build the real job timeline once. Show Travel is a visual overlay toggle;
  // hiding it must not change the job duration or remap the scrubber position.
  const timeline = useMemo<AnimationTimeline | null>(() => {
    if (!data) return null;
    const sourceFor = colorBySourceActive ? previewSourceLookup(layers, galvoProfile) : undefined;
    return buildTimeline(data, layerColors, DEFAULT_RAPID_SPEED_MM_MIN, false, layerOperations, sourceFor);
  }, [data, layerColors, layerOperations, layers, galvoProfile, colorBySourceActive]);

  const kerfLegend = useMemo(() => {
    const roles = new Map<string, [number, boolean]>();
    for (const layer of data?.layers ?? []) for (const path of layer.vector_paths) {
      if (path.kerf) roles.set(path.kerf.join('/'), path.kerf);
    }
    return Array.from(roles.values());
  }, [data]);

  const showKerf = kerfRequested && kerfLegend.length > 0;
  const visibleSources = useMemo(() => {
    const present = new Set<PreviewSource>();
    for (const seg of timeline?.segments ?? []) {
      if ((seg.type === 'vector' || seg.type === 'raster') && seg.source) present.add(seg.source);
    }
    return [...present];
  }, [timeline]);
  const focusedSource = soloSource && visibleSources.includes(soloSource) ? soloSource : null;

  const playbackDuration = timeline?.playbackDuration ?? 0;

  // Clamp currentTime when playback duration shrinks (e.g., toggling travel off)
  useEffect(() => {
    if (currentTimeRef.current > playbackDuration) {
      pausePlayback();
      setPlaybackTime(playbackDuration);
    }
  }, [pausePlayback, playbackDuration, setPlaybackTime]);

  // Canvas resize observer
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const { width, height } = entry.contentRect;
        if (width > 0 && height > 0) {
          setCanvasSize({ width: Math.floor(width), height: Math.floor(height) });
        }
      }
    });
    ro.observe(container);
    return () => ro.disconnect();
  }, []);

  // Set canvas pixel size
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = canvasSize.width * dpr;
    canvas.height = canvasSize.height * dpr;
    canvas.style.width = `${canvasSize.width}px`;
    canvas.style.height = `${canvasSize.height}px`;
    const ctx = canvas.getContext('2d');
    if (ctx) ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  }, [canvasSize]);

  // The G3 focus pattern sits at the field center. Fit its marking bounds
  // so the patches are legible, using the same starting view for pan and zoom.
  const defaultVp = useMemo(() => {
    const bounds = workspace && !g3FocusTest
      ? { min: { x: 0, y: 0 }, max: { x: workspace.bed_width_mm, y: workspace.bed_height_mm } }
      : (timeline?.jobBounds ?? { min: { x: 0, y: 0 }, max: { x: 400, y: 400 } });
    return zoomToFitBounds(bounds, canvasSize.width, canvasSize.height, 30);
  }, [workspace, g3FocusTest, timeline, canvasSize]);

  const fitArtwork = () => {
    const area = data?.artwork_bounds ?? data?.bounds;
    if (!area) return;
    // A straight line or a dot has no width or height to fit by itself.
    const span = (min: number, max: number) => {
      const spare = Math.max(0, 1 - (max - min)) / 2;
      return [min - spare, max + spare];
    };
    const [minX, maxX] = span(area.min.x, area.max.x);
    const [minY, maxY] = span(area.min.y, area.max.y);
    const { width, height } = canvasSize;
    const fit = zoomToFitBounds({ min: { x: minX, y: minY }, max: { x: maxX, y: maxY } }, width, height, 30);
    // The preview is in machine coordinates; the view is kept in bed ones.
    // The same flip converts either way.
    const { offset, zoom } = previewViewportForWorkspace(
      { ...fit, canvasWidth: width, canvasHeight: height },
      workspace,
    );
    setVpOverride({ offset, zoom });
  };

  const panTo = (event: React.MouseEvent<HTMLCanvasElement>) => {
    const drag = dragRef.current;
    if (!drag) return;
    const { zoom } = vpOverride ?? defaultVp;
    const scale = pxPerMm(zoom);
    const dx = event.clientX - drag.startX;
    const dy = event.clientY - drag.startY;
    if (!dx && !dy && !vpOverride) return;
    setVpOverride({
      offset: { x: drag.origOffset.x - dx / scale, y: drag.origOffset.y - dy / scale },
      zoom,
    });
  };

  // Render function
  const renderFrame = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas || !timeline) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;

    // Clear
    ctx.clearRect(0, 0, canvasSize.width, canvasSize.height);

    // Surround, from the canvas theme.
    ctx.fillStyle = canvasTheme.canvasBg;
    ctx.fillRect(0, 0, canvasSize.width, canvasSize.height);

    const displayVp = {
      offset: vpOverride?.offset ?? defaultVp.offset,
      zoom: vpOverride?.zoom ?? defaultVp.zoom,
      canvasWidth: canvasSize.width,
      canvasHeight: canvasSize.height,
    };
    const vp = previewViewportForWorkspace(displayVp, workspace);

    // Draw bed boundary so the user can see workspace extents.
    if (workspace) {
      const bedRect = worldBoundsToScreenRect(
        {
          min: { x: 0, y: 0 },
          max: { x: workspace.bed_width_mm, y: workspace.bed_height_mm },
        },
        vp,
      );

      // Bed fill and its thin outline, from the canvas theme.
      ctx.fillStyle = canvasTheme.bedFill;
      ctx.fillRect(bedRect.x, bedRect.y, bedRect.w, bedRect.h);
      ctx.strokeStyle = canvasTheme.bedStroke;
      ctx.lineWidth = 1;
      ctx.strokeRect(bedRect.x, bedRect.y, bedRect.w, bedRect.h);
    }

    drawAnimatedPreview(
      ctx,
      timeline,
      currentTime,
      vp,
      {
        focusedSource,
        showTravel,
        showKerf,
        showBurnProgress,
        showOverscan,
        shadeByPower,
        invertView: previewDarkBed,
      },
      bitmapCacheRef.current!,
    );
  }, [
    timeline,
    currentTime,
    canvasSize,
    focusedSource,
    showTravel,
    showKerf,
    showBurnProgress,
    showOverscan,
    shadeByPower,
    previewDarkBed,
    canvasTheme,
    vpOverride,
    defaultVp,
    workspace,
  ]);

  // Re-render on state changes
  useEffect(() => {
    renderFrame();
  }, [renderFrame]);

  // Wire the bitmap cache's decode-complete callback to re-render.
  useEffect(() => {
    bitmapCacheRef.current?.setOnLoad(() => {
      renderFrame();
    });
    return () => {
      bitmapCacheRef.current?.setOnLoad(null);
    };
  }, [renderFrame]);

  // Clear plan-scoped render state whenever the incoming plan changes, so
  // stale blob URLs from a previous plan are released promptly.
  useEffect(() => {
    bitmapCacheRef.current?.clear();
    pausePlayback();
    dragRef.current = null;
    setIsPanning(false);
    setVpOverride(null);
  }, [data?.plan_id, pausePlayback]);

  // A new preview opens at the completed state. The plan-id ref is load-bearing:
  // visual option toggles must not re-jump playback to the end.
  useEffect(() => {
    const planId = data?.plan_id ?? null;
    if (!planId) {
      lastInitedPlanIdRef.current = null;
      setPlaybackTime(0);
      return;
    }
    if (planId !== lastInitedPlanIdRef.current) {
      lastInitedPlanIdRef.current = planId;
      setPlaybackTime(playbackDuration);
    }
  }, [data?.plan_id, playbackDuration, setPlaybackTime]);

  // Continue mode shows the job as it stood at the chosen restart point: the
  // burned rendering draws everything before that time as done. Declared after
  // the completed-state effect above so it wins on the first render.
  const continueTime = continueMode ? continueMode.restartTimes[continueMode.selected] : undefined;
  useEffect(() => {
    if (continueTime === undefined) return;
    pausePlayback();
    setPlaybackTime(Math.min(continueTime, playbackDuration));
  }, [continueTime, data?.plan_id, playbackDuration, pausePlayback, setPlaybackTime]);

  // Dispose the cache on unmount.
  useEffect(() => {
    return () => {
      playingRef.current = false;
      if (cancelFrame.current) cancelFrame.current();
      bitmapCacheRef.current?.clear();
    };
  }, []);

  // Animation loop
  useEffect(() => {
    if (!playing || !timeline) return;

    playingRef.current = true;
    lastFrameRef.current = performance.now();

    const animate = (now: number) => {
      if (!playingRef.current) return;

      const dt = (now - lastFrameRef.current) / 1000;
      lastFrameRef.current = now;
      const next = Math.min(playbackDuration, currentTimeRef.current + dt * playbackSpeed);
      setPlaybackTime(next);

      if (next >= playbackDuration) {
        playingRef.current = false;
        setPlaying(false);
        cancelFrame.current = null;
        return;
      }

      if (playingRef.current) {
        cancelFrame.current = workspaceFrame(animate);
      }
    };

    cancelFrame.current = workspaceFrame(animate);

    return () => {
      if (cancelFrame.current) cancelFrame.current();
      cancelFrame.current = null;
    };
  }, [playing, playbackSpeed, playbackDuration, setPlaybackTime, timeline]);

  // --- Playback controls ---
  const goToStart = useCallback(() => {
    pausePlayback();
    setPlaybackTime(0);
  }, [pausePlayback, setPlaybackTime]);

  const goToEnd = useCallback(() => {
    pausePlayback();
    setPlaybackTime(playbackDuration);
  }, [pausePlayback, playbackDuration, setPlaybackTime]);

  const stepBack = useCallback(() => {
    if (!timeline) return;
    pausePlayback();
    // Find previous segment boundary
    let prev = 0;
    for (const seg of timeline.segments) {
      if (seg.startTime >= currentTimeRef.current - 0.001) break;
      prev = seg.startTime;
    }
    setPlaybackTime(prev);
  }, [pausePlayback, setPlaybackTime, timeline]);

  const stepForward = useCallback(() => {
    if (!timeline) return;
    pausePlayback();
    // Find next segment boundary
    for (const seg of timeline.segments) {
      if (seg.startTime > currentTimeRef.current + 0.001) {
        setPlaybackTime(seg.startTime);
        return;
      }
    }
    setPlaybackTime(playbackDuration);
  }, [pausePlayback, playbackDuration, setPlaybackTime, timeline]);

  const togglePlay = useCallback(() => {
    if (playingRef.current) {
      pausePlayback();
      return;
    }
    if (!timeline || playbackDuration <= 0) return;
    if (currentTimeRef.current >= playbackDuration) {
      setPlaybackTime(0);
    }
    playingRef.current = true;
    setPlaying(true);
  }, [pausePlayback, playbackDuration, setPlaybackTime, timeline]);

  // Space is the conventional transport shortcut. Keep form controls and
  // buttons isolated so adjusting speed or a toggle never starts playback.
  useEffect(() => {
    const handleKey = (event: KeyboardEvent) => {
      if (event.code !== 'Space') return;
      const target = event.target;
      if (
        target instanceof HTMLElement &&
        (target.isContentEditable ||
          ['INPUT', 'SELECT', 'TEXTAREA', 'BUTTON'].includes(target.tagName))
      ) {
        return;
      }
      event.preventDefault();
      togglePlay();
    };
    window.addEventListener('keydown', handleKey);
    return () => window.removeEventListener('keydown', handleKey);
  }, [togglePlay]);

  const toggleKerf = (enabled: boolean) => {
    setShowKerf(enabled);
    if (enabled) { setColorBySource(false); setSoloSource(null); }
  };
  const toggleSourceColor = (enabled: boolean) => {
    setColorBySource(enabled);
    setSoloSource(null);
    if (enabled) setShowKerf(false);
  };

  // Stats from backend (authoritative)
  const stats = data?.stats;

  return createPortal(
    <>
    <MovableResizableDialogFrame
      title={title ?? t('dialog.preview.title')}
      titleId="preview-window-title"
      agentControls={{
        ...draftControls({
          playing, seconds: currentTime, duration: playbackDuration, speed: playbackSpeed,
          speeds: SPEED_OPTIONS, travel: showTravel, ready: !!timeline, plan: data?.plan_id,
          showBurnProgress, showOverscan, shadeByPower, invertView, showKerf, colorBySource: colorBySourceActive,
          soloSource: focusedSource ?? '', zoom: (vpOverride ?? defaultVp).zoom,
          panX: (vpOverride ?? defaultVp).offset.x, panY: (vpOverride ?? defaultVp).offset.y,
        }, {
          showBurnProgress: setShowBurnProgress, showOverscan: setShowOverscan, shadeByPower: setShadeByPower,
          showKerf: kerfLegend.length > 0 ? toggleKerf : undefined,
          invertView: setInvertView, colorBySource: sourceViewAvailable ? toggleSourceColor : undefined,
          soloSource: colorBySourceActive ? v => setSoloSource(visibleSources.find(s => s === v) ?? null) : undefined,
          zoom: v => setVpOverride({ ...(vpOverride ?? defaultVp), zoom: inRange(v, 5, 2000) }),
          panX: x => setVpOverride({ ...(vpOverride ?? defaultVp), offset: { ...(vpOverride ?? defaultVp).offset, x } }),
          panY: y => setVpOverride({ ...(vpOverride ?? defaultVp), offset: { ...(vpOverride ?? defaultVp).offset, y } }),
        }, undefined, { soloSource: ['', ...visibleSources] }),
        actions: { fit: () => setVpOverride(null) },
        preview: ({ transport, seconds, speed, travel }) => {
          if (transport && !agentTransport.includes(transport)) {
            throw agentTransportError();
          }
          if ((transport || seconds != null) && !timeline) throw agentPreviewError();
          if (speed != null && !SPEED_OPTIONS.some(s => s === speed)) throw agentSpeedError();
          if (seconds != null && (seconds < 0 || seconds > playbackDuration)) throw agentTimeError();
          if (speed != null) setPlaybackSpeed(speed);
          if (travel != null) setShowTravel(travel);
          if (seconds != null) { pausePlayback(); setPlaybackTime(seconds); }
          switch (transport) {
            case 'play': if (!playingRef.current) togglePlay(); break;
            case 'pause': pausePlayback(); break;
            case 'start': goToStart(); break;
            case 'end': goToEnd(); break;
            case 'next': stepForward(); break;
            case 'previous': stepBack(); break;
          }
        },
      }}
      testId="preview-window"
      initialWidth={900}
      initialHeight={680}
      minWidth={640}
      minHeight={460}
      zIndexClassName="z-[9750]"
      closeOnBackdropClick
      onRequestClose={onClose}
      closeOnEscape={!showSheets}
      closeDisabled={closeDisabled}
      headerActions={
        <>
          {previewState === 'stale' && (
            <span className="text-label text-bb-warning-fg">
              {manualRefreshRequired
                ? t('dialog.preview.stale_refresh_required')
                : t('dialog.preview.stale')}
            </span>
          )}
          {previewState === 'stale' && onRefresh && (
            <IconButton size="xs" icon={<RefreshCw size={16} />} label={t('dialog.preview.refresh')} onClick={onRefresh} />
          )}
        </>
      }
      footer={
        <div className="flex flex-col">
          {continueMode && (
            <div className="flex flex-wrap items-center gap-2 px-3.5 pt-[9px]">
              <span className="min-w-0 flex-1 text-label text-bb-text">
                {t('panels.machine.continue_job.notice')}
              </span>
              {continueMode.onFrame && (
                <Button onClick={continueMode.onFrame}>
                  {t('panels.machine.continue_job.frame')}
                </Button>
              )}
              <Button tone="primary" disabled={continueMode.starting} onClick={continueMode.onStartHere}>
                {t('panels.machine.continue_job.start_here')}
              </Button>
            </div>
          )}
          <Section>
            <div className="flex flex-wrap gap-1.5">
              <PreviewOption
                checked={showTravel}
                onChange={setShowTravel}
                label={t('dialog.preview.show_travel')}
              />
              <PreviewOption
                checked={showBurnProgress}
                onChange={setShowBurnProgress}
                label={t('dialog.preview.show_progress')}
              />
              <PreviewOption
                checked={showOverscan}
                onChange={setShowOverscan}
                label={t('dialog.preview.show_overscan')}
              />
              <PreviewOption
                checked={shadeByPower}
                onChange={setShadeByPower}
                label={t('dialog.preview.shade_by_power')}
              />
              {kerfLegend.length > 0 && (
                <PreviewOption checked={showKerf} onChange={toggleKerf}
                  label={t('workshop.kerf')} />
              )}
              {sourceViewAvailable && (
                <PreviewOption
                  checked={colorBySource}
                  onChange={toggleSourceColor}
                  label={t('dialog.preview.color_by_source')}
                />
              )}
              <PreviewOption
                checked={invertView}
                onChange={setInvertView}
                label={t('dialog.preview.invert')}
              />
            </div>
            {showKerf && (
              <div className="flex flex-wrap gap-2 text-hint">
                {kerfLegend.map(role => (
                  <span key={role.join('/')} className="flex items-center gap-1">
                    <span className="size-3 rounded-full" style={{ backgroundColor: kerfColor(role, previewDarkBed) }} />
                    {t(role[1] ? 'workshop.hole' : 'workshop.part')} · {t(role[0] > 0 ? 'workshop.outside' : 'workshop.inside')} {displayLineInterval(Math.abs(role[0]), displayUnit)} {lengthUnitLabel(displayUnit)}
                  </span>
                ))}
                <span className="text-bb-text-muted">{t('workshop.nesting')}</span>
              </div>
            )}
            {colorBySourceActive && visibleSources.length > 0 && (
              <div className="flex flex-wrap items-center gap-2" role="group" aria-label={t('controller_choice.galvo_source')}>
                {visibleSources.map(source => (
                  <Button
                    key={source}
                    tone={focusedSource === source ? 'tint' : 'default'}
                    aria-pressed={focusedSource === source}
                    onClick={() => setSoloSource(focusedSource === source ? null : source)}
                    icon={<span aria-hidden="true" className="h-2.5 w-2.5 rounded-full" style={{ background: sourceColors[source] }} />}
                  >
                    {t(sourceLabels[source])}
                  </Button>
                ))}
              </div>
            )}
            {!continueMode && !g3FocusTest && data && previewState === 'current' && (
              <Button onClick={() => { pausePlayback(); setSheetPlan(data.plan_id); }}>
                {t('dialog.preview.sheets')}
              </Button>
            )}
            <p className="m-0 text-hint text-bb-text-muted" data-testid="preview-options-help">
              {t('dialog.preview.options_help', {
                defaultValue: 'Travel is laser-off motion. Progress shows completed burn. Overscan shows raster acceleration beyond the artwork. Shade by Power and Invert affect only this display.',
              })}
            </p>
          </Section>
        </div>
      }
    >
      <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
        {/* Canvas area */}
        <div
          ref={containerRef}
          className="relative m-3 mb-2 min-h-0 flex-1 overflow-hidden rounded-bb-panel bg-bb-bg shadow-bb-panel"
        >
          {previewState === 'generating' && !previewGenerationDialogVisible && (
            <div className="absolute inset-0 z-10 flex flex-col items-center justify-center gap-3 bg-bb-bg/70 backdrop-blur-[1px]">
              <span className="text-label text-bb-text-muted">{t('dialog.preview.generating')}</span>
              {onCancelGeneration && (
                <Button onClick={onCancelGeneration}>{t('common.cancel')}</Button>
              )}
            </div>
          )}
          {previewState === 'error' && (
            <div className="absolute inset-0 z-10 flex items-center justify-center bg-bb-bg/70">
              <span className="text-label text-bb-error-fg">
                {t('dialog.preview.generation_failed')}
              </span>
            </div>
          )}
          {previewState === 'idle' && !data && (
            <div className="absolute inset-0 z-10 flex items-center justify-center bg-bb-bg/70">
              <span className="text-label text-bb-text-muted">{t('dialog.preview.no_data')}</span>
            </div>
          )}
          <canvas
            ref={canvasRef}
            className="w-full h-full"
            style={{ display: 'block', cursor: isPanning ? 'grabbing' : 'grab' }}
            onWheel={(e) => {
              e.preventDefault();
              // Compute the current viewport so we zoom around the mouse
              const cur = vpOverride ?? defaultVp;
              const factor = e.deltaY < 0 ? 1.15 : 1 / 1.15;
              const newZoom = Math.max(5, Math.min(2000, cur.zoom * factor));

              // Zoom toward mouse position: adjust offset so the world
              // point under the cursor stays fixed on screen.
              const rect = canvasRef.current?.getBoundingClientRect();
              const mouseX = e.clientX - (rect?.left ?? 0);
              const mouseY = e.clientY - (rect?.top ?? 0);
              const scale = pxPerMm(cur.zoom);
              const newScale = pxPerMm(newZoom);
              // World point under mouse: (mouseX - canvasWidth/2) / scale + offset
              const worldX = (mouseX - canvasSize.width / 2) / scale + cur.offset.x;
              const worldY = (mouseY - canvasSize.height / 2) / scale + cur.offset.y;
              // New offset so the same world point maps to the same screen pos
              const newOffsetX = worldX - (mouseX - canvasSize.width / 2) / newScale;
              const newOffsetY = worldY - (mouseY - canvasSize.height / 2) / newScale;

              setVpOverride({ offset: { x: newOffsetX, y: newOffsetY }, zoom: newZoom });
            }}
            onMouseDown={(e) => {
              if (e.button !== 0) return;
              const cur = vpOverride ?? defaultVp;
              dragRef.current = {
                startX: e.clientX,
                startY: e.clientY,
                origOffset: { ...cur.offset },
              };
              setIsPanning(true);
            }}
            onMouseMove={panTo}
            onMouseUp={(e) => {
              panTo(e);
              dragRef.current = null;
              setIsPanning(false);
            }}
            onMouseLeave={() => {
              dragRef.current = null;
              setIsPanning(false);
            }}
            onDoubleClick={() => setVpOverride(null)}
          />
          <div className="absolute right-2 top-2 flex gap-0.5 rounded-bb-control bg-bb-panel/90 p-0.5 shadow-bb-panel">
            <IconButton
              size="xs"
              icon={<Scan size={16} aria-hidden />}
              label={t('dialog.preview.fit_artwork')}
              onClick={fitArtwork}
              disabled={!data}
            />
            <IconButton
              size="xs"
              icon={<Maximize2 size={16} aria-hidden />}
              label={t('toolbars.main.fit_page')}
              onClick={() => setVpOverride(null)}
              disabled={!data}
            />
          </div>
        </div>

        {machine && data && previewState !== 'stale' && (
          <MarkingSummary layers={layers} profile={machine} preview={data} g3FocusTest={g3FocusTest} />
        )}
        {/* Warnings row */}
        {data && data.warnings.length > 0 && (
          <div className="mx-3 mb-2">
            <DialogNotice tone="warning">
              <div className="flex flex-col gap-0.5">
                {data.warnings.map((w, i) => (
                  <span key={i}>{w}</span>
                ))}
              </div>
            </DialogNotice>
          </div>
        )}

        {data && data.failed_entries.length > 0 && (
          <div className="mx-3 mb-2">
            <DialogNotice tone="error">
              <div className="flex flex-col gap-0.5">
                {data.failed_entries.map((failure, i) => (
                  <span key={i}>{failure}</span>
                ))}
              </div>
            </DialogNotice>
          </div>
        )}

        {/* Stats row */}
        <div className="mx-3 mb-2 flex flex-wrap gap-1.5">
          <PreviewStat
            icon={<Clock3 size={13} />}
            label={t('dialog.preview.duration', {
              value: stats ? formatTime(stats.estimated_duration_secs) : '--:--',
            })}
          />
          <PreviewStat
            icon={<ListTree size={13} />}
            label={t('dialog.preview.segments', { value: stats?.segment_count ?? '-' })}
          />
          <PreviewStat
            icon={<Flame size={13} />}
            label={t('dialog.preview.burn', {
              value: stats ? formatDistance(stats.burn_distance_mm, displayUnit) : '-',
            })}
          />
          <PreviewStat
            icon={<Route size={13} />}
            label={t('dialog.preview.travel', {
              value: stats ? formatDistance(stats.travel_distance_mm, displayUnit) : '-',
            })}
          />
          {stats && stats.raster_line_count > 0 && (
            <PreviewStat
              icon={<ScanLine size={13} />}
              label={t('dialog.preview.raster_lines', { value: stats.raster_line_count })}
            />
          )}
        </div>

        {/* Playback controls */}
        <Panel
          className="mx-3 mb-3 shrink-0"
          title={
            <span className="tabular-nums">
              {t('dialog.preview.playback', {
                current: formatTime(currentTime),
                total: formatTime(playbackDuration),
              })}
            </span>
          }
        >
          <div className="flex items-center gap-3 px-3.5 pb-3 pt-2">
            {/* Transport buttons */}
            <div className="flex shrink-0 items-center gap-1">
              <IconButton
                size="sm"
                icon={<SkipBack size={16} />}
                label={t('dialog.preview.go_to_start')}
                onClick={goToStart}
                disabled={!timeline}
              />
              <IconButton
                size="sm"
                icon={<StepBack size={16} />}
                label={t('dialog.preview.previous_segment')}
                onClick={stepBack}
                disabled={!timeline}
              />
              <IconButton
                icon={
                  playing ? (
                    <Pause size={18} strokeWidth={2.5} />
                  ) : (
                    <Play size={18} strokeWidth={2.5} />
                  )
                }
                label={playing ? t('dialog.preview.pause') : t('dialog.preview.play')}
                onClick={togglePlay}
                disabled={!timeline}
                pressed={playing}
                testId="preview-play-pause"
              />
              <IconButton
                size="sm"
                icon={<StepForward size={16} />}
                label={t('dialog.preview.next_segment')}
                onClick={stepForward}
                disabled={!timeline}
              />
              <IconButton
                size="sm"
                icon={<SkipForward size={16} />}
                label={t('dialog.preview.go_to_end')}
                onClick={goToEnd}
                disabled={!timeline}
              />
            </div>

            {/* Scrubber */}
            <div className="relative flex min-w-0 flex-1 items-center">
              {continueMode && continueTime !== undefined && playbackDuration > 0 && (
                <div
                  data-testid="continue-restart-marker"
                  aria-hidden="true"
                  className="pointer-events-none absolute top-0 h-full w-0.5 -translate-x-1/2 bg-bb-warning-fg"
                  style={{ left: `${Math.min(100, Math.max(0, (continueTime / playbackDuration) * 100))}%` }}
                />
              )}
              <input type="range"
                aria-label={t('dialog.preview.playback_position')}
                min={0}
                max={playbackDuration || 1}
                step={0.01}
                value={currentTime}
                onPointerDown={pausePlayback}
                onChange={(e) => {
                  pausePlayback();
                  const value = Number(e.target.value);
                  if (continueMode) {
                    // Snap to a restart point so the user can only pick real ones.
                    const index = restartIndexAtOrBefore(continueMode.restartTimes, value);
                    setPlaybackTime(continueMode.restartTimes[index] ?? 0);
                    continueMode.onSelect(index);
                    return;
                  }
                  setPlaybackTime(value);
                }}
                className="bb-range w-full cursor-pointer disabled:cursor-not-allowed disabled:opacity-50"
                style={{ background: rangeTrackBackground(currentTime, 0, playbackDuration || 1) }}
                disabled={!timeline}
              />
            </div>

            {/* Speed selector */}
            <Select
              label={t('dialog.preview.playback_speed')}
              hideLabel
              value={String(playbackSpeed)}
              options={SPEED_OPTIONS.map((s) => ({
                value: String(s),
                label: t('dialog.preview.speed_multiplier', { value: s }),
              }))}
              onChange={(value) => setPlaybackSpeed(Number(value))}
            />
          </div>
        </Panel>
      </div>
    </MovableResizableDialogFrame>
    {showSheets && data && (
      <SheetPreview data={data} colors={layerColors} displayUnit={displayUnit} onClose={() => setSheetPlan(null)} />
    )}
    </>,
    document.body,
  );
}

function PreviewOption({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
}) {
  return (
    <label
      className={`flex h-bb-control cursor-pointer items-center gap-1.5 rounded-bb-control px-2.5 text-label transition-colors ${
        checked ? 'bg-bb-accent/10 text-bb-text' : 'text-bb-text-muted hover:bg-bb-hover hover:text-bb-text'
      }`}
    >
      <input type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
        className="accent-bb-accent"
      />
      {label}
    </label>
  );
}

function PreviewStat({ icon, label }: { icon: React.ReactNode; label: string }) {
  return (
    <span className="flex h-7 items-center gap-1.5 rounded-bb-control bg-bb-surface-2 px-2.5 text-label tabular-nums text-bb-text-muted">
      <span aria-hidden="true" className="flex text-bb-text-dim">{icon}</span>
      {label}
    </span>
  );
}
