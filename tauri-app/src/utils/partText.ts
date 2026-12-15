import type { TFunction } from 'i18next';

type Part = {
  number: number;
  /** 0 when the project has no target. */
  wanted: number;
};

/** The Start button of a counted production run: "Start part 4 of 20". */
export function startPartText(t: TFunction, part: Part): string {
  return part.wanted > 0
    ? t('panels.machine.production.start_part_of', part)
    : t('panels.machine.production.start_part', part);
}

/** The part a running job makes: "Part 4 of 20". */
export function jobPartText(t: TFunction, part: Part): string {
  return part.wanted > 0
    ? t('panels.machine.job_progress.part_of', part)
    : t('panels.machine.job_progress.part', part);
}

/** The notice after a completed part: "Part 4 of 20 done", or "All 20 parts done" at the target. */
export function partDoneText(t: TFunction, part: Part): string {
  if (part.wanted > 0 && part.number === part.wanted) {
    return t('notifications.all_parts_done', part);
  }
  return part.wanted > 0
    ? t('notifications.part_done_of', part)
    : t('notifications.part_done', part);
}
