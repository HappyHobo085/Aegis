// Design notes: src/DESIGN-NOTES.md § hooks/useAutofillSave.ts
import { useCallback, useEffect, useRef, useState } from 'react';
import type { FormWillSubmit } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

export interface UseAutofillSave {
  pending: FormWillSubmit | null;
  alreadySaved: boolean;
  save(): Promise<void>;
  dismiss(): void;
}

export function useAutofillSave(): UseAutofillSave {
  const [pending, setPending] = useState<FormWillSubmit | null>(null);
  const [alreadySaved, setAlreadySaved] = useState(false);
  const pendingRef = useRef<FormWillSubmit | null>(null);

  const checkExisting = useCallback(async (cred: FormWillSubmit) => {
    try {
      const records = await aegis.vault.autofillSuggestions(cred.domain);
      const match = records.some(
        (r) =>
          r.username.toLowerCase() === cred.username.toLowerCase() && r.password === cred.password,
      );
      setAlreadySaved(match);
    } catch {
      setAlreadySaved(false);
    }
  }, []);

  useEffect(() => {
    const off = aegis.form.onWillSubmit((cred: FormWillSubmit) => {
      void aegis.vault.getState().then((st) => {
        if (!st.unlocked) return;
        pendingRef.current = cred;
        setPending(cred);
        void checkExisting(cred);
      });
    });
    return off;
  }, [checkExisting]);

  const save = useCallback(async () => {
    const cred = pendingRef.current;
    if (!cred) return;
    try {
      await aegis.vault.add({
        site: `https://${cred.domain}`,
        username: cred.username,
        password: cred.password,
      });
    } catch {
    } finally {
      pendingRef.current = null;
      setPending(null);
      setAlreadySaved(false);
    }
  }, []);

  const dismiss = useCallback(() => {
    pendingRef.current = null;
    setPending(null);
    setAlreadySaved(false);
  }, []);

  return { pending, alreadySaved, save, dismiss };
}
