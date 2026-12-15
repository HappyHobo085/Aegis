import { describe, expect, it, vi } from 'vitest';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const SRC = readFileSync(
  join(import.meta.dirname, '..', '..', 'src-tauri', 'src', 'vault_inject.js'),
  'utf8',
);

function runIn(isTop: boolean): ReturnType<typeof vi.fn> {
  const addEventListener = vi.fn();
  const fakeWindow: Record<string, unknown> = {
    location: { protocol: 'https:', hostname: 'login.example' },
    addEventListener,
  };
  fakeWindow.top = isTop ? fakeWindow : {};
  fakeWindow.self = fakeWindow;
  new Function('window', 'document', SRC)(fakeWindow, document);
  return addEventListener;
}

describe('vault_inject.js runs in the top frame only', () => {
  it('installs its page listeners in the top frame (control)', () => {
    expect(runIn(true)).toHaveBeenCalled();
  });

  it('does nothing at all inside a subframe', () => {
    expect(runIn(false)).not.toHaveBeenCalled();
  });
});
