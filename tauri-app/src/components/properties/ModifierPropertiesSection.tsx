import { CircularArrayPropertiesSection } from './CircularArrayPropertiesSection';
import { GridArrayPropertiesSection } from './GridArrayPropertiesSection';
import { OffsetPropertiesSection } from './OffsetPropertiesSection';
import { useUiStore } from '../../stores/uiStore';

/** The open modifier session as a Properties section; `className` comes from the Properties card. */
export function ModifierPropertiesSection({ className }: { className?: string }) {
  const session = useUiStore((state) => state.modifierPropertiesSession);
  const close = useUiStore((state) => state.closeModifierProperties);

  if (!session) return null;

  switch (session.kind) {
    case 'offset':
      return <OffsetPropertiesSection objectIds={session.objectIds} onClose={close} className={className} />;
    case 'grid_array':
      return <GridArrayPropertiesSection objectIds={session.objectIds} onClose={close} className={className} />;
    case 'circular_array':
      return <CircularArrayPropertiesSection objectIds={session.objectIds} onClose={close} className={className} />;
  }
}
