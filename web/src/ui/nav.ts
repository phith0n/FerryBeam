import { createContext } from 'preact';
import type { DeviceId } from '../backend/backend';

/** Moves between the shell's pages and dialogs. */
export interface Nav {
  showMessages(): void;
  showDevices(): void;
  /** A device's page (a dialog over whatever is shown). */
  showDevice(id: DeviceId): void;
  addDevice(): void;
}

export const NavContext = createContext<Nav>({
  showMessages: () => {},
  showDevices: () => {},
  showDevice: () => {},
  addDevice: () => {},
});
