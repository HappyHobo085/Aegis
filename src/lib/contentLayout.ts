export interface ContentLayoutState {
  fullOverlay: boolean;
  sidebar: boolean;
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
