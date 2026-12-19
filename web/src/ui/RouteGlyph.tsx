// The connection drawn as a tiny route between two points (as the app's
// RouteGlyph): an unbroken line is direct; a dashed line through a waypoint
// goes through the server (slower); a line that stops short with a hollow
// far point is offline. The shape reads without colour.

import type { JSX } from 'preact';
import type { ConnState } from '../backend/backend';

export const routeColor = (c: ConnState): string =>
  c === 'direct' ? 'var(--direct)' : c === 'offline' ? 'var(--offline)' : 'var(--relay)';

export function RouteGlyph(props: { state: ConnState; width?: number }): JSX.Element {
  const w = props.width ?? 30;
  const h = 12;
  const y = h / 2;
  const r = 2.6;
  const color = routeColor(props.state);
  const mid = w / 2;
  let body: JSX.Element;
  switch (props.state) {
    case 'direct':
      body = (
        <>
          <line x1={r} y1={y} x2={w - r} y2={y} />
          <circle cx={w - r} cy={y} r={r} fill={color} stroke="none" />
        </>
      );
      break;
    case 'offline':
      body = (
        <>
          <line x1={r} y1={y} x2={r + w * 0.24} y2={y} />
          <circle cx={w - r} cy={y} r={r - 0.8} fill="none" />
        </>
      );
      break;
    default:
      body = (
        <>
          <line x1={r * 2 + 1.5} y1={y} x2={mid - 4.2} y2={y} stroke-dasharray="2.2 2.6" />
          <line x1={mid + 4.2} y1={y} x2={w - r * 2 - 1.5} y2={y} stroke-dasharray="2.2 2.6" />
          <circle cx={mid} cy={y} r={2.4} fill="none" />
          <circle cx={w - r} cy={y} r={r} fill={color} stroke="none" />
        </>
      );
  }
  return (
    <svg
      width={w}
      height={h}
      viewBox={`0 0 ${w} ${h}`}
      stroke={color}
      stroke-width="1.6"
      stroke-linecap="round"
      fill="none"
      aria-hidden="true"
      style={{ flex: 'none' }}
    >
      <circle cx={r} cy={y} r={r} fill={color} stroke="none" />
      {body}
    </svg>
  );
}
