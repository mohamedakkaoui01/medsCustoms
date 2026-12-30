import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Texts } from "./i18n";

type Source = { id: string; name: string };
export function MediaSources({ selected, onChange, t }: {
  selected: string[] | null;
  onChange: (sources: string[] | null) => void;
  t: Texts;
}) {
  const [sources, setSources] = useState<Source[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const generation = useRef(0);
  const refresh = useCallback(async () => {
    const request = ++generation.current;
    setBusy(true);
    setError(false);
    try {
      const next = await invoke<Source[]>("media_sources");
      if (generation.current === request) setSources(next);
    } catch {
      if (generation.current === request) setError(true);
    } finally {
      if (generation.current === request) setBusy(false);
    }
  }, []);
  useEffect(() => {
    void refresh();
    return () => { generation.current++; };
  }, [refresh]);
  const equal = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();
  const entries = [...sources, ...(selected ?? []).filter(id => !sources.some(source => equal(source.id, id))).map(id => ({ id, name: id }))];
  return (
    <div className="media-source-picker">
      <div className="media-source-toolbar">
        <label><input type="radio" checked={selected === null} onChange={() => onChange(null)} /> {t.mediaSourcesAll}</label>
        <label><input type="radio" checked={selected !== null} onChange={() => onChange(sources.map(source => source.id))} /> {t.mediaSourcesSelected}</label>
        <button type="button" disabled={busy} onClick={() => void refresh()}>{t.mediaSourcesRefresh}</button>
      </div>
      {error && <p role="alert">{t.mediaSourcesError}</p>}
      {selected !== null && (
        <div className="media-source-list">
          {entries.length === 0 && <p>{t.mediaSourcesEmpty}</p>}
          {entries.map(source => (
            <label key={source.id} title={source.id}>
              <input type="checkbox" checked={selected.some(id => equal(id, source.id))}
                onChange={event => onChange(event.target.checked ? [...selected, source.id] : selected.filter(id => !equal(id, source.id)))} />
              <span>{source.name}</span>
            </label>
          ))}
        </div>
      )}
    </div>
  );
}
