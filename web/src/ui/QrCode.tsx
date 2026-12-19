// A QR code drawn as one SVG path. Always dark on white with a quiet zone,
// in both themes: scanners need the contrast more than the page needs to match.

import type { JSX } from 'preact';
import { useMemo } from 'preact/hooks';
import { encode } from 'uqr';

export function QrCode(props: { data: string; label: string }): JSX.Element {
  const { d, size } = useMemo(() => {
    const qr = encode(props.data, { ecc: 'M', border: 2 });
    let path = '';
    qr.data.forEach((row, y) => {
      row.forEach((dark, x) => {
        if (dark) path += `M${x} ${y}h1v1h-1z`;
      });
    });
    return { d: path, size: qr.size };
  }, [props.data]);
  return (
    <svg viewBox={`0 0 ${size} ${size}`} role="img" aria-label={props.label} shape-rendering="crispEdges">
      <rect width={size} height={size} fill="#ffffff" />
      <path d={d} fill="#10161d" />
    </svg>
  );
}
