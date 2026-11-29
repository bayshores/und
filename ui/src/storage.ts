// Browser storage can throw when cookies are blocked, in a sandboxed frame,
// or when an exported map is opened from a restricted file:// page.

/** Read a saved value from localStorage, or null if storage is unavailable. */
export function readStorage(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

/** Save a value in localStorage, ignoring errors if storage is blocked or full. */
export function writeStorage(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Ignore storage failures so the map keeps working without persistence.
  }
}
