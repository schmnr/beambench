import { useRemoteHostStore } from '../stores/remoteHostStore';
import type { ComponentType, ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../stores/projectStore';
import { LayerList } from '../components/layers/LayerList';
import { PropertiesPanel } from '../components/properties/PropertiesPanel';
import { TextDefaultsSection } from '../components/properties/TextDefaultsSection';
import { useUiStore } from '../stores/uiStore';
import { MovePanel } from '../components/machine/MovePanel';
import { ConsoleWindow } from '../components/machine/ConsoleWindow';
import { MacrosWindow } from '../components/machine/MacrosWindow';
import { LaserPanel } from '../components/machine/LaserPanel';
import { MaterialLibrary } from '../components/machine/MaterialLibrary';
import { CameraContent } from '../components/machine/CameraContent';
import { ArtLibraryPanel } from '../components/panels/ArtLibraryPanel';
import { ConnectionDiagnosticsPanel } from '../components/panels/ConnectionDiagnosticsPanel';
import { ProjectNotesPanel } from '../components/panels/ProjectNotesPanel';
import { OutlinerPanel } from '../components/panels/OutlinerPanel';
import { INSPECTOR_CARD_CLASS } from '../components/shared/panelAppearance';
import { EmptyState } from '../components/shared/EmptyState';
import { getPanelTypeId } from './panelRegistry';
import { usePanelHost } from './PanelHost';

function CutsLayersContent() {
  const { t } = useTranslation();
  const hasProject = useProjectStore((s) => s.project !== null);
  return hasProject ? <LayerList /> : <div className="text-xs text-bb-text-dim italic px-2 py-2">{t('panels.empty.no_project')}</div>;
}

/** `fill`: the card is at least as tall as the panel, so content such as the console log can grow into it. */
function RunInspectorCard({ children, fill = false }: { children: ReactNode; fill?: boolean }) {
  const { orientation } = usePanelHost();
  return (
    <div
      className={orientation === 'wide'
        ? 'bb-wide-inspector-card'
        : fill ? `${INSPECTOR_CARD_CLASS} flex min-h-[calc(100%-1rem)] flex-col` : INSPECTOR_CARD_CLASS}
      data-testid="run-inspector-card"
    >
      {children}
    </div>
  );
}

function LocalMachineContent({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const remote = useRemoteHostStore((s) => s.enabled);
  return remote
    ? <div className="p-3"><EmptyState title={t('remote_host.remote_controls')} /></div>
    : children;
}

function MoveContent() {
  return <RunInspectorCard><LocalMachineContent><MovePanel /></LocalMachineContent></RunInspectorCard>;
}

function LaserContent() {
  return <RunInspectorCard><LaserPanel /></RunInspectorCard>;
}

function CameraPanelContent() {
  return <RunInspectorCard><LocalMachineContent><CameraContent /></LocalMachineContent></RunInspectorCard>;
}

function MacrosContent() {
  return <RunInspectorCard><LocalMachineContent><MacrosWindow /></LocalMachineContent></RunInspectorCard>;
}

function ConsoleContent() {
  return <RunInspectorCard fill><LocalMachineContent><ConsoleWindow /></LocalMachineContent></RunInspectorCard>;
}

function PropertiesContent() {
  const { t } = useTranslation();
  const hasProject = useProjectStore((s) => s.project !== null);
  const hasSelection = useProjectStore((s) => s.selectedObjectIds.length > 0);
  const textToolActive = useUiStore((s) => s.activeTool === 'text');
  if (!hasProject) {
    return <div className="text-xs text-bb-text-dim italic px-2 py-2">{t('panels.empty.nothing_selected')}</div>;
  }
  // Text tool armed with nothing selected: edit the defaults for the next
  // text object (previously lived in the properties toolbar).
  if (!hasSelection && textToolActive) {
    return <TextDefaultsSection />;
  }
  return <PropertiesPanel />;
}

function ArtLibraryContent() {
  return <ArtLibraryPanel />;
}

/**
 * Authoritative map from panel ID to React component.
 * Every panel in PANEL_REGISTRY must have an entry here.
 */
export const PANEL_COMPONENTS: Record<string, ComponentType> = {
  outliner: OutlinerPanel,
  cuts_layers: CutsLayersContent,
  move: MoveContent,
  console: ConsoleContent,
  macros: MacrosContent,
  properties: PropertiesContent,
  laser: LaserContent,
  material: MaterialLibrary,
  camera: CameraPanelContent,
  art_library: ArtLibraryContent,
  connection_diagnostics: ConnectionDiagnosticsPanel,
  notes: ProjectNotesPanel,
};

export function getPanelComponent(panelInstanceId: string): ComponentType | null {
  return PANEL_COMPONENTS[getPanelTypeId(panelInstanceId)] ?? null;
}
