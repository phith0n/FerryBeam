import { render } from 'preact';
import { createBackend, devForcesUnsupported } from './app-entry';
import { browserSupported, defaultDeviceName, takeTabLock } from './env';
import { lang, t } from './i18n';
import { AppStore } from './state/store';
import { App, type Boot } from './ui/App';
import './styles.css';

const root = document.getElementById('app')!;
document.documentElement.lang = t.lang;

function show(boot: Boot): void {
  render(<App boot={boot} onOtherTab={() => void waitForTab()} />, root);
}

let store: AppStore | null = null;

async function start(): Promise<void> {
  let handle;
  try {
    handle = await createBackend();
  } catch (error) {
    show({ kind: 'no_backend', error });
    return;
  }
  store = new AppStore(handle.backend);
  show({ kind: 'running', store });
  await store.init({ device_name: defaultDeviceName(lang === 'zh') });
  if (import.meta.env.DEV && handle.controls) {
    const { mountDevPanel } = await import('./dev/panel');
    mountDevPanel(handle.controls);
  }
}

/** Another tab runs the device: say so, and continue here once it lets go. */
async function waitForTab(): Promise<void> {
  show({ kind: 'other_tab' });
  await takeTabLock(true);
  await start();
}

async function boot(): Promise<void> {
  show({ kind: 'checking' });
  if (!browserSupported() || (await devForcesUnsupported())) {
    show({ kind: 'unsupported' });
    return;
  }
  if (!(await takeTabLock(false))) {
    await waitForTab();
    return;
  }
  await start();
}

void boot();
