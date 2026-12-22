import { APP_COMMANDS } from '../../commands/appCommandIds';
import { executeAppCommand } from '../../commands/appCommands';
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { useTranslation } from 'react-i18next';
import { Type } from '../../icons';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import { useNotificationStore } from '../../stores/notificationStore';
import type { ObjectData } from '../../types/project';
import { TextControls, type TextControlValue } from './TextControls';
import { clearTextGuidePath } from './textLayoutMode';
import { patchForTextShape, type TextShapeMode } from './textShapeMode';
import {
  getPendingContentForObject,
  subscribePendingTextEdit,
} from '../../canvas/textEditSession';
import { usePanelHost } from '../../panels';
import { Button } from '../shared/Button';
import { Section } from '../shared/Panel';
import { propertiesSectionClass } from '../shared/panelAppearance';
import { variableTextAfterEdit } from '../../utils/variableTextEdit';

const TOAST_INFO = 'info' as const;
const EDIT_SESSION_SOURCE = 'double-click' as const;
const HEADER_TEST_ID = 'text-properties-header';

interface TextPropertiesPanelProps {
  objectId: string;
  data: Extract<ObjectData, { type: 'text' }>;
}

function TextContentEditor({
  value,
  label,
  onCommit,
}: {
  value: string;
  label: string;
  onCommit: (content: string) => void;
}) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);

  const commit = () => {
    if (draft !== value) onCommit(draft);
  };

  return (
    <label className="flex flex-col gap-1 text-label">
      <span className="text-bb-text-muted">{label}</span>
      <textarea
        value={draft}
        rows={2}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
            event.preventDefault();
            commit();
            event.currentTarget.blur();
          }
        }}
        className="min-h-14 w-full resize-y rounded-bb-control bg-bb-input px-2 py-1.5 text-label text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
      />
    </label>
  );
}

/** Switches off every field of locked text without changing the layout. */
const LOCKABLE_FIELDS_CLASS = 'contents';

export function TextPropertiesPanel({ objectId, data }: TextPropertiesPanelProps) {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const updateObjectData = useProjectStore((state) => state.updateObjectData);
  const locked = useProjectStore(
    (state) => state.project?.objects.find((object) => object.id === objectId)?.locked === true,
  );
  const pendingContentSave = useRef<Promise<boolean> | null>(null);
  const pendingContent = useSyncExternalStore(
    subscribePendingTextEdit,
    () => getPendingContentForObject(objectId),
    () => null,
  );
  const missingGlyphs = data.missing_glyphs ?? [];
  const controlValue: TextControlValue = {
    font_family: data.font_family,
    font_size_mm: data.font_size_mm,
    alignment: data.alignment,
    alignment_v: data.alignment_v ?? 'top',
    bold: data.bold,
    italic: data.italic,
    upper_case: data.upper_case ?? false,
    welded: data.welded ?? false,
    h_spacing: data.h_spacing ?? 0,
    v_spacing: data.v_spacing ?? 0,
    layout_mode: data.layout_mode ?? 'straight',
    on_path: data.on_path ?? false,
    path_offset: data.path_offset ?? 0,
    distort: data.distort ?? false,
    rtl: data.rtl ?? false,
    bend_radius: data.bend_radius ?? 0,
    transform_style: data.transform_style ?? 'none',
    transform_curve: data.transform_curve ?? 0,
    circle_placement: data.circle_placement ?? 'top_outside',
    max_width: data.max_width ?? null,
    squeeze: data.squeeze ?? false,
  };

  const patchData = (patch: Partial<TextControlValue>) => {
    void updateObjectData(objectId, { ...data, ...patch });
  };

  const changeShape = async (shape: TextShapeMode) => {
    useUiStore.getState().setPendingGuidePathText(null);
    const shapePatch = patchForTextShape(controlValue, shape);
    const nextData = {
      ...data,
      ...shapePatch,
      ...(shape === 'path' ? {} : { guide_path_id: null }),
    };
    const updated = await updateObjectData(objectId, nextData);
    if (updated && shape === 'path' && !nextData.guide_path_id) {
      useUiStore.getState().setPendingGuidePathText(objectId);
      useNotificationStore.getState().push(t('toolbars.properties.select_guide_path_hint'), 'info');
    }
  };

  const effectiveMode = data.on_path && (data.layout_mode ?? 'straight') === 'straight'
    ? 'path'
    : data.layout_mode ?? 'straight';

  const pathControls = effectiveMode === 'path' ? (
    <div className="flex flex-wrap items-center justify-between gap-2 rounded-bb-control bg-bb-surface-2 px-2 py-1.5">
      <span className={`text-label ${data.guide_path_id ? 'text-bb-text-muted' : 'text-bb-warning-fg'}`}>
        {data.guide_path_id ? t('toolbars.properties.linked') : t('toolbars.properties.no_path')}
      </span>
      <div className="flex gap-1">
        <Button
          onClick={() => {
            useUiStore.getState().setPendingGuidePathText(objectId);
            useNotificationStore.getState().push(t('toolbars.properties.select_guide_path_hint'), TOAST_INFO);
          }}
        >
          {data.guide_path_id ? t('toolbars.properties.pick') : t('toolbars.properties.select_path')}
        </Button>
        {data.guide_path_id ? (
          <Button tone="quiet" onClick={() => void clearTextGuidePath(objectId)}>
            {t('toolbars.properties.clear')}
          </Button>
        ) : null}
      </div>
    </div>
  ) : null;

  return (
    <Section
      title={t('panels.text_properties.title')}
      testId="text-properties-panel"
      headerTestId={HEADER_TEST_ID}
      className={propertiesSectionClass(orientation === 'wide')}
      actions={(
        <Button
          icon={<Type size={16} />}
          disabled={locked}
          onClick={() => useUiStore.getState().beginTextEditSession(objectId, EDIT_SESSION_SOURCE)}
        >
          {t('panels.text_properties.edit_on_canvas')}
        </Button>
      )}
    >
      <fieldset disabled={locked} className={LOCKABLE_FIELDS_CLASS}>
        <TextContentEditor
          label={t('panels.text_properties.content')}
          value={pendingContent ?? data.content}
          onCommit={(content) => { pendingContentSave.current = updateObjectData(objectId, { ...data, content, variable_text: variableTextAfterEdit(content, data.variable_text) }); }}
        />

        {(data.missing_font || missingGlyphs.length > 0) ? (
          <div className="rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-2 py-1.5 text-hint text-bb-warning-fg">
            {data.missing_font
              ? t('toolbars.properties.font_missing', { font: data.font_family })
              : t('toolbars.properties.missing_glyphs', { glyphs: missingGlyphs.join(' ') })}
          </div>
        ) : null}

        <Button
          wrap
          className="w-full"
          onClick={() => void (async () => {
            const projectId = useProjectStore.getState().project?.metadata.project_id;
            if (pendingContentSave.current && !await pendingContentSave.current) return;
            const current = useProjectStore.getState();
            if (current.project?.metadata.project_id === projectId && current.selectedObjectIds.length === 1 && current.selectedObjectIds[0] === objectId) {
              await executeAppCommand(APP_COMMANDS.TOOLS_PERSONALIZE_TEXT);
            }
          })()}
        >
          {t('personalization.title')}
        </Button>

        <TextControls
          value={controlValue}
          onPatch={patchData}
          onShapeChange={(shape) => void changeShape(shape)}
          pathControls={pathControls}
        />
      </fieldset>
    </Section>
  );
}
