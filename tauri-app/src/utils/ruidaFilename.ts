export const MAX_RUIDA_FILENAME_LENGTH = 8;
export const RUIDA_MAX_CONTROLLER_FILES = 99;
export const RUIDA_STORAGE_WARNING_THRESHOLD = 80;

const VALID_RUIDA_FILENAME_RE = /^[A-Z0-9_-]{1,8}$/;

/**
 * Derive a valid 1–8 character uppercase ASCII controller filename from a
 * project title or disk file path.
 */
export function sanitizeRuidaFilename(input: string, fallback = 'JOB'): string {
  const base = input
    .trim()
    .split(/[\\/]/)
    .pop()
    ?.replace(/\.(rd|bbproj)$/i, '') ?? '';
  const cleaned = base
    .toUpperCase()
    .replace(/\s+/g, '_')
    .replace(/[^A-Z0-9_-]/g, '')
    .slice(0, MAX_RUIDA_FILENAME_LENGTH);
  return cleaned.length > 0 ? cleaned : fallback;
}

/**
 * Validate and normalize a user-entered Ruida controller filename.
 */
export function validateRuidaFilename(input: string): { valid: boolean; normalized: string } {
  const normalized = input.trim().toUpperCase();
  return {
    valid: VALID_RUIDA_FILENAME_RE.test(normalized),
    normalized,
  };
}

/**
 * Detect whether a backend error indicates a duplicate controller filename
 * that requires explicit overwrite confirmation.
 */
export function isRuidaDuplicateFileError(error: unknown): boolean {
  const text = error instanceof Error ? error.message : String(error ?? '');
  return (
    text.includes('[ruida_duplicate_file]') ||
    text.toLowerCase().includes('already contains a file named')
  );
}
