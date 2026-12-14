import { ChevronRight, X } from '../../icons';
import { useTranslation } from 'react-i18next';
import type { ProjectObject } from '../../types/project';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { Tooltip } from '../shared/Tooltip';

interface SelectionIsolationBreadcrumbProps {
  path: string[];
  objects: ProjectObject[];
  onNavigate: (depth: number) => void;
  onExit: () => void;
}

/** A crumb: quiet 24 px text button with a 6 px radius (mockup menu row radius). */

/** `aria-current` of the crumb for the group the user is inside. */
const CURRENT_LOCATION = 'location';

export function SelectionIsolationBreadcrumb({ path, objects, onNavigate, onExit }: SelectionIsolationBreadcrumbProps) {
  const { t } = useTranslation();
  if (path.length === 0) return null;
  const objectsById = new Map(objects.map((object) => [object.id, object]));

  return (
    <nav
      aria-label={t('selection.isolation_path')}
      className="absolute left-8 top-8 z-40 flex max-w-[calc(100%-4rem)] items-center gap-0.5 rounded-bb-panel bg-bb-surface-elevated p-1 text-label text-bb-text-soft shadow-bb-popover"
    >
      <Button tone="quiet" onClick={() => onNavigate(0)}>
        {t('selection.canvas')}
      </Button>
      {path.map((id, index) => {
        const name = objectsById.get(id)?.name || t('selection.group');
        const current = index === path.length - 1;
        return (
          <span key={id} className="flex min-w-0 items-center gap-0.5">
            <ChevronRight size={12} className="shrink-0 text-bb-text-dim" aria-hidden={true} />
            <Tooltip label={name}>
              <Button
                tone="quiet"
                aria-current={current ? CURRENT_LOCATION : undefined}
                className={`max-w-40 ${current ? 'font-semibold' : ''}`}
                onClick={() => onNavigate(index + 1)}
              >
                <span className="min-w-0 truncate">{name}</span>
              </Button>
            </Tooltip>
          </span>
        );
      })}
      <span className="ml-0.5 flex shrink-0">
        <IconButton size="xs" icon={<X size={13} />} label={t('selection.exit_isolation')} onClick={onExit} />
      </span>
    </nav>
  );
}
