// The devices page (app/lib/ui/devices/): this device, the other devices and
// how each is connected, join requests. Signing this browser out is in
// Settings.

import type { JSX } from 'preact';
import { useContext, useRef, useState } from 'preact/hooks';
import { BackendError, type DeviceId, type Member, type PairingRequestInfo } from '../backend/backend';
import { withDevice } from '../backend/model';
import { groupedDeviceId, platformName, withoutBidiControls } from '../format';
import { errorText, localizedError, t } from '../i18n';
import type { AppStore } from '../state/store';
import { useStore } from './hooks';
import { Icon, platformIcon } from './icons';
import { NavContext } from './nav';
import { ask, Dialog, toast } from './overlays';
import { RouteGlyph } from './RouteGlyph';

export function DevicesPage(): JSX.Element {
  const store = useStore();
  const nav = useContext(NavContext);
  const self = store.self;
  const others = store.others;
  return (
    <div class="main">
      <div class="page">
        <div class="page-inner">
          <div class="page-head">
            <h1 class="t-title-l">{t.navDevices}</h1>
            <button class="btn btn-filled" type="button" onClick={nav.addDevice}>
              <Icon name="plus" size={18} />
              {t.addDevice}
            </button>
          </div>
          {store.pairingRequests.map((r) => (
            <PairingRequestCard key={r.request_id} request={r} />
          ))}
          <h2 class="section-label">{t.thisDevice}</h2>
          {self && (
            <div class="paper">
              <button class="device-row" type="button" onClick={() => nav.showDevice(self.id)}>
                <Icon name={platformIcon(self.platform)} size={22} />
                <span class="grow t-title-m ellipsis">{withoutBidiControls(self.name)}</span>
                <span style={{ color: 'var(--ink-faint)' }}>
                  <Icon name="chevron" />
                </span>
              </button>
              <div class="divided">
                <DeviceIdBlock id={self.id} />
              </div>
            </div>
          )}
          <h2 class="section-label">{t.otherDevices(others.length)}</h2>
          <div class="paper">
            {others.length === 0 ? (
              <p style={{ margin: 0, padding: '16px', color: 'var(--ink-soft)' }}>{t.devicesEmpty}</p>
            ) : (
              others.map((m) => <MemberRow key={m.id} member={m} />)
            )}
          </div>
          <p class="t-body-s footnote">{t.devicesFootnote}</p>
        </div>
      </div>
    </div>
  );
}

function routeLabel(m: Member): string {
  return m.state === 'offline' ? t.routeOffline : t.routeConnected;
}

function MemberRow(props: { member: Member }): JSX.Element {
  const nav = useContext(NavContext);
  const m = props.member;
  const offline = m.state === 'offline';
  return (
    <button class="device-row" type="button" onClick={() => nav.showDevice(m.id)}>
      <span style={{ color: offline ? 'var(--ink-faint)' : 'var(--ink)', display: 'inline-flex' }}>
        <Icon name={platformIcon(m.platform)} size={22} />
      </span>
      <span class="grow">
        <span class="t-title-s ellipsis" style={{ display: 'block', fontSize: '15px' }}>
          {withoutBidiControls(m.name)}
        </span>
        <span class="route-badge" style={{ marginTop: '5px', color: 'var(--ink-soft)' }}>
          <RouteGlyph state={m.state} width={24} />
          {routeLabel(m)}
        </span>
      </span>
      <span style={{ color: 'var(--ink-faint)' }}>
        <Icon name="chevron" />
      </span>
    </button>
  );
}

/** A device ID grouped in fours, with a copy button. */
function DeviceIdBlock(props: { id: DeviceId }): JSX.Element {
  return (
    <div class="device-id">
      <div style={{ flex: 1, minWidth: 0 }}>
        <div class="t-label-s">{t.deviceId}</div>
        <code>{groupedDeviceId(props.id)}</code>
      </div>
      <button
        class="icon-btn"
        type="button"
        aria-label={`${t.copy} ${t.deviceId}`}
        title={t.copy}
        onClick={() =>
          navigator.clipboard.writeText(props.id).then(
            () => toast(t.copied, undefined, 1400),
            () => toast(t.errGeneric),
          )
        }
      >
        <Icon name="copy" size={17} />
      </button>
    </div>
  );
}

/** "X wants to join", on the devices page and as a dialog over any page. */
export function PairingRequestCard(props: { request: PairingRequestInfo; onDone?: () => void }): JSX.Element {
  const store = useStore();
  const r = props.request;
  const answer = (accept: boolean): void => {
    props.onDone?.();
    store.respondPairing(r, accept).catch((e) => toast(e instanceof BackendError ? errorText(e.code) : t.errGeneric));
  };
  return (
    <div class="request-card" role="group" aria-label={t.pairRequestTitle(withoutBidiControls(r.name))}>
      <div class="row">
        <Icon name={platformIcon(r.platform)} />
        <div class="t-title-s" style={{ fontSize: '15px', overflowWrap: 'anywhere' }}>
          {t.pairRequestTitle(withoutBidiControls(r.name))}
        </div>
      </div>
      <p class="t-body-s" style={{ margin: '6px 0 0' }}>
        {t.pairRequestBody}
      </p>
      <div class="buttons">
        <button class="btn btn-outlined" type="button" onClick={() => answer(false)}>
          {t.pairReject}
        </button>
        <button class="btn btn-filled" type="button" onClick={() => answer(true)}>
          {t.pairAccept}
        </button>
      </div>
    </div>
  );
}

/** The same question as a dialog over whatever page is shown. Escape leaves it on the devices page. */
export function PairingRequestDialog(props: { request: PairingRequestInfo; onDone: () => void }): JSX.Element {
  const store = useStore();
  const r = props.request;
  const answer = (accept: boolean): void => {
    props.onDone();
    store.respondPairing(r, accept).catch((e) => toast(e instanceof BackendError ? errorText(e.code) : t.errGeneric));
  };
  return (
    <Dialog
      title={t.pairRequestTitle(withoutBidiControls(r.name))}
      onClose={props.onDone}
      actions={
        <>
          <button class="btn btn-outlined" type="button" onClick={() => answer(false)}>
            {t.pairReject}
          </button>
          <button class="btn btn-filled" type="button" onClick={() => answer(true)}>
            {t.pairAccept}
          </button>
        </>
      }
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: '8px', color: 'var(--ink-soft)', marginBottom: '10px' }}>
        <Icon name={platformIcon(r.platform)} size={18} />
        <span>{platformName(r.platform)}</span>
      </div>
      <p>{t.pairRequestBody}</p>
    </Dialog>
  );
}

// ------------------------------------------------------- device detail

/** One device: what it is, how it is connected; rename (this one) or remove (another). */
/**
 * Asks before removing the device [id], then removes it and says how it
 * went. [agreed] runs once the user has said yes.
 */
export async function confirmAndRemoveDevice(
  store: AppStore,
  id: DeviceId,
  name: string,
  agreed?: () => void,
): Promise<void> {
  const ok = await ask({ title: t.removeTitle(name), body: t.removeBody, confirm: t.remove, destructive: true });
  if (!ok) return;
  agreed?.();
  toast(t.removing(name), undefined, 2500);
  try {
    await store.removeMember(id);
    toast(t.removedDone(name));
  } catch (e) {
    toast((e instanceof BackendError && localizedError(e.code)) || t.errRemoveFailed);
  }
}

export function DeviceDialog(props: { id: DeviceId; onClose: () => void }): JSX.Element | null {
  const store = useStore();
  const nav = useContext(NavContext);
  const [renaming, setRenaming] = useState(false);
  const isSelf = store.isSelf(props.id);
  const member = store.member(props.id);
  const device = isSelf ? store.self : member;
  if (!device) {
    // Removed meanwhile: nothing to show.
    queueMicrotask(props.onClose);
    return null;
  }
  const name = withoutBidiControls(device.name);

  const remove = (): Promise<void> => confirmAndRemoveDevice(store, props.id, name, props.onClose);

  if (renaming) return <RenameDialog current={device.name} onClose={() => setRenaming(false)} />;

  return (
    <Dialog title={name} onClose={props.onClose} closeButton>
      <div style={{ display: 'flex', alignItems: 'center', gap: '10px', color: 'var(--ink-soft)', marginBottom: '16px' }}>
        <Icon name={platformIcon(device.platform)} size={18} />
        <span>{isSelf ? `${t.thisDevice} · ${platformName(device.platform)}` : platformName(device.platform)}</span>
      </div>
      {member && (
        <>
          <div class="t-label-m" style={{ color: 'var(--ink-soft)', marginBottom: '6px' }}>
            {t.detailStatus}
          </div>
          <div class="route-badge" style={{ fontWeight: 600 }}>
            <RouteGlyph state={member.state} />
            {routeLabel(member)}
          </div>
          <p class="t-body-s" style={{ margin: '6px 0 16px' }}>
            {member.state === 'offline' ? t.routeOfflineDetail : t.routeConnectedDetail}
          </p>
        </>
      )}
      <div class="paper" style={{ background: 'var(--fog)', marginBottom: '8px' }}>
        <div class="device-id" style={{ paddingLeft: '14px' }}>
          <div style={{ flex: 1, minWidth: 0 }}>
            <div class="t-label-s">{t.deviceId}</div>
            <code>{groupedDeviceId(device.id)}</code>
          </div>
        </div>
      </div>
      <div style={{ display: 'flex', flexWrap: 'wrap', gap: '8px', margin: '16px 0 12px' }}>
        {member && (
          <button
            class="btn btn-filled"
            type="button"
            onClick={() => {
              props.onClose();
              nav.showMessages();
              void store.openConversation(withDevice(member.id));
            }}
          >
            {t.sendMessage}
          </button>
        )}
        {isSelf && (
          <button class="btn btn-outlined" type="button" onClick={() => setRenaming(true)}>
            <Icon name="edit" size={16} />
            {t.rename}
          </button>
        )}
        {member && (
          <button class="btn btn-text text-danger" type="button" onClick={() => void remove()}>
            {t.removeDevice}
          </button>
        )}
      </div>
    </Dialog>
  );
}

/**
 * Renames this device. A name another device already has is allowed, with
 * a quiet hint under the field.
 */
export function RenameDialog(props: { current: string; onClose: () => void }): JSX.Element {
  const store = useStore();
  const [value, setValue] = useState(props.current);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const hintId = useRef(`rename-hint-${Math.random().toString(36).slice(2)}`).current;
  const taken = !error && store.nameUsedByOther(value);
  const save = async (e: Event): Promise<void> => {
    e.preventDefault();
    const name = value.trim();
    if (!name || busy) return;
    setBusy(true);
    try {
      await store.rename(name);
      props.onClose();
    } catch (err) {
      setError(err instanceof BackendError ? errorText(err.code) : t.errGeneric);
      setBusy(false);
    }
  };
  return (
    <Dialog title={t.renameTitle} onClose={props.onClose}>
      <form onSubmit={save}>
        <input
          class={`field${error ? ' invalid' : ''}`}
          value={value}
          maxLength={60}
          placeholder={t.renameHint}
          aria-label={t.renameTitle}
          aria-describedby={taken ? hintId : undefined}
          autoFocus
          onInput={(e) => {
            setValue((e.target as HTMLInputElement).value);
            setError(null);
          }}
        />
        {error && (
          <p class="field-error" role="alert">
            {error}
          </p>
        )}
        <p id={hintId} class="field-hint" aria-live="polite">
          {taken ? t.renameDuplicate : ''}
        </p>
        <div class="dialog-actions" style={{ padding: '16px 0 12px' }}>
          <button class="btn btn-text" type="button" onClick={props.onClose}>
            {t.cancel}
          </button>
          <button class="btn btn-filled" type="submit" disabled={!value.trim() || busy}>
            {t.save}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
