import { openFolder } from '../services/tauriApi';

/**
 * Extract a user-facing error message from Tauri IPC rejections (`Err(String)`
 * arrives as a raw string) or standard Error objects.
 */
export function extractErrorMessage(
  err: unknown,
  fallback = 'An unexpected error occurred'
): string {
  if (typeof err === 'string') {
    const trimmed = err.trim();
    if (trimmed.length > 0) return trimmed;
  }
  if (err instanceof Error && err.message.trim().length > 0) {
    return err.message.trim();
  }
  return fallback;
}

/**
 * Open the directory containing a downloaded file via the validated backend
 * `open_folder` command.
 */
export async function openContainingFolder(filePath: string): Promise<void> {
  const dir = filePath.replace(/[\\/][^\\/]*$/, '');
  if (!dir) {
    throw new Error('Could not determine containing folder path');
  }
  await openFolder(dir);
}
