// Design notes: src/DESIGN-NOTES.md § hooks/useWorkspaces.ts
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

export function useWorkspaces(): UseWorkspaces {
  const [state, setState] = useState<WorkspaceState>(EMPTY);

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

  const create = useCallback(async (name: string, color?: string) => {
    await aegis.workspace.create(name, color);
  }, []);

  const switchWs = useCallback(async (id: string) => {
    await aegis.workspace.switch(id);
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
