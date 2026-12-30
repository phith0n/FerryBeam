// One conversation: its header, the timeline, the send box, and files
// dropped on it (app/lib/ui/timeline/timeline_page.dart).

import type { JSX, RefObject } from 'preact';
import { type Dispatch, type StateUpdater, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'preact/hooks';
import { BackendError, type FileItem, type Scope } from '../backend/backend';
import { authorOf, scopeDevice, scopeKey } from '../backend/model';
import { formatBytes, formatDay, formatLimit, showsStagedThumbnail, splitByWebLimit, withoutBidiControls } from '../format';
import { errorText, t } from '../i18n';
import type { AppStore } from '../state/store';
import { PictureDialog, PictureGroupEntry, PictureViewer, TimelineEntry, ViewerContext } from './Entry';
import { isApplePlatform } from '../env';
import { useKeyboardNorm, usePrefs, useStore, useWide } from './hooks';
import { Icon, platformIcon } from './icons';
import { NavContext } from './nav';
import { Spinner, toast } from './overlays';
import { RouteGlyph } from './RouteGlyph';
import { timelineRows } from './rows';
import { sendsOnKey } from './send-key';

const APPLE = isApplePlatform();

/** A file waiting in the send box, with a key of its own for its chip. */
interface Staged {
  key: number;
  file: File;
}

let stagedKeys = 0;

export function ConversationView(props: { scope: Scope; onBack?: () => void }): JSX.Element {
  const store = useStore();
  const [viewing, setViewing] = useState<FileItem | null>(null);
  const [dropping, setDropping] = useState(false);
  // The send box's files live here, so files dropped anywhere on the pane
  // can join them; the box empties when the conversation changes (Composer).
  const [staged, setStaged] = useState<Staged[]>([]);
  const field = useRef<HTMLTextAreaElement>(null);
  const depth = useRef(0);
  const target = store.targetFor(props.scope);

  /** Puts files in the send box (picked, dropped or pasted); nothing goes out until Send. */
  const stage = (files: File[]): void => {
    const ok = withinWebLimit(files, store.maxFileBytes);
    if (ok.length > 0) setStaged((now) => [...now, ...ok.map((file) => ({ key: stagedKeys++, file }))]);
    field.current?.focus();
  };

  const hasFiles = (e: DragEvent): boolean => !!e.dataTransfer && [...e.dataTransfer.types].includes('Files');
  const onDrop = (e: DragEvent): void => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    depth.current = 0;
    setDropping(false);
    const files = [...(e.dataTransfer?.files ?? [])];
    if (files.length > 0 && target) stage(files);
  };

  return (
    <ViewerContext.Provider value={setViewing}>
      <div
        class="conv-pane"
        onDragEnter={(e) => {
          if (!hasFiles(e)) return;
          e.preventDefault();
          depth.current++;
          setDropping(true);
        }}
        onDragOver={(e) => {
          if (!hasFiles(e)) return;
          e.preventDefault();
          if (e.dataTransfer) e.dataTransfer.dropEffect = target ? 'copy' : 'none';
        }}
        onDragLeave={() => {
          depth.current = Math.max(0, depth.current - 1);
          if (depth.current === 0) setDropping(false);
        }}
        onDrop={onDrop}
      >
        <ConversationHeader scope={props.scope} onBack={props.onBack} />
        <Timeline scope={props.scope} />
        <Composer scope={props.scope} staged={staged} setStaged={setStaged} stage={stage} field={field} />
        {dropping && <DropOverlay scope={props.scope} />}
      </div>
      {viewing && <PictureViewer item={viewing} onClose={() => setViewing(null)} />}
    </ViewerContext.Provider>
  );
}

/** The files the web version can carry; the others are refused with a note. */
function withinWebLimit(files: File[], limit: number): File[] {
  const { ok, tooLarge } = splitByWebLimit(files, limit);
  if (tooLarge.length > 0) {
    const names = tooLarge.map((f) => `${withoutBidiControls(f.name)} (${formatBytes(f.size)})`).join(', ');
    toast(t.sendTooLargeForWeb(formatLimit(limit), names));
  }
  return ok;
}

/** Sends files to a conversation, refusing what the web version cannot carry. */
async function sendFiles(store: AppStore, files: File[], scope: Scope): Promise<boolean> {
  const ok = withinWebLimit(files, store.maxFileBytes);
  if (ok.length === 0) return files.length === 0;
  try {
    await store.sendFiles(ok, scope);
    return true;
  } catch (e) {
    toast(e instanceof BackendError ? errorText(e.code) : t.errGeneric);
    return false;
  }
}

function DropOverlay(props: { scope: Scope }): JSX.Element {
  const store = useStore();
  const to = store.targetFor(props.scope);
  const hint =
    to === null
      ? t.noOtherDevice
      : to.kind === 'all'
        ? t.dropToSendHintAll
        : t.dropToSendHintTo(withoutBidiControls(store.nameOf(to.devices[0]) ?? ''));
  return (
    <div class="drop-overlay" aria-hidden="true">
      <div>
        <div style={{ display: 'flex', justifyContent: 'center', color: 'var(--ink-soft)' }}>
          <Icon name="arrowDown" size={28} />
        </div>
        <div class="t-title-m" style={{ marginTop: '8px' }}>
          {t.dropToSend}
        </div>
        <div class="t-body-s" style={{ marginTop: '4px' }}>
          {hint}
        </div>
      </div>
    </div>
  );
}

// ------------------------------------------------------------- header

/** Who the conversation is with and how it is connected; a click opens that device. */
function ConversationHeader(props: { scope: Scope; onBack?: () => void }): JSX.Element {
  const store = useStore();
  const nav = useContext(NavContext);
  const others = store.others;
  const deviceId =
    scopeDevice(props.scope) ?? (props.scope.kind === 'everything' && others.length === 1 ? others[0].id : null);
  const member = deviceId ? store.member(deviceId) : undefined;

  let title: string;
  let status: JSX.Element;
  if (deviceId) {
    title = withoutBidiControls(member?.name ?? store.nameOf(deviceId) ?? t.removedDevice);
    status = member ? (
      <>
        <RouteGlyph state={member.state} width={24} />
        <span class="t-body-s ellipsis">{member.state === 'offline' ? t.routeOffline : t.routeConnected}</span>
      </>
    ) : (
      <span class="t-body-s ellipsis">{t.headerRemoved}</span>
    );
  } else {
    title = props.scope.kind === 'all' ? t.allDevices : t.navMessages;
    const online = others.filter((m) => m.state !== 'offline').length;
    status = (
      <>
        {others.length > 0 && (
          <span class="dot" style={{ background: online > 0 ? 'var(--relay)' : 'var(--offline)' }} />
        )}
        <span class="t-body-s ellipsis">
          {others.length === 0 ? t.timelineNoDevices : online === 0 ? t.timelineAllOffline : t.timelineOnline(online)}
        </span>
      </>
    );
  }

  return (
    <header class={`header${props.onBack ? ' with-back' : ''}`}>
      {props.onBack && (
        <button class="icon-btn" type="button" aria-label={t.back} onClick={props.onBack} style={{ marginRight: '4px' }}>
          <Icon name="back" />
        </button>
      )}
      <button
        class="header-button"
        type="button"
        onClick={() => (member ? nav.showDevice(member.id) : nav.showDevices())}
      >
        <h1 class="header-title t-title-l" style={{ margin: 0 }}>
          {member && (
            <span style={{ color: 'var(--ink-soft)', display: 'inline-flex' }}>
              <Icon name={platformIcon(member.platform)} size={18} />
            </span>
          )}
          <span class="ellipsis">{title}</span>
        </h1>
        <div class="status-line">{status}</div>
      </button>
    </header>
  );
}

// ----------------------------------------------------------- timeline

/** Scrolled up further than this from the newest entry: new ones are counted, not followed. */
const AWAY = 120;

function Timeline(props: { scope: Scope }): JSX.Element {
  const store = useStore();
  const scroller = useRef<HTMLDivElement>(null);
  const items = store.openItems;
  const rows = useMemo(() => timelineRows(items), [items]);
  const [unseen, setUnseen] = useState(0);
  const [away, setAway] = useState(false);
  const last = useRef<{ first?: string; last?: string; height: number; atBottom: boolean; scope: string }>({
    height: 0,
    atBottom: true,
    scope: '',
  });

  // Keeps the view where the reader is: at the bottom it follows new
  // entries; older pages loaded above do not move what is on screen.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const prev = last.current;
    const key = scopeKey(props.scope);
    const first = items[0]?.id;
    const newest = items[items.length - 1];
    if (prev.scope !== key) {
      el.scrollTop = el.scrollHeight;
      setUnseen(0);
    } else if (first !== prev.first && prev.first && items.some((i) => i.id === prev.first)) {
      // Older entries came in above.
      el.scrollTop += el.scrollHeight - prev.height;
    } else if (newest && newest.id !== prev.last) {
      const mine = newest.is_mine || store.isSelf(authorOf(newest.id));
      if (prev.atBottom || mine) el.scrollTop = el.scrollHeight;
      else setUnseen((n) => n + 1);
    } else if (prev.atBottom) {
      el.scrollTop = el.scrollHeight;
    }
    last.current = { first, last: newest?.id, height: el.scrollHeight, atBottom: last.current.atBottom, scope: key };
    if (prev.scope !== key) last.current.atBottom = true;
  });

  // Pictures load after the first layout: at the bottom, stay there.
  useEffect(() => {
    const el = scroller.current;
    const inner = el?.firstElementChild;
    if (!el || !inner || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => {
      if (last.current.atBottom) el.scrollTop = el.scrollHeight;
      last.current.height = el.scrollHeight;
    });
    observer.observe(inner);
    return () => observer.disconnect();
  }, [items.length === 0]);

  const onScroll = (): void => {
    const el = scroller.current!;
    const fromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    const atBottom = fromBottom < AWAY;
    last.current.atBottom = atBottom;
    last.current.height = el.scrollHeight;
    if (atBottom && unseen > 0) setUnseen(0);
    if (away !== fromBottom > el.clientHeight * 1.5) setAway(!away);
    if (el.scrollTop < 300 && store.openHasOlder && !store.loadingOlder) void store.loadOlder();
  };

  const jump = (): void => {
    const el = scroller.current!;
    el.scrollTo({ top: el.scrollHeight, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
    setUnseen(0);
  };

  return (
    <div class="timeline">
      <div class="timeline-scroll" ref={scroller} onScroll={onScroll} tabIndex={-1}>
        {items.length === 0 ? (
          <EmptyConversation scope={props.scope} />
        ) : (
          <div class="timeline-inner" role="feed" aria-busy={store.loadingOlder}>
            {store.loadingOlder && (
              <div class="older">
                <Spinner /> <span style={{ marginLeft: '8px' }}>{t.loadingOlder}</span>
              </div>
            )}
            {rows.map((row) =>
              row.kind === 'day' ? (
                <div class="day" key={row.key}>
                  <span>{formatDay(row.at)}</span>
                </div>
              ) : row.kind === 'grid' ? (
                <PictureGroupEntry key={row.key} items={row.items} showMeta={row.meta} />
              ) : (
                <TimelineEntry key={row.key} item={row.item} showMeta={row.meta} />
              ),
            )}
          </div>
        )}
      </div>
      {(unseen > 0 || away) && (
        <button class="jump" type="button" onClick={jump}>
          <Icon name="arrowDown" size={16} />
          {unseen > 0 ? t.newEntries(unseen) : t.jumpToLatest}
        </button>
      )}
    </div>
  );
}

function EmptyConversation(props: { scope: Scope }): JSX.Element {
  const store = useStore();
  const nav = useContext(NavContext);
  const alone = store.others.length === 0;
  const device = scopeDevice(props.scope);
  const single = props.scope.kind === 'everything' && store.others.length === 1 ? store.others[0].id : null;
  const name = device ?? single;
  return (
    <div class="empty">
      <div class="t-title-m">{alone ? t.emptyAloneTitle : t.conversationEmptyTitle}</div>
      <p>
        {alone
          ? t.emptyAloneBody
          : name
            ? t.conversationEmptyDevice(withoutBidiControls(store.nameOf(name) ?? ''))
            : t.conversationEmptyAll}
      </p>
      {alone && (
        <button class="btn btn-filled" type="button" style={{ marginTop: '12px' }} onClick={nav.addDevice}>
          <Icon name="plus" size={18} />
          {t.addDevice}
        </button>
      )}
    </div>
  );
}

// ----------------------------------------------------------- composer

/**
 * An address for a file the page holds, made once per file and freed when
 * the component using it goes away or is given another file.
 */
function useObjectUrl(file: File | null): string | null {
  const url = useMemo(() => (file ? URL.createObjectURL(file) : null), [file]);
  useEffect(() => () => url !== null && URL.revokeObjectURL(url), [url]);
  return url;
}

/**
 * A file waiting in the send box: its name and Remove. A picture also shows
 * a small preview of itself, and a click on it or its name shows it large.
 * The preview's address lives as long as the chip: removed, sent, another
 * conversation opened or the page left, it is freed.
 */
function StagedChip(props: { file: File; onView: () => void; onRemove: () => void }): JSX.Element {
  const name = withoutBidiControls(props.file.name);
  const thumb = useObjectUrl(showsStagedThumbnail(props.file) ? props.file : null);
  // A type this browser cannot decode (HEIC outside Safari): just the name.
  const [broken, setBroken] = useState(false);
  const viewable = thumb !== null && !broken;
  return (
    <span class="chip">
      {viewable ? (
        <button class="chip-view" type="button" aria-label={`${t.view} ${name}`} title={t.view} onClick={props.onView}>
          <img class="chip-thumb" src={thumb} alt="" decoding="async" onError={() => setBroken(true)} />
          <span class="ellipsis">{name}</span>
        </button>
      ) : (
        <span class="ellipsis">{name}</span>
      )}
      <button class="icon-btn small" type="button" aria-label={`${t.removeAttachment} ${name}`} onClick={props.onRemove}>
        <Icon name="close" size={14} />
      </button>
    </span>
  );
}

/**
 * A staged picture large, to check it is the right one. It has an address
 * of its own, freed when it closes, so the chip may go meanwhile; nothing
 * here acts on the file.
 */
function StagedPictureViewer(props: { file: File; onClose: () => void }): JSX.Element {
  const url = useObjectUrl(props.file);
  const [broken, setBroken] = useState(false);
  return (
    <PictureDialog
      name={withoutBidiControls(props.file.name)}
      url={url}
      broken={broken}
      onBroken={() => setBroken(true)}
      onClose={props.onClose}
    />
  );
}

function Composer(props: {
  scope: Scope;
  /** Files waiting for Send (owned by ConversationView, which also takes dropped files). */
  staged: Staged[];
  setStaged: Dispatch<StateUpdater<Staged[]>>;
  /** Adds files to `staged`, refusing those too large, and puts the cursor in the field. */
  stage: (files: File[]) => void;
  field: RefObject<HTMLTextAreaElement>;
}): JSX.Element {
  const store = useStore();
  const nav = useContext(NavContext);
  const wide = useWide();
  const keyboardNorm = useKeyboardNorm();
  const prefs = usePrefs();
  const [text, setText] = useState('');
  const { staged, setStaged, stage, field } = props;
  const [sending, setSending] = useState(false);
  const [previewing, setPreviewing] = useState<File | null>(null);
  const picker = useRef<HTMLInputElement>(null);
  const target = store.targetFor(props.scope);
  const alone = store.others.length === 0;

  // Once the large picture has closed (and the page behind it can take
  // focus again), the cursor goes back to the field.
  useEffect(() => {
    if (previewing) return () => field.current?.focus();
  }, [previewing]);

  // Grows with its text up to six lines.
  useLayoutEffect(() => {
    const el = field.current;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${el.scrollHeight}px`;
  }, [text]);

  // A new conversation starts with an empty box and the cursor in it.
  useEffect(() => {
    setText('');
    setStaged([]);
    setPreviewing(null);
    if (wide) field.current?.focus();
  }, [scopeKey(props.scope)]);

  const gone = scopeDevice(props.scope);
  if (gone && !target && !alone) {
    return (
      <div class="composer">
        <div class="composer-inner composer-note">
          {t.composerReadOnly(withoutBidiControls(store.nameOf(gone) ?? t.removedDevice))}
        </div>
      </div>
    );
  }

  const hint = !target
    ? t.composerAlone
    : target.kind === 'all'
      ? t.composerHintAll
      : t.composerHintTo(withoutBidiControls(store.nameOf(target.devices[0]) ?? ''));
  const canSend = !sending && target !== null && (text.trim().length > 0 || staged.length > 0);

  const send = async (): Promise<void> => {
    if (!canSend) return;
    const body = text.trim();
    const files = staged;
    setSending(true);
    setText('');
    setStaged([]);
    // What has not gone out goes back into the box, so nothing typed is lost.
    let filesSent = files.length === 0;
    try {
      if (files.length > 0) {
        filesSent = await sendFiles(store, files.map((s) => s.file), props.scope);
        if (!filesSent) throw null;
      }
      if (body) await store.sendText(body, props.scope);
    } catch (e) {
      setText((typed) => (typed ? `${body}\n${typed}` : body));
      if (!filesSent) setStaged((now) => [...files, ...now]);
      if (e) toast(e instanceof BackendError ? errorText(e.code) : t.errGeneric);
    } finally {
      setSending(false);
      field.current?.focus();
    }
  };

  const onKeyDown = (e: KeyboardEvent): void => {
    // Enter sends (on phones the keyboard's return key is a new line), or,
    // with "Press Enter to send" off, Ctrl/⌘+Enter does. The setting is
    // offered only where a hardware keyboard is the norm; elsewhere Enter
    // behaves as by default. See send-key.ts.
    const enterSends = prefs.enterSends || !keyboardNorm;
    if (!sendsOnKey(e, { enterSends, wide, apple: APPLE })) return;
    e.preventDefault();
    void send();
  };

  // Pasted files wait for Send, like picked and dropped ones.
  const onPaste = (e: ClipboardEvent): void => {
    const files = [...(e.clipboardData?.files ?? [])];
    if (files.length === 0 || !target) return;
    e.preventDefault();
    stage(files);
  };

  const preparing = [...store.preparing.values()];
  const prep = preparing.reduce(
    (a, p) => ({
      bytesDone: a.bytesDone + p.bytesDone,
      bytesTotal: a.bytesTotal + p.bytesTotal,
      filesDone: a.filesDone + p.filesDone,
      filesTotal: a.filesTotal + p.filesTotal,
    }),
    { bytesDone: 0, bytesTotal: 0, filesDone: 0, filesTotal: 0 },
  );
  const pct = prep.bytesTotal === 0 ? 0 : Math.round((prep.bytesDone / prep.bytesTotal) * 100);

  return (
    <div class="composer">
      <div class="composer-inner">
        {preparing.length > 0 && (
          <div class="preparing" role="status">
            <div class="bar">
              <i style={{ width: `${pct}%`, background: 'var(--ink-soft)' }} />
            </div>
            <span class="num">
              {prep.filesTotal > 1 ? t.preparingSend(Math.min(prep.filesDone + 1, prep.filesTotal), prep.filesTotal, pct) : t.preparingSendOne(pct)}
            </span>
          </div>
        )}
        <div class="composer-box">
          {staged.length > 0 && (
            <div class="staged">
              {staged.map(({ key, file }) => (
                <StagedChip
                  key={key}
                  file={file}
                  onView={() => setPreviewing(file)}
                  onRemove={() => setStaged((now) => now.filter((s) => s.key !== key))}
                />
              ))}
            </div>
          )}
          <div class="composer-row">
            <button
              class="icon-btn"
              type="button"
              aria-label={t.attachFiles}
              title={t.attachFiles}
              disabled={!target}
              onClick={() => picker.current?.click()}
            >
              <Icon name="plus" size={22} />
            </button>
            <input
              ref={picker}
              type="file"
              multiple
              hidden
              onChange={(e) => {
                const input = e.target as HTMLInputElement;
                const files = [...(input.files ?? [])];
                input.value = '';
                if (files.length > 0) stage(files);
              }}
            />
            <textarea
              ref={field}
              rows={1}
              value={text}
              placeholder={hint}
              aria-label={hint}
              disabled={!target}
              onInput={(e) => setText((e.target as HTMLTextAreaElement).value)}
              onKeyDown={onKeyDown}
              onPaste={onPaste}
            />
            {!target && store.openItems.length > 0 ? (
              <button class="btn btn-filled" type="button" onClick={nav.addDevice}>
                {t.addDevice}
              </button>
            ) : (
              <button class="send-btn" type="button" aria-label={t.send} title={t.send} disabled={!canSend} onClick={() => void send()}>
                <Icon name="arrowUp" size={20} />
              </button>
            )}
          </div>
        </div>
      </div>
      {previewing && <StagedPictureViewer file={previewing} onClose={() => setPreviewing(null)} />}
    </div>
  );
}
