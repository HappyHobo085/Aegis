// Design notes: src/DESIGN-NOTES.md § lib/updateResult.ts
import type { ListUpdateResult } from '../../shared/types';

export const UPDATE_RESULT_TIMEOUT_MS = 60_000;

const LIST_TIMEOUT_MESSAGE =
  'The filter-list refresh never reported back. The core may have stopped ' +
  'mid-update; your lists are unchanged, so it is safe to try again.';

export function awaitUpdateResult<T = ListUpdateResult>(
  onResult: (cb: (r: T) => void) => () => void,
  kick: () => Promise<unknown>,
  timeoutMs: number,
  timeoutMessage = LIST_TIMEOUT_MESSAGE,
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    let settled = false;
    const io: { off?: () => void; timer?: ReturnType<typeof setTimeout> } = {};
    const finish = (settle: () => void): void => {
      if (settled) return;
      settled = true;
      if (io.timer !== undefined) clearTimeout(io.timer);
      io.off?.();
      settle();
    };
    io.off = onResult((r) => finish(() => resolve(r)));
    io.timer = setTimeout(() => finish(() => reject(new Error(timeoutMessage))), timeoutMs);
    void kick().catch((e: unknown) =>
      finish(() => reject(e instanceof Error ? e : new Error(String(e)))),
    );
  });
}
