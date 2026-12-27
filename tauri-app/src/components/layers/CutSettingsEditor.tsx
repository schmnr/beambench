import { draftControls } from '../../commands/dialogControl';
import { useEffect, useId, useRef } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { getDocumentGeneration, useProjectStore } from '../../stores/projectStore';
import { SubLayerStack } from '../properties/SubLayerStack';
import { ArrowLeft, ArrowRight } from '../../icons';
import { IconButton } from '../shared/IconButton';
import { TextInput } from '../shared/TextInput';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { displayLayerName } from './layerNaming';

/** As wide as the old dialog (760 px); the frame keeps it inside the window. */
const INITIAL_WIDTH = 760;
const INITIAL_HEIGHT = 680;
const MIN_WIDTH = 420;
const MIN_HEIGHT = 320;

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

interface CutSettingsEditorProps {
  layerId: string;
  onClose: () => void;
  onSwitchLayer?: (newLayerId: string) => void;
}

const OVERLAY_TEST_ID = 'cut-settings-overlay';

export function CutSettingsEditor({ layerId, onClose, onSwitchLayer }: CutSettingsEditorProps) {
  const { t } = useTranslation();
  const titleId = useId();
  const layers = useProjectStore((s) => s.project?.layers ?? []);
  const layer = layers.find((candidate) => candidate.id === layerId) ?? null;
  const updateLayer = useProjectStore((s) => s.updateLayer);
  const bodyRef = useRef<HTMLDivElement>(null);
  const open = layer !== null;

  // The frame focuses its backdrop; this dialog has always opened on its first
  // control (Previous layer, or the name field when there is no previous layer).
  useEffect(() => {
    if (!open) return;
    const dialog = bodyRef.current?.closest('[role="dialog"]');
    dialog?.querySelector<HTMLElement>(FOCUSABLE)?.focus();
  }, [open]);

  if (!layer) {
    return null;
  }

  const layerIndex = layers.findIndex((candidate) => candidate.id === layerId);
  const previousLayer = layerIndex > 0 ? layers[layerIndex - 1] : null;
  const nextLayer = layerIndex >= 0 && layerIndex < layers.length - 1 ? layers[layerIndex + 1] : null;

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{
        ...draftControls({ layerId, name: displayLayerName(layer) }, {
          name: async name => { await updateLayer(layer.id, { name }); },
        }),
        actions: {
          previous: previousLayer && onSwitchLayer ? () => onSwitchLayer(previousLayer.id) : undefined,
          next: nextLayer && onSwitchLayer ? () => onSwitchLayer(nextLayer.id) : undefined,
        },
      }}
      title={t('panels.cut_settings.title')}
      titleId={titleId}
      testId="cut-settings-dialog"
      backdropTestId={OVERLAY_TEST_ID}
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={onClose}
      closeOnBackdropClick
      headerActions={
        <>
          <IconButton
            size="xs"
            icon={<ArrowLeft size={16} />}
            label={t('panels.cut_settings.previous_layer')}
            onClick={() => previousLayer && onSwitchLayer?.(previousLayer.id)}
            disabled={!previousLayer}
          />
          {/* Writes on every keystroke, as it always has (one undo step per edit). */}
          <TextInput
            label={t('panels.properties.name')}
            value={displayLayerName(layer)}
            onChange={(name) => void updateLayer(layer.id, { name })}
            data-testid="layer-name-input"
          />
          <IconButton
            size="xs"
            icon={<ArrowRight size={16} />}
            label={t('panels.cut_settings.next_layer')}
            onClick={() => nextLayer && onSwitchLayer?.(nextLayer.id)}
            disabled={!nextLayer}
          />
        </>
      }
    >
      <div ref={bodyRef} className="min-h-0 flex-1 overflow-y-auto px-[18px] py-3">
        {/* Keyed by the document so a half-typed value never carries into another project. */}
        <SubLayerStack key={getDocumentGeneration()} layerId={layer.id} />
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
