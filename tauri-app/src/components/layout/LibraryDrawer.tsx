import { useState } from 'react';
import { CraftgineerPanel } from '../panels/CraftgineerPanel';
import {
  useConnectedLibraryStore,
  usePrintcutcarveLibraryStore,
} from '../../stores/connectedLibraryStore';
import type { LibraryProvider } from '../../services/connectedLibraryService';
import { useTranslation } from 'react-i18next';
import { X } from '../../icons';
import { useUiStore } from '../../stores/uiStore';
import { ArtLibraryPanel } from '../panels/ArtLibraryPanel';
import { MaterialLibrary } from '../machine/MaterialLibrary';
import { IconButton } from '../shared/IconButton';
import { tabButtonClass } from '../shared/TabBar';
const providers = ['craftgineer', 'printcutcarve'] as const;

export function LibraryDrawer() {
  const { t } = useTranslation();
  const open = useUiStore((s) => s.libraryDrawerOpen);
  const tab = useUiStore((s) => s.libraryDrawerTab);
  const setTab = useUiStore((s) => s.setLibraryDrawerTab);
  const toggle = useUiStore((s) => s.toggleLibraryDrawer);
  const craftgineer = useConnectedLibraryStore((s) => !!s.status?.account);
  const printcutcarve = usePrintcutcarveLibraryStore((s) => !!s.status?.account);
  const [connectionProvider, setConnectionProvider] = useState<LibraryProvider>('craftgineer');
  if (!open) return null;
  const tabs = [
    { id: 'art' as const, label: t('panels.registry.art_library') },
    { id: 'materials' as const, label: t('panels.registry.material') },
    { id: 'craftgineer' as const, label: t('connected_library.provider') },
    { id: 'printcutcarve' as const, label: t('printcutcarve_library.provider') },
  ];
  const provider = tab === 'printcutcarve' || tab === 'craftgineer' ? tab : connectionProvider;
  const connections =
    tab === 'connections' ||
    (tab === 'craftgineer' && !craftgineer) ||
    (tab === 'printcutcarve' && !printcutcarve);
  const visibleSelected = tabs.some((value) => value.id === tab);
  return (
    <div
      className="no-select absolute bottom-2 left-[4.75rem] top-2 z-[35] flex w-[26rem] max-w-[calc(100%-5.5rem)] flex-col overflow-hidden rounded-bb-panel bg-bb-surface-elevated shadow-bb-popover"
      data-testid="library-drawer"
    >
      {/* Four tabs in a 2 x 2 grid with the shared tab look: one TabBar row cannot fit them at this width in long locales. */}
      <div className="flex items-start gap-1 px-[9px] pb-[7px] pt-[7px] shadow-[inset_0_-1px_0_rgb(var(--bb-border))]">
        <div
          className="grid min-w-0 flex-1 grid-cols-2 gap-0.5"
          role="tablist"
          onKeyDown={(event) => {
            if ((event.target as HTMLElement).getAttribute('role') !== 'tab') return;
            const buttons = Array.from(
              event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]'),
            );
            const current = buttons.indexOf(event.target as HTMLButtonElement);
            const next =
              event.key === 'ArrowRight'
                ? (current + 1) % buttons.length
                : event.key === 'ArrowLeft'
                  ? (current - 1 + buttons.length) % buttons.length
                  : event.key === 'Home'
                    ? 0
                    : event.key === 'End'
                      ? buttons.length - 1
                      : -1;
            if (next >= 0) {
              event.preventDefault();
              // A key the tab strip handles stops here, so the canvas arrow-key nudge never also acts.
              event.stopPropagation();
              buttons[next].focus();
              buttons[next].click();
            }
          }}
        >
          {tabs.map((value) => (
            <button
              key={value.id}
              id={`library-tab-${value.id}`}
              data-testid={`library-tab-${value.id}`}
              className={`${tabButtonClass(tab === value.id)} min-w-0 justify-center text-center`}
              onClick={() => setTab(value.id)}
              role="tab"
              aria-selected={tab === value.id}
              aria-controls="library-content"
              tabIndex={tab === value.id || (!visibleSelected && value.id === 'art') ? 0 : -1}
            >
              {value.label}
            </button>
          ))}
        </div>
        <IconButton size="header" icon={<X size={14} />} label={t('common.close')} onClick={toggle} />
      </div>
      <div
        id="library-content"
        className="min-h-0 flex-1 overflow-y-auto"
        role="tabpanel"
        aria-labelledby={visibleSelected ? `library-tab-${tab}` : undefined}
        aria-label={visibleSelected ? undefined : t('connected_library.manage')}
      >
        {tab === 'art' ? (
          <ArtLibraryPanel />
        ) : tab === 'materials' ? (
          <MaterialLibrary />
        ) : (
          <>
            {tab === 'connections' && (
              <div className="px-3.5 pt-3">
                {/* The segmented look, kept as pressed buttons: picking a provider also opens its connection screen. */}
                <div
                  className="grid h-bb-control auto-cols-[minmax(max-content,1fr)] grid-flow-col rounded-bb-control bg-bb-track p-0.5 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
                  role="group"
                  aria-label={t('connected_library.manage')}
                >
                  {providers.map((value) => (
                    <button
                      key={value}
                      type="button"
                      aria-pressed={provider === value}
                      className={`grid place-items-center whitespace-nowrap rounded-[5px] px-2 text-label transition-colors ${provider === value ? 'bg-bb-raised font-semibold text-bb-text shadow-bb-raised' : 'text-bb-text-muted hover:bg-bb-raised/50 hover:text-bb-text'}`}
                      onClick={() => {
                        setConnectionProvider(value);
                        setTab('connections');
                      }}
                    >
                      {t(
                        `${value === 'craftgineer' ? 'connected_library' : 'printcutcarve_library'}.provider`,
                      )}
                    </button>
                  ))}
                </div>
              </div>
            )}
            <CraftgineerPanel
              key={`${provider}-${connections}`}
              provider={provider}
              connections={connections}
              compactConnection={tab !== 'connections'}
              onBrowseLibrary={() => setTab(provider)}
            />
          </>
        )}
      </div>
      <button
        type="button"
        className="flex h-bb-control shrink-0 items-center px-3.5 text-left text-label text-bb-text-soft shadow-[inset_0_1px_0_rgb(var(--bb-border))] transition-colors hover:bg-bb-hover hover:text-bb-text"
        onClick={() => {
          setConnectionProvider(provider);
          setTab('connections');
        }}
      >
        {t('connected_library.manage')}
      </button>
    </div>
  );
}
