import { useTranslation } from 'react-i18next';
import { MousePointer2 } from '../../icons';
import { Section } from '../shared/Panel';
import { INSPECTOR_HELP_TEXT_CLASS } from '../shared/panelAppearance';
import { useUiStore } from '../../stores/uiStore';
import { TextControls, type TextControlValue } from './TextControls';
import { patchForTextShape } from './textShapeMode';

/**
 * Settings for the next text object, shown before anything is placed. The same
 * text controls as a selected text object, in the same Section treatment.
 */
export function TextDefaultsSection({ className }: { className?: string }) {
  const { t } = useTranslation();
  const textDefaults = useUiStore((state) => state.textDefaults);
  const updateTextDefaults = useUiStore((state) => state.updateTextDefaults);

  const value: TextControlValue = {
    ...textDefaults,
    max_width: textDefaults.max_width ?? null,
    squeeze: textDefaults.squeeze ?? false,
    rtl: textDefaults.rtl ?? false,
  };

  return (
    <Section title={t('panels.text_properties.tool_title')} testId="text-defaults-section" className={className}>
      <p className={`m-0 flex gap-2 ${INSPECTOR_HELP_TEXT_CLASS}`}>
        <MousePointer2 size={16} className="shrink-0 text-bb-text-dim" aria-hidden />
        <span>{t('panels.text_properties.creation_hint')}</span>
      </p>
      <TextControls
        value={value}
        creationMode
        onPatch={(patch) => updateTextDefaults(patch)}
        onShapeChange={(shape) => updateTextDefaults(patchForTextShape(value, shape))}
      />
    </Section>
  );
}
