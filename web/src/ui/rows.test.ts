import { describe, expect, it } from 'vitest';
import type { FileItem, FileState, TimelineItem } from '../backend/backend';
import { authorOf } from '../backend/model';
import { deliveryStates } from './Entry';
import { timelineRows } from './rows';

const PHONE = 'a'.repeat(64);
const LAPTOP = 'b'.repeat(64);
const START = Date.UTC(2026, 11, 8, 10, 0, 0);
let seq = 0;

function file(name: string, state: FileState, batch: string | null, author = PHONE, size = 2 << 20): FileItem {
  seq++;
  return {
    kind: 'file',
    id: `${author}:${seq}`,
    timestamp_ms: START + seq * 1000,
    hlc: seq,
    author_name: 'Phone',
    is_mine: false,
    to_all: false,
    recipients: [],
    deliveries: [],
    name,
    size,
    mime: '',
    batch_id: batch,
    rel_path: null,
    state,
    bytes_done: state === 'done' ? size : 0,
    local_path: null,
    internal: state === 'done',
    stored_at_ms: null,
    exported_at_ms: null,
    error: null,
    error_code: null,
    path: 'offline',
    done_path: null,
  };
}

/** The rows without the day headings, as "grid(n)" or the entry's name. */
function shape(items: TimelineItem[]): string[] {
  return timelineRows(items)
    .filter((r) => r.kind !== 'day')
    .map((r) => (r.kind === 'grid' ? `grid(${r.items.length})` : r.kind === 'item' && r.item.kind === 'file' ? r.item.name : '?'));
}

describe('timelineRows', () => {
  it('reads the author from the ids this test makes', () => {
    expect(authorOf(file('a.jpg', 'done', null).id)).toBe(PHONE);
  });

  it('makes one grid of pictures sent together, here or still on their way', () => {
    const batch = [
      file('1.jpg', 'done', 'trip'),
      file('2.jpg', 'downloading', 'trip'),
      file('3.jpg', 'queued', 'trip'),
      file('4.jpg', 'waiting_peer', 'trip'),
      file('5.jpg', 'remote', 'trip'),
      file('6.jpg', 'source_unavailable', 'trip'),
    ];
    expect(shape(batch)).toEqual(['grid(6)']);
    // None of them here yet: still one grid, not six cards.
    expect(shape([file('1.jpg', 'queued', 'new'), file('2.jpg', 'queued', 'new')])).toEqual(['grid(2)']);
  });

  it('keeps as cards what needs an answer, what failed, and what is not a picture', () => {
    const batch = [
      file('1.jpg', 'done', 'trip'),
      file('2.jpg', 'need_relay_confirm', 'trip'),
      file('3.jpg', 'failed', 'trip'),
      file('clip.mp4', 'done', 'trip'),
      file('4.jpg', 'downloading', 'trip'),
      file('5.jpg', 'waiting_direct', 'trip'),
      // Too large to show in the page.
      file('6.jpg', 'remote', 'trip', PHONE, 80 << 20),
    ];
    expect(shape(batch)).toEqual(['grid(2)', '2.jpg', '3.jpg', 'clip.mp4', '5.jpg', '6.jpg']);
  });

  it('leaves single pictures and pictures sent one by one alone', () => {
    expect(shape([file('1.jpg', 'done', null), file('2.jpg', 'done', null)])).toEqual(['1.jpg', '2.jpg']);
    expect(shape([file('1.jpg', 'done', 'x'), file('notes.pdf', 'done', 'x')])).toEqual(['1.jpg', 'notes.pdf']);
    // The same batch id from another device is another batch.
    expect(shape([file('1.jpg', 'done', 'x'), file('2.jpg', 'done', 'x', LAPTOP)])).toEqual(['1.jpg', '2.jpg']);
  });

  it('shows who and when once for a grid and what follows it', () => {
    const rows = timelineRows([
      file('1.jpg', 'done', 'trip'),
      file('2.jpg', 'done', 'trip'),
      file('clip.mp4', 'done', 'trip'),
    ]);
    expect(rows.map((r) => r.kind)).toEqual(['day', 'grid', 'item']);
    expect(rows.map((r) => (r.kind === 'day' ? null : r.meta))).toEqual([null, true, false]);
  });
});

describe('deliveryStates', () => {
  it('counts a device as far as the least of the pictures sent together got', () => {
    const a = file('1.jpg', 'local', 'trip');
    const b = file('2.jpg', 'local', 'trip');
    a.deliveries = [
      { device: LAPTOP, state: 'delivered', updated_ms: 1 },
      { device: PHONE, state: 'cancelled', updated_ms: 1 },
    ];
    b.deliveries = [
      { device: LAPTOP, state: 'sent', updated_ms: 2 },
      { device: PHONE, state: 'cancelled', updated_ms: 2 },
    ];
    expect([...deliveryStates([a, b])]).toEqual([[LAPTOP, 'sent']]);
    expect([...deliveryStates([a])]).toEqual([[LAPTOP, 'delivered']]);
  });
});
