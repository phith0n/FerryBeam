import { render } from 'preact';
import { createBackend, devForcesUnsupported } from './app-entry';
import { browserSupported, defaultDeviceName, deviceFree, findPictureTypes } from './env';
import { browserLanguage } from './i18n';
import { prefs } from './state/prefs';
import { AppStore } from './state/store';
import { App, type Boot } from './ui/App';
import './styles.css';

const root = document.getElementById('app')!;
// Theme and language before anything is drawn.
prefs.apply();

function show(boot: Boot): void {
  render(<App boot={boot} onOtherTab={() => void waitForTab()} />, root);
}

let store: AppStore | null = null;

// Started now, finished long before the backend is up.
const pictureTypes = findPictureTypes();

async function start(): Promise<void> {
  let handle;
  try {
    handle = await createBackend();
  } catch (error) {
    show({ kind: 'no_backend', error });
    return;
  }
  await pictureTypes;
  store = new AppStore(handle.backend);
  show({ kind: 'running', store });
  // The browser's language, never the one picked in Settings: the name the
  // core is given must not depend on a preference (see defaultDeviceName).
  await store.init({ device_name: defaultDeviceName(browserLanguage === 'zh') });
  if (import.meta.env.DEV && handle.controls) {
    const { mountDevPanel } = await import('./dev/panel');
    mountDevPanel(handle.controls);
  }
}

/** Another tab runs the device: say so, and continue here once it lets go. */
async function waitForTab(): Promise<void> {
  show({ kind: 'other_tab' });
  await deviceFree(true);
  await start();
}

async function boot(): Promise<void> {
  show({ kind: 'checking' });
  if (!browserSupported() || (await devForcesUnsupported())) {
    show({ kind: 'unsupported' });
    return;
  }
  if (!(await deviceFree(false))) {
    await waitForTab();
    return;
  }
  await start();
}

void boot();
