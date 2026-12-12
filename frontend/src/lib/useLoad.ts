import { useCallback, useEffect, useState } from "react";

export interface Load<T> {
  data: T | undefined;
  error: unknown;
  reload: () => void;
}

/** Loads again when `key` changes, and drops an answer that arrives for an older key. */
export function useLoad<T>(key: string, loader: () => Promise<T>): Load<T> {
  const [round, setRound] = useState(0);
  const [state, setState] = useState<{ key: string; data?: T; error?: unknown }>({ key: "" });
  const wanted = `${key}#${round}`;

  useEffect(() => {
    let current = true;
    loader().then(
      (data) => current && setState({ key: wanted, data }),
      (error: unknown) => current && setState({ key: wanted, error }),
    );
    return () => {
      current = false;
    };
    // The loader is rebuilt on every render; `key` names what it loads.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [wanted]);

  const reload = useCallback(() => setRound((value) => value + 1), []);
  const fresh = state.key === wanted;
  return {
    data: fresh ? state.data : undefined,
    error: fresh ? state.error : undefined,
    reload,
  };
}

/**
 * The last answer for `key`, shown while a refresh is on its way, so a screen that asks again
 * every second does not flash its loading state. A new `key` starts empty.
 */
export function useKept<T>(key: string, data: T | undefined): T | undefined {
  const [kept, setKept] = useState<{ key: string; data: T }>();
  // Remembering what arrived while rendering is the documented way to derive state from props.
  if (data !== undefined && kept?.data !== data) setKept({ key, data });
  return data ?? (kept?.key === key ? kept.data : undefined);
}
