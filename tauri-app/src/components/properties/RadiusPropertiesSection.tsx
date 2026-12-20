import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import { useUiStore } from '../../stores/uiStore';
import { displayToMm, lengthStep, lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { NumberInput } from '../shared/NumberInput';
import { TriangleRight } from '../../icons';
import { ContextualToolSection } from './ContextualToolSection';

export function RadiusPropertiesSection({ className }: { className?: string }) {
  const { t } = useTranslation();
  const settings = useAppStore((state) => state.settings);
  const radiusToolValue = useUiStore((state) => state.radiusToolValue);
  const setRadiusToolValue = useUiStore((state) => state.setRadiusToolValue);
  const displayUnit = settings?.display_unit === 'inches' ? 'inches' : 'mm';
  const radiusMm = radiusToolValue ?? settings?.last_radius_mm ?? 5;

  return (
    <ContextualToolSection
      help={t('status.tool_hint.radius')}
      title={t('toolbars.modifiers.radius_tool')}
      icon={<TriangleRight size={16} />}
      testId="radius-properties-section"
      className={className}
    >
      <NumberInput commit="blur"
        label={t('toolbars.modifiers.radius_with_unit', { unit: lengthUnitLabel(displayUnit) })}
        value={roundDisplayLength(mmToDisplay(radiusMm, displayUnit), displayUnit)}
        onChange={(value) => setRadiusToolValue(displayToMm(value, displayUnit))}
        min={mmToDisplay(0.01, displayUnit)}
        step={lengthStep(displayUnit, 0.5, 0.01)}
      />
    </ContextualToolSection>
  );
}
