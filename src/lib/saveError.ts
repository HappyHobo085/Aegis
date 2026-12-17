// Design notes: src/DESIGN-NOTES.md § lib/saveError.ts
export function saveErrorText(err: unknown): string {
  if (typeof err === 'string' && err.trim().length > 0) return err;
  if (err instanceof Error && err.message.trim().length > 0) return err.message;
  return 'The change was not saved.';
}
