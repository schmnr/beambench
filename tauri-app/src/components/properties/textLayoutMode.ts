import { projectService } from '../../services/projectService';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import { usePreviewStore } from '../../stores/previewStore';
import { decorateProject, getDocumentGeneration, useProjectStore } from '../../stores/projectStore';
import { useUndoStore } from '../../stores/undoStore';

async function refreshProjectAfterGuideChange(generation: number): Promise<void> {
  const refreshed = await projectService.getProject();
  if (!refreshed || generation !== getDocumentGeneration()) {
    return;
  }
  useProjectStore.setState({ project: decorateProject({ ...refreshed, dirty: true }) });
  usePreviewStore.getState().invalidate();
  await useUndoStore.getState().refresh();
}

export async function clearTextGuidePath(textObjectId: string): Promise<void> {
  const generation = getDocumentGeneration();
  try {
    await projectService.setTextGuidePath(textObjectId, null);
    await refreshProjectAfterGuideChange(generation);
  } catch (err) {
    useNotificationStore.getState().push(wrapBackendError(String(err)), 'error');
  }
}
