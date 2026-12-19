// Design notes: src/DESIGN-NOTES.md § components/BookmarkButton.tsx
import { Bookmark } from 'lucide-react';

export interface BookmarkButtonProps {
  saved: boolean;
  canSave: boolean;
  onSave(): void;
  onUnsave(): void;
}

export function BookmarkButton({ saved, canSave, onSave, onUnsave }: BookmarkButtonProps) {
  const label = saved ? 'Remove bookmark' : 'Save bookmark';

  return (
    <button
      type="button"
      className="bookmark-button"
      aria-label={label}
      title={label}
      aria-pressed={saved}
      disabled={!canSave}
      onClick={() => (saved ? onUnsave() : onSave())}
    >
      <span aria-hidden="true" className="bookmark-button__icon">
        <Bookmark size={18} aria-hidden="true" fill={saved ? 'currentColor' : 'none'} />
      </span>
    </button>
  );
}
