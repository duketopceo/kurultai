/** Shared UI primitives. Styling is in `ui.css`; every value comes from `next/tokens.css`. */
import {
  useEffect, useRef, useState,
  type ButtonHTMLAttributes, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes,
} from 'react';
import { createConfirm } from './confirm';
import './ui.css';

const cx = (...parts: (string | false | undefined)[]) => parts.filter(Boolean).join(' ');

export type ButtonVariant = 'default' | 'primary' | 'ghost' | 'danger';

export function Button({ variant = 'default', className, type = 'button', ...rest }:
  ButtonHTMLAttributes<HTMLButtonElement> & { variant?: ButtonVariant }) {
  return <button type={type} className={cx('kt-btn', variant !== 'default' && `kt-btn--${variant}`, className)} {...rest} />;
}

export function Input({ className, ...rest }: InputHTMLAttributes<HTMLInputElement>) {
  return <input className={cx('kt-input', className)} {...rest} />;
}

export function Select({ className, ...rest }: SelectHTMLAttributes<HTMLSelectElement>) {
  return <select className={cx('kt-input', className)} {...rest} />;
}

export function Toggle({ label, ...rest }: InputHTMLAttributes<HTMLInputElement> & { label: ReactNode }) {
  return (
    <label className="kt-toggle">
      <input type="checkbox" {...rest} />
      <span>{label}</span>
    </label>
  );
}

export function Card({ title, label, className, children }:
  { title?: ReactNode; label?: string; className?: string; children: ReactNode }) {
  return (
    <section className={cx('kt-card', className)} aria-label={label}>
      {title != null && <h2>{title}</h2>}
      {children}
    </section>
  );
}

export type Tone = 'neutral' | 'accent' | 'ok' | 'warn' | 'danger';

export function Badge({ tone = 'neutral', children }: { tone?: Tone; children: ReactNode }) {
  return <span className={`kt-badge kt-badge--${tone}`}>{children}</span>;
}

export function Tabs<T extends string>({ label, value, options, onChange, className }: {
  label: string;
  value: T | null;
  options: readonly { key: T; label: string }[];
  onChange: (key: T) => void;
  className?: string;
}) {
  return (
    <div className={className} role="tablist" aria-label={label}>
      {options.map((o) => (
        <button key={o.key} type="button" role="tab" aria-selected={value === o.key} className={value === o.key ? 'on' : ''} onClick={() => onChange(o.key)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function Toast({ toast, onDismiss, className }: {
  toast: { ok: boolean; text: string };
  onDismiss: () => void;
  className?: string;
}) {
  return (
    <div className={cx('kt-toast', !toast.ok && 'kt-toast--error', className)} role={toast.ok ? 'status' : 'alert'}>
      <span>{toast.text}</span>
      <Button onClick={onDismiss}>dismiss</Button>
    </div>
  );
}

/** Modal: focuses once on open, closes on Escape or a scrim click. */
export function Dialog({ label, onClose, className, scrimClassName, children }: {
  label: string;
  onClose: () => void;
  className?: string;
  scrimClassName?: string;
  children: ReactNode;
}) {
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    if (!panel.current?.contains(document.activeElement)) panel.current?.focus();
    return () => before?.focus?.();
  }, []);
  return (
    <div
      className={cx('kt-scrim', scrimClassName)}
      onClick={(e) => { if (e.target === e.currentTarget) onClose(); }}
      onKeyDown={(e) => { if (e.key === 'Escape') { e.stopPropagation(); onClose(); } }}
    >
      <div ref={panel} className={cx('kt-dialog', className)} role="dialog" aria-modal="true" aria-label={label} tabIndex={-1}>
        {children}
      </div>
    </div>
  );
}

export function Loading({ what, className }: { what?: string; className?: string }) {
  return <p className={cx('kt-state', className)} role="status">loading{what ? ` ${what}` : ''}</p>;
}

export function Empty({ className, children }: { className?: string; children: ReactNode }) {
  return <p className={cx('kt-state', className)}>{children}</p>;
}

export function ErrorState({ onRetry, className, children }:
  { onRetry?: () => void; className?: string; children: ReactNode }) {
  return (
    <p className={cx('kt-state', 'kt-state--error', className)} role="alert">
      {children}
      {onRetry && <> <Button onClick={onRetry}>retry</Button></>}
    </p>
  );
}

export type CopyState = 'idle' | 'copied' | 'failed';

export function useCopy(): { state: CopyState; copy: (text: string) => void } {
  const [state, setState] = useState<CopyState>('idle');
  useEffect(() => {
    if (state !== 'copied') return;
    const id = setTimeout(() => setState('idle'), 1800);
    return () => clearTimeout(id);
  }, [state]);
  const copy = (text: string) => {
    const done = navigator.clipboard?.writeText(text) ?? Promise.reject(new Error('no clipboard'));
    done.then(() => setState('copied'), () => setState('failed'));
  };
  return { state, copy };
}

export function CopyBlock({ label, value }: { label: string; value: string }) {
  const { state, copy } = useCopy();
  return (
    <div className="kt-copy">
      <div className="kt-copy-head">
        <span className="kt-meta">{label}</span>
        <Button onClick={() => copy(value)}>{state === 'copied' ? 'copied' : 'copy'}</Button>
      </div>
      <pre>{value}</pre>
      {state === 'failed' && <p className="kt-state kt-state--error" role="alert">Clipboard copy failed. Select the text and copy it by hand.</p>}
    </div>
  );
}

/** A secret the server shows once. */
export function TokenReveal({ name, token, onDone, children }: {
  /** `codename@seat`. */
  name: string;
  token: string;
  onDone?: () => void;
  /** Extra copy blocks built around the token. */
  children?: ReactNode;
}) {
  return (
    <section className="kt-reveal" aria-live="polite">
      <div className="kt-copy-head">
        <strong>{name}</strong>
        <span className="kt-reveal-note">shown once, save it now</span>
      </div>
      <CopyBlock label="Bearer token" value={token} />
      {children}
      {onDone && <div><Button onClick={onDone}>done</Button></div>}
    </section>
  );
}

/** Arm-and-confirm state shared by a group of destructive buttons. Arms expire. */
export function useConfirm() {
  const [armed, setArmed] = useState<string | null>(null);
  const [confirm] = useState(() => createConfirm(setArmed));
  useEffect(() => () => confirm.disarm(), [confirm]);
  return { armed, press: (id: string) => confirm.press(id), disarm: () => confirm.disarm() };
}

export function ConfirmButton({ label, confirmLabel, onConfirm, variant = 'danger', onBlur, ...rest }:
  Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'onClick' | 'children'> & {
    label: ReactNode;
    confirmLabel: ReactNode;
    onConfirm: () => void;
    variant?: ButtonVariant;
  }) {
  const { armed, press, disarm } = useConfirm();
  return (
    <Button
      {...rest}
      variant={armed ? variant : 'default'}
      onClick={() => { if (press('go')) onConfirm(); }}
      onBlur={(e) => { disarm(); onBlur?.(e); }}
      onKeyDown={(e) => { if (e.repeat) e.preventDefault(); }}
    >
      {armed ? confirmLabel : label}
    </Button>
  );
}
