// Dialogs, the "…" menu and toasts.

import type { ComponentChildren, JSX } from 'preact';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { t } from '../i18n';
import { Icon, type IconName } from './icons';

// --------------------------------------------------------------- dialog

/**
 * A modal sheet on the native `<dialog>`: focus is kept inside, Escape
 * closes, the page behind is inert.
 */
export function Dialog(props: {
  title?: string;
  onClose: () => void;
  children: ComponentChildren;
  actions?: ComponentChildren;
  class?: string;
  labelledBy?: string;
  closeButton?: boolean;
}): JSX.Element {
  const ref = useRef<HTMLDialogElement>(null);
  const onClose = useRef(props.onClose);
  onClose.current = props.onClose;
  useEffect(() => {
    const dialog = ref.current!;
    if (!dialog.open) dialog.showModal();
    const cancel = (e: Event): void => {
      e.preventDefault();
      onClose.current();
    };
    dialog.addEventListener('cancel', cancel);
    return () => {
      dialog.removeEventListener('cancel', cancel);
      if (dialog.open) dialog.close();
    };
  }, []);
  const titleId = useRef(`dlg-${Math.random().toString(36).slice(2)}`).current;
  return (
    <dialog
      ref={ref}
      class={`sheet ${props.class ?? ''}`}
      aria-labelledby={props.title ? titleId : props.labelledBy}
      onClick={(e) => {
        // A click on the backdrop (the dialog element itself) closes.
        if (e.target === ref.current) onClose.current();
      }}
      onKeyDown={(e) => {
        // Enter still held from what opened the dialog must not answer it.
        if (e.repeat && e.key === 'Enter' && e.target instanceof HTMLButtonElement) e.preventDefault();
      }}
    >
      {props.title !== undefined && (
        <div class="dialog-head">
          <h2 id={titleId} class="t-title-l">
            {props.title}
          </h2>
          {props.closeButton && (
            <button class="icon-btn" type="button" aria-label={t.close} onClick={() => onClose.current()}>
              <Icon name="close" />
            </button>
          )}
        </div>
      )}
      <div class="dialog-body">{props.children}</div>
      {props.actions && <div class="dialog-actions">{props.actions}</div>}
    </dialog>
  );
}

// --------------------------------------- confirm, choose (one at a time)

export interface AskOptions {
  title: string;
  body?: string;
  confirm: string;
  destructive?: boolean;
}

export interface ChooseOptions {
  title: string;
  choices: { label: string; icon: IconName }[];
}

/** `resolve` gets the index of the choice (0 for the confirming button), null when dismissed. */
type Pending = (AskOptions | ChooseOptions) & { resolve: (answer: number | null) => void };
let pending: Pending | null = null;
const askListeners = new Set<() => void>();

function open(options: AskOptions | ChooseOptions): Promise<number | null> {
  pending?.resolve(null);
  return new Promise((resolve) => {
    pending = { ...options, resolve };
    for (const l of askListeners) l();
  });
}

/** Asks a yes/no question in a dialog; resolves true for the confirming button. */
export async function ask(options: AskOptions): Promise<boolean> {
  return (await open(options)) !== null;
}

/** Offers a list in a dialog, a click takes one; resolves its index, or null when dismissed. */
export function choose(options: ChooseOptions): Promise<number | null> {
  return open(options);
}

export function AskHost(): JSX.Element | null {
  const [, set] = useState(0);
  useEffect(() => {
    const l = (): void => set((n) => n + 1);
    askListeners.add(l);
    return () => askListeners.delete(l);
  }, []);
  const current = pending;
  if (!current) return null;
  const done = (answer: number | null): void => {
    if (pending === current) pending = null;
    current.resolve(answer);
    set((n) => n + 1);
  };
  return (
    <Dialog
      key={current.title}
      title={current.title}
      onClose={() => done(null)}
      actions={
        <>
          {/* The focus starts here, not on a choice: a click on one acts at once. */}
          <button class="btn btn-text" type="button" autofocus onClick={() => done(null)}>
            {t.cancel}
          </button>
          {'confirm' in current && (
            <button
              class={`btn ${current.destructive ? 'btn-danger' : 'btn-filled'}`}
              type="button"
              onClick={() => done(0)}
            >
              {current.confirm}
            </button>
          )}
        </>
      }
    >
      {'choices' in current
        ? current.choices.map((c, i) => (
            <button key={i} class="choice" type="button" onClick={() => done(i)}>
              <Icon name={c.icon} size={18} />
              <span>{c.label}</span>
            </button>
          ))
        : current.body && <p>{current.body}</p>}
    </Dialog>
  );
}

// ---------------------------------------------------------------- toasts

interface Toast {
  id: number;
  text: string;
  action?: { label: string; run: () => void };
}

let toasts: Toast[] = [];
let nextToast = 1;
const toastListeners = new Set<() => void>();

function setToasts(next: Toast[]): void {
  toasts = next;
  for (const l of toastListeners) l();
}

/** A short message at the bottom of the window, gone after a few seconds. */
export function toast(text: string, action?: Toast['action'], ms = 4500): void {
  const item: Toast = { id: nextToast++, text, action };
  setToasts([...toasts.slice(-2), item]);
  setTimeout(() => setToasts(toasts.filter((x) => x.id !== item.id)), action ? ms + 2000 : ms);
}

export function ToastHost(): JSX.Element {
  const [, set] = useState(0);
  useEffect(() => {
    const l = (): void => set((n) => n + 1);
    toastListeners.add(l);
    return () => toastListeners.delete(l);
  }, []);
  return (
    <div class="toasts" role="status" aria-live="polite">
      {toasts.map((x) => (
        <div class="toast" key={x.id}>
          <p>{x.text}</p>
          {x.action && (
            <button
              type="button"
              onClick={() => {
                setToasts(toasts.filter((y) => y.id !== x.id));
                x.action!.run();
              }}
            >
              {x.action.label}
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

// ------------------------------------------------------------------ menu

export interface MenuAction {
  id: string;
  label: string;
  icon: IconName;
  destructive?: boolean;
  run: () => void;
}

/** The "…" button and its menu. Arrow keys move, Escape closes. */
export function MoreMenu(props: { actions: () => MenuAction[]; label?: string }): JSX.Element {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button
        ref={button}
        type="button"
        class="icon-btn small more-btn"
        aria-label={props.label ?? t.moreActions}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Icon name="more" size={18} />
      </button>
      {open && (
        <Menu
          anchor={button.current!}
          actions={props.actions()}
          onClose={(refocus) => {
            setOpen(false);
            if (refocus) button.current?.focus();
          }}
        />
      )}
    </>
  );
}

/** The menu of a button ([anchor]), or, with [at], a context menu at that point. */
export function Menu(props: {
  anchor: HTMLElement;
  at?: { x: number; y: number };
  actions: MenuAction[];
  onClose: (refocus: boolean) => void;
}): JSX.Element {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);

  useLayoutEffect(() => {
    const menu = ref.current!;
    const { at } = props;
    const a = props.anchor.getBoundingClientRect();
    const m = menu.getBoundingClientRect();
    let top = at ? at.y : a.bottom + 4;
    if (top + m.height > innerHeight - 8) top = Math.max(8, (at ? at.y : a.top - 4) - m.height);
    let left = at ? at.x : a.right - m.width;
    left = Math.max(8, Math.min(left, innerWidth - m.width - 8));
    setPos({ top, left });
    (menu.querySelector('button') as HTMLButtonElement | null)?.focus();
  }, []);

  useEffect(() => {
    const down = (e: PointerEvent): void => {
      const target = e.target as Node;
      // The button closes its own menu.
      if (ref.current?.contains(target) || (!props.at && props.anchor.contains(target))) return;
      props.onClose(false);
    };
    const away = (): void => props.onClose(false);
    document.addEventListener('pointerdown', down, true);
    window.addEventListener('resize', away);
    window.addEventListener('blur', away);
    return () => {
      document.removeEventListener('pointerdown', down, true);
      window.removeEventListener('resize', away);
      window.removeEventListener('blur', away);
    };
  }, []);

  const onKey = (e: KeyboardEvent): void => {
    const items = [...ref.current!.querySelectorAll('button')];
    const i = items.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      props.onClose(true);
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      items[(i + 1) % items.length]?.focus();
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      items[(i - 1 + items.length) % items.length]?.focus();
    } else if (e.key === 'Tab') {
      props.onClose(false);
    }
  };

  return (
    <div
      ref={ref}
      class="menu"
      role="menu"
      style={pos ? { top: `${pos.top}px`, left: `${pos.left}px` } : { top: '-9999px', left: '-9999px' }}
      onKeyDown={onKey}
    >
      {props.actions.map((a) => (
        <button
          key={a.id}
          type="button"
          role="menuitem"
          class={a.destructive ? 'destructive' : undefined}
          onClick={() => {
            props.onClose(true);
            a.run();
          }}
        >
          <Icon name={a.icon} size={18} />
          {a.label}
        </button>
      ))}
    </div>
  );
}

export function Spinner(props: { label?: string }): JSX.Element {
  return <span class="spinner" role={props.label ? 'status' : undefined} aria-label={props.label} />;
}
