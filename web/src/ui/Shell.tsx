// The three pages and the navigation around them: a side rail on wide
// windows, a bottom bar on phones. Also the one place that turns notices
// into toasts and join requests into a dialog.

import type { JSX } from 'preact';
import { useEffect, useMemo, useState } from 'preact/hooks';
import type { DeviceId } from '../backend/backend';
import { requestPersistentStorage } from '../env';
import { withoutBidiControls } from '../format';
import { errorText, t } from '../i18n';
import { DeviceDialog, DevicesPage, PairingRequestDialog } from './Devices';
import { FirstRun } from './FirstRun';
import { Home } from './Home';
import { useStore } from './hooks';
import { Icon, platformIcon, type IconName } from './icons';
import { NavContext, type Nav } from './nav';
import { AskHost, toast, ToastHost } from './overlays';
import { AddDeviceDialog } from './Pairing';
import { SettingsPage } from './Settings';

type Tab = 'messages' | 'devices' | 'settings';

export function Shell(): JSX.Element {
  const store = useStore();
  const [tab, setTab] = useState<Tab>('messages');
  const [device, setDevice] = useState<DeviceId | null>(null);
  const [adding, setAdding] = useState(false);
  const [unseen, setUnseen] = useState(false);
  const [answered, setAnswered] = useState<Set<number>>(new Set());

  const nav: Nav = useMemo(
    () => ({
      showMessages: () => {
        setTab('messages');
        setUnseen(false);
      },
      showDevices: () => setTab('devices'),
      showDevice: (id) => setDevice(id),
      addDevice: () => setAdding(true),
    }),
    [],
  );

  useEffect(
    () =>
      store.onNotice((n) => {
        switch (n.kind) {
          case 'paired':
            toast(t.pairAdded(withoutBidiControls(n.name)));
            break;
          case 'error':
            toast(errorText(n.code), undefined, 6000);
            break;
          case 'incoming':
            setUnseen(true);
            break;
          case 'downloaded':
            break;
        }
      }),
    [],
  );

  useEffect(() => {
    if (tab === 'messages') setUnseen(false);
  }, [tab]);

  useEffect(() => {
    const visibility = (): void => {
      if (!document.hidden) void store.checkPresence();
    };
    document.addEventListener('visibilitychange', visibility);
    return () => document.removeEventListener('visibilitychange', visibility);
  }, []);

  // Closing the page while bytes move stops them: the browser asks first.
  useEffect(() => {
    const before = (e: BeforeUnloadEvent): void => {
      if (!store.busy) return;
      e.preventDefault();
      e.returnValue = t.leaveWhileBusy;
    };
    addEventListener('beforeunload', before);
    return () => removeEventListener('beforeunload', before);
  }, []);

  // Once this browser is one of the user's devices, ask the browser to keep
  // its data (once per page load; never before pairing).
  const paired = store.others.length > 0;
  useEffect(() => {
    void requestPersistentStorage(paired);
  }, [paired]);

  // New messages in the title while the page is in the background.
  useEffect(() => {
    const count = [...store.unread.values()].reduce((a, b) => a + b, 0);
    document.title = count > 0 ? `(${count}) FerryBeam` : 'FerryBeam';
  });

  const request = store.pairingRequests.find((r) => !answered.has(r.request_id));
  const overlays = (
    <>
      {adding && <AddDeviceDialog onClose={() => setAdding(false)} />}
      {device && <DeviceDialog id={device} onClose={() => setDevice(null)} />}
      {request && !adding && (
        <PairingRequestDialog
          key={request.request_id}
          request={request}
          onDone={() => setAnswered(new Set([...answered, request.request_id]))}
        />
      )}
      <AskHost />
      <ToastHost />
    </>
  );

  if (store.firstRun) {
    return (
      <NavContext.Provider value={nav}>
        <FirstRun />
        {overlays}
      </NavContext.Provider>
    );
  }

  const inConversation = tab === 'messages' && store.listMode && store.openScope !== null;
  const items: { tab: Tab; label: string; icon: IconName; badge: boolean }[] = [
    { tab: 'messages', label: t.navMessages, icon: 'chat', badge: unseen && tab !== 'messages' },
    { tab: 'devices', label: t.navDevices, icon: 'devices', badge: store.pairingRequests.length > 0 },
    { tab: 'settings', label: t.navSettings, icon: 'settings', badge: false },
  ];
  const go = (next: Tab): void =>
    next === 'messages' ? nav.showMessages() : next === 'devices' ? nav.showDevices() : setTab('settings');
  const self = store.self;

  return (
    <NavContext.Provider value={nav}>
      <div class="shell">
        <nav class="rail" aria-label="FerryBeam">
          <div class="wordmark">FerryBeam</div>
          {items.map((i) => (
            <button
              key={i.tab}
              type="button"
              class="rail-item"
              aria-current={tab === i.tab ? 'page' : undefined}
              onClick={() => go(i.tab)}
            >
              <span class={i.badge ? 'badge-dot' : undefined} style={{ display: 'inline-grid' }}>
                <Icon name={i.icon} size={19} />
              </span>
              {i.label}
            </button>
          ))}
          {self && (
            <div class="rail-self">
              <Icon name={platformIcon(self.platform)} size={15} />
              <div style={{ minWidth: 0 }}>
                <div class="name ellipsis">{withoutBidiControls(self.name)}</div>
                <div class="t-label-s">{t.thisDevice}</div>
              </div>
            </div>
          )}
        </nav>
        {tab === 'messages' ? <Home /> : tab === 'devices' ? <DevicesPage /> : <SettingsPage />}
        <nav class={`tabbar${inConversation ? ' hidden' : ''}`} aria-label="FerryBeam">
          {items.map((i) => (
            <button
              key={i.tab}
              type="button"
              class="tab"
              aria-current={tab === i.tab ? 'page' : undefined}
              onClick={() => go(i.tab)}
            >
              <span class="pill">
                <span class={i.badge ? 'badge-dot' : undefined} style={{ display: 'inline-grid' }}>
                  <Icon name={i.icon} size={22} />
                </span>
              </span>
              {i.label}
            </button>
          ))}
        </nav>
      </div>
      {overlays}
    </NavContext.Provider>
  );
}
