// Sizes, times and file kinds as the app shows them (app/lib/ui/format.dart,
// app/lib/ui/files/file_kind.dart).

import type { FileItem, Platform } from './backend/backend';
import { locale, t } from './i18n';

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB'];

/** 1536 -> "1.5 KB". Binary units, one decimal below 100. */
export function formatBytes(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit++;
  }
  const text = unit === 0 || value >= 100 ? String(Math.round(value)) : value.toFixed(1);
  return `${text} ${UNITS[unit]}`;
}

/** A round limit as people say it: 10 MiB -> "10 MB" (not "10.0 MB"); others as `formatBytes`. */
export function formatLimit(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < UNITS.length - 1) {
    value /= 1024;
    unit++;
  }
  return Number.isInteger(value) ? `${value} ${UNITS[unit]}` : formatBytes(bytes);
}

/** "312 / 842 MB": both numbers in the unit of the total. */
export function formatProgressBytes(received: number, total: number): string {
  let divisor = 1;
  let unit = 0;
  while (total / divisor >= 1024 && unit < UNITS.length - 1) {
    divisor *= 1024;
    unit++;
  }
  const part = (v: number): string => {
    const value = v / divisor;
    return unit === 0 || value >= 100 ? String(Math.round(value)) : value.toFixed(1);
  };
  return `${part(received)} / ${part(total)} ${UNITS[unit]}`;
}

export const formatRate = (bytesPerSecond: number): string => `${formatBytes(bytesPerSecond)}/s`;

/** Remaining time for a transfer, or null when it cannot be estimated. */
export function formatRemaining(remainingBytes: number, bytesPerSecond: number): string | null {
  if (bytesPerSecond <= 0) return null;
  const seconds = Math.ceil(remainingBytes / bytesPerSecond);
  if (seconds < 60) return t.remainingSeconds(seconds);
  if (seconds < 3600) return t.remainingMinutes(Math.ceil(seconds / 60));
  return t.remainingHours(Math.ceil(seconds / 3600));
}

/** Coarse time left on a slow link; unknown or very low rates are "a long time". */
export function formatEta(remainingBytes: number, bytesPerSecond: number): string {
  if (bytesPerSecond < 50 * 1024) return t.etaLong;
  const seconds = remainingBytes / bytesPerSecond;
  if (seconds < 60) return t.etaUnderMinute;
  const minutes = Math.ceil(seconds / 60);
  if (minutes < 10) return t.etaMinutes(minutes);
  if (minutes < 90) return t.etaMinutes(Math.floor((minutes + 4) / 5) * 5);
  const hours = seconds / 3600;
  if (hours > 48) return t.etaLong;
  return t.etaHours(Math.round(hours));
}

export function formatClock(ms: number): string {
  return new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit', hour12: false }).format(ms);
}

function startOfDay(ms: number): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
}

function daysBetween(a: number, b: number): number {
  return Math.round((startOfDay(b) - startOfDay(a)) / 86_400_000);
}

/** "Today", "Yesterday", or a date. */
export function formatDay(ms: number, now = Date.now()): string {
  const diff = daysBetween(ms, now);
  if (diff === 0) return t.today;
  if (diff === 1) return t.yesterday;
  const sameYear = new Date(ms).getFullYear() === new Date(now).getFullYear();
  return new Intl.DateTimeFormat(locale, {
    weekday: 'short',
    month: 'short',
    day: 'numeric',
    year: sameYear ? undefined : 'numeric',
  }).format(ms);
}

/** "March 5, 2027": a date that is not about today. */
export function formatDate(ms: number): string {
  return new Intl.DateTimeFormat(locale, { dateStyle: 'long' }).format(ms);
}

/** The time today, "Yesterday", or the date: as a conversation list shows it. */
export function formatListTime(ms: number, now = Date.now()): string {
  const diff = daysBetween(ms, now);
  if (diff === 0) return formatClock(ms);
  if (diff === 1) return t.yesterday;
  const sameYear = new Date(ms).getFullYear() === new Date(now).getFullYear();
  return new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric', year: sameYear ? undefined : 'numeric' }).format(ms);
}

export function sameDay(a: number, b: number): boolean {
  return startOfDay(a) === startOfDay(b);
}

/** Groups a hex device id in fours so two ids can be compared by eye. */
export function groupedDeviceId(id: string): string {
  return id.match(/.{1,4}/g)?.join(' ') ?? id;
}

export function platformName(p: Platform | null): string {
  switch (p) {
    case 'windows':
      return t.platformWindows;
    case 'macos':
      return t.platformMac;
    case 'linux':
      return t.platformLinux;
    case 'android':
      return t.platformAndroid;
    case 'ios':
      return t.platformIphone;
    case 'cli':
      return t.platformCli;
    case 'web':
      return t.platformWeb;
    default:
      return t.removedDevice;
  }
}

// ------------------------------------------------------------------ files

/** Largest file a browser can transfer without a plan (`AppStore.maxFileBytes`): the shared relay's cap. */
export const WEB_MAX_FILE_BYTES = 100 * 1024 * 1024;

/** Pictures larger than this are never decoded in the page. */
export const MAX_PREVIEW_BYTES = 50 * 1024 * 1024;

/** Splits files into those the web version can send and those over `limit`. */
export function splitByWebLimit<F extends { size: number }>(files: F[], limit: number): { ok: F[]; tooLarge: F[] } {
  return {
    ok: files.filter((f) => f.size <= limit),
    tooLarge: files.filter((f) => f.size > limit),
  };
}

/**
 * Whether a file waiting in the send box shows a small picture of itself.
 * The file is the user's own, not a received one, so the type the browser
 * gives it is enough; it is shown only as an `<img>`, which runs no script.
 */
export function showsStagedThumbnail(file: { type: string; size: number }): boolean {
  return file.type.startsWith('image/') && file.size <= MAX_PREVIEW_BYTES;
}

const BIDI = /[‪-‮⁦-⁩‎‏]/g;

/** Text without the characters that change text direction. */
export function withoutBidiControls(text: string): string {
  return text.replace(BIDI, '');
}

export function displayName(item: FileItem): string {
  return withoutBidiControls(item.name);
}

function extension(name: string): string {
  const dot = name.lastIndexOf('.');
  return dot < 0 ? '' : name.slice(dot + 1).toLowerCase();
}

/**
 * Picture types this page shows itself, and the type it decodes them as.
 * Decided by the file name only, never by the type the sending device
 * claimed. No SVG, no HTML, nothing that can carry script.
 */
const IMAGE_TYPES: Record<string, string> = {
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  png: 'image/png',
  gif: 'image/gif',
  webp: 'image/webp',
  bmp: 'image/bmp',
  avif: 'image/avif',
};

/**
 * Picture types only some browsers decode (today: Safari). They are shown
 * once this browser has decoded a sample (`findPictureTypes` in env.ts);
 * until then, and in every other browser, such a file is a file like any
 * other: an icon and "Save".
 */
const HEIF_TYPES: Record<string, string> = {
  heic: 'image/heic',
  heif: 'image/heif',
};

let heifDecodes = false;

/** Whether this browser shows HEIC and HEIF pictures. */
export function setHeifDecodes(yes: boolean): void {
  heifDecodes = yes;
}

export function imageType(name: string): string | null {
  const ext = extension(name);
  return IMAGE_TYPES[ext] ?? (heifDecodes ? HEIF_TYPES[ext] : undefined) ?? null;
}

/** A picture this device has the bytes for and may decode. */
export function showsAsPicture(item: FileItem): boolean {
  return (
    imageType(item.name) !== null &&
    (item.state === 'done' || item.state === 'local') &&
    item.size <= MAX_PREVIEW_BYTES
  );
}

/**
 * A picture of a batch that is not on this device, and whose place in the
 * batch's grid is held by an empty tile instead of a file card: on its way
 * by itself (queued, arriving), one click away (not downloaded), or gone
 * for good. A picture that waits for the user's answer or failed stays a
 * card, where the question and its buttons are.
 */
export function holdsGridPlace(item: FileItem): boolean {
  if (imageType(item.name) === null || item.size > MAX_PREVIEW_BYTES) return false;
  switch (item.state) {
    case 'queued':
    case 'waiting_peer':
    case 'downloading':
    case 'remote':
    case 'source_unavailable':
      return true;
    default:
      return false;
  }
}

/** Belongs in its batch's grid: a picture that can be shown, or the place of one that cannot yet. */
export function inPictureGrid(item: FileItem): boolean {
  return item.batch_id !== null && (showsAsPicture(item) || holdsGridPlace(item));
}

/**
 * A PDF this device has the bytes for; the browser's own PDF reader can
 * show it in a tab of its own (`pdfUrl` in ui/files.ts). Decided by the
 * file name only.
 */
export function isKeptPdf(item: FileItem): boolean {
  return extension(item.name) === 'pdf' && (item.state === 'done' || item.state === 'local');
}

export type FileKind = 'image' | 'video' | 'audio' | 'pdf' | 'text' | 'archive' | 'sheet' | 'file';

/** Which icon a file gets (by name; the claimed type only for the broad class). */
export function fileKind(name: string, mime: string): FileKind {
  const ext = extension(name);
  if (imageType(name) || ['heic', 'heif', 'tif', 'tiff'].includes(ext)) return 'image';
  if (['mp4', 'mov', 'm4v', '3gp', 'webm', 'mkv', 'avi'].includes(ext) || mime.startsWith('video/')) return 'video';
  if (['mp3', 'm4a', 'aac', 'wav', 'flac', 'ogg', 'opus'].includes(ext) || mime.startsWith('audio/')) return 'audio';
  if (ext === 'pdf') return 'pdf';
  if (['zip', 'rar', '7z', 'gz', 'tgz', 'tar', 'bz2', 'xz'].includes(ext)) return 'archive';
  if (['xls', 'xlsx', 'csv', 'numbers', 'ods'].includes(ext)) return 'sheet';
  if (['txt', 'md', 'rtf', 'doc', 'docx', 'pages', 'odt'].includes(ext) || mime.startsWith('text/')) return 'text';
  return 'file';
}

/**
 * A name safe to hand to the browser as a download name: no folders, no
 * control or direction characters, nothing the file system refuses.
 */
export function safeDownloadName(name: string): string {
  const cleaned = withoutBidiControls(name)
    .replace(/[\u0000-\u001f\u007f]/g, '')
    .replace(/[\\/:*?"<>|]/g, '_')
    .replace(/^[.\s]+/, '')
    .trim();
  return cleaned.slice(0, 200) || 'file';
}
