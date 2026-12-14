import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useProjectStore } from '../../stores/projectStore';
import { Button } from '../shared/Button';
import { EmptyState } from '../shared/EmptyState';

export function ProjectNotesPanel() {
  const { t } = useTranslation();
  const projectId = useProjectStore((state) => state.project?.metadata.project_id ?? null);
  const existingNotes = useProjectStore((state) => state.project?.notes ?? '');
  const [draft, setDraft] = useState(existingNotes);
  const [saving, setSaving] = useState(false);
  const sourceRef = useRef({ projectId, notes: existingNotes });

  useEffect(() => {
    const previous = sourceRef.current;
    if (projectId !== previous.projectId || draft === previous.notes) {
      setDraft(existingNotes);
    }
    sourceRef.current = { projectId, notes: existingNotes };
  }, [draft, existingNotes, projectId]);

  const saveNotes = async () => {
    if (!projectId || saving || draft === existingNotes) return;
    const currentProjectId = useProjectStore.getState().project?.metadata.project_id ?? null;
    if (currentProjectId !== projectId) return;

    setSaving(true);
    try {
      await useProjectStore.getState().updateProjectNotes(draft);
    } finally {
      setSaving(false);
    }
  };

  if (!projectId) {
    return (
      <div className="m-2">
        <EmptyState title={t('panels.empty.no_project')} />
      </div>
    );
  }

  const dirty = draft !== existingNotes;

  return (
    <div className="flex h-full min-h-0 flex-col gap-2 bg-bb-panel p-3">
      <textarea
        data-testid="notes-textarea"
        aria-label={t('dialog.notes.title')}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={(event) => {
          if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
            event.preventDefault();
            void saveNotes();
          }
          // Keys typed in the notes belong to them: none reach the canvas or app shortcuts.
          event.stopPropagation();
        }}
        className="min-h-[88px] flex-1 resize-none rounded-bb-control bg-bb-input px-2.5 py-2 text-label leading-relaxed text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] transition-colors placeholder:text-bb-text-muted hover:shadow-[inset_0_0_0_1px_rgb(var(--bb-text-muted))]"
        placeholder={t('dialog.notes.placeholder')}
      />
      <div className="flex justify-end">
        <Button
          tone="primary"
          data-testid="notes-save"
          disabled={!dirty}
          busy={saving}
          onClick={() => void saveNotes()}
        >
          {t('common.save')}
        </Button>
      </div>
    </div>
  );
}
