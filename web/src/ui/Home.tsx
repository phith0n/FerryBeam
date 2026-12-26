// The first page (app/lib/ui/timeline/home_page.dart). One other device (or
// none yet): the conversation with it. Two or more: the conversation list,
// with the chosen conversation beside it on a wide window, or over it on a
// phone.

import type { JSX } from 'preact';
import { useContext, useEffect, useState } from 'preact/hooks';
import type { Conversation, TimelineItem } from '../backend/backend';
import { EVERYTHING, sameScope, scopeKey } from '../backend/model';
import { displayName, fileKind, formatListTime, imageType, withoutBidiControls } from '../format';
import { t } from '../i18n';
import { ConversationView } from './Conversation';
import { useStore, useWide } from './hooks';
import { fileIcon, Icon, platformIcon } from './icons';
import { NavContext } from './nav';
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

function ConversationList(): JSX.Element {
  const store = useStore();
  return (
    <nav class="conv-list" aria-label={t.navMessages}>
      {store.conversations.map((c) => (
        <ConversationRow key={scopeKey(c.scope)} conversation={c} selected={sameScope(c.scope, store.openScope)} />
      ))}
    </nav>
  );
}

function ConversationRow(props: { conversation: Conversation; selected: boolean }): JSX.Element {
  const store = useStore();
  const { scope, last } = props.conversation;
  const all = scope.kind === 'all';
  const id = scope.kind === 'with' ? scope.device : null;
  const member = id ? store.member(id) : undefined;
  const left = !all && !member;
  const name = all
    ? t.allDevices
    : withoutBidiControls(member?.name ?? (props.conversation.name || store.nameOf(id!) || t.removedDevice));
  const unread = store.unreadOf(scope);
  return (
    <button
      type="button"
      class={`conv-row${left ? ' left' : ''}`}
      aria-current={props.selected ? 'true' : undefined}
      onClick={() => void store.openConversation(scope)}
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
