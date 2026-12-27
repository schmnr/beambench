import { draftControls, inRange } from '../../commands/dialogControl';
import { ToolButton } from '../shared/ToolButton';
import { useMachineStore } from '../../stores/machineStore';
import { activeCapabilities } from '../../utils/machineCapabilities';
import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
  type WheelEvent as ReactWheelEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import {
  Maximize2,
  Check,
  ImageIcon,
  LoaderCircle,
  Minus,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  X,
} from '../../icons';
import { importService } from '../../services/importService';
import { projectService } from '../../services/projectService';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import { useProjectStore } from '../../stores/projectStore';
import { objectContentKind } from '../../commands/selectionContext';
import { useAppStore } from '../../stores/appStore';
import { defaultRasterSettings } from '../../types/cutEntryDefaults';
import { effectiveDpi, effectiveLineIntervalMm, imageRasterSettings } from '../../types/rasterSettings';
import {
  displayToMm,
  labelWithUnit,
  lengthStep,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';
import type { RasterAdjustments, RasterMode, RasterSettings } from '../../types/project';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { NumberInput } from '../shared/NumberInput';
import { RangeInput } from '../shared/RangeInput';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { Select } from '../shared/Select';
import { TextInput } from '../shared/TextInput';
import { Toggle } from '../shared/Toggle';
import { Tooltip } from '../shared/Tooltip';
import { Section } from '../shared/Panel';
import {
  DIALOG_TONE,
  DialogButton,
  DialogFooter,
  DialogNotice,
  DialogSectionHeader,
} from '../shared/DialogPrimitives';

const HELP_TEXT_CLASS = 'm-0 text-hint text-bb-text-muted';

interface AdjustImageDialogProps {
  objectId: string;
  onClose: () => void;
}

interface PreviewData {
  png_base64: string;
  width: number;
  height: number;
}

const DEFAULT_ADJUSTMENTS: RasterAdjustments = {
  brightness: 0,
  contrast: 0,
  gamma: 1,
  invert: false,
  threshold: 128,
  saturation: 1,
  sharpen: 0,
  edge_enhance: false,
  enhance_radius: 0,
  enhance_amount: 0,
  enhance_denoise: 0,
};

// The backend compares request IDs across dialog lifetimes. Keep this sequence
// outside the component so reopening Adjust Image cannot restart at request 1.
let adjustPreviewRequestSequence = Date.now() * 1000;

function nextAdjustPreviewRequestId(): number {
  adjustPreviewRequestSequence += 1;
  return adjustPreviewRequestSequence;
}

function errorMessage(error: unknown): string {
  return wrapBackendError(error instanceof Error ? error.message : String(error));
}

export function AdjustImageDialog({ objectId, onClose }: AdjustImageDialogProps) {
  const { t } = useTranslation();
  const displayUnit = useAppStore((state) => state.settings?.display_unit) ?? 'mm';
  const object = useProjectStore(
    (state) => state.project?.objects.find((candidate) => candidate.id === objectId) ?? null,
  );
  const layer = useProjectStore((state) => {
    const currentObject = state.project?.objects.find((candidate) => candidate.id === objectId);
    if (!currentObject) return null;
    return state.project?.layers.find((candidate) => candidate.id === currentObject.layer_id) ?? null;
  });

  const hasOtherImage = useProjectStore(({ project }) =>
    !!project && !!layer && project.objects.some((candidate) =>
      candidate.layer_id === layer.id && candidate.id !== objectId &&
      objectContentKind(candidate.data, project.objects) === 'raster',
    ),
  );

  const assetKey =
    object?.data.type === 'raster_image'
      ? (object.data as { asset_key: string }).asset_key
      : null;
  const adjustments =
    object?.data.type === 'raster_image'
      ? (object.data as { adjustments?: RasterAdjustments }).adjustments ?? DEFAULT_ADJUSTMENTS
      : DEFAULT_ADJUSTMENTS;
  const rasterSettings = layer ? imageRasterSettings(layer) ?? null : null;

  const [brightness, setBrightness] = useState(adjustments.brightness);
  const [contrast, setContrast] = useState(adjustments.contrast);
  const [gamma, setGamma] = useState(adjustments.gamma);
  const [invertAdjust, setInvertAdjust] = useState(adjustments.invert);
  const [threshold, setThreshold] = useState(adjustments.threshold);
  const [saturation, setSaturation] = useState(adjustments.saturation);
  const [sharpen, setSharpen] = useState(adjustments.sharpen ?? 0);
  const [edgeEnhance, setEdgeEnhance] = useState(adjustments.edge_enhance ?? false);
  const [enhanceRadius, setEnhanceRadius] = useState(adjustments.enhance_radius ?? 0);
  const [enhanceAmount, setEnhanceAmount] = useState(adjustments.enhance_amount ?? 0);
  const [enhanceDenoise, setEnhanceDenoise] = useState(adjustments.enhance_denoise ?? 0);

  const grayscale = useMachineStore(s => activeCapabilities(s).grayscale);
  const defaultMode = grayscale ? 'grayscale' : 'floyd_steinberg';
  const [mode, setMode] = useState<RasterMode>(rasterSettings?.mode ?? defaultMode);
  const [negative, setNegative] = useState(rasterSettings?.invert ?? false);
  const [lineInterval, setLineInterval] = useState(effectiveLineIntervalMm(rasterSettings));
  const [halftoneCpi, setHalftoneCpi] = useState(
    rasterSettings?.halftone_cells_per_inch ?? 10,
  );
  const [halftoneAngle, setHalftoneAngle] = useState(
    rasterSettings?.halftone_angle_deg ?? 0,
  );
  const [newsprintAngle, setNewsprintAngle] = useState(
    rasterSettings?.newsprint_angle_deg ?? 45,
  );
  const [newsprintFreq, setNewsprintFreq] = useState(
    rasterSettings?.newsprint_frequency ?? 10,
  );

  const [presets, setPresets] = useState<
    Array<{ name: string; adjustments: RasterAdjustments }>
  >([]);
  const [selectedPreset, setSelectedPreset] = useState('');
  const [showSaveInput, setShowSaveInput] = useState(false);
  const [savePresetName, setSavePresetName] = useState('');
  const [presetSaving, setPresetSaving] = useState(false);
  const [presetDeleting, setPresetDeleting] = useState(false);
  const [autoAdjusting, setAutoAdjusting] = useState(false);
  const [applying, setApplying] = useState(false);

  const [sourceBlobUrl, setSourceBlobUrl] = useState<string | null>(null);
  const [sourceLoading, setSourceLoading] = useState(true);
  const [sourceError, setSourceError] = useState<string | null>(null);
  const [sourceRefreshToken, setSourceRefreshToken] = useState(0);
  const [previewData, setPreviewData] = useState<PreviewData | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [previewRefreshToken, setPreviewRefreshToken] = useState(0);
  const requestIdRef = useRef(0);

  const [invertDisplay, setInvertDisplay] = useState(false);
  const [pixelSample, setPixelSample] = useState(false);
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [isPanning, setIsPanning] = useState(false);
  const panDragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    originX: number;
    originY: number;
  } | null>(null);

  useEffect(() => {
    if (!object || assetKey === null) onClose();
  }, [assetKey, object, onClose]);

  const loadPresets = useCallback(async () => {
    try {
      const next = await importService.getImagePresets();
      setPresets(Array.isArray(next) ? next : []);
    } catch (error) {
      setPresets([]);
      useNotificationStore.getState().push(errorMessage(error), 'error');
    }
  }, []);

  useEffect(() => {
    void loadPresets();
  }, [loadPresets]);

  useEffect(() => {
    if (!assetKey) return;
    let active = true;
    setSourceLoading(true);
    setSourceError(null);
    useProjectStore
      .getState()
      .loadAssetData(assetKey)
      .then((url) => {
        if (!active) return;
        if (!url) {
          setSourceBlobUrl(null);
          setSourceError(t('dialog.preview.generation_failed'));
          return;
        }
        setSourceBlobUrl(url);
      })
      .catch((error) => {
        if (!active) return;
        setSourceBlobUrl(null);
        setSourceError(errorMessage(error));
      })
      .finally(() => {
        if (active) setSourceLoading(false);
      });
    return () => {
      active = false;
    };
  }, [assetKey, sourceRefreshToken, t]);

  const currentAdjustments = useCallback(
    (): RasterAdjustments => ({
      ...adjustments,
      brightness,
      contrast,
      gamma,
      invert: invertAdjust,
      threshold,
      saturation,
      sharpen,
      edge_enhance: edgeEnhance,
      enhance_radius: enhanceRadius,
      enhance_amount: enhanceAmount,
      enhance_denoise: enhanceDenoise,
    }),
    [
      adjustments,
      brightness,
      contrast,
      edgeEnhance,
      enhanceAmount,
      enhanceDenoise,
      enhanceRadius,
      gamma,
      invertAdjust,
      saturation,
      sharpen,
      threshold,
    ],
  );

  const dpi = lineInterval > 0 ? Math.round(25.4 / lineInterval) : effectiveDpi(rasterSettings);

  useEffect(() => {
    const requestId = nextAdjustPreviewRequestId();
    requestIdRef.current = requestId;
    setPreviewError(null);
    void importService.cancelAdjustImagePreview(requestId).catch(() => undefined);

    const timer = window.setTimeout(() => {
      setPreviewLoading(true);
      importService
        .adjustImagePreview({
          objectId,
          brightness,
          contrast,
          gamma,
          invert: invertAdjust,
          threshold,
          saturation,
          sharpen,
          edgeEnhance,
          enhanceRadius,
          enhanceAmount,
          enhanceDenoise,
          mode,
          dpi,
          negative,
          passThrough: rasterSettings?.pass_through ?? false,
          halftoneCellsPerInch: halftoneCpi,
          halftoneAngleDeg: halftoneAngle,
          newsprintAngleDeg: newsprintAngle,
          newsprintFrequency: newsprintFreq,
          pixelSample,
          requestId,
        })
        .then((data) => {
          if (requestId !== requestIdRef.current) return;
          setPreviewData(data);
        })
        .catch((error) => {
          if (requestId !== requestIdRef.current) return;
          setPreviewError(errorMessage(error));
        })
        .finally(() => {
          if (requestId === requestIdRef.current) setPreviewLoading(false);
        });
    }, 300);

    return () => window.clearTimeout(timer);
  }, [
    brightness,
    contrast,
    dpi,
    edgeEnhance,
    enhanceAmount,
    enhanceDenoise,
    enhanceRadius,
    gamma,
    halftoneAngle,
    halftoneCpi,
    invertAdjust,
    mode,
    negative,
    newsprintAngle,
    newsprintFreq,
    objectId,
    pixelSample,
    previewRefreshToken,
    rasterSettings?.pass_through,
    saturation,
    sharpen,
    threshold,
  ]);

  useEffect(
    () => () => {
      const cancelId = nextAdjustPreviewRequestId();
      requestIdRef.current = cancelId;
      void importService.cancelAdjustImagePreview(cancelId).catch(() => undefined);
    },
    [],
  );

  const resetView = useCallback(() => {
    setZoom(1);
    setPan({ x: 0, y: 0 });
  }, []);

  const adjustZoom = useCallback((nextZoom: number) => {
    const clamped = Math.max(0.5, Math.min(10, nextZoom));
    setZoom(clamped);
    if (Math.abs(clamped - 1) < 1e-6) setPan({ x: 0, y: 0 });
  }, []);

  const handleWheel = useCallback(
    (event: ReactWheelEvent) => {
      event.preventDefault();
      event.stopPropagation();
      adjustZoom(zoom * (event.deltaY < 0 ? 1.15 : 1 / 1.15));
    },
    [adjustZoom, zoom],
  );

  const handlePointerDown = useCallback(
    (event: ReactPointerEvent<HTMLDivElement>) => {
      if (event.button !== 0) return;
      event.preventDefault();
      event.currentTarget.setPointerCapture(event.pointerId);
      panDragRef.current = {
        pointerId: event.pointerId,
        startX: event.clientX,
        startY: event.clientY,
        originX: pan.x,
        originY: pan.y,
      };
      setIsPanning(true);
    },
    [pan.x, pan.y],
  );

  const handlePointerMove = useCallback((event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = panDragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    setPan({
      x: drag.originX + event.clientX - drag.startX,
      y: drag.originY + event.clientY - drag.startY,
    });
  }, []);

  const handlePointerEnd = useCallback((event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = panDragRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    if (event.type === 'pointerup') handlePointerMove(event);
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    panDragRef.current = null;
    setIsPanning(false);
  }, [handlePointerMove]);

  const handleResetAll = () => {
    setBrightness(0);
    setContrast(0);
    setGamma(1);
    setInvertAdjust(false);
    setThreshold(128);
    setSaturation(1);
    setSharpen(0);
    setEdgeEnhance(false);
    setEnhanceRadius(0);
    setEnhanceAmount(0);
    setEnhanceDenoise(0);
    setMode(defaultMode);
    setNegative(false);
    setLineInterval(0.1);
    setHalftoneCpi(10);
    setHalftoneAngle(0);
    setNewsprintAngle(45);
    setNewsprintFreq(10);
    setSelectedPreset('');
  };

  const handleAutoAdjust = async () => {
    if (autoAdjusting || applying) return;
    setAutoAdjusting(true);
    try {
      const auto = await importService.autoAdjustImage(objectId);
      setBrightness(Math.round(auto.brightness * 100) / 100);
      setContrast(Math.round(auto.contrast * 100) / 100);
      setGamma(Math.round(auto.gamma * 100) / 100);
      setSharpen(Math.round(auto.sharpen * 100) / 100);
      setSelectedPreset('');
    } catch (error) {
      useNotificationStore.getState().push(errorMessage(error), 'error');
    } finally {
      setAutoAdjusting(false);
    }
  };

  const handlePresetSave = async () => {
    const presetName = savePresetName.trim();
    if (!presetName || presetSaving || applying) return;
    setPresetSaving(true);
    try {
      await importService.saveImagePreset(presetName, currentAdjustments());
      await loadPresets();
      setSelectedPreset(presetName);
      setShowSaveInput(false);
      setSavePresetName('');
    } catch (error) {
      useNotificationStore.getState().push(errorMessage(error), 'error');
    } finally {
      setPresetSaving(false);
    }
  };

  const handlePresetDelete = async () => {
    if (!selectedPreset || presetDeleting || applying) return;
    setPresetDeleting(true);
    try {
      await importService.deleteImagePreset(selectedPreset);
      await loadPresets();
      setSelectedPreset('');
    } catch (error) {
      useNotificationStore.getState().push(errorMessage(error), 'error');
    } finally {
      setPresetDeleting(false);
    }
  };

  // Only an explicit edit can clear the other switch. Moving or deleting a
  // sibling must leave a saved exception to the layer's negative intact.
  const changeImageInvert = (checked: boolean) => {
    setInvertAdjust(checked);
    if (checked && !hasOtherImage) setNegative(false);
  };

  const applyPreset = (name: string) => {
    const preset = presets.find((candidate) => candidate.name === name);
    setSelectedPreset(name);
    if (!preset) return;
    setBrightness(preset.adjustments.brightness);
    setContrast(preset.adjustments.contrast);
    setGamma(preset.adjustments.gamma);
    changeImageInvert(preset.adjustments.invert);
    setThreshold(preset.adjustments.threshold);
    setSaturation(preset.adjustments.saturation);
    setSharpen(preset.adjustments.sharpen ?? 0);
    setEdgeEnhance(preset.adjustments.edge_enhance ?? false);
    setEnhanceRadius(preset.adjustments.enhance_radius ?? 0);
    setEnhanceAmount(preset.adjustments.enhance_amount ?? 0);
    setEnhanceDenoise(preset.adjustments.enhance_denoise ?? 0);
  };

  const handleOk = async () => {
    if (applying) return;
    const currentObject = useProjectStore
      .getState()
      .project?.objects.find((candidate) => candidate.id === objectId);
    if (!currentObject || currentObject.data.type !== 'raster_image' || !layer) {
      onClose();
      return;
    }

    const canonicalLineInterval = lineInterval > 0 ? lineInterval : 0.1;
    // Keep settings edited elsewhere, including depth focus and cleanup passes.
    const nextRasterSettings: RasterSettings = {
      ...(rasterSettings ?? defaultRasterSettings()),
      dpi: Math.max(1, Math.round(25.4 / canonicalLineInterval)),
      mode,
      line_interval_mm: canonicalLineInterval,
      halftone_cells_per_inch: halftoneCpi,
      halftone_angle_deg: halftoneAngle,
      newsprint_angle_deg: newsprintAngle,
      newsprint_frequency: newsprintFreq,
      invert: negative,
    };

    setApplying(true);
    try {
      await projectService.applyAdjustImageDialog(
        objectId,
        currentAdjustments(),
        layer.id,
        nextRasterSettings,
      );
      await useProjectStore.getState().loadProject({ invalidatePreview: true });
      onClose();
    } catch (error) {
      useNotificationStore.getState().push(errorMessage(error), 'error');
      setApplying(false);
    }
  };

  const sourceWidth =
    object?.data.type === 'raster_image'
      ? (object.data as { original_width_px: number }).original_width_px
      : 0;
  const sourceHeight =
    object?.data.type === 'raster_image'
      ? (object.data as { original_height_px: number }).original_height_px
      : 0;
  const geometry = object?.transform ?? { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 };
  const geometryTransform = `matrix(${geometry.a}, ${geometry.b}, ${geometry.c}, ${geometry.d}, 0, 0)`;
  const previewTransform = {
    transform: `${pixelSample ? 'translate(-50%, -50%) ' : ''}translate(${pan.x}px, ${pan.y}px) scale(${zoom}) ${geometryTransform}`,
    transformOrigin: 'center center',
    filter: invertDisplay ? 'invert(1)' : undefined,
    width: pixelSample && previewData ? `${previewData.width}px` : undefined,
    height: pixelSample && previewData ? `${previewData.height}px` : undefined,
  };
  const originalTransform = {
    transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom}) ${geometryTransform}`,
    transformOrigin: 'center center',
  };
  const busy = applying || autoAdjusting || presetSaving || presetDeleting;
  const numberInputWidthClassName = 'w-24';
  const rasterModeOptions: Array<{ value: RasterMode; label: string }> = [
    ...(grayscale || mode === 'grayscale'
      ? [{ value: 'grayscale' as const, label: t('dialog.adjust_image.mode_grayscale') }]
      : []),
    { value: 'threshold', label: t('dialog.adjust_image.mode_threshold') },
    { value: 'floyd_steinberg', label: t('dialog.adjust_image.mode_floyd_steinberg') },
    { value: 'ordered_dither', label: t('dialog.adjust_image.mode_ordered_dither') },
    { value: 'stucki', label: t('dialog.adjust_image.mode_stucki') },
    { value: 'jarvis', label: t('dialog.adjust_image.mode_jarvis') },
    { value: 'sierra', label: t('dialog.adjust_image.mode_sierra') },
    { value: 'atkinson', label: t('dialog.adjust_image.mode_atkinson') },
    { value: 'halftone', label: t('dialog.adjust_image.mode_halftone') },
    { value: 'newsprint', label: t('dialog.adjust_image.mode_newsprint') },
    { value: 'sketch', label: t('dialog.adjust_image.mode_sketch') },
  ];
  // Sliced depth engraving is chosen in the layer settings, where its pass
  // settings live. A layer that already uses it keeps it here.
  const isDepthMap = mode === 'depth_map';
  if (rasterSettings?.mode === 'depth_map') {
    rasterModeOptions.push({ value: 'depth_map', label: t('panels.sub_layer_stack.raster_mode_depth_map') });
  }
  // A sliced depth image is read as it is: the tone controls do nothing.
  const toneDisabled = busy || isDepthMap;
  const previewPaneClass = `relative min-h-0 flex-1 overflow-hidden rounded-bb-panel border border-bb-accent/30 bg-bb-bg shadow-inner ${isPanning ? 'cursor-grabbing' : 'cursor-grab'}`;
  const viewIsFit = Math.abs(zoom - 1) < 1e-6 && Math.abs(pan.x) < 1e-6 && Math.abs(pan.y) < 1e-6;
  const pixelSampleLabel = `${t('dialog.adjust_image.processed')} 1:1`;
  const spinner = (size: number) => (
    <LoaderCircle size={size} className="animate-spin motion-reduce:animate-none" />
  );
  const presetOptions = [
    { value: '', label: t('dialog.adjust_image.select_preset') },
    ...presets.map((preset) => ({ value: preset.name, label: preset.name })),
  ];
  const modeOptions = rasterModeOptions.map((option) => {
    const unsupported = !grayscale && option.value === 'grayscale';
    return {
      value: option.value,
      label: option.label,
      disabled: unsupported,
      secondary: unsupported ? t('common.machine_unsupported') : undefined,
    };
  });
  const cancelPresetName = () => {
    setShowSaveInput(false);
    setSavePresetName('');
  };
  const renderPaneOverlays = ({
    loading,
    loadingLabel,
    error,
    onRetry,
  }: {
    loading: boolean;
    loadingLabel: string;
    error: string | null;
    onRetry: () => void;
  }) => (
    <>
      {loading && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 bg-bb-bg/60">
          <LoaderCircle size={20} className="animate-spin text-bb-accent motion-reduce:animate-none" />
          <span className="text-label text-bb-text">{loadingLabel}</span>
        </div>
      )}
      {error && !loading && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-bb-bg/85 px-6 text-center" role="alert">
          <span className="text-label text-bb-error-fg">{error}</span>
          <Button icon={<RefreshCw size={13} />} onClick={onRetry}>
            {t('dialog.preview.refresh')}
          </Button>
        </div>
      )}
    </>
  );

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...draftControls({
          contrast, brightness, gamma, threshold, saturation, sharpen, edgeEnhance, enhanceRadius, enhanceAmount, enhanceDenoise,
          invertAdjust, mode, negative, lineInterval, halftoneCpi, halftoneAngle, newsprintAngle, newsprintFreq,
          invertDisplay, pixelSample, zoom, panX: pan.x, panY: pan.y, selectedPreset, busy, previewError,
        }, busy ? {} : {
          ...(!toneDisabled && {
            contrast: v => setContrast(inRange(v, -1, 1)), brightness: v => setBrightness(inRange(v, -1, 1)),
            gamma: v => setGamma(inRange(v, 0.1, 3)), threshold: v => setThreshold(inRange(v, 0, 255, true)),
            saturation: v => setSaturation(inRange(v, 0, 2)), sharpen: v => setSharpen(inRange(v, 0, 2)),
            edgeEnhance: setEdgeEnhance, enhanceRadius: v => setEnhanceRadius(inRange(v, 0, 10)),
            enhanceAmount: v => setEnhanceAmount(inRange(v, 0, 3)), enhanceDenoise: v => setEnhanceDenoise(inRange(v, 0, 3)),
            invertAdjust: changeImageInvert,
          }),
          mode: setMode, negative: v => { setNegative(v); if (v && !hasOtherImage) setInvertAdjust(false); },
          lineInterval: v => setLineInterval(inRange(v, 0.01, 10)), halftoneCpi: v => setHalftoneCpi(inRange(v, 1, 100, true)),
          halftoneAngle: v => setHalftoneAngle(inRange(v, 0, 360)), newsprintAngle: v => setNewsprintAngle(inRange(v, 0, 360)),
          newsprintFreq: v => setNewsprintFreq(inRange(v, 1, 100)), invertDisplay: setInvertDisplay, pixelSample: setPixelSample,
          zoom: adjustZoom, panX: x => setPan({ ...pan, x }), panY: y => setPan({ ...pan, y }), selectedPreset: applyPreset,
        }, busy ? undefined : handleOk, {
          mode: modeOptions.filter(o => !o.disabled).map(o => o.value), selectedPreset: presetOptions.map(o => o.value),
        }),
        actions: busy ? {} : { auto: toneDisabled ? undefined : handleAutoAdjust, reset: handleResetAll, fit: resetView },
      }}
      title={t('dialog.adjust_image.title')}
      titleId="adjust-image-title"
      testId="adjust-image-dialog"
      initialWidth={1080}
      initialHeight={700}
      minWidth={780}
      minHeight={520}
      onRequestClose={busy ? undefined : onClose}
      footer={
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.secondary} onClick={onClose} disabled={busy}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.primary}
            onClick={() => void handleOk()}
            disabled={busy}
            data-testid="adjust-submit"
            icon={applying ? spinner(14) : undefined}
          >
            {t('common.ok')}
          </DialogButton>
        </DialogFooter>
      }
    >
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <section className="flex min-w-0 flex-1 flex-col gap-2 p-3 pr-2">
          <div className="flex min-h-bb-control items-center gap-2">
            <div className="flex min-w-0 items-center gap-2 text-label text-bb-text-dim" aria-live="polite">
              <ImageIcon size={14} className="shrink-0" />
              <span className="truncate">
                {previewLoading
                  ? t('dialog.adjust_image.updating')
                  : `${sourceWidth} × ${sourceHeight}`}
              </span>
            </div>
            <div className="flex-1" />
            <span className="w-12 text-right text-label tabular-nums text-bb-text-dim">
              {Math.round(zoom * 100)}%
            </span>
            <IconButton
              size="xs"
              icon={<Minus size={14} />}
              label={t('menus.view.zoom_out')}
              onClick={() => adjustZoom(zoom / 1.2)}
            />
            <ToolButton label={t('dialog.trace_image.fit')} icon={<Maximize2 size={16} aria-hidden />}
              tone={viewIsFit ? 'tint' : 'default'} onClick={resetView} aria-pressed={viewIsFit} />
            <Tooltip label={pixelSampleLabel}>
              <Button
                tone={pixelSample ? 'tint' : 'default'}
                onClick={() => {
                  setPixelSample((enabled) => !enabled);
                  resetView();
                }}
                aria-label={pixelSampleLabel}
                aria-pressed={pixelSample}
                data-testid="adjust-pixel-sample"
              >
                1:1
              </Button>
            </Tooltip>
            <IconButton
              size="xs"
              icon={<Plus size={14} />}
              label={t('menus.view.zoom_in')}
              onClick={() => adjustZoom(zoom * 1.2)}
            />
          </div>

          <div className="flex min-h-0 flex-1 gap-2">
            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
              <div className="flex items-center justify-between px-1 text-label">
                <span className="font-medium text-bb-text">{t('dialog.adjust_image.original')}</span>
                <span className="tabular-nums text-bb-text-dim">
                  {sourceWidth > 0 ? `${sourceWidth} × ${sourceHeight}` : ''}
                </span>
              </div>
              <div
                className={previewPaneClass}
                onWheel={handleWheel}
                onPointerDown={handlePointerDown}
                onPointerMove={handlePointerMove}
                onPointerUp={handlePointerEnd}
                onPointerCancel={handlePointerEnd}
                data-testid="adjust-original-preview"
              >
                {sourceBlobUrl && (
                  <img
                    src={sourceBlobUrl}
                    alt={t('dialog.adjust_image.original')}
                    className="h-full w-full select-none object-contain pointer-events-none"
                    style={originalTransform}
                    onError={() => {
                      setSourceBlobUrl(null);
                      setSourceError(t('dialog.preview.generation_failed'));
                    }}
                  />
                )}
                {renderPaneOverlays({
                  loading: sourceLoading,
                  loadingLabel: t('dialog.adjust_image.loading'),
                  error: sourceError,
                  onRetry: () => setSourceRefreshToken((token) => token + 1),
                })}
              </div>
            </div>

            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
              <div className="flex items-center justify-between px-1 text-label">
                <span className="font-medium text-bb-text">{t('dialog.adjust_image.processed')}</span>
                <span className="tabular-nums text-bb-text-dim">
                  {previewData ? `${previewData.width} × ${previewData.height}` : ''}
                </span>
              </div>
              <div
                className={previewPaneClass}
                onWheel={handleWheel}
                onPointerDown={handlePointerDown}
                onPointerMove={handlePointerMove}
                onPointerUp={handlePointerEnd}
                onPointerCancel={handlePointerEnd}
                data-testid="adjust-processed-preview"
              >
                {previewData && (
                  <img
                    src={`data:image/png;base64,${previewData.png_base64}`}
                    alt={t('dialog.adjust_image.processed')}
                    className={
                      pixelSample
                        ? 'absolute left-1/2 top-1/2 max-h-none max-w-none select-none pointer-events-none'
                        : 'h-full w-full select-none object-contain pointer-events-none'
                    }
                    style={previewTransform}
                  />
                )}
                {renderPaneOverlays({
                  loading: previewLoading,
                  loadingLabel: t('dialog.adjust_image.updating'),
                  error: previewError,
                  onRetry: () => setPreviewRefreshToken((token) => token + 1),
                })}
                {!previewData && !previewLoading && !previewError && (
                  <div className="absolute inset-0 flex items-center justify-center text-label text-bb-text-dim">
                    {t('dialog.adjust_image.no_preview')}
                  </div>
                )}
              </div>
            </div>
          </div>

          <div className="flex flex-col gap-0.5">
            <div className="flex items-center">
              <Toggle
                label={t('dialog.adjust_image.invert_display')}
                checked={invertDisplay}
                onChange={setInvertDisplay}
              />
            </div>
            <p className={HELP_TEXT_CLASS} data-testid="invert-display-help">
              {t('dialog.adjust_image.invert_display_help', {
                defaultValue: 'Preview only. The saved image and laser output are unchanged.',
              })}
            </p>
          </div>
        </section>

        <aside className="w-[330px] shrink-0 overflow-y-auto border-l border-bb-border">
          <DialogSectionHeader
            icon={<SlidersHorizontal size={14} />}
            title={t('menus.edit.settings')}
            actions={
              <>
                <Button
                  tone="quiet"
                  data-testid="adjust-auto"
                  onClick={() => void handleAutoAdjust()}
                  disabled={toneDisabled}
                  icon={autoAdjusting ? spinner(13) : <Sparkles size={13} />}
                >
                  {t('dialog.adjust_image.auto')}
                </Button>
                <IconButton
                  size="xs"
                  icon={<RotateCcw size={13} />}
                  label={t('dialog.adjust_image.reset_all')}
                  onClick={handleResetAll}
                  disabled={busy}
                />
              </>
            }
          />

          <Section
            title={t('dialog.adjust_image.presets')}
            actions={
              <div className="flex items-center gap-1">
                <IconButton
                  size="xs"
                  icon={presetSaving ? spinner(13) : <Save size={13} />}
                  label={t('common.save')}
                  onClick={() => setShowSaveInput(true)}
                  disabled={busy || showSaveInput}
                />
                <IconButton
                  size="xs"
                  icon={presetDeleting ? spinner(13) : <Trash2 size={13} />}
                  label={t('dialog.adjust_image.delete')}
                  onClick={() => void handlePresetDelete()}
                  disabled={busy || !selectedPreset}
                />
              </div>
            }
          >
            <Select
              label={t('dialog.adjust_image.presets')}
              hideLabel
              value={selectedPreset}
              options={presetOptions}
              onChange={applyPreset}
              disabled={busy}
              selectClassName="w-full"
              testId="adjust-preset-select"
            />
            {showSaveInput && (
              <div className="flex items-center gap-1.5">
                <div className="min-w-0 flex-1">
                  <TextInput
                    label={t('dialog.adjust_image.preset_name')}
                    labelHidden
                    placeholder={t('dialog.adjust_image.preset_name')}
                    inputWidthClassName="w-full"
                    value={savePresetName}
                    onChange={setSavePresetName}
                    onKeyDown={(event) => {
                      if (event.key === 'Enter' && savePresetName.trim()) {
                        event.preventDefault();
                        event.stopPropagation();
                        void handlePresetSave();
                      } else if (event.key === 'Escape') {
                        event.preventDefault();
                        event.stopPropagation();
                        cancelPresetName();
                      }
                    }}
                    autoFocus
                    disabled={presetSaving}
                    data-testid="adjust-preset-name"
                  />
                </div>
                <IconButton
                  size="xs"
                  icon={<Check size={13} />}
                  label={t('common.ok')}
                  onClick={() => void handlePresetSave()}
                  disabled={!savePresetName.trim() || presetSaving}
                  testId="adjust-save-preset-confirm"
                />
                <IconButton
                  size="xs"
                  icon={<X size={13} />}
                  label={t('common.cancel')}
                  onClick={cancelPresetName}
                  disabled={presetSaving}
                />
              </div>
            )}
          </Section>

          <Section title={t('dialog.adjust_image.image_settings')}>
            {isDepthMap && (
              <DialogNotice tone="warning">
                {t('dialog.adjust_image.depth_map_no_adjustments')}
              </DialogNotice>
            )}
            <RangeInput label={t('dialog.adjust_image.contrast')} value={contrast} onChange={setContrast} min={-1} max={1} step={0.01} disabled={toneDisabled} testId="adjust-contrast" />
            <RangeInput label={t('dialog.adjust_image.brightness')} value={brightness} onChange={setBrightness} min={-1} max={1} step={0.01} disabled={toneDisabled} testId="adjust-brightness" />
            <RangeInput label={t('dialog.adjust_image.gamma')} value={gamma} onChange={setGamma} min={0.1} max={3} step={0.01} disabled={toneDisabled} testId="adjust-gamma" />
            {(mode === 'threshold' || rasterSettings?.pass_through) && (
              <RangeInput label={t('dialog.adjust_image.threshold')} value={threshold} onChange={(value) => setThreshold(Math.round(value))} min={0} max={255} step={1} disabled={toneDisabled} testId="adjust-threshold" />
            )}
            {!rasterSettings?.pass_through && (
              <>
                <RangeInput label={t('dialog.adjust_image.saturation')} value={saturation} onChange={setSaturation} min={0} max={2} step={0.01} disabled={toneDisabled} testId="adjust-saturation" />
                <RangeInput label={t('dialog.adjust_image.sharpen')} value={sharpen} onChange={setSharpen} min={0} max={2} step={0.01} disabled={toneDisabled} testId="adjust-sharpen" />
                <Toggle
                  label={t('dialog.adjust_image.invert')}
                  checked={invertAdjust}
                  onChange={changeImageInvert}
                  disabled={toneDisabled}
                />
                <Toggle label={t('dialog.adjust_image.edge_enhance')} checked={edgeEnhance} onChange={setEdgeEnhance} disabled={toneDisabled} />
                <p className={HELP_TEXT_CLASS}>
                  {t('dialog.adjust_image.invert_adjustment_help', {
                    defaultValue: 'Invert is saved with this image and runs before the layer’s raster processing.',
                  })}
                </p>
              </>
            )}
            <RangeInput label={t('dialog.adjust_image.enhance_radius')} value={enhanceRadius} onChange={setEnhanceRadius} min={0} max={10} step={0.1} disabled={toneDisabled} testId="adjust-enhance-radius" />
            <RangeInput label={t('dialog.adjust_image.enhance_amount')} value={enhanceAmount} onChange={setEnhanceAmount} min={0} max={3} step={0.1} disabled={toneDisabled} testId="adjust-enhance-amount" />
            <RangeInput label={t('dialog.adjust_image.enhance_denoise')} value={enhanceDenoise} onChange={setEnhanceDenoise} min={0} max={3} step={0.1} disabled={toneDisabled} testId="adjust-enhance-denoise" />
          </Section>

          <Section title={t('dialog.adjust_image.layer_settings')}>
            <Select
              label={t('dialog.adjust_image.image_mode')}
              value={mode}
              options={modeOptions}
              onChange={(value) => setMode(value as RasterMode)}
              disabled={busy}
              selectClassName="w-40"
            />
            <Toggle
              label={t('dialog.adjust_image.negative_image')}
              checked={negative}
              onChange={(checked) => {
                setNegative(checked);
                if (checked && !hasOtherImage) setInvertAdjust(false);
              }}
              disabled={busy}
            />
            {invertAdjust && negative ? (
              <DialogNotice tone="warning" testId="double-invert-warning">
                {t('dialog.adjust_image.double_invert_warning')}
              </DialogNotice>
            ) : (
              <p className={HELP_TEXT_CLASS}>
                {t('dialog.adjust_image.negative_image_help', {
                  defaultValue: 'Negative Image inverts the layer output. If Invert above is also on, the two inversions can cancel.',
                })}
              </p>
            )}
            {mode === 'halftone' && (
              <>
                <NumberInput label={t('dialog.adjust_image.cells_per_inch')} value={halftoneCpi} onChange={(value) => setHalftoneCpi(Math.round(value))} min={1} max={100} step={1} disabled={busy} inputWidthClassName={numberInputWidthClassName} />
                <NumberInput label={t('dialog.adjust_image.halftone_angle')} value={halftoneAngle} onChange={setHalftoneAngle} min={0} max={360} step={0.5} disabled={busy} inputWidthClassName={numberInputWidthClassName} />
              </>
            )}
            {mode === 'newsprint' && (
              <>
                <NumberInput label={t('dialog.adjust_image.newsprint_angle')} value={newsprintAngle} onChange={setNewsprintAngle} min={0} max={360} step={1} disabled={busy} inputWidthClassName={numberInputWidthClassName} />
                <NumberInput label={t('dialog.adjust_image.frequency')} value={newsprintFreq} onChange={setNewsprintFreq} min={1} max={100} step={1} disabled={busy} inputWidthClassName={numberInputWidthClassName} />
              </>
            )}
            <NumberInput
              label={labelWithUnit(t('dialog.adjust_image.line_interval'), lengthUnitLabel(displayUnit))}
              value={roundDisplayLength(mmToDisplay(lineInterval, displayUnit), displayUnit)}
              onChange={(value) => setLineInterval(displayToMm(value, displayUnit))}
              min={mmToDisplay(0.01, displayUnit)}
              max={mmToDisplay(10, displayUnit)}
              step={lengthStep(displayUnit, 0.001, 0.001)}
              disabled={busy}
              inputWidthClassName={numberInputWidthClassName}
            />
            <NumberInput
              label={t('dialog.adjust_image.dpi')}
              value={dpi}
              onChange={(value) => {
                const nextDpi = Math.max(1, value);
                setLineInterval(parseFloat((25.4 / nextDpi).toFixed(4)));
              }}
              min={1}
              max={2540}
              step={1}
              disabled={busy}
              inputWidthClassName={numberInputWidthClassName}
            />
          </Section>
        </aside>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
