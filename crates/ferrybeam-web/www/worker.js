// The dedicated worker of the test page: loads the module, prepares the
// worker for one profile, runs a node and answers the page's calls.
import init, * as fb from "./pkg/ferrybeam_web.js";

// The core's log goes to this worker's console; the page shows it too.
for (const level of ["log", "warn", "error"]) {
  const original = console[level].bind(console);
  console[level] = (...args) => {
    original(...args);
    postMessage({ log: `[${level}] ${args.map(String).join(" ")}` });
  };
}

const loaded = init().then(() => fb.log_to_console());
let node = null;

async function pumpEvents() {
  for (;;) {
    const event = await node.next_event();
    if (event === undefined) return;
    postMessage({ event: JSON.parse(event) });
  }
}

const calls = {
  boot: (profile) => fb.boot(profile),
  selfTest: () => fb.fs_self_test(),
  // Makes this worker a browser without `FileSystemHandle.move()`, to check
  // that renaming still works (by copying).
  withoutMove: () => delete FileSystemFileHandle.prototype.move,
  async start(name) {
    node = await fb.start_node(name);
    pumpEvents();
    return node.device();
  },
};

onmessage = async ({ data: { id, method, args } }) => {
  try {
    await loaded;
    let result;
    if (calls[method]) result = await calls[method](...args);
    else if (node && typeof node[method] === "function") result = await node[method](...args);
    else throw new Error(`no such call: ${method}`);
    postMessage({ id, result });
  } catch (error) {
    postMessage({ id, error: String((error && error.message) || error) });
  }
};
