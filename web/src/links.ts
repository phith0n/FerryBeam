// Web addresses in a message's text, found the way the app finds them
// (app/lib/ui/timeline/links.dart): what starts with `http://`, `https://`
// or `www.`, without the punctuation after it.

/** A web address in a text: the part it takes, `[start, end)`, and what a click opens. */
export interface TextLink {
  start: number;
  end: number;
  url: string;
}

// Up to the first space, quote, angle bracket or character outside ASCII
// (an address is usually followed directly by text in languages written
// without spaces).
const CANDIDATE = /(?:https?:\/\/|www\.)[^\x00-\x20\x7f-￿<>"`]+/gi;
// Right after one of these a candidate is part of a longer word or of
// another kind of address (`ftp://www.…`, `name@www.…`).
const JOINED = /[A-Za-z0-9/@._-]/;
// Punctuation that ends the sentence an address is in, not the address.
const TRAILING = ".,;:!?'*~";
const CLOSERS: Record<string, string> = { ')': '(', ']': '[', '}': '{' };

function count(text: string, char: string, start: number, end: number): number {
  let n = 0;
  for (let i = start; i < end; i++) if (text[i] === char) n++;
  return n;
}

/** An absolute `http` or `https` address with a host and no user name. */
export function isWebUrl(url: string): boolean {
  // `new URL` reads "http:///x" as the host "x"; the app does not.
  if (!/^https?:\/\/[^/]/i.test(url)) return false;
  try {
    const parsed = new URL(url);
    return (
      (parsed.protocol === 'http:' || parsed.protocol === 'https:') &&
      parsed.hostname !== '' &&
      parsed.username === '' &&
      parsed.password === ''
    );
  } catch {
    return false;
  }
}

/** The web addresses in `text`, in order. A closing bracket stays only when the address opened it. */
export function findLinks(text: string): TextLink[] {
  const links: TextLink[] = [];
  for (const match of text.matchAll(CANDIDATE)) {
    const start = match.index;
    if (start > 0 && JOINED.test(text[start - 1]!)) continue;
    let end = start + match[0].length;
    while (end > start) {
      const last = text[end - 1]!;
      const opener = CLOSERS[last];
      const extra =
        TRAILING.includes(last) ||
        (opener !== undefined && count(text, last, start, end) > count(text, opener, start, end));
      if (!extra) break;
      end--;
    }
    const shown = text.slice(start, end);
    const url = shown.toLowerCase().startsWith('www.') ? `https://${shown}` : shown;
    if (isWebUrl(url)) links.push({ start, end, url });
  }
  return links;
}
