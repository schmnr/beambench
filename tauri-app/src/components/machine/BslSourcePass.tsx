import { sourceDisplayName } from '../../canvas/previewSources';
import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../../stores/projectStore';
import type { GalvoProfileSource } from '../../types/machine';
import type { Project } from '../../types/project';
import { Button } from '../shared/Button';
import { BSL_CARD } from './bslUi';

export function BslSourcePass({ project, profileId, sources, disabled }: {
  project: Project; profileId: string; sources: GalvoProfileSource[]; disabled: boolean;
}) {
  const { t } = useTranslation();
  const isolate = useProjectStore(s => s.setAllLayersEnabled);
  const enabled = new Set(project.layers.filter(l => l.enabled && !l.is_tool_layer)
    .flatMap(l => l.entries.filter(e => e.output_enabled).map(e => e.galvo?.source_id ?? sources[0]?.id)));
  const options = sources.filter(s => enabled.has(s.id));
  if (options.length < 2 || options.length !== enabled.size) return null;
  const kind = 'only_galvo_source';
  return <section className={BSL_CARD}>
    <p>{t('dialog.device_settings.bsl_pass_help')}</p>
    <div className="flex flex-wrap gap-1">
      {options.map(source => <Button key={source.id} disabled={disabled} wrap
        onClick={() => void isolate({ kind, project_id: project.metadata.project_id, profile_id: profileId, source_id: source.id })}>
        {t('dialog.device_settings.bsl_only', { source: sourceDisplayName(source, t) || source.id })}
      </Button>)}
    </div>
  </section>;
}
