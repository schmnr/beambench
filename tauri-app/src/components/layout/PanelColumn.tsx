import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { useUiStore } from '../../stores/uiStore';
import {
  COLUMN_ZONES,
  getPanelComponent,
  getPanelById,
  getWorkspacePanelLayout,
  PanelHost,
  panelTabIcon,
} from '../../panels';
import type { ColumnDockZone, PanelColumnSide } from '../../panels';
import { TabBar } from '../shared/TabBar';
import { Select } from '../shared/Select';
import { Tooltip } from '../shared/Tooltip';
import { STATE_TONE_DOT_CLASS, useMachineTone } from '../machine/stateColors';
import { ZoneSplitter } from './ZoneSplitter';
import { appService } from '../../services/appService';
import { usePanelDnd } from '../../panels/DndContext';
import { ContextMenu } from '../shared/ContextMenu';
import { usePanelTabContextMenu } from '../panels/usePanelTabContextMenu';
import { DeviceSettingsDialog } from '../dialogs/DeviceSettingsDialog';
import { panelsForActiveMachine, panelUnusedByMachine, useActiveMachineIsGalvo } from '../../utils/galvoUi';

const TOP_PANEL_EDGE = 'top' as const;
const BOTTOM_PANEL_EDGE = 'bottom' as const;

function DockZonePanel({ zone }: { zone: ColumnDockZone }) {
  const { t } = useTranslation();
  const panelLayout = useUiStore((state) => state.panelLayout);
  const workspaceMode = useUiStore((state) => state.workspaceMode);
  const setZoneActiveTab = useUiStore((state) => state.setZoneActiveTab);
  const addPanelInstance = useUiStore((state) => state.addPanelInstance);
  const { dragState, startDrag, registerDropZone } = usePanelDnd();
  const { menuState, handleTabContextMenu, closeMenu } = usePanelTabContextMenu(zone);
  const workspaceLayout = getWorkspacePanelLayout(panelLayout, workspaceMode);
  const zoneState = workspaceLayout.zones[zone];
  const galvo = useActiveMachineIsGalvo();
  const visiblePanelIds = zoneState.panelIds.filter(
    (panelId) => !workspaceLayout.hiddenPanelIds.includes(panelId) && !panelUnusedByMachine(panelId, galvo),
  );
  const tabs = visiblePanelIds.map((panelId) => {
    const definition = getPanelById(panelId);
    const instanceSuffix = panelId.includes('::') ? ` ${panelId.split('::').slice(-1)[0]}` : '';
    return {
      id: panelId,
      label: definition ? `${t(definition.titleKey)}${instanceSuffix}` : panelId,
      icon: panelTabIcon(panelId),
    };
  });
  const activeTab = visiblePanelIds.includes(zoneState.activeTab)
    ? zoneState.activeTab
    : visiblePanelIds[0] ?? '';
  const PanelContent = activeTab ? getPanelComponent(activeTab) : null;
  // Run mode is the only thing that sets its columns apart from Design docks.
  // There a zone whose layout holds exactly one panel (Move, Laser Control by
  // default) gets a heading instead of a lone tab. A shared zone that shows one
  // tab only because the others are hidden or unused keeps its tabs.
  const singleRunPanel = workspaceMode === 'run' && zoneState.panelIds.length === 1 && tabs.length === 1;
  const panelPlacement = { kind: 'docked', zone } as const;
  const zoneRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    registerDropZone(zone, zoneRef.current);
    return () => registerDropZone(zone, null);
  }, [registerDropZone, zone]);

  const dropInsertIndex = dragState?.isDragging
    && dragState.activeDropTarget?.type === 'zone'
    && dragState.activeDropTarget.zone === zone
    ? dragState.activeDropTarget.insertIndex
    : null;

  if (tabs.length === 0) {
    return (
      <div
        ref={zoneRef}
        className="flex h-full items-start justify-center px-3 pt-3"
        onContextMenu={(event) => event.preventDefault()}
        data-testid={`empty-panel-zone-${zone}`}
      >
        <div className="w-full">
          <Select
            label={t('context_menu.panels')}
            hideLabel
            value=""
            options={[
              { value: '', label: `+ ${t('context_menu.panels')}` },
              ...panelsForActiveMachine(galvo).map((panel) => ({ value: panel.id, label: t(panel.titleKey) })),
            ]}
            onChange={(panelId) => {
              if (panelId) addPanelInstance(panelId, zone);
            }}
            selectClassName="w-full"
            testId={`empty-zone-panel-picker-${zone}`}
          />
        </div>
      </div>
    );
  }

  return (
    <div
      ref={zoneRef}
      className="flex h-full flex-col overflow-hidden"
      onContextMenu={(event) => event.preventDefault()}
      data-testid={`panel-zone-${zone}`}
    >
      {singleRunPanel ? (
        // A Run zone with one panel names it with a plain heading. The heading
        // keeps what the lone tab offered: drag to move or float, and the panel menu.
        // Padding copies TabBar's strip (px-[9px] pt-[7px]) and tab (px-2.5) so the title sits where the tab did.
        <div
          className="flex shrink-0 items-center px-[9px] pt-[7px]"
          data-testid={`panel-zone-heading-${zone}`}
          onContextMenu={(event) => handleTabContextMenu(activeTab, event)}
        >
          {dropInsertIndex === 0 && (
            <div className="h-5 w-0.5 self-center bg-bb-accent" data-testid="drop-indicator" />
          )}
          <h2 className="min-w-0 text-title text-bb-text">
            {/* Focusable like the tab it replaces, so the panel menu stays on the keyboard. */}
            <button
              type="button"
              className="block max-w-full truncate rounded-bb-control px-2.5 py-[4px] text-left"
              onMouseDown={(event) => {
                if (event.button !== 0) return; // left button only, as on a tab
                startDrag(activeTab, zone, event);
              }}
              onKeyDown={(event) => {
                if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
                event.preventDefault();
                const rect = event.currentTarget.getBoundingClientRect();
                event.currentTarget.dispatchEvent(new MouseEvent('contextmenu', {
                  bubbles: true,
                  cancelable: true,
                  clientX: rect.left,
                  clientY: rect.bottom,
                }));
              }}
            >
              {tabs[0].label}
            </button>
          </h2>
          {dropInsertIndex === tabs.length && (
            <div className="h-5 w-0.5 self-center bg-bb-accent" data-testid="drop-indicator" />
          )}
        </div>
      ) : (
        <TabBar
          tabs={tabs}
          activeTab={activeTab}
          onTabChange={(panelId) => {
            setZoneActiveTab(zone, panelId);
            appService.persistLayout(useUiStore.getState().panelLayout);
          }}
          onTabDragStart={(panelId, event) => startDrag(panelId, zone, event)}
          onTabContextMenu={handleTabContextMenu}
          dropInsertIndex={dropInsertIndex}
        />
      )}
      <div className="min-h-0 flex-1 overflow-hidden">
        {PanelContent && (
          <PanelHost panelInstanceId={activeTab} placement={panelPlacement}>
            <PanelContent />
          </PanelHost>
        )}
      </div>
      {menuState.visible && (
        <ContextMenu x={menuState.x} y={menuState.y} items={menuState.items} onClose={closeMenu} />
      )}
    </div>
  );
}

export function PanelColumn({ side, showMachineProfile = false }: {
  side: PanelColumnSide;
  showMachineProfile?: boolean;
}) {
  const { t } = useTranslation();
  const panelLayout = useUiStore((state) => state.panelLayout);
  const workspaceMode = useUiStore((state) => state.workspaceMode);
  const setColumnBoundary = useUiStore((state) => state.setColumnBoundary);
  const revealColumnEdge = useUiStore((state) => state.revealColumnEdge);
  const workspaceLayout = getWorkspacePanelLayout(panelLayout, workspaceMode);
  const ratios = workspaceLayout.columnRatios[side];
  const zones = COLUMN_ZONES[side];
  const activeIndices = ratios
    .map((ratio, index) => ratio > 0 ? index : -1)
    .filter((index) => index >= 0);
  const showProfileChip = showMachineProfile && workspaceMode !== 'run';
  const machineTone = useMachineTone();
  const manageProfilesLabel = t('panels.machine.laser.manage_machine_profiles');
  const activeProfile = useMachineStore(
    (state) => (state.profiles ?? []).find((profile) => profile.id === state.activeProfileId) ?? null,
  );
  const profileName = activeProfile?.name ?? t('panels.machine.laser.no_machine');
  const [showProfiles, setShowProfiles] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const canSplit = activeIndices.length < 3;
  const bottomBoundary = activeIndices.length <= 1 ? 0 : 1;

  return (
    <div
      ref={containerRef}
      className="no-select flex h-full w-full flex-col bg-bb-bg px-2 pb-2 pt-1.5"
      onContextMenu={(event) => event.preventDefault()}
      data-testid={`panel-column-${side}`}
    >
      {showProfileChip && (
        <Tooltip label={manageProfilesLabel}>
          <button
            type="button"
            className={`${canSplit ? '' : 'mb-2 '}flex max-w-full items-center gap-1.5 self-start rounded-[6px] bg-bb-surface-2 py-[3px] pl-[9px] pr-[7px] text-label font-medium text-bb-text-soft shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))] transition-colors hover:bg-bb-surface-3 hover:text-bb-text`}
            onClick={() => setShowProfiles(true)}
            aria-label={t('panels.machine.laser.profile_chip_label', { name: profileName })}
            data-testid="machine-profile-chip"
          >
            <span
              aria-hidden="true"
              className={`h-2 w-2 shrink-0 rounded-full ${STATE_TONE_DOT_CLASS[machineTone]}`}
              data-testid="machine-profile-chip-state"
            />
            <span className="truncate">{profileName}</span>
          </button>
        </Tooltip>
      )}

      {canSplit && (
        <ZoneSplitter
          containerRef={containerRef}
          edge={TOP_PANEL_EDGE}
          onBeforeDrag={() => revealColumnEdge(side, TOP_PANEL_EDGE)}
          onDragRatio={(ratio) => setColumnBoundary(side, 0, ratio)}
          testId={`panel-column-${side}-top-reveal-handle`}
        />
      )}

      {activeIndices.map((zoneIndex, visibleIndex) => (
        <div key={zones[zoneIndex]} className="contents">
          <div
            className="flex min-h-0 flex-col overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel"
            style={{ flex: ratios[zoneIndex] }}
          >
            <DockZonePanel zone={zones[zoneIndex]} />
          </div>
          {visibleIndex < activeIndices.length - 1 && (
            <ZoneSplitter
              containerRef={containerRef}
              onDragRatio={(ratio) => setColumnBoundary(
                side,
                zoneIndex as 0 | 1,
                ratio,
                activeIndices[visibleIndex + 1] as 1 | 2,
              )}
              testId={`panel-column-${side}-splitter-${zoneIndex}`}
            />
          )}
        </div>
      ))}

      {canSplit && (
        <ZoneSplitter
          containerRef={containerRef}
          edge={BOTTOM_PANEL_EDGE}
          onBeforeDrag={() => revealColumnEdge(side, BOTTOM_PANEL_EDGE)}
          onDragRatio={(ratio) => setColumnBoundary(side, bottomBoundary as 0 | 1, ratio)}
          testId={`panel-column-${side}-bottom-reveal-handle`}
        />
      )}

      {showProfiles && <DeviceSettingsDialog onClose={() => setShowProfiles(false)} />}
    </div>
  );
}
