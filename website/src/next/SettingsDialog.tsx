/** Modal frame for the access settings. */
import type { ReactNode } from 'react';
import { Button, Dialog } from '../ui';

export function SettingsDialog({ onClose, children }: { onClose: () => void; children: ReactNode }) {
  return (
    <Dialog label="Access and status" onClose={onClose}>
      <div style={{ display: 'flex', justifyContent: 'flex-end', marginBottom: 6 }}>
        <Button onClick={onClose}>close</Button>
      </div>
      {children}
    </Dialog>
  );
}
