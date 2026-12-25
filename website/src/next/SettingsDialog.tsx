/** Modal frame for the access settings: focuses once on open, closes on Escape, scrim or button. */
import { useEffect, useRef, type ReactNode } from 'react';

export function SettingsDialog({ onClose, children }: { onClose: () => void; children: ReactNode }) {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!root.current?.contains(document.activeElement)) root.current?.focus();
  }, []);
  return (
    <div
      ref={root}
      role="dialog"
      aria-modal="true"
      aria-label="Access and status"
      tabIndex={-1}
      onKeyDown={(e) => { if (e.key === 'Escape') onClose(); }}
      onClick={(e) => { if (e.target === e.currentTarget) onClose(); }}
      style={{ position: 'fixed', inset: 0, zIndex: 300, background: 'var(--scrim)' }}
    >
      <div style={{ maxWidth: 720, margin: '8vh auto', maxHeight: '84vh', overflow: 'auto' }}>
        <div style={{ display: 'flex', justifyContent: 'flex-end', marginBottom: 6 }}>
          <button type="button" className="k-btn k-btn--ghost" onClick={onClose}>close</button>
        </div>
        {children}
      </div>
    </div>
  );
}
