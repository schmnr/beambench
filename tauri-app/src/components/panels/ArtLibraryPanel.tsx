import { draftControls } from '../../commands/dialogControl';
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { open, save } from '@tauri-apps/plugin-dialog';
import { CopyPlus, FolderOpen, Import, Plus, Search, X } from '../../icons';

import { artLibraryService, type FolderImport } from '../../services/artLibraryService';
import { useArtLibraryStore } from '../../stores/artLibraryStore';
import { useProjectStore } from '../../stores/projectStore';
import { ContextMenu } from '../shared/ContextMenu';
import type { ContextMenuEntry } from '../shared/ContextMenu';
import { IconButton } from '../shared/IconButton';
import { EmptyState } from '../shared/EmptyState';
import { Select } from '../shared/Select';
import { TextInput } from '../shared/TextInput';
import { Tooltip } from '../shared/Tooltip';
import { DialogButton, DialogFooter, DialogNotice, DIALOG_TONE } from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { ART_LIBRARY_DRAG_MIME, encodeArtLibraryDragData } from '../shared/artLibraryDragData';
import { rangeTrackBackground } from '../shared/RangeInput';
import { INSPECTOR_HELP_TEXT_CLASS } from '../shared/panelAppearance';
import { usePanelHost } from '../../panels';

/** A text field on the input well (mockup `.field`). */
const fieldClass =
  'h-bb-control rounded-bb-control bg-bb-input px-2 text-label text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] placeholder:text-bb-text-muted';
/** A section heading inside the panel (as `Section`): sentence case, muted, never accent. */
const headingClass = 'm-0 min-w-0 flex-1 truncate text-label font-medium text-bb-text-muted';
/** Mockup `--accent-soft`: 0.14 in dark, 0.10 in light (the selected library row). */
const ACCENT_SOFT = "bg-bb-accent/[0.14] [html[data-theme='light']_&]:bg-bb-accent/10";
const ICON_SIZE_STORAGE_KEY = 'beam-bench.art-library.icon-size';
const DEFAULT_ICON_SIZE = 128;
const MIN_ICON_SIZE = 96;
const MAX_ICON_SIZE = 160;

function getStorage(): Pick<Storage, 'getItem' | 'setItem'> | null {
  if (typeof window === 'undefined') return null;
  const storage = window.localStorage as Partial<Storage> | undefined;
  if (!storage || typeof storage.getItem !== 'function' || typeof storage.setItem !== 'function') {
    return null;
  }
  return storage as Pick<Storage, 'getItem' | 'setItem'>;
}

function fileStem(path: string): string {
  return path.split('/').pop()?.replace(/\.[^.]+$/, '') || 'Library';
}

function clampIconSize(value: number): number {
  return Math.max(MIN_ICON_SIZE, Math.min(MAX_ICON_SIZE, Math.round(value)));
}

function readStoredIconSize(): number {
  const storage = getStorage();
  if (!storage) return DEFAULT_ICON_SIZE;
  const raw = storage.getItem(ICON_SIZE_STORAGE_KEY);
  const parsed = raw ? Number(raw) : NaN;
  return Number.isFinite(parsed) ? clampIconSize(parsed) : DEFAULT_ICON_SIZE;
}

type RenameDialogState =
  | { target: 'library'; libraryId: string; value: string }
  | { target: 'item'; libraryId: string; itemId: string; value: string };

type DeleteDialogState =
  | { target: 'library'; libraryId: string; name: string }
  | { target: 'item'; libraryId: string; itemId: string; name: string };

/** Keys typed in a field of the panel belong to it: none reach the canvas or app shortcuts. */
function keepKeysInField(event: KeyboardEvent<HTMLElement>) {
  event.stopPropagation();
}

/**
 * The rename and delete prompts on the shared dialog frame. Escape and a click
 * outside close it; `initialFocus` gets focus when it opens (the frame focuses
 * itself otherwise, so no button is focused by default).
 */
function ArtLibraryDialog({
  controls,
  title,
  children,
  footer,
  onClose,
  initialFocus,
}: {
  title: string;
  children: ReactNode;
  footer: ReactNode;
  onClose: () => void;
  controls: import('../../commands/dialogControl').DialogControls;
  initialFocus?: React.RefObject<HTMLElement | null>;
}) {
  const titleId = useId();
  // Runs after the frame's own focus effect (a parent's effects run after its children's).
  useEffect(() => {
    initialFocus?.current?.focus();
  }, [initialFocus]);
  return createPortal(
    <MovableResizableDialogFrame
      title={title}
      titleId={titleId}
      agentControls={controls}
      testId="art-library-dialog"
      rememberFrame={false}
      initialWidth={384}
      initialHeight={190}
      minWidth={320}
      minHeight={170}
      onRequestClose={onClose}
      closeOnBackdropClick
      footer={<DialogFooter>{footer}</DialogFooter>}
    >
      <div className="flex min-h-0 flex-1 flex-col justify-center px-[18px] py-3 text-label text-bb-text">
        {children}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}

export function ArtLibraryPanel() {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const libraries = useArtLibraryStore((s) => s.libraries);
  const selectedLibraryId = useArtLibraryStore((s) => s.selectedLibraryId);
  const searchQuery = useArtLibraryStore((s) => s.searchQuery);
  const dragState = useArtLibraryStore((s) => s.dragState);
  const project = useProjectStore((s) => s.project);
  const loadLibraries = useArtLibraryStore((s) => s.loadLibraries);
  const createLibrary = useArtLibraryStore((s) => s.createLibrary);
  const loadLibrary = useArtLibraryStore((s) => s.loadLibrary);
  const unloadLibrary = useArtLibraryStore((s) => s.unloadLibrary);
  const saveLibraryAs = useArtLibraryStore((s) => s.saveLibraryAs);
  const renameLibrary = useArtLibraryStore((s) => s.renameLibrary);
  const deleteLibrary = useArtLibraryStore((s) => s.deleteLibrary);
  const addFileItems = useArtLibraryStore((s) => s.addFileItems);
  const addSelectionItem = useArtLibraryStore((s) => s.addSelectionItem);
  const renameItem = useArtLibraryStore((s) => s.renameItem);
  const removeItem = useArtLibraryStore((s) => s.removeItem);
  const insertToProject = useArtLibraryStore((s) => s.insertToProject);
  const moveItem = useArtLibraryStore((s) => s.moveItem);
  const setSelectedLibrary = useArtLibraryStore((s) => s.setSelectedLibrary);
  const setSearchQuery = useArtLibraryStore((s) => s.setSearchQuery);
  const setDragState = useArtLibraryStore((s) => s.setDragState);

  const [contextMenu, setContextMenu] = useState<{
    x: number;
    y: number;
    items: ContextMenuEntry[];
  } | null>(null);
  const [renameDialog, setRenameDialog] = useState<RenameDialogState | null>(null);
  const [deleteDialog, setDeleteDialog] = useState<DeleteDialogState | null>(null);
  const [batch, setBatch] = useState<FolderImport | null>(null);
  const [importing, setImporting] = useState(false);
  const [folderError, setFolderError] = useState(false);
  const [iconSize, setIconSize] = useState<number>(readStoredIconSize);
  useEffect(() => {
    const refresh = () => { setIconSize(readStoredIconSize()); };
    window.addEventListener('beambench:library-preferences', refresh);
    return () => window.removeEventListener('beambench:library-preferences', refresh);
  }, []);
  const renameInputRef = useRef<HTMLInputElement>(null);
  const iconSizeId = useId();

  useEffect(() => {
    void loadLibraries();
  }, [loadLibraries]);

  useEffect(() => {
    const storage = getStorage();
    if (!storage) return;
    storage.setItem(ICON_SIZE_STORAGE_KEY, String(iconSize));
    window.dispatchEvent(new Event('beambench:editor-choices'));
  }, [iconSize]);

  const currentLibrary = libraries.find((library) => library.library_id === selectedLibraryId) ?? null;

  const filteredItems = useMemo(() => {
    if (!currentLibrary) return [];
    if (!searchQuery) return currentLibrary.items;
    const q = searchQuery.toLowerCase();
    return currentLibrary.items.filter(
      (item) =>
        item.name.toLowerCase().includes(q)
        || item.tags.some((tag) => tag.toLowerCase().includes(q))
        || item.category.toLowerCase().includes(q),
    );
  }, [currentLibrary, searchQuery]);

  const canInsertIntoProject = Boolean(project);

  async function handleNewLibrary() {
    const path = await save({
      title: t('panels.art_library.dialog_new'),
      defaultPath: 'Untitled.bbart',
      filters: [{ name: t('panels.art_library.filter_library'), extensions: ['bbart'] }],
    });
    if (!path || Array.isArray(path)) return;
    const name = fileStem(path);
    await createLibrary(path, name);
  }

  async function handleFolder() {
    setImporting(true);
    try {
      const result = await artLibraryService.importFolder(
        t('panels.art_library.folder_source'), t('panels.art_library.folder_target'),
      );
      if (!result) return;
      setBatch(result);
      setFolderError(false);
    } catch {
      setFolderError(true);
    } finally {
      setImporting(false);
    }
  }

  async function handleLoadLibrary() {
    const path = await open({
      title: t('panels.art_library.dialog_load'),
      multiple: false,
      filters: [{ name: t('panels.art_library.art_filter'), extensions: ['bbart', 'lbart'] }],
    });
    if (!path || Array.isArray(path)) return;
    if (/\.lbart$/i.test(path)) {
      const destination = await save({
        title: t('panels.art_library.dialog_save_as'),
        defaultPath: path.replace(/\.lbart$/i, '.bbart'),
        filters: [{ name: t('panels.art_library.filter_library'), extensions: ['bbart'] }],
      });
      if (destination) await loadLibrary(destination, path);
      return;
    }
    await loadLibrary(path);
  }

  async function handleSaveAs(library = currentLibrary) {
    if (!library) return;
    const path = await save({
      title: t('panels.art_library.dialog_save_as'),
      defaultPath: library.path,
      filters: [{ name: t('panels.art_library.filter_library'), extensions: ['bbart'] }],
    });
    if (!path || Array.isArray(path)) return;
    await saveLibraryAs(library.library_id, path);
  }

  async function handleAddFile() {
    if (!currentLibrary) return;
    const paths = await open({
      title: t('panels.art_library.dialog_add_items'),
      multiple: true,
      filters: [
        { name: t('panels.art_library.filter_artwork'), extensions: ['svg', 'png', 'jpg', 'jpeg', 'gif', 'bmp', 'webp', 'tif', 'tiff', 'tga', 'dxf', 'pdf', 'ai', 'eps'] },
      ],
    });
    if (!paths || paths.length === 0) return;
    await addFileItems(
      currentLibrary.library_id,
      paths.map((path) => ({ filePath: path, name: fileStem(path) })),
      'General',
      [],
    );
  }

  async function handleAddSelection() {
    if (!currentLibrary) return;
    await addSelectionItem(currentLibrary.library_id, 'Selection', 'General', []);
  }

  function buildEmptyMenu(): ContextMenuEntry[] {
    return [
      { id: 'art-add-file', label: t('context_menu.import'), onClick: () => void handleAddFile() },
      { id: 'art-add-selection', label: t('context_menu.add_selection_to_library'), onClick: () => void handleAddSelection() },
      ...(currentLibrary
        ? [
            { type: 'separator' as const },
            { id: 'library-save-as', label: t('context_menu.save_as'), onClick: () => void handleSaveAs(currentLibrary) },
          ]
        : []),
    ];
  }

  function buildItemMenu(itemId: string, itemName: string): ContextMenuEntry[] {
    return [
      {
        id: 'art-insert',
        label: t('context_menu.insert_into_project'),
        disabled: !canInsertIntoProject,
        onClick: () => {
          if (!currentLibrary || !canInsertIntoProject) return;
          void insertToProject(currentLibrary.library_id, itemId);
        },
      },
      { id: 'art-add-selection', label: t('context_menu.add_selection_to_library'), onClick: () => void handleAddSelection() },
      {
        id: 'art-rename',
        label: t('common.rename'),
        onClick: () => currentLibrary && setRenameDialog({
          target: 'item',
          libraryId: currentLibrary.library_id,
          itemId,
          value: itemName,
        }),
      },
      { type: 'separator' as const },
      {
        id: 'art-delete',
        label: t('context_menu.delete'),
        disabled: !!currentLibrary?.save_error,
        onClick: () => currentLibrary && setDeleteDialog({
          target: 'item',
          libraryId: currentLibrary.library_id,
          itemId,
          name: itemName,
        }),
      },
    ];
  }

  async function handleRenameSubmit() {
    if (!renameDialog) return;
    const next = renameDialog.value.trim();
    if (!next) return;
    if (renameDialog.target === 'library') {
      await renameLibrary(renameDialog.libraryId, next);
    } else {
      await renameItem(renameDialog.libraryId, renameDialog.itemId, next);
    }
    setRenameDialog(null);
  }

  async function handleDeleteConfirm() {
    if (!deleteDialog) return;
    if (deleteDialog.target === 'library') {
      await deleteLibrary(deleteDialog.libraryId);
    } else {
      await removeItem(deleteDialog.libraryId, deleteDialog.itemId);
    }
    setDeleteDialog(null);
  }

  const browserGridStyle = useMemo(
    () => ({
      gridTemplateColumns: `repeat(auto-fill, minmax(${Math.max(108, iconSize + 10)}px, 1fr))`,
    }),
    [iconSize],
  );

  return (
    <div className="h-full min-h-0 overflow-hidden px-2 py-2 text-label text-bb-text">
      <div className="flex h-full min-h-0 flex-col">
        <div className={orientation === 'wide'
          ? 'bb-wide-art-library min-h-0 flex-1'
          : 'flex min-h-0 flex-1 flex-col gap-2'}>
          <div
            className="flex min-h-0 flex-col overflow-hidden rounded-bb-control bg-bb-input shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
            style={{ height: 132, flex: '0 0 auto' }}
            data-testid="art-library-libraries"
          >
            <div className="flex h-8 shrink-0 items-center gap-1 pl-2.5 pr-1 shadow-[inset_0_-1px_0_rgb(var(--bb-border))]">
              <h4 className={headingClass}>{t('panels.registry.art_library')}</h4>
              <IconButton
                size="header"
                icon={<Plus size={16} />}
                label={t('panels.art_library.new_library')}
                onClick={() => void handleNewLibrary()}
              />
              <IconButton
                size="header"
                icon={<FolderOpen size={16} />}
                label={t('panels.art_library.load_library')}
                onClick={() => void handleLoadLibrary()}
              />
              <IconButton size="header" icon={<Import size={16} />}
                label={t('panels.art_library.import_folder')}
                disabled={importing} onClick={() => void handleFolder()} />
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto p-1" data-testid="art-library-list">
              {importing && <progress className="w-full" aria-label={t('panels.art_library.import_folder')} />}
              {folderError && <p role="alert">{t('panels.art_library.folder_error')}</p>}
              {batch && (
                <div className="space-y-1 p-1 text-hint">
                  <p role="status">{batch.imported.length + batch.skipped + batch.failed.length === 0
                    ? t('panels.art_library.folder_empty')
                    : t('panels.art_library.folder_result', {
                      count: batch.imported.length, skipped: batch.skipped, failed: batch.failed.length,
                    })}</p>
                  {batch.imported.length > 0 && (
                    <Select
                      hideLabel
                      selectClassName="w-full"
                      label={t('panels.art_library.open_import')}
                      value=""
                      options={[
                        { value: '', label: t('panels.art_library.open_import'), disabled: true },
                        ...batch.imported.map(path => ({
                          value: path,
                          label: path.split(/[\\/]/).slice(-2).join('/'),
                          secondary: path,
                        })),
                      ]}
                      onChange={path => { if (path) void loadLibrary(path); }}
                    />
                  )}
                  {batch.failed.map(path => <p className="break-all" key={path}>{path}</p>)}
                </div>
              )}
              {libraries.length === 0 ? (
                <div className="p-1">
                  <EmptyState title={t('panels.art_library.no_libraries')} />
                </div>
              ) : (
                libraries.map((library) => {
                  const isActive = library.library_id === selectedLibraryId;
                  const isDragTarget = dragState?.targetLibraryId === library.library_id;
                  return (
                    <div
                      key={library.library_id}
                      className={`group flex w-full items-center rounded-[6px] pr-0.5 transition-colors ${isActive ? `${ACCENT_SOFT} text-bb-text` : 'text-bb-text-soft hover:bg-bb-hover'} ${isDragTarget ? 'shadow-[inset_0_0_0_1px_rgb(var(--bb-accent))]' : ''}`}
                      onContextMenu={(e) => {
                        e.preventDefault();
                        e.stopPropagation();
                        setSelectedLibrary(library.library_id);
                        setContextMenu({
                          x: e.clientX,
                          y: e.clientY,
                          items: [
                            {
                              id: 'library-rename',
                              label: t('context_menu.rename_library'),
                              onClick: () => setRenameDialog({
                                target: 'library',
                                libraryId: library.library_id,
                                value: library.name,
                              }),
                            },
                            {
                              id: 'library-save-as',
                              label: t('context_menu.save_as'),
                              onClick: () => void handleSaveAs(library),
                            },
                            { type: 'separator' as const },
                            {
                              id: 'library-delete',
                              label: t('context_menu.delete'),
                              disabled: !!library.save_error,
                              onClick: () => setDeleteDialog({
                                target: 'library',
                                libraryId: library.library_id,
                                name: library.name,
                              }),
                            },
                          ],
                        });
                      }}
                      onDragOver={(e) => {
                        const liveDragState = useArtLibraryStore.getState().dragState;
                        if (!liveDragState) return;
                        const dropAllowed = liveDragState.sourceLibraryId !== library.library_id;
                        e.preventDefault();
                        e.dataTransfer.dropEffect = dropAllowed ? (e.shiftKey ? 'move' : 'copy') : 'none';
                        setDragState({
                          ...liveDragState,
                          targetLibraryId: library.library_id,
                          dropAllowed,
                          dropEffect: e.shiftKey ? 'move' : 'copy',
                        });
                      }}
                      onDrop={(e) => {
                        const liveDragState = useArtLibraryStore.getState().dragState;
                        if (!liveDragState || liveDragState.sourceLibraryId === library.library_id) return;
                        e.preventDefault();
                        void moveItem(
                          liveDragState.sourceLibraryId,
                          liveDragState.itemId,
                          library.library_id,
                          e.shiftKey,
                        );
                        setDragState(null);
                      }}
                    >
                      {/* The file path shows only here, as the row's tooltip. */}
                      <Tooltip label={library.path ?? library.name}>
                        <button onClick={() => setSelectedLibrary(library.library_id)}
                          type="button"
                          className="min-w-0 flex-1 px-2 py-1 text-left"
                        >
                          <span className="block truncate text-label font-medium">
                            {library.name}
                          </span>
                        </button>
                      </Tooltip>
                      <span className={isActive ? 'opacity-80' : 'opacity-0 group-hover:opacity-70 group-focus-within:opacity-70'}>
                        <IconButton
                          size="header"
                          icon={<X size={14} />}
                          label={`${t('panels.art_library.unload_library')}: ${library.name}`}
                          disabled={!!library.save_error}
                          onClick={() => void unloadLibrary(library.library_id)}
                        />
                      </span>
                    </div>
                  );
                })
              )}
            </div>
          </div>

          <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-hidden">
            <div className="flex h-7 shrink-0 items-center gap-1 pl-1">
              <h4 className={headingClass}>{t('panels.art_library.graphic')}</h4>
              <IconButton
                size="header"
                icon={<Import size={16} />}
                label={t('context_menu.import')}
                disabled={!currentLibrary || !!currentLibrary.save_error}
                onClick={() => void handleAddFile()}
              />
              <IconButton
                size="header"
                icon={<CopyPlus size={16} />}
                label={t('panels.art_library.import_from_project')}
                disabled={!currentLibrary || !!currentLibrary.save_error}
                onClick={() => void handleAddSelection()}
              />
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <div className={`flex min-w-[140px] flex-[1_1_180px] items-center gap-2 ${fieldClass}`}>
                <Search size={16} className="shrink-0 text-bb-text-muted" aria-hidden />
                <input type="text"
                  aria-label={t('panels.art_library.search')}
                  className="min-w-0 flex-1 bg-transparent text-label text-bb-text placeholder:text-bb-text-muted"
                  placeholder={t('panels.art_library.search')}
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  onKeyDown={keepKeysInField}
                />
              </div>
              <div className="flex min-w-[150px] flex-[1_1_220px] items-center justify-end gap-2">
                <label htmlFor={iconSizeId} className="shrink-0 text-label text-bb-text-soft">{t('panels.art_library.icon_size')}</label>
                <input type="range"
                  id={iconSizeId}
                  data-testid="art-library-icon-size"
                  min={MIN_ICON_SIZE}
                  max={MAX_ICON_SIZE}
                  step={8}
                  value={iconSize}
                  onChange={(e) => setIconSize(clampIconSize(Number(e.target.value)))}
                  className="bb-range min-w-0 flex-1"
                  style={{ background: rangeTrackBackground(iconSize, MIN_ICON_SIZE, MAX_ICON_SIZE) }}
                />
                <div
                  data-testid="art-library-icon-size-readout"
                  className="min-w-[68px] text-right text-label tabular-nums text-bb-text"
                >
                  {iconSize} x {iconSize}
                </div>
              </div>
            </div>

            {orientation !== 'wide' && (
              <div className={INSPECTOR_HELP_TEXT_CLASS} data-testid="art-library-help">
                {t('panels.art_library.drag_help', {
                  defaultValue: 'Drag artwork onto the canvas. Use × to delete it from the library.',
                })}
              </div>
            )}

            {currentLibrary?.save_error ? (
              <DialogNotice tone={DIALOG_TONE.error} role="alert">
                {t('panels.art_library.save_error', { detail: currentLibrary.save_error })}
              </DialogNotice>
            ) : null}

            <div
              className="min-h-0 flex-1 overflow-hidden rounded-bb-control bg-bb-bg p-2 shadow-[inset_0_0_0_1px_rgb(var(--bb-border))]"
              onContextMenu={(e) => {
                e.preventDefault();
                setContextMenu({ x: e.clientX, y: e.clientY, items: buildEmptyMenu() });
              }}
            >
              {!currentLibrary ? (
                <div className="flex h-full items-center justify-center">
                  <EmptyState title={t('panels.art_library.empty_hint')} />
                </div>
              ) : filteredItems.length === 0 ? (
                <div className="flex h-full items-center justify-center">
                  <EmptyState
                    title={currentLibrary.items.length === 0 ? t('panels.art_library.no_items') : t('panels.art_library.no_matches')}
                  />
                </div>
              ) : (
                <div
                  role="list"
                  aria-label={t('panels.art_library.graphic')}
                  className="grid h-full content-start gap-x-4 gap-y-4 overflow-y-auto"
                  style={browserGridStyle}
                  data-testid="art-library-browser-grid"
                >
                  {filteredItems.map((item) => {
                    const thumbBoxSize = iconSize;
                    return (
                      <div
                        key={item.id}
                        draggable
                        role="listitem"
                        aria-label={item.name}
                        data-testid={`art-item-${item.id}`}
                        className="group relative flex flex-col items-center rounded-bb-control text-center transition-colors hover:bg-bb-hover"
                        onContextMenu={(e) => {
                          e.preventDefault();
                          e.stopPropagation();
                          setContextMenu({
                            x: e.clientX,
                            y: e.clientY,
                            items: buildItemMenu(item.id, item.name),
                          });
                        }}
                        onDragStart={(e) => {
                          e.dataTransfer.effectAllowed = 'copyMove';
                          e.dataTransfer.setData(
                            ART_LIBRARY_DRAG_MIME,
                            encodeArtLibraryDragData({
                              sourceLibraryId: currentLibrary.library_id,
                              itemId: item.id,
                            }),
                          );
                          e.dataTransfer.setData('text/plain', item.id);
                          setDragState({
                            sourceLibraryId: currentLibrary.library_id,
                            itemId: item.id,
                            dropEffect: 'copy',
                            dropAllowed: true,
                            targetLibraryId: null,
                          });
                        }}
                        onDragEnd={() => setDragState(null)}
                      >
                        {/*
                          The tile's focusable part. A click does nothing, as before: artwork is
                          placed by dragging the tile, and the context menu key opens its menu.
                        */}
                        <Tooltip label={item.name}>
                          <button type="button"
                            aria-label={item.name}
                            className="flex w-full flex-col items-center gap-2 rounded-bb-control px-1 py-2"
                          >
                            <span
                              className="flex items-center justify-center overflow-hidden rounded-bb-control bg-white shadow-[inset_0_0_0_1px_rgb(var(--bb-border))]"
                              style={{ width: thumbBoxSize, height: thumbBoxSize }}
                            >
                              {item.thumbnail ? (
                                <img
                                  src={`data:image/png;base64,${item.thumbnail}`}
                                  alt={item.name}
                                  className="h-full w-full object-contain"
                                />
                              ) : (
                                <span aria-hidden="true" className="text-readout text-bb-text-dim">
                                  {item.kind === 'selection_snapshot' ? '◫' : item.media_type.includes('svg') ? '◇' : '▣'}
                                </span>
                              )}
                            </span>
                            <span className="max-w-full truncate text-hint font-medium text-bb-text">
                              {item.name}
                            </span>
                          </button>
                        </Tooltip>
                        {/* Stops the press, drag and menu here so the tile under it does not get them. */}
                        <span
                          draggable={false}
                          className="absolute right-2 top-2 z-10 rounded-bb-control bg-bb-panel/90 opacity-70 shadow-bb-raised transition-opacity hover:opacity-100 focus-within:opacity-100"
                          onMouseDown={(e) => e.stopPropagation()}
                          onDragStart={(e) => e.preventDefault()}
                          onContextMenu={(e) => e.stopPropagation()}
                        >
                          <IconButton
                            size="header"
                            testId={`art-item-delete-${item.id}`}
                            icon={<X size={14} />}
                            label={`${t('panels.art_library.delete_item')}: ${item.name}`}
                            onClick={(e) => {
                              e?.stopPropagation();
                              setDeleteDialog({
                                target: 'item',
                                libraryId: currentLibrary.library_id,
                                itemId: item.id,
                                name: item.name,
                              });
                            }}
                          />
                        </span>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        </div>
      </div>

      {contextMenu ? (
        <ContextMenu
          x={contextMenu.x}
          y={contextMenu.y}
          items={contextMenu.items}
          onClose={() => setContextMenu(null)}
        />
      ) : null}

      {renameDialog ? (
        <ArtLibraryDialog
          controls={draftControls(renameDialog, {
            value: value => setRenameDialog({ ...renameDialog, value }),
          }, renameDialog.value.trim() ? handleRenameSubmit : undefined)}
          title={renameDialog.target === 'library' ? t('context_menu.rename_library') : t('panels.art_library.rename_item')}
          onClose={() => setRenameDialog(null)}
          initialFocus={renameInputRef}
          footer={(
            <>
              <DialogButton tone={DIALOG_TONE.secondary} onClick={() => setRenameDialog(null)}>
                {t('common.cancel')}
              </DialogButton>
              <DialogButton tone={DIALOG_TONE.primary} onClick={() => void handleRenameSubmit()}>
                {t('common.save')}
              </DialogButton>
            </>
          )}
        >
          <TextInput
            inputRef={renameInputRef}
            labelHidden
            label={renameDialog.target === 'library' ? t('context_menu.rename_library') : t('panels.art_library.rename_item')}
            inputWidthClassName="w-full"
            value={renameDialog.value}
            onChange={(value) => setRenameDialog({ ...renameDialog, value })}
            onKeyDown={(e) => {
              if (e.key === 'Enter') void handleRenameSubmit();
              if (e.key === 'Escape') setRenameDialog(null);
            }}
            data-testid="art-library-rename-input"
          />
        </ArtLibraryDialog>
      ) : null}

      {deleteDialog ? (
        <ArtLibraryDialog
          controls={{ state: deleteDialog, apply: deleteDialog.target === 'item' ? handleDeleteConfirm : undefined }}
          title={deleteDialog.target === 'library' ? t('panels.art_library.delete_library') : t('panels.art_library.delete_item')}
          onClose={() => setDeleteDialog(null)}
          footer={(
            <>
              <DialogButton tone={DIALOG_TONE.secondary} onClick={() => setDeleteDialog(null)}>
                {t('common.cancel')}
              </DialogButton>
              <DialogButton tone={DIALOG_TONE.danger} onClick={() => void handleDeleteConfirm()}>
                {t('context_menu.delete')}
              </DialogButton>
            </>
          )}
        >
          <p className="m-0">
            {deleteDialog.target === 'library'
              ? t('panels.art_library.confirm_delete_library', { name: deleteDialog.name })
              : t('panels.art_library.confirm_delete_item', { name: deleteDialog.name })}
          </p>
        </ArtLibraryDialog>
      ) : null}
    </div>
  );
}
