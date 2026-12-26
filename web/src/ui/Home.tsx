// The first page (app/lib/ui/timeline/home_page.dart). One other device (or
// none yet): the conversation with it. Two or more: the conversation list,
// with the chosen conversation beside it on a wide window, or over it on a
// phone.

import type { JSX } from 'preact';
import { useContext, useEffect, useRef, useState } from 'preact/hooks';
import type { Conversation, TimelineItem } from '../backend/backend';
import { EVERYTHING, sameScope, scopeKey } from '../backend/model';
import { displayName, fileKind, formatListTime, imageType, withoutBidiControls } from '../format';
import { t } from '../i18n';
import type { AppStore } from '../state/store';
import { ConversationView } from './Conversation';
import { report } from './Entry';
import { forgetPictures } from './files';
import { useStore, useWide } from './hooks';
import { fileIcon, Icon, platformIcon } from './icons';
import { NavContext } from './nav';
import { ask, Menu, type MenuAction } from './overlays';
import { routeColor } from './RouteGlyph';

export function Home(): JSX.Element {
  const store = useStore();
  const wide = useWide();
  const open = store.openScope;
  const first = store.conversations.at(0);

  // Something is always open beside the list on a wide window: its first row.
  useEffect(() => {
    if (store.listMode && wide && !open && first) void store.openConversation(first.scope);
  }, [store.listMode, wide, open, !first]);

  // The browser's back button closes a conversation opened over the list (phones).
  useEffect(() => {
    if (wide || !open || !store.listMode) return;
    history.pushState({ fbConversation: true }, '');
    const pop = (): void => store.closeConversation();
    addEventListener('popstate', pop);
    return () => removeEventListener('popstate', pop);
  }, [wide, open && scopeKey(open), store.listMode]);

  return (
    <div class="main">
      <Banners />
      {!store.listMode ? (
        <div class="home has-open">
          <ConversationView scope={EVERYTHING} />
        </div>
      ) : (
        <div class={`home${open ? ' has-open' : ''}`}>
          <div class="list-pane">
            <ListHeader />
            <ConversationList />
          </div>
          {open && (
            <ConversationView
              key={scopeKey(open)}
              scope={open}
              onBack={wide ? undefined : () => history.back()}
            />
          )}
        </div>
      )}
    </div>
  );
}

const NOTE_KEY = 'fb.webNoteSeen';

function noteSeen(): boolean {
  try {
    return localStorage.getItem(NOTE_KEY) === '1';
  } catch {
    return false;
  }
}

/** The notices that stay until dealt with: removed from the devices; the one-time note about this browser. */
function Banners(): JSX.Element | null {
  const store = useStore();
  const nav = useContext(NavContext);
  const [seen, setSeen] = useState(noteSeen);
  if (store.serviceDown) return <ServiceDownBanner />;
  if (store.removedAlert) {
    return (
      <div class="banner" role="status">
        <p>{t.removedBanner}</p>
        <div class="actions">
          <button class="btn btn-text" type="button" onClick={nav.addDevice}>
            {t.addDevice}
          </button>
          <button class="btn btn-text" type="button" onClick={() => store.dismissRemovedAlert()}>
            {t.gotIt}
          </button>
        </div>
      </div>
    );
  }
  if (seen) return null;
  return (
    <div class="banner" role="note">
      <p class="t-body-s" style={{ color: 'var(--ink)' }}>
        {t.webNote}
      </p>
      <div class="actions">
        <button
          class="btn btn-text"
          type="button"
          onClick={() => {
            try {
              localStorage.setItem(NOTE_KEY, '1');
            } catch {
              // Shown again next time at worst.
            }
            setSeen(true);
          }}
        >
          {t.gotIt}
        </button>
      </div>
    </div>
  );
}

/** FerryBeam's servers are out of reach: nothing gets through until they answer. Clears by itself. */
export function ServiceDownBanner(): JSX.Element {
  return (
    <div class="banner service-down" role="alert">
      <span class="dot" style={{ background: 'var(--danger)' }} />
      <p>{t.serviceDown}</p>
    </div>
  );
}

/** "Messages" and how many devices are online; a click opens the devices page. */
function ListHeader(): JSX.Element {
  const store = useStore();
  const nav = useContext(NavContext);
  const online = store.others.filter((m) => m.state !== 'offline').length;
  return (
    <header class="header">
      <button class="header-button" type="button" onClick={nav.showDevices}>
        <h1 class="t-title-l" style={{ margin: 0 }}>
          {t.navMessages}
        </h1>
        <div class="status-line">
          <span class="dot" style={{ background: online > 0 ? 'var(--relay)' : 'var(--offline)' }} />
          <span class="t-body-s ellipsis">{online === 0 ? t.timelineAllOffline : t.timelineOnline(online)}</span>
        </div>
      </button>
    </header>
  );
}

interface RowMenu {
  row: HTMLElement;
  at: { x: number; y: number };
  conversation: Conversation;
}

function ConversationList(): JSX.Element {
  const store = useStore();
  const [menu, setMenu] = useState<RowMenu | null>(null);
  return (
    <nav class="conv-list" aria-label={t.navMessages}>
      {store.conversations.map((c) => (
        <ConversationRow
          key={scopeKey(c.scope)}
          conversation={c}
          selected={sameScope(c.scope, store.openScope)}
          onMenu={(row, at) => setMenu({ row, at, conversation: c })}
        />
      ))}
      {menu && (
        <Menu
          anchor={menu.row}
          at={menu.at}
          actions={rowActions(store, menu.conversation)}
          onClose={(refocus) => {
            setMenu(null);
            if (refocus) menu.row.focus();
          }}
        />
      )}
    </nav>
  );
}

function rowName(store: AppStore, c: Conversation): string {
  if (c.scope.kind !== 'with') return t.allDevices;
  const id = c.scope.device;
  return withoutBidiControls(store.member(id)?.name ?? (c.name || store.nameOf(id) || t.removedDevice));
}

/** What a row's menu offers. A device that has left cannot be pinned. */
function rowActions(store: AppStore, c: Conversation): MenuAction[] {
  const out: MenuAction[] = [];
  if (c.is_member) {
    out.push({
      id: 'pin',
      label: c.pinned ? t.conversationUnpin : t.conversationPin,
      icon: 'pin',
      run: () => void store.setPinned(c.scope, !c.pinned).catch(report),
    });
  }
  if (c.last) {
    out.push({
      id: 'deleteConversation',
      label: t.deleteConversation,
      icon: 'trash',
      destructive: true,
      run: async () => {
        const ok = await ask({
          title: t.deleteConversationTitle(rowName(store, c)),
          body: t.deleteConversationBody,
          confirm: t.delete,
          destructive: true,
        });
        if (ok) store.deleteConversation(c.scope).then((ids) => ids.forEach(forgetPictures), report);
      },
    });
  }
  return out;
}

const LONG_PRESS_MS = 500;
/** How far a finger may move and still be pressing, in pixels. */
const PRESS_SLOP = 10;

/**
 * A right-click or a long press on a row. iPhone and iPad browsers send no
 * `contextmenu` for a long press, so touches are timed here.
 */
function useRowMenu(open: (row: HTMLElement, at: { x: number; y: number }) => void) {
  const press = useRef<{ timer: ReturnType<typeof setTimeout>; x: number; y: number } | null>(null);
  /** The menu opened under the finger: lifting it is not a click. */
  const held = useRef(false);
  const stop = (): void => {
    if (press.current) clearTimeout(press.current.timer);
    press.current = null;
  };
  useEffect(() => stop, []);
  return {
    /** Whether this click only ends a long press. */
    endsPress: (): boolean => {
      const was = held.current;
      held.current = false;
      return was;
    },
    handlers: {
      onContextMenu: (e: JSX.TargetedMouseEvent<HTMLButtonElement>): void => {
        e.preventDefault();
        stop();
        if (!held.current) open(e.currentTarget, { x: e.clientX, y: e.clientY });
      },
      onPointerDown: (e: JSX.TargetedPointerEvent<HTMLButtonElement>): void => {
        stop();
        held.current = false;
        if (e.pointerType !== 'touch') return;
        const row = e.currentTarget;
        const { clientX: x, clientY: y } = e;
        const timer = setTimeout(() => {
          held.current = true;
          open(row, { x, y });
        }, LONG_PRESS_MS);
        press.current = { timer, x, y };
      },
      onPointerMove: (e: JSX.TargetedPointerEvent<HTMLButtonElement>): void => {
        const p = press.current;
        if (p && Math.hypot(e.clientX - p.x, e.clientY - p.y) > PRESS_SLOP) stop();
      },
      onPointerUp: stop,
      onPointerCancel: stop,
    },
  };
}

function ConversationRow(props: {
  conversation: Conversation;
  selected: boolean;
  onMenu: (row: HTMLElement, at: { x: number; y: number }) => void;
}): JSX.Element {
  const store = useStore();
  const { scope, last } = props.conversation;
  const all = scope.kind === 'all';
  const id = scope.kind === 'with' ? scope.device : null;
  const member = id ? store.member(id) : undefined;
  const left = !all && !member;
  const name = rowName(store, props.conversation);
  const unread = store.unreadOf(scope);
  const menu = useRowMenu(props.onMenu);
  return (
    <button
      type="button"
      class={`conv-row${left ? ' left' : ''}`}
      aria-current={props.selected ? 'true' : undefined}
      onClick={() => {
        if (!menu.endsPress()) void store.openConversation(scope);
      }}
      {...(props.conversation.is_member || last ? menu.handlers : {})}
    >
      <span class="avatar">
        <Icon name={all ? 'devices' : platformIcon(member?.platform ?? props.conversation.platform)} />
        {member && <span class="presence" style={{ background: routeColor(member.state) }} />}
      </span>
      <span class="conv-text">
        <span class="conv-top">
          <span class={`conv-name ellipsis${unread > 0 ? ' unread' : ''}`}>{name}</span>
          {left && <span class="conv-time">{t.conversationRemoved}</span>}
          {last && <span class="conv-time num">{formatListTime(last.timestamp_ms)}</span>}
        </span>
        <span class="conv-bottom">
          <Summary last={last} all={all} />
          {props.conversation.pinned && (
            <Icon class="conv-pin" name="pin" size={14} label={t.conversationPinned} />
          )}
          {unread > 0 && (
            <span class="unread-count" aria-label={t.unreadCount(unread)}>
              {unread > 99 ? '99+' : unread}
            </span>
          )}
        </span>
      </span>
    </button>
  );
}

/** The newest message in one line; in "All devices" one from another device starts with its name. */
function Summary(props: { last: TimelineItem | null; all: boolean }): JSX.Element {
  const { last } = props;
  if (!last) {
    return <span class="conv-summary ellipsis">{props.all ? t.allDevicesHint : t.conversationNoMessages}</span>;
  }
  const from = props.all && !last.is_mine && last.author_name ? withoutBidiControls(last.author_name) : null;
  if (last.kind === 'text') {
    const line = withoutBidiControls(last.text.trim().split('\n')[0]);
    return <span class="conv-summary ellipsis">{from ? t.summaryFrom(from, line) : line}</span>;
  }
  const picture = imageType(last.name) !== null;
  return (
    <span class="conv-summary">
      {from && <span class="ellipsis" style={{ flex: 'none', maxWidth: '50%' }}>{t.summaryFrom(from, '')}</span>}
      <Icon name={picture ? 'image' : fileIcon(fileKind(last.name, last.mime))} size={14} />
      <span class="ellipsis">{picture ? t.summaryPicture : displayName(last)}</span>
    </span>
  );
}
