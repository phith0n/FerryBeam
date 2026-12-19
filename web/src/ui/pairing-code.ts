/**
 * The part of a pairing code put on screen: the prefix and a few characters,
 * never the end, which holds the one-time secret (the last 48 characters,
 * `ticket::SECRET_TAIL_CHARS`). The whole code only leaves this device
 * through "Copy pairing code" (and, in another code, the QR code).
 */
export function visibleTicketPart(ticket: string): string {
  const prefix = 'ferrybeam:pair:';
  if (!ticket.startsWith(prefix)) return '';
  const body = ticket.length - prefix.length;
  const shown = Math.max(0, Math.min(16, Math.floor(body / 2), body - 48));
  return ticket.slice(0, prefix.length + shown);
}
