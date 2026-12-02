// src/hooks/useWorkspaces.ts
import { useCallback, useEffect, useRef, useState } from 'react';
import type { Workspace, WorkspaceState } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

const EMPTY: WorkspaceState = {
  workspaces: [],
  activeWorkspaceId: 'default',
};

export interface UseWorkspaces {
  workspaces: Workspace[];
  activeWorkspaceId: string;
  create(name: string, color?: string): Promise<void>;
  switch(id: string): Promise<void>;
  rename(id: string, name: string): Promise<void>;
  setColor(id: string, color: string): Promise<void>;
  remove(id: string): Promise<void>;
  reorder(ids: string[]): Promise<void>;
}

/**
 * Owns workspace state and exposes typed mutation methods. Follows the
 * one-hook-per-domain convention — kept separate from useTabs so each
 * hook stays focused.
 *
 * Seeds from `workspace.list()` on mount, subscribes to `workspace.state`
 * events, and exposes every workspace mutation. The Rust side filters
 * `tabs_state()` by active workspace, so `useTabs` already gets the
 * correct tab list — no workspace awareness needed there.
 */
export function useWorkspaces(): UseWorkspaces {
  const [state, setState] = useState<WorkspaceState>(EMPTY);

  // Subscribe FIRST, then seed (see subscribeBeforeFetch.test.tsx): the subscription reaches the
  // core through an async `listen()`, so seeding first loses any `workspace.state` emitted before
  // the listener exists. And a seed that resolves AFTER an event must not overwrite it — the
  // event is newer, so once one has arrived the seed is dropped.
  useEffect(() => {
    let active = true;
    let sawEvent = false;
    const unsub = aegis.workspace.onState((ws: WorkspaceState) => {
      sawEvent = true;
      setState(ws);
    });
    void aegis.workspace
      .list()
      .then((ws: WorkspaceState) => {
        if (!active || sawEvent) return;
        // `workspace.list` always replies with the full WorkspaceState (the Rust arm returns
        // `workspace_state_value`), so no shape-sniffing is needed.
        setState({
          workspaces: ws.workspaces ?? [],
          activeWorkspaceId: ws.activeWorkspaceId ?? 'default',
        });
      })
      .catch((e: unknown) => console.error('[aegis] workspace.list failed', e));
    return () => {
      active = false;
      unsub();
    };
  }, []);

  // Stable refs so the callbacks never re-trigger effects
  const create = useCallback(async (name: string, color?: string) => {
    await aegis.workspace.create(name, color);
  }, []);

  const switchWs = useCallback(async (id: string) => {
    await aegis.workspace.switch(id);
    // workspace.switch also triggers workspace.state + tabs.state events,
    // so the state updates flow in naturally.
  }, []);

  const rename = useCallback(async (id: string, name: string) => {
    await aegis.workspace.rename(id, name);
  }, []);

  const setColor = useCallback(async (id: string, color: string) => {
    await aegis.workspace.setColor(id, color);
  }, []);

  const remove = useCallback(async (id: string) => {
    await aegis.workspace.remove(id);
  }, []);

  const reorder = useCallback(async (ids: string[]) => {
    await aegis.workspace.reorder(ids);
  }, []);

  return {
    workspaces: state.workspaces,
    activeWorkspaceId: state.activeWorkspaceId,
    create,
    switch: switchWs,
    rename,
    setColor,
    remove,
    reorder,
  };
}
