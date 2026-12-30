// One message of a conversation (app/lib/ui/timeline/entries.dart): who and
// when, the text or file, and under a message sent from here how far it got.
// Everything from other devices (names, file names, text) is rendered as
// text only; the one exception is a web address in a text, which becomes a
// link that opens in a new tab (../links.ts).

import { type ComponentChildren, createContext, type JSX } from 'preact';
import { useContext, useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { BackendError, type DeliveryState, type FileItem, type TextItem, type TimelineItem } from '../backend/backend';
import { authorOf, isFile, otherRecipients, sameScope, withDevice } from '../backend/model';
import {
  displayName,
  fileKind,
  isKeptPdf,
  formatBytes,
  formatLimit,
  formatClock,
  formatDay,
  formatEta,
  formatProgressBytes,
  formatRate,
  formatRemaining,
  sameDay,
  showsAsPicture,
  splitByWebLimit,
  withoutBidiControls,
} from '../format';
import { showsPdf } from '../env';
import { errorText, t } from '../i18n';
import { findLinks } from '../links';
import type { AppStore } from '../state/store';
import { forgetPictures, pdfUrl, pictureUrl, saveFile } from './files';
import { useStore, useWide } from './hooks';
import { fileIcon, Icon, platformIcon, type IconName } from './icons';
import { ask, choose, Dialog, MoreMenu, toast, type MenuAction } from './overlays';
import { routeColor, RouteGlyph } from './RouteGlyph';

/** Opens the picture viewer (provided by the conversation). */
export const ViewerContext = createContext<(item: FileItem) => void>(() => {});

/** Shown until the app's free relay rate is known from a transfer. */
const ASSUMED_RATE = 128 * 1024;

export function report(e: unknown): void {
  toast(e instanceof BackendError ? errorText(e.code) : t.errGeneric);
}

// ---------------------------------------------------------------- row

export function TimelineEntry(props: { item: TimelineItem; showMeta: boolean }): JSX.Element {
  const store = useStore();
  const wide = useWide();
  const { item } = props;
  const mine = item.is_mine || store.isSelf(authorOf(item.id));
  const more = <MoreMenu actions={() => entryActions(store, item)} />;
  let body: JSX.Element;
  if (item.kind === 'text') body = <TextCard item={item} mine={mine} more={more} />;
  else if (showsAsPicture(item)) body = <PictureEntry item={item} mine={mine} more={more} />;
  else body = <FileCard item={item} mine={mine} more={more} />;
  return (
    <article class={`entry${props.showMeta ? ' meta' : ''}`}>
      {props.showMeta ? <Meta item={item} mine={mine} /> : wide ? <div /> : null}
      <div class="entry-body">
        {body}
        {mine && <DeliveryLine items={[item]} />}
      </div>
    </article>
  );
}

/**
 * Pictures sent together (one batch from one device), as a grid of up to
 * nine; "+N" on the last one when there are more. A click on a picture opens
 * it in the viewer. The grid's "…" acts on all of them together.
 *
 * The grid has its full size from the moment the batch is announced:
 * pictures that are not here yet are empty tiles (`holdsGridPlace`), and one
 * line under the grid says how far the batch is (`GridStatus`).
 */
export function PictureGroupEntry(props: { items: FileItem[]; showMeta: boolean }): JSX.Element {
  const store = useStore();
  const wide = useWide();
  const { items } = props;
  const first = items[0];
  const mine = first.is_mine || store.isSelf(authorOf(first.id));
  return (
    <article class={`entry${props.showMeta ? ' meta' : ''}`}>
      {props.showMeta ? <Meta item={first} mine={mine} /> : wide ? <div /> : null}
      <div class="entry-body">
        <div class="picture-row">
          <div style={{ flex: 1, minWidth: 0 }}>
            <PictureGrid items={items} />
            <GridStatus items={items} />
          </div>
          <MoreMenu actions={() => pictureGroupActions(store, items)} />
        </div>
        {mine && <DeliveryLine items={items} />}
      </div>
    </article>
  );
}

/** The device's icon and name ("This device" for what was sent from here), and the time. */
function Meta(props: { item: TimelineItem; mine: boolean }): JSX.Element {
  const store = useStore();
  const author = authorOf(props.item.id);
  const member = store.member(author);
  const name = props.mine
    ? t.thisDevice
    : withoutBidiControls(member?.name ?? (props.item.author_name || t.removedDevice));
  return (
    <div class="entry-meta">
      <div class={`who t-label-m${props.mine ? ' mine' : ''}`}>
        {member && <Icon name={platformIcon(member.platform)} size={14} />}
        <span class="ellipsis">{name}</span>
      </div>
      <time class="when num" dateTime={new Date(props.item.timestamp_ms).toISOString()}>
        {formatClock(props.item.timestamp_ms)}
      </time>
    </div>
  );
}

// --------------------------------------------------------------- text

/** Past this many lines a text is folded to eight, with "Show all". */
const FOLD_ABOVE_LINES = 12;

/** `text` with its web addresses as links; the rest stays plain text. */
function linked(text: string): (string | JSX.Element)[] {
  const parts: (string | JSX.Element)[] = [];
  let at = 0;
  for (const link of findLinks(text)) {
    if (link.start > at) parts.push(text.slice(at, link.start));
    parts.push(
      <a href={link.url} target="_blank" rel="noopener noreferrer">
        {text.slice(link.start, link.end)}
      </a>,
    );
    at = link.end;
  }
  if (at < text.length) parts.push(text.slice(at));
  return parts;
}

function TextCard(props: { item: TextItem; mine: boolean; more: JSX.Element }): JSX.Element {
  const ref = useRef<HTMLDivElement>(null);
  const [long, setLong] = useState(false);
  const [open, setOpen] = useState(false);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const measure = (): void => {
      // Not laid out (a page or panel out of sight): measured once it is.
      if (el.clientWidth === 0) return;
      const lineHeight = parseFloat(getComputedStyle(el).lineHeight) || 22;
      // Measured unfolded: is it more than the limit?
      el.classList.remove('folded');
      const isLong = el.scrollHeight > lineHeight * FOLD_ABOVE_LINES + 14;
      if (isLong && !open) el.classList.add('folded');
      setLong(isLong);
    };
    measure();
    // The line count follows the width: measure again when it changes (a
    // text measured in a narrow or hidden layout is not long once wide).
    if (typeof ResizeObserver === 'undefined') return;
    let width = el.clientWidth;
    const observer = new ResizeObserver(() => {
      if (el.clientWidth === width) return;
      width = el.clientWidth;
      measure();
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [props.item.text, open]);
  return (
    <div class={`card text-card${props.mine ? ' mine' : ''}`}>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div ref={ref} class={`text-body${long && !open ? ' folded' : ''}`}>
          {linked(props.item.text)}
        </div>
        {long && (
          <button class="btn btn-text btn-compact fold-toggle" type="button" onClick={() => setOpen(!open)}>
            {open ? t.showLess : t.showAll}
          </button>
        )}
      </div>
      {props.more}
    </div>
  );
}

// --------------------------------------------------------------- file

function FileCard(props: { item: FileItem; mine: boolean; more?: JSX.Element }): JSX.Element {
  const { item } = props;
  const store = useStore();
  const asking = item.state === 'need_relay_confirm';
  const broken = item.state === 'source_unavailable' || item.state === 'failed';
  // A PDF this device holds: its name is a link that opens it in the
  // browser's own PDF reader, in a new tab. A real link, so the browser
  // treats it as the user's click (no pop-up blocking).
  const opens = isKeptPdf(item) && showsPdf();
  const [pdf, setPdf] = useState<string | null>(null);
  useEffect(() => {
    setPdf(null);
    if (!opens) return;
    let live = true;
    pdfUrl(store, item).then(
      (u) => live && setPdf(u),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [item.id, item.state, opens]);
  return (
    <div class={`card file-card${props.mine ? ' mine' : ''}${asking ? ' asking' : ''}`}>
      <div class="file-icon" style={broken ? { color: 'var(--ink-faint)' } : undefined}>
        <Icon name={fileIcon(fileKind(item.name, item.mime))} />
      </div>
      <div class="file-main">
        {pdf ? (
          <a class="file-name" href={pdf} target="_blank" rel="noopener noreferrer">
            {displayName(item)}
          </a>
        ) : (
          <div class={`file-name${broken ? ' broken' : ''}`}>{displayName(item)}</div>
        )}
        <FileStatus item={item} />
        <SendProgress item={item} />
      </div>
      {props.more}
    </div>
  );
}

function Bar(props: { progress: number; color: string; paused?: boolean }): JSX.Element {
  const pct = Math.round(Math.max(0, Math.min(1, props.progress)) * 100);
  return (
    <div
      class={`bar${props.paused ? ' paused' : ''}`}
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={pct}
    >
      <i style={{ width: `${pct}%`, background: props.color }} />
    </div>
  );
}

/** Everything below the file name: one line of state, a bar, the actions that state allows. */
function FileStatus(props: { item: FileItem }): JSX.Element {
  const store = useStore();
  const { item } = props;
  const size = formatBytes(item.size);
  const author = authorOf(item.id);
  const authorName = withoutBidiControls(store.member(author)?.name ?? (item.author_name || t.removedDevice));
  const progress = item.size === 0 ? 1 : item.bytes_done / item.size;
  const act = (run: () => Promise<void>) => () => void run().catch(report);
  const cancel = (
    <button class="btn btn-text btn-compact" type="button" onClick={act(() => store.cancel(item.id))}>
      {t.cancel}
    </button>
  );
  const sendNow = (
    <button class="btn btn-slow btn-compact" type="button" onClick={act(() => store.confirmRelay(item.id, true))}>
      {t.useRelay}
    </button>
  );
  const limit = store.maxFileBytes;
  const tooLarge = item.size > limit;

  switch (item.state) {
    case 'remote': {
      if (tooLarge) {
        return (
          <div class="file-status">
            <div>{size}</div>
            <div style={{ marginTop: '2px' }}>{t.fileTooLargeForWeb(formatLimit(limit))}</div>
          </div>
        );
      }
      const partial = item.bytes_done > 0;
      return (
        <div class="file-status">
          <div class="num">{partial ? t.filePartial(formatProgressBytes(item.bytes_done, item.size)) : size}</div>
          <div class="file-actions">
            <button class="btn btn-outlined btn-compact" type="button" onClick={act(() => store.download(item.id))}>
              <Icon name="arrowDown" size={16} />
              {partial ? t.resume : t.download}
            </button>
          </div>
        </div>
      );
    }
    case 'queued':
    case 'waiting_peer':
      return (
        <div class="file-status">
          <div class="bar-row">
            <Bar progress={progress} color="var(--offline)" />
          </div>
          <div class="row" style={{ marginTop: '6px' }}>
            <RouteGlyph state="offline" width={24} />
            <span>{t.fileWaitingFor(authorName)}</span>
          </div>
          <div class="file-actions">{cancel}</div>
        </div>
      );
    case 'downloading': {
      const rate = store.rateOf(item.id);
      const left = item.size - item.bytes_done;
      // Every transfer of the web version is on the slow link; it says so
      // (and what is faster) only when the wait is long enough to matter.
      const slow = (item.path === 'relay' || item.path === 'bluetooth') && (rate <= 0 || left / rate >= 60);
      const remaining = formatRemaining(left, rate);
      return (
        <div class="file-status">
          <div class="bar-row">
            <Bar progress={progress} color={routeColor(item.path)} />
            <button class="icon-btn small" type="button" aria-label={t.cancel} onClick={act(() => store.cancel(item.id))}>
              <Icon name="close" size={16} />
            </button>
          </div>
          <div class="meta-wrap">
            <span class="strong num">{formatProgressBytes(item.bytes_done, item.size)}</span>
            {rate > 0 && <span class="num">{formatRate(rate)}</span>}
            {remaining && !slow && <span class="num">{remaining}</span>}
          </div>
          {slow && <div style={{ marginTop: '4px' }}>{rate > 0 ? t.fileSlowEta(formatEta(left, rate)) : t.fileSlowLong}</div>}
        </div>
      );
    }
    case 'need_relay_confirm': {
      const rate = store.lastSlowRate || ASSUMED_RATE;
      return (
        <div class="file-status">
          {item.bytes_done > 0 && (
            <div class="bar-row">
              <Bar progress={progress} color="var(--relay)" paused />
            </div>
          )}
          <div class="row top" style={{ marginTop: '4px' }}>
            <span style={{ paddingTop: '3px' }}>
              <RouteGlyph state="relay" width={24} />
            </span>
            <span class="strong">{t.fileSlowQuestion(formatEta(item.size - item.bytes_done, rate))}</span>
          </div>
          <div class="file-actions">
            {sendNow}
            {cancel}
          </div>
        </div>
      );
    }
    case 'waiting_direct':
      // A browser only ever reaches other devices through the server, so
      // nothing faster comes: say plainly what will happen.
      return (
        <div class="file-status">
          <div class="bar-row">
            <Bar progress={progress} color="var(--relay)" paused />
          </div>
          <div class="row top" style={{ marginTop: '6px' }}>
            <span style={{ paddingTop: '3px' }}>
              <RouteGlyph state="relay" width={24} />
            </span>
            <span>{tooLarge ? t.fileTooLargeForWeb(formatLimit(limit)) : t.fileWaitingConfirm}</span>
          </div>
          <div class="file-actions">
            {!tooLarge && sendNow}
            {cancel}
          </div>
        </div>
      );
    case 'done':
      return (
        <div class="file-status">
          <div class="row">
            <Icon name="check" size={14} class="ok" />
            <span>{t.fileSaved(size)}</span>
          </div>
          {!item.is_mine && (
            <div class="file-actions">
              <button
                class="btn btn-outlined btn-compact"
                type="button"
                onClick={() => void saveFile(store, item).catch(() => toast(t.fileSaveFailed))}
              >
                <Icon name="save" size={16} />
                {t.fileSave}
              </button>
            </div>
          )}
        </div>
      );
    case 'local':
      return <div class="file-status">{t.fileSentFromHere(size)}</div>;
    case 'source_unavailable':
      return (
        <div class="file-status">
          <div class="row top">
            <span style={{ paddingTop: '1px', color: 'var(--danger)' }}>
              <Icon name="linkOff" size={14} />
            </span>
            <span>{item.error_code === 'not_member' ? t.fileSourcesLeft(authorName) : t.fileSourceGone(authorName)}</span>
          </div>
        </div>
      );
    case 'failed':
      return (
        <div class="file-status">
          <div class="danger">{fileFailureText(item.error_code)}</div>
          {item.error_code !== 'too_large' && (
            <div class="file-actions">
              <button class="btn btn-outlined btn-compact" type="button" onClick={act(() => store.download(item.id))}>
                {t.retry}
              </button>
            </div>
          )}
        </div>
      );
  }
}

function fileFailureText(code: string | null): string {
  switch (code) {
    case 'insufficient_space':
      return t.errInsufficientSpace;
    case 'too_large':
      return t.errTooLarge;
    case 'hash_mismatch':
      return t.fileHashMismatch;
    default:
      return t.fileFailed;
  }
}

/** The sender's side: another device downloading this file from this one, a bar per device. */
function SendProgress(props: { item: FileItem }): JSX.Element | null {
  const store = useStore();
  const sending = store.uploadsOf(props.item.id);
  if (sending.length === 0) return null;
  return (
    <div class="file-status">
      {sending.map((u) => (
        <div key={u.upload_id} style={{ marginTop: '8px' }}>
          <Bar progress={u.total === 0 ? 1 : u.bytes_sent / u.total} color={routeColor(u.path)} />
          <div class="meta-wrap" style={{ marginTop: '4px' }}>
            <span class="strong">{t.fileSendingTo(withoutBidiControls(store.nameOf(u.peer) ?? t.removedDevice))}</span>
            <span class="num">{formatProgressBytes(u.bytes_sent, u.total)}</span>
          </div>
        </div>
      ))}
    </div>
  );
}

// ------------------------------------------------------------ picture

/**
 * A picture shown as itself (within 260 × 320); a tap opens the viewer. One
 * that turns out not to decode becomes a file card.
 */
function PictureEntry(props: { item: FileItem; mine: boolean; more: JSX.Element }): JSX.Element {
  const open = useContext(ViewerContext);
  const picture = usePicture(props.item);
  if (picture.broken) return <FileCard item={props.item} mine={props.mine} more={props.more} />;
  return (
    <div class="picture-row">
      <div style={{ flex: 1, minWidth: 0 }}>
        <button class="picture" type="button" aria-label={displayName(props.item)} onClick={() => open(props.item)}>
          {picture.url ? (
            <img src={picture.url} alt={displayName(props.item)} onError={picture.fail} draggable={false} />
          ) : (
            <div class="placeholder" />
          )}
          <PictureSendBar item={props.item} />
        </button>
      </div>
      {props.more}
    </div>
  );
}

/** The address of a picture this device holds (null until it is read), and whether it cannot be shown. */
function usePicture(item: FileItem): { url: string | null; broken: boolean; fail: () => void } {
  const store = useStore();
  const [url, setUrl] = useState<string | null>(null);
  const [broken, setBroken] = useState(false);
  useEffect(() => {
    let live = true;
    setUrl(null);
    setBroken(false);
    pictureUrl(store, item).then(
      (u) => live && setUrl(u),
      () => live && setBroken(true),
    );
    return () => {
      live = false;
    };
  }, [item.id, item.state]);
  return { url, broken, fail: () => setBroken(true) };
}

/** A thin bar along the bottom of a picture while another device downloads it from this one. */
function PictureSendBar(props: { item: FileItem }): JSX.Element | null {
  const store = useStore();
  const sending = store.uploadsOf(props.item.id);
  const slowest = sending.reduce<(typeof sending)[number] | null>(
    (a, b) => (!a || b.bytes_sent / Math.max(1, b.total) < a.bytes_sent / Math.max(1, a.total) ? b : a),
    null,
  );
  if (!slowest) return null;
  return <Bar progress={slowest.bytes_sent / Math.max(1, slowest.total)} color={routeColor(slowest.path)} />;
}

/** A grid shows this many pictures; the last tile says how many more there are. */
const MAX_TILES = 9;

/** Up to nine pictures in a grid of two or three columns. */
function PictureGrid(props: { items: FileItem[] }): JSX.Element {
  const shown = props.items.slice(0, MAX_TILES);
  const hidden = props.items.length - shown.length;
  const columns = shown.length === 2 || shown.length === 4 ? 2 : 3;
  return (
    <div class={`picture-grid cols-${columns}`}>
      {shown.map((item, i) => {
        const more = i === shown.length - 1 ? hidden : 0;
        return showsAsPicture(item) ? (
          <PictureTile key={item.id} item={item} more={more} />
        ) : (
          <EmptyTile key={item.id} item={item} more={more} />
        );
      })}
    </div>
  );
}

/** A picture of a grid, cropped to a square. One that does not decode keeps its place, empty. */
function PictureTile(props: { item: FileItem; more: number }): JSX.Element {
  const open = useContext(ViewerContext);
  const picture = usePicture(props.item);
  const name = displayName(props.item);
  return (
    <button class="tile" type="button" aria-label={name} onClick={() => open(props.item)}>
      {picture.broken ? (
        <Icon name="image" size={22} />
      ) : (
        picture.url && <img src={picture.url} alt={name} onError={picture.fail} draggable={false} />
      )}
      <PictureSendBar item={props.item} />
      {props.more > 0 && <span class="tile-more">+{props.more}</span>}
    </button>
  );
}

/**
 * The place in a grid of a picture that is not on this device: a thin bar
 * while its bytes arrive, an arrow when it is not downloaded (a click
 * downloads this one), a broken link when it can no longer be had.
 */
function EmptyTile(props: { item: FileItem; more: number }): JSX.Element {
  const store = useStore();
  const { item } = props;
  const name = displayName(item);
  const count = props.more > 0 && <span class="tile-more">+{props.more}</span>;
  if (item.state === 'remote') {
    return (
      <button
        class="tile empty remote"
        type="button"
        aria-label={`${t.download}: ${name}`}
        title={t.download}
        onClick={() => void store.download(item.id).catch(report)}
      >
        {!count && <Icon name="arrowDown" size={22} />}
        {count}
      </button>
    );
  }
  return (
    <div class="tile empty" role="img" aria-label={name}>
      {!count && <Icon name={item.state === 'source_unavailable' ? 'linkOff' : 'image'} size={22} />}
      {!count && item.state === 'downloading' && (
        <Bar progress={item.size === 0 ? 1 : item.bytes_done / item.size} color={routeColor(item.path)} />
      )}
      {count}
    </div>
  );
}

/**
 * Under a grid with pictures that are not here: how many have arrived (with
 * "Cancel" for the rest), how many are not downloaded (with "Download"), how
 * many can no longer be had. Each button acts on all the pictures its line
 * counts. Nothing when every picture is here.
 */
function GridStatus(props: { items: FileItem[] }): JSX.Element | null {
  const store = useStore();
  const { items } = props;
  const moving = items.filter((f) => f.state === 'queued' || f.state === 'waiting_peer' || f.state === 'downloading');
  const remote = items.filter((f) => f.state === 'remote');
  const gone = items.filter((f) => f.state === 'source_unavailable').length;
  if (moving.length === 0 && remote.length === 0 && gone === 0) return null;
  const all = (files: FileItem[], run: (id: FileItem['id']) => Promise<void>) => () => {
    for (const f of files) void run(f.id).catch(report);
  };
  const arriving = moving.filter((f) => f.state === 'downloading');
  // Bytes of the pictures that were to come by themselves: those here and
  // those on their way.
  const here = items.filter((f) => f.state === 'done' && !f.is_mine);
  const total = [...here, ...moving].reduce((sum, f) => sum + f.size, 0);
  const got = here.reduce((sum, f) => sum + f.size, 0) + moving.reduce((sum, f) => sum + f.bytes_done, 0);
  const first = items[0];
  const author = withoutBidiControls(
    store.member(authorOf(first.id))?.name ?? (first.author_name || t.removedDevice),
  );
  return (
    <div class="file-status grid-status">
      {moving.length > 0 && (
        <>
          <Bar
            progress={total === 0 ? 0 : got / total}
            color={arriving.length > 0 ? routeColor(arriving[0].path) : 'var(--offline)'}
          />
          <div class="line">
            {/* Nothing arriving: every source is away. */}
            <span class="num">
              {arriving.length > 0
                ? t.picturesReceived(items.filter(showsAsPicture).length, items.length)
                : t.fileWaitingFor(author)}
            </span>
            <button class="btn btn-text btn-compact" type="button" onClick={all(moving, (id) => store.cancel(id))}>
              {t.cancel}
            </button>
          </div>
        </>
      )}
      {remote.length > 0 && (
        <div class="line">
          <span class="num">{t.picturesNotDownloaded(remote.length)}</span>
          <button class="btn btn-outlined btn-compact" type="button" onClick={all(remote, (id) => store.download(id))}>
            <Icon name="arrowDown" size={16} />
            {t.download}
          </button>
        </div>
      )}
      {gone > 0 && (
        <div class="line">
          <span class="num">{t.picturesGone(gone)}</span>
        </div>
      )}
    </div>
  );
}

/** A timeline picture on its own over the page; Save and Close. */
export function PictureViewer(props: { item: FileItem; onClose: () => void }): JSX.Element {
  const store = useStore();
  const [url, setUrl] = useState<string | null>(null);
  const [broken, setBroken] = useState(false);
  useEffect(() => {
    pictureUrl(store, props.item).then(setUrl, () => setBroken(true));
  }, []);
  const received = !props.item.is_mine && props.item.state === 'done';
  return (
    <PictureDialog name={displayName(props.item)} url={url} broken={broken} onBroken={() => setBroken(true)} onClose={props.onClose}>
      {received && (
        <button
          class="icon-btn"
          type="button"
          aria-label={t.fileSave}
          title={t.fileSave}
          onClick={() => void saveFile(store, props.item).catch(() => toast(t.fileSaveFailed))}
        >
          <Icon name="save" />
        </button>
      )}
    </PictureDialog>
  );
}

/**
 * A picture fitted to the window over the page: its name, the buttons given
 * as children, and Close (also Esc, or a click beside the picture).
 */
export function PictureDialog(props: {
  /** Already without direction controls. */
  name: string;
  /** Null while the picture is being fetched. */
  url: string | null;
  broken: boolean;
  onBroken: () => void;
  onClose: () => void;
  children?: ComponentChildren;
}): JSX.Element {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = ref.current!;
    d.showModal();
    const cancel = (e: Event): void => {
      e.preventDefault();
      props.onClose();
    };
    d.addEventListener('cancel', cancel);
    return () => d.removeEventListener('cancel', cancel);
  }, []);
  return (
    <dialog ref={ref} class="viewer" aria-label={props.name}>
      <div class="bar-top">
        <span class="name ellipsis t-title-s">{props.name}</span>
        {props.children}
        <button class="icon-btn" type="button" aria-label={t.close} title={t.close} onClick={props.onClose}>
          <Icon name="close" />
        </button>
      </div>
      <div class="stage" onClick={(e) => e.target === e.currentTarget && props.onClose()}>
        {props.broken ? <p>{t.imageUnreadable}</p> : props.url && <img src={props.url} alt={props.name} onError={props.onBroken} />}
      </div>
    </dialog>
  );
}

// ------------------------------------------------------------ actions

/** This device holds the whole file (received, or sent from here). */
const isKept = (item: FileItem): boolean => item.state === 'done' || item.state === 'local';

/** "Forward" for a message, or the pictures of a grid; none when a file is not all here or no device is left. */
function forwardAction(store: AppStore, items: TimelineItem[], label: string): MenuAction[] {
  if (!items.filter(isFile).every(isKept) || store.forwardTargets(items).length === 0) return [];
  return [{ id: 'forward', label, icon: 'forward', run: () => void forward(store, items).catch(report) }];
}

/** Asks which device, then sends the content there as new messages. */
async function forward(store: AppStore, items: TimelineItem[]): Promise<void> {
  const limit = store.maxFileBytes;
  const { tooLarge } = splitByWebLimit(items.filter(isFile), limit);
  if (tooLarge.length > 0) {
    const names = tooLarge.map((f) => `${displayName(f)} (${formatBytes(f.size)})`).join(', ');
    toast(t.sendTooLargeForWeb(formatLimit(limit), names));
    return;
  }
  const targets = store.forwardTargets(items);
  if (targets.length === 0) return;
  let to = targets;
  if (targets.length === 1) {
    if (!(await ask({ title: t.forwardConfirm(withoutBidiControls(targets[0].name)), confirm: t.send }))) return;
  } else {
    // The conversation list's rows, as far as they are on offer.
    const rows = store.conversations.flatMap(({ scope }) => {
      if (scope.kind === 'all') return [{ to: targets, label: t.allDevices, icon: 'devices' as const }];
      const m = targets.find((x) => sameScope(scope, withDevice(x.id)));
      return m ? [{ to: [m], label: withoutBidiControls(m.name), icon: platformIcon(m.platform) }] : [];
    });
    const picked = await choose({
      title: t.forwardChoose,
      choices: rows.map(({ label, icon }) => ({ label, icon })),
    });
    if (picked === null) return;
    to = rows[picked].to;
  }
  await store.forward(
    items,
    to.map((m) => m.id),
  );
  toast(t.deliverySent, undefined, 1400);
}

/** What a message offers besides what stays on the message itself. */
export function entryActions(store: AppStore, item: TimelineItem): MenuAction[] {
  const out: MenuAction[] = [];
  if (item.kind === 'text') {
    out.push({
      id: 'copy',
      label: t.copy,
      icon: 'copy',
      run: () => {
        navigator.clipboard.writeText(item.text).then(
          () => toast(t.copied, undefined, 1400),
          () => toast(t.errGeneric),
        );
      },
    });
  } else if (item.state === 'done' && !item.is_mine) {
    out.push({
      id: 'save',
      label: t.fileSave,
      icon: 'save',
      run: () => void saveFile(store, item).catch(() => toast(t.fileSaveFailed)),
    });
  }
  out.push(
    ...forwardAction(store, [item], t.forward),
    {
      id: 'delete',
      label: t.delete,
      icon: 'trash',
      destructive: true,
      run: async () => {
        const ok = await ask({
          title: t.deleteHereTitle,
          body: t.deleteHereBody,
          confirm: t.delete,
          destructive: true,
        });
        if (!ok) return;
        forgetPictures(item.id);
        store.delete(item.id).catch(report);
      },
    },
    {
      id: 'deleteEverywhere',
      label: t.deleteEverywhere,
      icon: 'trashAll',
      destructive: true,
      run: async () => {
        const ok = await ask({
          title: t.deleteEverywhereTitle,
          body: t.deleteEverywhereBody,
          confirm: t.delete,
          destructive: true,
        });
        if (!ok) return;
        forgetPictures(item.id);
        store.deleteEverywhere(item.id).catch(report);
      },
    },
  );
  return out;
}

/** What a grid's "…" offers: Forward and both deletes, for all its pictures at once. */
export function pictureGroupActions(store: AppStore, items: FileItem[]): MenuAction[] {
  const each = (run: (id: FileItem['id']) => Promise<void>): void => {
    for (const item of items) {
      forgetPictures(item.id);
      run(item.id).catch(report);
    }
  };
  return [
    ...forwardAction(store, items, t.picturesForward(items.length)),
    {
      id: 'deleteAll',
      label: t.picturesDelete(items.length),
      icon: 'trash',
      destructive: true,
      run: async () => {
        const ok = await ask({
          title: t.picturesDeleteTitle(items.length),
          body: t.picturesDeleteBody,
          confirm: t.delete,
          destructive: true,
        });
        if (ok) each((id) => store.delete(id));
      },
    },
    {
      id: 'deleteAllEverywhere',
      label: t.picturesDeleteEverywhere(items.length),
      icon: 'trashAll',
      destructive: true,
      run: async () => {
        const ok = await ask({
          title: t.picturesDeleteEverywhereTitle(items.length),
          body: t.picturesDeleteEverywhereBody,
          confirm: t.delete,
          destructive: true,
        });
        if (ok) each((id) => store.deleteEverywhere(id));
      },
    },
  ];
}

// ----------------------------------------------------------- delivery

/** Least first: for pictures sent together a device counts as far as the least of them got. */
const DELIVERY_RANK: Record<DeliveryState, number> = {
  expired: 0,
  refused: 0,
  waiting: 1,
  sent: 2,
  delivered: 3,
  cancelled: 4,
};

/**
 * How far a message sent from here got, per device (cancelled ones left
 * out). `items` is the message, or the pictures sent together with it.
 */
export function deliveryStates(items: TimelineItem[]): Map<string, DeliveryState> {
  const states = new Map<string, DeliveryState>();
  for (const item of items) {
    for (const d of item.deliveries) {
      const seen = states.get(d.device);
      if (seen === undefined || DELIVERY_RANK[d.state] < DELIVERY_RANK[seen]) states.set(d.device, d.state);
    }
  }
  for (const [device, state] of states) if (state === 'cancelled') states.delete(device);
  return states;
}

function deliveryWord(s: DeliveryState): string {
  switch (s) {
    case 'waiting':
      return t.deliveryWaiting;
    case 'sent':
      return t.deliverySent;
    case 'delivered':
      return t.deliveryDelivered;
    case 'expired':
      return t.deliveryExpired;
    case 'refused':
      return t.deliveryRefused;
    case 'cancelled':
      return t.deliveryCancelled;
  }
}

function deliveryIcon(s: DeliveryState): { icon: IconName; color: string } {
  switch (s) {
    case 'waiting':
      return { icon: 'clock', color: 'var(--ink-faint)' };
    case 'sent':
      return { icon: 'check', color: 'var(--ink-faint)' };
    case 'delivered':
      return { icon: 'checks', color: 'var(--direct)' };
    case 'expired':
    case 'refused':
      return { icon: 'alert', color: 'var(--danger)' };
    case 'cancelled':
      return { icon: 'block', color: 'var(--ink-faint)' };
  }
}

const reached = (s: DeliveryState): boolean => s === 'delivered';
const failed = (s: DeliveryState): boolean => s === 'expired' || s === 'refused';

/** To one device: one word. To several: "Delivered 2/3", and a click shows each device. */
function DeliveryLine(props: { items: TimelineItem[] }): JSX.Element | null {
  const [details, setDetails] = useState(false);
  const states = deliveryStates(props.items);
  if (states.size === 0) return null;
  let text: string;
  let look: { icon: IconName; color: string };
  if (states.size === 1) {
    const s = [...states.values()][0];
    text = deliveryWord(s);
    look = deliveryIcon(s);
  } else {
    const values = [...states.values()];
    const ok = values.filter(reached).length;
    const bad = values.filter(failed).length;
    text = [t.deliveryCount(ok, states.size), ...(bad > 0 ? [t.deliveryCountFailed(bad)] : [])].join(' · ');
    look =
      bad > 0
        ? { icon: 'alert', color: 'var(--danger)' }
        : ok === states.size
          ? { icon: 'checks', color: 'var(--direct)' }
          : { icon: 'check', color: 'var(--ink-faint)' };
  }
  const inner = (
    <>
      <span style={{ color: look.color, display: 'inline-flex' }}>
        <Icon name={look.icon} size={14} />
      </span>
      <span>{text}</span>
    </>
  );
  return (
    <div class="delivery">
      {states.size === 1 ? (
        <span>{inner}</span>
      ) : (
        <button class="delivery-open" type="button" aria-haspopup="dialog" onClick={() => setDetails(true)}>
          {inner}
          <Icon name="chevron" size={14} />
        </button>
      )}
      {details && <DeliveryDetails items={props.items} onClose={() => setDetails(false)} />}
    </div>
  );
}

function DeliveryDetails(props: { items: TimelineItem[]; onClose: () => void }): JSX.Element {
  const store = useStore();
  const { items } = props;
  const states = deliveryStates(items);
  // For pictures sent together: when the last of them got there.
  const when = new Map<string, number>();
  for (const item of items) {
    for (const d of item.deliveries) when.set(d.device, Math.max(when.get(d.device) ?? 0, d.updated_ms));
  }
  // Bytes on their way are shown for a single file only.
  const uploading = new Map(items.length === 1 ? store.uploadsOf(items[0].id).map((u) => [u.peer, u]) : []);
  const now = Date.now();
  const rows = otherRecipients(items[0]).filter((r) => states.has(r.device));
  return (
    <Dialog
      title={t.deliveryDetailsTitle}
      onClose={props.onClose}
      actions={
        <button class="btn btn-filled" type="button" onClick={props.onClose}>
          {t.close}
        </button>
      }
    >
      <ul style={{ listStyle: 'none', margin: 0, padding: 0 }}>
        {rows.map((r) => {
          const s = states.get(r.device)!;
          const look = deliveryIcon(s);
          const at = when.get(r.device);
          const u = uploading.get(r.device);
          const stamp =
            reached(s) && at ? (sameDay(at, now) ? formatClock(at) : `${formatDay(at, now)} ${formatClock(at)}`) : null;
          return (
            <li key={r.device} style={{ display: 'flex', gap: '10px', padding: '8px 0' }}>
              <span style={{ color: 'var(--ink-soft)', paddingTop: '1px' }}>
                <Icon name={platformIcon(store.member(r.device)?.platform ?? r.platform)} size={18} />
              </span>
              <div style={{ minWidth: 0 }}>
                <div style={{ overflowWrap: 'anywhere' }}>{withoutBidiControls(r.name || t.removedDevice)}</div>
                <div class="t-body-s num" style={{ display: 'flex', alignItems: 'center', gap: '4px', marginTop: '2px' }}>
                  <span style={{ color: look.color, display: 'inline-flex' }}>
                    <Icon name={look.icon} size={14} />
                  </span>
                  {u ? formatProgressBytes(u.bytes_sent, u.total) : [deliveryWord(s), stamp].filter(Boolean).join(' · ')}
                </div>
              </div>
            </li>
          );
        })}
      </ul>
    </Dialog>
  );
}
