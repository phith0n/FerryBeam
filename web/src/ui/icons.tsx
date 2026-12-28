// Line icons drawn for FerryBeam web (24 × 24, current colour). Decorative
// unless a label is given.

import type { JSX } from 'preact';
import type { Platform } from '../backend/backend';
import type { FileKind } from '../format';

const paths = {
  chat: 'M5 5.5h14a1.5 1.5 0 0 1 1.5 1.5v8.5A1.5 1.5 0 0 1 19 17h-8l-4.5 3.5V17H5a1.5 1.5 0 0 1-1.5-1.5V7A1.5 1.5 0 0 1 5 5.5Z',
  devices: 'M3.5 6.5A1.5 1.5 0 0 1 5 5h11a1.5 1.5 0 0 1 1.5 1.5V8M2.5 17.5h11M5 8.5v9M16.5 10.5h3a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-3a1 1 0 0 1-1-1v-7a1 1 0 0 1 1-1Z',
  settings:
    'M4 7h8.5M17.5 7H20M4 17h2.5M11.5 17H20M15 4.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5ZM9 14.5a2.5 2.5 0 1 1 0 5 2.5 2.5 0 0 1 0-5Z',
  plus: 'M12 5v14M5 12h14',
  arrowUp: 'M12 19V5M6 11l6-6 6 6',
  arrowDown: 'M12 5v14M6 13l6 6 6-6',
  pin: 'M9 4h6M10 4v5.5L7 13v1.5h10V13l-3-3.5V4M12 14.5V20',
  back: 'M19 12H5M11 6l-6 6 6 6',
  more: 'M6 12h.01M12 12h.01M18 12h.01',
  close: 'M6 6l12 12M18 6 6 18',
  copy: 'M9 9h10v10H9zM5 15V5h10',
  forward: 'M14.5 6l5.5 5.5-5.5 5.5M20 11.5H9.5A5.5 5.5 0 0 0 4 17v1.5',
  save: 'M12 4v11M7 10l5 5 5-5M5 19.5h14',
  check: 'M5 12.5l4.5 4.5L19 7.5',
  checks: 'M2.5 12.5 6.5 16.5 15 8M11 16l1 1 9.5-9.5',
  clock: 'M12 7v5l3 2M12 20.5a8.5 8.5 0 1 0 0-17 8.5 8.5 0 0 0 0 17Z',
  alert: 'M12 7.5v5.5M12 16.5h.01M12 20.5a8.5 8.5 0 1 0 0-17 8.5 8.5 0 0 0 0 17Z',
  trash: 'M4.5 7h15M9.5 7V4.5h5V7M6.5 7l1 12.5h9l1-12.5M10 10.5v6M14 10.5v6',
  trashAll: 'M4.5 7h15M9.5 7V4.5h5V7M6.5 7l1 12.5h9l1-12.5M9.5 11l5 5M14.5 11l-5 5',
  chevron: 'M9.5 6l6 6-6 6',
  linkOff: 'M9 7.5 10.5 6a4 4 0 0 1 5.7 5.7l-1.5 1.5M15 16.5 13.5 18a4 4 0 0 1-5.7-5.7l1.5-1.5M4 4l16 16',
  edit: 'M4.5 19.5l1-4.5L15 5.5l3.5 3.5L9 18.5zM13 7.5l3.5 3.5',
  reset: 'M19.5 12a7.5 7.5 0 1 1-2.2-5.3l2.2 1.8M19.5 4.5v4h-4',
  block: 'M12 20.5a8.5 8.5 0 1 0 0-17 8.5 8.5 0 0 0 0 17ZM6 6l12 12',
  bolt: 'M13 3 5 13.5h6L10 21l8.5-11H12.5z',
  // files
  file: 'M6.5 3.5h7l4 4v13h-11zM13.5 3.5v4h4',
  image: 'M4.5 5.5h15v13h-15zM4.5 15.5l4-4 3.5 3.5 2.5-2.5 5 4.5M15 9.5h.01',
  video: 'M4 6.5h11v11H4zM15 10l5-3v10l-5-3',
  audio: 'M4 10v4M8 7v10M12 4v16M16 8v8M20 11v2',
  pdf: 'M6.5 3.5h7l4 4v13h-11zM13.5 3.5v4h4M9 12.5h6M9 15.5h6',
  text: 'M5 6h14M5 10h14M5 14h10M5 18h7',
  archive: 'M4.5 4.5h15v15h-15zM12 4.5v2M12 8.5v2M12 12.5v3',
  sheet: 'M4.5 4.5h15v15h-15zM4.5 9.5h15M4.5 14.5h15M10 9.5v10',
  // platforms
  windows: 'M3.5 5.5h17v11h-17zM9 20h6M12 16.5V20',
  laptop: 'M5 6h14v9.5H5zM2.5 18.5h19',
  computer: 'M3.5 5.5h17v11h-17zM8.5 20h7',
  phone: 'M7.5 3h9v18h-9zM11 18h2',
  terminal: 'M3.5 5h17v14h-17zM7 10l3 2.5L7 15M12 15h5',
  globe: 'M12 20.5a8.5 8.5 0 1 0 0-17 8.5 8.5 0 0 0 0 17ZM3.5 12h17M12 3.5c2.4 2.3 3.5 5.2 3.5 8.5s-1.1 6.2-3.5 8.5c-2.4-2.3-3.5-5.2-3.5-8.5s1.1-6.2 3.5-8.5Z',
  unknown: 'M5 5h14v10H5zM8.5 19h7M12 15v4',
} as const;

export type IconName = keyof typeof paths;

export function Icon(props: { name: IconName; size?: number; label?: string; class?: string }): JSX.Element {
  const size = props.size ?? 20;
  return (
    <svg
      class={props.class}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      stroke-width={props.name === 'more' ? 3 : 1.75}
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden={props.label ? undefined : 'true'}
      role={props.label ? 'img' : undefined}
      aria-label={props.label}
      focusable="false"
    >
      <path d={paths[props.name]} />
    </svg>
  );
}

export function platformIcon(p: Platform | null): IconName {
  switch (p) {
    case 'windows':
      return 'windows';
    case 'macos':
      return 'laptop';
    case 'linux':
      return 'computer';
    case 'android':
    case 'ios':
      return 'phone';
    case 'cli':
      return 'terminal';
    case 'web':
      return 'globe';
    default:
      return 'unknown';
  }
}

export function fileIcon(kind: FileKind): IconName {
  return kind;
}
