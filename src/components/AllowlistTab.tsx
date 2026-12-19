// Design notes: src/DESIGN-NOTES.md § components/AllowlistTab.tsx
import { confirm } from '../lib/toast';

export interface AllowlistTabProps {
  hosts: string[];
  removeAllowlist(host: string): void;
  clearAllowlist(): void;
}

export function AllowlistTab({ hosts, removeAllowlist, clearAllowlist }: AllowlistTabProps) {
  const handleClear = (): void => {
    void (async () => {
      if (await confirm('Remove all allowlisted sites?', { destructive: true })) {
        clearAllowlist();
      }
    })();
  };

  return (
    <div className="allowlist-tab">
      <div className="allowlist-tab__actions">
        <button type="button" disabled={hosts.length === 0} onClick={handleClear}>
          Clear all
        </button>
      </div>
      {hosts.length === 0 ? (
        <p className="allowlist-tab__empty">No allowlisted hosts.</p>
      ) : (
        <ul className="allowlist-tab__list">
          {hosts.map((host) => (
            <li key={host} className="allowlist-tab__row">
              <span className="allowlist-tab__host">{host}</span>
              <button
                type="button"
                aria-label={`Remove ${host} from allowlist`}
                onClick={() => removeAllowlist(host)}
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
