import { create } from 'zustand';

export type BusyKind = 'opening' | 'importing' | 'saving';

export interface BusyActivity {
  id: number;
  kind: BusyKind;
  /** File name to show, without its folder. Absent for several files at once. */
  name?: string;
}

interface BusyState {
  /** Running file work, oldest first. The indicator shows the newest. */
  activities: BusyActivity[];
}

export const useBusyStore = create<BusyState>(() => ({ activities: [] }));

let nextId = 1;

/** The last part of a path or file name, for display. */
export function fileDisplayName(pathOrName: string): string {
  return pathOrName.split(/[/\\]/u).pop() || pathOrName;
}

/**
 * Marks file work as running while `work` is pending, so the app can show
 * that it is busy and not frozen. Start it only once the work really begins
 * (after a file picker has returned), never while the user is still choosing.
 */
export async function withBusy<T>(kind: BusyKind, name: string | undefined, work: () => Promise<T>): Promise<T> {
  const id = nextId++;
  useBusyStore.setState((state) => ({ activities: [...state.activities, { id, kind, name }] }));
  try {
    return await work();
  } finally {
    useBusyStore.setState((state) => ({
      activities: state.activities.filter((activity) => activity.id !== id),
    }));
  }
}
