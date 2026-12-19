// A fan-out of backend events to async-iterable subscriptions.

import type { EventStream, NodeEvent } from './backend';

class Subscription implements EventStream {
  private buffer: NodeEvent[] = [];
  private waiting: ((r: IteratorResult<NodeEvent>) => void) | null = null;
  private closed = false;

  constructor(private readonly onClose: (s: Subscription) => void) {}

  push(event: NodeEvent): void {
    if (this.closed) return;
    const waiter = this.waiting;
    if (waiter) {
      this.waiting = null;
      waiter({ value: event, done: false });
    } else {
      this.buffer.push(event);
    }
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.buffer = [];
    this.onClose(this);
    const waiter = this.waiting;
    this.waiting = null;
    waiter?.({ value: undefined, done: true });
  }

  [Symbol.asyncIterator](): AsyncIterator<NodeEvent> {
    return {
      next: () => {
        const ready = this.buffer.shift();
        if (ready) return Promise.resolve({ value: ready, done: false });
        if (this.closed) return Promise.resolve({ value: undefined, done: true });
        return new Promise((resolve) => {
          this.waiting = resolve;
        });
      },
      return: () => {
        this.close();
        return Promise.resolve({ value: undefined, done: true });
      },
    };
  }
}

/** Every subscriber gets every event emitted after it subscribed. */
export class EventHub {
  private subscribers = new Set<Subscription>();

  subscribe(): EventStream {
    const s = new Subscription((gone) => this.subscribers.delete(gone));
    this.subscribers.add(s);
    return s;
  }

  emit(event: NodeEvent): void {
    for (const s of this.subscribers) s.push(event);
  }

  closeAll(): void {
    for (const s of [...this.subscribers]) s.close();
  }
}
