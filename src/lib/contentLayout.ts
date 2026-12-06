export interface ContentLayoutState {
  /** Any full-window, content-hiding surface is open (settings, downloads, dialogs, ...). */
  fullOverlay: boolean;
  /** The right-hand sidebar panel is open (insets, does not hide). */
  sidebar: boolean;
  /** Current user-resized sidebar width, forwarded so the inset matches exactly. */
  sidebarWidth: number;
}

export interface ContentLayout {
  overlay: boolean;
  sidebar: boolean;
  width: number;
}

export function computeContentLayout(s: ContentLayoutState): ContentLayout {
  return {
    overlay: s.fullOverlay || s.sidebar,
    sidebar: s.sidebar && !s.fullOverlay,
    width: s.sidebarWidth,
  };
}
