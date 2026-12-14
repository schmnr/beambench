import { useState, useCallback, useEffect, type DragEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import { getCurrentWebviewWindow, type DragDropEvent } from '@tauri-apps/api/webviewWindow';
import { useProjectStore } from '../../stores/projectStore';
import { withBusy } from '../../stores/busyStore';
import { useNotificationStore } from '../../stores/notificationStore';
import i18n from '../../i18n';
import { localizePdfImportError } from '../../i18n/errors';
import { useArtLibraryStore } from '../../stores/artLibraryStore';
import { isArtLibraryDragDataTransfer } from '../shared/artLibraryDragData';
import { blobToBase64 } from '../../utils/systemClipboard';
import { Import } from '../../icons';

interface ImportDropZoneProps {
  children: ReactNode;
}

const SUPPORTED_EXTS = new Set([
  'svg',
  'png',
  'jpg',
  'jpeg',
  'bmp',
  'gif',
  'tif',
  'tiff',
  'webp',
  'tga',
  'dxf',
  'ai',
  'pdf',
  'eps',
  'lbrn',
  'lbrn2',
]);

function getSupportedPaths(paths: string[]): string[] {
  return paths.filter((path) => {
    const ext = path.split('.').pop()?.toLowerCase() ?? '';
    return SUPPORTED_EXTS.has(ext);
  });
}

function isUnreadableDroppedFileError(error: unknown): boolean {
  if (typeof error === 'object' && error !== null && 'name' in error) {
    return (error as { name?: unknown }).name === 'NotReadableError';
  }
  return String(error).includes('NotReadableError');
}

function notifyImportFailure(error: unknown) {
  const detail = String(error);
  useNotificationStore.getState().push(
    i18n.t('notifications.import_failed', { detail: localizePdfImportError(detail) ?? detail }),
    'error',
  );
}

export function ImportDropZone({ children }: ImportDropZoneProps) {
  const { t } = useTranslation();
  const project = useProjectStore((s) => s.project);
  const [isDragging, setIsDragging] = useState(false);

  const isOsFileDrag = useCallback(
    (e: DragEvent) => e.dataTransfer?.types?.includes('Files') ?? false,
    [],
  );

  const hasActiveArtLibraryDrag = useCallback(
    (e: DragEvent) =>
      useArtLibraryStore.getState().dragState !== null ||
      isArtLibraryDragDataTransfer(e.dataTransfer),
    [],
  );

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;

    const handleWindowDragDrop = async (event: { payload: DragDropEvent }) => {
      if (disposed) return;

      switch (event.payload.type) {
        case 'enter': {
          if (!project) {
            setIsDragging(false);
            return;
          }
          setIsDragging(getSupportedPaths(event.payload.paths ?? []).length > 0);
          return;
        }
        case 'over':
          return;
        case 'leave':
          setIsDragging(false);
          return;
        case 'drop': {
          setIsDragging(false);
          if (!project) return;
          const filePaths = getSupportedPaths(event.payload.paths ?? []);
          if (filePaths.length === 0) return;
          try {
            await useProjectStore.getState().importFilePaths(filePaths);
          } catch (err) {
            notifyImportFailure(err);
          } finally {
            // Some WebViews can deliver a trailing drag-enter while the
            // asynchronous import is being processed. The completed drop
            // always owns the final overlay state.
            setIsDragging(false);
          }
        }
      }
    };

    void getCurrentWebviewWindow()
      .onDragDropEvent(handleWindowDragDrop)
      .then((fn) => {
        if (disposed) {
          fn();
          return;
        }
        unlisten = fn;
      })
      .catch(() => {
        // HTML5 drop fallback below remains available in non-Tauri contexts.
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [project]);

  const handleDragEnter = useCallback(
    (e: DragEvent) => {
      if (hasActiveArtLibraryDrag(e) || !isOsFileDrag(e)) return;
      e.preventDefault();
      e.stopPropagation();
      if (project) setIsDragging(true);
    },
    [hasActiveArtLibraryDrag, isOsFileDrag, project],
  );

  const handleDragOver = useCallback(
    (e: DragEvent) => {
      if (hasActiveArtLibraryDrag(e) || !isOsFileDrag(e)) return;
      e.preventDefault();
      e.stopPropagation();
    },
    [hasActiveArtLibraryDrag, isOsFileDrag],
  );

  const handleDragLeave = useCallback(
    (e: DragEvent) => {
      if (hasActiveArtLibraryDrag(e) || !isOsFileDrag(e)) return;
      e.preventDefault();
      e.stopPropagation();
      // React reports the canvas child as the target when a desktop drag leaves
      // the workspace. Use the destination instead so transitions between
      // children stay active, while actually leaving the drop zone clears it.
      const destination = e.relatedTarget;
      if (!(destination instanceof Node) || !e.currentTarget.contains(destination)) {
        setIsDragging(false);
      }
    },
    [hasActiveArtLibraryDrag, isOsFileDrag],
  );

  const handleDrop = useCallback(
    async (e: DragEvent) => {
      if (hasActiveArtLibraryDrag(e) || !isOsFileDrag(e)) return;
      e.preventDefault();
      e.stopPropagation();
      setIsDragging(false);

      if (!project) return;

      // The webview never exposes OS paths for dropped files (and with
      // native drag-drop disabled for in-app HTML5 drags, the Tauri
      // path-based event doesn't fire) — so ship the file CONTENTS to the
      // backend instead.
      const files = e.dataTransfer?.files;
      if (!files || files.length === 0) return;

      const supported = Array.from(files).filter((file) => {
        const ext = file.name.split('.').pop()?.toLowerCase() ?? '';
        return SUPPORTED_EXTS.has(ext);
      });
      if (supported.length === 0) return;

      try {
        // Reading a large dropped file takes a moment too, so the notice covers it.
        const payload = await withBusy(
          'importing',
          supported.length === 1 ? supported[0].name : undefined,
          () => Promise.all(
            supported.map(async (file) => ({
              filename: file.name,
              dataBase64: await blobToBase64(file),
            })),
          ),
        );
        await useProjectStore.getState().importFileData(payload);
      } catch (err) {
        if (isUnreadableDroppedFileError(err)) {
          // Windows file providers (cloud folders, archives, mail clients,
          // etc.) can revoke an HTML5 File handle immediately after a drop.
          // Re-open the native picker so Tauri receives a durable OS path.
          await useProjectStore.getState().importFiles();
          return;
        }
        notifyImportFailure(err);
      } finally {
        // Keep the drop overlay transient even if the WebView emits a late
        // drag-enter while the file contents are being imported.
        setIsDragging(false);
      }
    },
    [hasActiveArtLibraryDrag, isOsFileDrag, project],
  );

  return (
    <div
      className="relative w-full h-full"
      onDragEnter={handleDragEnter}
      onDragOver={handleDragOver}
      onDragLeave={handleDragLeave}
      onDrop={handleDrop}
    >
      {children}
      {isDragging && (
        <div
          className="absolute inset-0 bg-bb-accent/10 border-2 border-dashed border-bb-accent rounded-bb-panel flex items-center justify-center z-40 pointer-events-none"
          data-testid="import-drop-overlay"
        >
          <span className="flex items-center gap-2 rounded-bb-panel bg-bb-surface-elevated px-4 py-2.5 text-title text-bb-text shadow-bb-popover">
            <Import size={20} className="text-bb-accent" aria-hidden={true} />
            {t('import.drop_to_import')}
          </span>
        </div>
      )}
    </div>
  );
}
