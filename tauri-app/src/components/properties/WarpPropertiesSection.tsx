import { useTranslation } from 'react-i18next';
import { useUiStore, type MeshDeformMode } from '../../stores/uiStore';
import { WaveSine } from '../../icons';
import { SegmentedControl } from '../shared/SegmentedControl';
import { INSPECTOR_HELP_TEXT_CLASS } from '../shared/panelAppearance';
import { ContextualToolSection } from './ContextualToolSection';

const MODES: Array<{
  mode: MeshDeformMode;
  labelKey: 'warp_tool.four_points' | 'warp_tool.sixteen_points';
  titleKey: 'menus.tools.warp_selection_4_points' | 'menus.tools.deform_selection_16_points';
}> = [
  { mode: 'warp', labelKey: 'warp_tool.four_points', titleKey: 'menus.tools.warp_selection_4_points' },
  { mode: 'mesh', labelKey: 'warp_tool.sixteen_points', titleKey: 'menus.tools.deform_selection_16_points' },
];

export function WarpPropertiesSection({ className }: { className?: string }) {
  const { t } = useTranslation();
  const mode = useUiStore((state) => state.meshDeformMode);
  const setMode = useUiStore((state) => state.setMeshDeformMode);

  return (
    <ContextualToolSection title={t('warp_tool.title')} icon={<WaveSine size={16} />} testId="warp-properties-section" className={className}>
      {/* Each mode keeps its longer menu name as its accessible name and tooltip. */}
      <SegmentedControl
        label={t('warp_tool.title')}
        value={mode}
        options={MODES.map((option) => ({ value: option.mode, label: t(option.labelKey), ariaLabel: t(option.titleKey) }))}
        onChange={setMode}
      />
      <p className={`m-0 ${INSPECTOR_HELP_TEXT_CLASS}`}>
        {t(mode === 'warp' ? 'status.tool_hint.warp_selection' : 'status.tool_hint.deform_selection')}
      </p>
    </ContextualToolSection>
  );
}
