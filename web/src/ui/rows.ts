// The rows of a conversation's timeline (app/lib/ui/timeline/timeline_page.dart,
// `_timelineRows`): a heading per day, and each entry. Pictures sent together
// (one batch from one device) become one grid, whether they are here yet or
// not, so a hundred photos on their way take the room of nine; the batch's
// other files follow the grid as cards.

import type { FileItem, TimelineItem } from '../backend/backend';
import { authorOf } from '../backend/model';
import { inPictureGrid, sameDay } from '../format';

export type Row =
  | { kind: 'day'; at: number; key: string }
  | { kind: 'item'; item: TimelineItem; meta: boolean; key: string }
  | { kind: 'grid'; items: FileItem[]; meta: boolean; key: string };

/** Entries from one device less than this far apart share one name and time. */
const GROUP_WINDOW = 5 * 60_000;

export function timelineRows(items: TimelineItem[]): Row[] {
  const rows: Row[] = [];
  let previous: TimelineItem | null = null;
  /** Adds the day heading when [item] starts a day; whether it shows who and when. */
  const startsGroup = (item: TimelineItem): boolean => {
    const newDay = !previous || !sameDay(previous.timestamp_ms, item.timestamp_ms);
    if (newDay) rows.push({ kind: 'day', at: item.timestamp_ms, key: `day-${item.id}` });
    return (
      newDay ||
      authorOf(previous!.id) !== authorOf(item.id) ||
      Math.abs(item.timestamp_ms - previous!.timestamp_ms) >= GROUP_WINDOW
    );
  };
  const add = (item: TimelineItem): void => {
    rows.push({ kind: 'item', item, meta: startsGroup(item), key: item.id });
    previous = item;
  };
  let i = 0;
  while (i < items.length) {
    const item = items[i];
    if (item.kind === 'file' && inPictureGrid(item)) {
      // The run of this batch from this device.
      const run: FileItem[] = [];
      let end = i;
      while (end < items.length) {
        const next = items[end];
        if (next.kind !== 'file' || next.batch_id !== item.batch_id || authorOf(next.id) !== authorOf(item.id)) break;
        run.push(next);
        end++;
      }
      const pictures = run.filter(inPictureGrid);
      if (pictures.length >= 2) {
        rows.push({ kind: 'grid', items: pictures, meta: startsGroup(item), key: `grid-${item.id}` });
        previous = item;
        for (const other of run) if (!inPictureGrid(other)) add(other);
        i = end;
        continue;
      }
    }
    add(item);
    i++;
  }
  return rows;
}
