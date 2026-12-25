import { useEffect, useState, useRef } from 'react';
import { fetchActivity } from '../api';
import type { ActivityEvent } from '../types';

interface Props {
  live: boolean;
  onLiveToggle: (live: boolean) => void;
}

export function ActivityPanel({ live, onLiveToggle }: Props) {
  const [items, setItems] = useState<ActivityEvent[]>([]);
  const [error, setError] = useState<string | null>(null);
  const abortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    if (!live) return;
    let alive = true;
    const poll = async () => {
      while (alive) {
        try {
          abortRef.current?.abort();
          const ac = new AbortController();
          abortRef.current = ac;
          const page = await fetchActivity(0, ac.signal);
          if (alive) {
            setItems(page.events.slice(-30).reverse());
            setError(null);
          }
        } catch (e) {
          if (alive) setError(e instanceof Error ? e.message : String(e));
        }
        await new Promise((r) => setTimeout(r, 4000));
      }
    };
    poll();
    return () => { alive = false; abortRef.current?.abort(); };
  }, [live]);

  return (
    <aside className="panel chrome-panel stream-panel" aria-labelledby="stream-heading">
      <div className="panel-heading">
        <p className="eyebrow">Pulse</p>
        <h2 id="stream-heading">Memory stream</h2>
        <button
          id="stream-toggle"
          className="quiet-button"
          type="button"
          aria-pressed={live}
          onClick={() => onLiveToggle(!live)}
        >
          {live ? 'live' : 'paused'}
        </button>
      </div>
      <div id="activity-stream" className="activity-stream" aria-live="polite">
        {error && <p className="empty-state" role="alert">Activity failed: {error}</p>}
        {items.length === 0 && !error ? (
          <p className="empty-state">Listening for activity…</p>
        ) : (
          items.map((item) => (
            <div key={item.seq} className="activity-item">
              <span className="activity-event">{item.tool}</span>
              {item.query && <span className="activity-title">{item.query}</span>}
            </div>
          ))
        )}
      </div>
    </aside>
  );
}
