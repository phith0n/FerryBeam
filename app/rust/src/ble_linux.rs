//! Bluetooth LE on Linux: the native side of the `app.ferrybeam/ble` channel
//! (docs/architecture/bluetooth.md, section 8 "Native contract"), on BlueZ
//! over D-Bus through the `bluer` crate. The runner's
//! `linux/runner/ble_channel.cc` only moves calls and events between the
//! method channel and the C interface below; all Bluetooth work is here.
//!
//! # C interface
//!
//! ```c
//! typedef void (*FbBleEventFn)(int32_t event, int64_t link, int32_t flag,
//!                              int64_t number, const uint8_t* data,
//!                              size_t length);
//! void ferrybeam_ble_init(FbBleEventFn callback);  // null: drop events
//! int32_t ferrybeam_ble_call(int32_t method, int64_t link, int32_t flag,
//!                            const uint8_t* data, size_t length);
//! ```
//!
//! | `method` | Channel method | Arguments | Returns |
//! |---|---|---|---|
//! | 0 | `permission` | — | 0 (`granted`) |
//! | 1 | `requestPermission` | — | 0 (`granted`) |
//! | 2 | `start` | `flag`: scan (the runner passes 1 when the argument is missing) | 0 |
//! | 3 | `stop` | — | 0 |
//! | 4 | `reset` | — | 0 |
//! | 5 | `send` | `link`, `data` + `length` (copied) | 0, or -1 when `data` is null |
//! | 6 | `disconnect` | `link`, `flag`: ban | 0 |
//!
//! Any other `method` returns -1. Arguments a method does not use are
//! ignored.
//!
//! | `event` | Channel method | Arguments |
//! |---|---|---|
//! | 0 | `adapter` | `flag`: on |
//! | 1 | `linkUp` | `link`, `flag`: central, `number`: maxChunk |
//! | 2 | `linkDown` | `link` |
//! | 3 | `chunk` | `link`, `data` + `length` (valid only during the call) |
//! | 4 | `sent` | `link`, `number`: count |
//!
//! Calls return at once and may come from any thread (the runner makes them
//! on the GTK main thread). Events arrive on the bridge's runtime threads, one
//! at a time and in order; the callback must copy what it keeps, hand the
//! event to the main thread and return without calling into this library.
//! When `reset` returns, no event of a link from before it follows.
//!
//! # How it works
//!
//! * All state is in one mutex ([`STATE`]), never held across an `.await`.
//!   Events are emitted while holding it, so they reach the callback in order
//!   and nothing of a link follows its `linkDown`.
//! * A supervisor task ([`supervise`]) does the BlueZ registrations one at a
//!   time. While Bluetooth is wanted (or links exist) it checks every few
//!   seconds that BlueZ runs (the bus name has an owner; asking BlueZ itself
//!   would have D-Bus start a stopped `bluetooth` service) and that the
//!   default adapter is powered. It never changes the adapter's settings
//!   (BlueZ itself makes the adapter pairable while the pairing agent is
//!   the default one).
//! * Peripheral: one GATT application (service, RX written without response,
//!   TX notified; no security flags, so nothing asks for pairing), and one
//!   connectable advertisement carrying only the service UUID. BlueZ hands
//!   each central its own TX notify socket when it subscribes (that is the
//!   link) and its own RX write socket at its first write; both are matched
//!   by the central's address. BlueZ remembers a paired central's
//!   subscription after its link has ended and swallows the next one, so the
//!   application is registered again once the peripheral side is idle after
//!   a paired central's link ended or after two links that never received
//!   anything, and by force when a paired central's subscription went
//!   missing ("Registering again" below).
//! * Central: discovery filtered on the service UUID (the UUIDs are checked
//!   again here, since another program's discovery widens BlueZ's filter),
//!   then connect, resolve services, take the TX notify socket and the RX
//!   write socket: the connection within 10 seconds, all of it within 10
//!   seconds with a paired device; with one that is not (it may be
//!   pairing), the rest within 40 seconds of the connection. A device BlueZ
//!   reports as paired is not connected to: BlueZ's view of its services may
//!   be stale, and it connects here instead.
//! * When nothing uses a device's connection any more, a paired device that
//!   FerryBeam has seen to be a member's is disconnected; otherwise BlueZ
//!   keeps its connection, on which a later link may find no resolved
//!   services. Other devices are tidied without touching what the user set
//!   up: a device the user paired or trusted stays connected ([`undo`]).
//!   While a
//!   pairing the agent let through is still running, that waits until it
//!   ends.
//! * Data: one bounded FIFO per link, drained by the link's task with one
//!   socket write per chunk; `sent` counts what the socket took. A
//!   peripheral link writes nothing until its central's write socket has
//!   opened ([`State::first_write_seen`]).
//! * Pairing: BlueZ starts the system's pairing by itself when a device
//!   protects something BlueZ reads on every connection (an iPhone its
//!   battery level), and disconnects the device when that pairing fails.
//!   So while Bluetooth is in use and no other program's pairing agent is in
//!   charge, an agent is registered that lets such a pairing through for a
//!   device whose link the core recognizes as a member's (or did, at the same
//!   address, within the last 5 minutes), and refuses every other request
//!   (see "Pairing agent" below and docs/architecture/bluetooth.md,
//!   section 8.5; section 10 lists the pairings the kernel accepts without
//!   asking any agent).

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    io,
    os::unix::io::FromRawFd,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

use bluer::{
    adv::{Advertisement, AdvertisementHandle},
    gatt::{
        local::{
            characteristic_control, Application, ApplicationHandle, Characteristic,
            CharacteristicControl, CharacteristicControlEvent, CharacteristicNotify,
            CharacteristicNotifyMethod, CharacteristicWrite, CharacteristicWriteMethod, Service,
        },
        CharacteristicWriter,
    },
    Adapter, AdapterEvent, Address, Device, DeviceEvent, DeviceProperty, DiscoveryFilter,
    DiscoveryTransport, Session, Uuid,
};
use dbus::{channel::MatchingReceiver, message::MatchRule, nonblock::SyncConnection};
use dbus_crossroads::{Crossroads, IfaceBuilder, IfaceToken, MethodErr};
use futures::{Stream, StreamExt};
use tokio::{net::UnixDatagram, sync::Notify, task::AbortHandle, time::timeout};

/// docs/architecture/bluetooth.md, section 3.1.
const SERVICE_UUID: Uuid = Uuid::from_u128(0x1271f6b1_9285_47cf_ad1e_f5071bd2fa4b);
const RX_UUID: Uuid = Uuid::from_u128(0xd78143b4_326f_4bda_abe9_0c05a408d080);
const TX_UUID: Uuid = Uuid::from_u128(0x71c1dcb9_ae6e_4734_bc2a_9b78960bdea9);

/// Separate limits, so centrals connecting in cannot stop this device from
/// connecting out.
const MAX_CENTRAL_LINKS: usize = 4;
const MAX_PERIPHERAL_LINKS: usize = 8;
/// For the radio connection of an outgoing link, and for all of the set-up
/// with a paired device.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// For the rest of the set-up with a device that is not paired, counted from
/// when the radio connection exists (so up to 50 seconds in all). BlueZ may
/// start the system's pairing a second or two after connecting (see
/// "Pairing agent"); until that ends no GATT traffic gets through, and the
/// other device's user has the kernel's 30 seconds to answer. Ending the
/// attempt sooner tears the connection down, and the next one asks that user
/// again.
const PAIRING_SET_UP_TIMEOUT: Duration = Duration::from_secs(40);
const RETRY_AFTER: Duration = Duration::from_secs(30);
const BAN_TIME: Duration = Duration::from_secs(10 * 60);
/// First delay before registering or scanning again after BlueZ refused;
/// doubles with each further failure (to about 5 minutes).
const RESTART_DELAY: Duration = Duration::from_secs(5);
/// How often BlueZ and the adapter are looked at while Bluetooth is needed.
const POLL_PERIOD: Duration = Duration::from_secs(3);
/// Bound for each D-Bus call made here (bluer's own is 2 minutes).
const DBUS_TIMEOUT: Duration = Duration::from_secs(10);
/// Bound for each call to BlueZ's agent manager, which answers at once.
const AGENT_CALL_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_ATT_MTU: usize = 23;
const MIN_CHUNK: usize = 20;
const MAX_CHUNK: usize = 509;
/// bluer reports the MTU of a notify socket (either side's) 5 bytes lower
/// than BlueZ gave it (its `mtu_workaround`); BlueZ itself takes MTU - 3.
const BLUER_MTU_SHORTFALL: usize = 5;
/// Room for one notification or write: the largest ATT MTU (517) less the
/// 3-byte header is 514.
const MAX_DATAGRAM: usize = 517;
/// Chunks waiting per link. The core keeps at most 16 unconfirmed, so this
/// is only reached by a misbehaving caller.
const MAX_QUEUED_CHUNKS: usize = 256;
/// Writes from a central received before its subscription made it a link.
const MAX_EARLY_CHUNKS: usize = 64;
const MAX_EARLY_DEVICES: usize = 16;
/// Discovery results remembered (devices with or without the service).
const MAX_REMEMBERED: usize = 256;
/// A device without the service is not asked again for this long.
const RECHECK_AFTER: Duration = Duration::from_secs(10);
/// Where the pairing agent's object is on the bus.
const AGENT_PATH: &str = "/app/ferrybeam/agent";
/// The default agent's capability becomes the adapter's IO capability. Not
/// `NoInputNoOutput`: with that, the kernel accepts a classic pairing that
/// the other device starts without asking any agent. With this one every
/// pairing the other device starts reaches the agent (classic pairings this
/// computer starts itself still may not; docs/architecture/bluetooth.md,
/// section 10). An iPhone then shows a 6-digit code to compare; the agent
/// answers that question by the same rule and shows nothing, so the bond
/// counts as protected against a man in the middle although nobody compared
/// the code. What travels over a link is sealed by the core whatever the
/// pairing is worth.
const AGENT_CAPABILITY: &str = "DisplayYesNo";
/// How long a pairing request waits for the device's link to be recognized
/// as a member's (the request may come before the link is up). The kernel
/// gives up on a pairing after 30 seconds.
const PAIR_WAIT: Duration = Duration::from_secs(20);
const PAIR_POLL: Duration = Duration::from_millis(250);
/// How long an accepted pairing may take to show as done (the kernel's
/// 30 seconds, and a little more).
const PAIR_SETTLE: Duration = Duration::from_secs(40);
/// How often an accepted pairing is looked at: often at first, since one
/// that succeeds does so within about a second, then less often.
const SETTLE_POLL_FAST: Duration = Duration::from_millis(250);
const SETTLE_POLL: Duration = Duration::from_secs(1);
const SETTLE_FAST_FOR: Duration = Duration::from_secs(5);
/// How long an address counts as a member's after a link with it was last
/// seen to be one. A phone keeps its random address for about 15 minutes.
const MEMBER_MEMORY: Duration = Duration::from_secs(5 * 60);
const MAX_MEMBERS: usize = 64;
/// Devices remembered as members' for deciding whether to disconnect them.
const MAX_MEMBER_DEVICES: usize = 64;
/// How long the service stays away after an application handle was dropped,
/// so that BlueZ has removed the old service (bluer unregisters it in a task
/// of its own) before the next one appears: never two FerryBeam services at
/// once, and no event of the old one after the new one is there.
const REREGISTER_GAP: Duration = Duration::from_millis(250);
/// At most one registration for an idle reason (a paired central's link
/// ended, or links that received nothing) per this period. Each
/// registration takes BlueZ handles that are not given back until
/// bluetoothd restarts (docs/architecture/bluetooth.md, section 10).
const IDLE_EVERY: Duration = Duration::from_secs(10);
/// Peripheral links in a row that ended without a write socket and without
/// a chunk: BlueZ's queue of writes for the service is probably stuck.
const QUIET_LINKS: u32 = 2;
/// A central with a write socket and no link for this long did not
/// subscribe, or its subscription was swallowed (a link in the making
/// subscribes within moments of its first write).
const ORPHAN_WAIT: Duration = Duration::from_secs(5);
/// At most one forced registration (one that ends other peripheral links)
/// per this period, so that a broken central cannot keep the service away.
const FORCED_EVERY: Duration = Duration::from_secs(30);
/// How long a peripheral link holds what the core sends until its central's
/// first write ([`State::first_write_seen`]). FerryBeam's centrals write
/// their `HELLO` within moments of subscribing.
const FIRST_WRITE_WAIT: Duration = Duration::from_secs(2);
/// Centrals with a write socket and no link tracked at a time.
const MAX_ORPHANS: usize = 16;
/// Centrals remembered as having subscribed to the registered service.
const MAX_SERVED: usize = 64;
const REASON_PAIRED: &str = "a paired central's link ended";
const REASON_QUIET: &str = "peripheral links ended without receiving anything";
const REASON_SWALLOWED: &str = "a paired central's subscription did not arrive";

const METHOD_PERMISSION: i32 = 0;
const METHOD_REQUEST_PERMISSION: i32 = 1;
const METHOD_START: i32 = 2;
const METHOD_STOP: i32 = 3;
const METHOD_RESET: i32 = 4;
const METHOD_SEND: i32 = 5;
const METHOD_DISCONNECT: i32 = 6;
const PERMISSION_GRANTED: i32 = 0;
const BAD_CALL: i32 = -1;

const EVENT_ADAPTER: i32 = 0;
const EVENT_LINK_UP: i32 = 1;
const EVENT_LINK_DOWN: i32 = 2;
const EVENT_CHUNK: i32 = 3;
const EVENT_SENT: i32 = 4;

/// The runner's event callback (see the module documentation).
pub type EventFn =
    extern "C" fn(event: i32, link: i64, flag: i32, number: i64, data: *const u8, length: usize);

/// Sets the callback that receives every event from now on; null drops them.
#[no_mangle]
pub extern "C" fn ferrybeam_ble_init(callback: Option<EventFn>) {
    with_state(|s| {
        s.emit_to = callback
            .map(|callback| Box::new(move |event: &Event| deliver(callback, event)) as Emit);
    });
}

/// One channel call (see the module documentation).
///
/// # Safety
///
/// `data` is null or points to `length` readable bytes for the call.
#[no_mangle]
pub unsafe extern "C" fn ferrybeam_ble_call(
    method: i32,
    link: i64,
    flag: i32,
    data: *const u8,
    length: usize,
) -> i32 {
    let link = u64::try_from(link).unwrap_or(0);
    match method {
        // BlueZ's D-Bus policy lets a logged-in user's programs use it.
        METHOD_PERMISSION | METHOD_REQUEST_PERMISSION => PERMISSION_GRANTED,
        METHOD_START => {
            with_state(|s| {
                s.start(flag != 0);
                s.supervise();
            });
            0
        }
        METHOD_STOP => {
            with_state(|s| {
                s.stop();
                s.kick.notify_one();
            });
            0
        }
        METHOD_RESET => {
            with_state(|s| {
                for (addr, how) in s.reset() {
                    s.spawn_release(addr, how);
                }
                s.kick.notify_one();
            });
            0
        }
        METHOD_SEND => {
            if data.is_null() {
                return BAD_CALL;
            }
            // SAFETY: the caller passes `length` readable bytes at `data`.
            let chunk = unsafe { std::slice::from_raw_parts(data, length) };
            with_state(|s| s.send(link, chunk));
            0
        }
        METHOD_DISCONNECT => {
            with_state(|s| {
                if let Some((addr, how)) = s.disconnect(link, flag != 0, Instant::now()) {
                    s.spawn_release(addr, how);
                }
                s.kick.notify_one();
            });
            0
        }
        _ => BAD_CALL,
    }
}

// ---------------------------------------------------------------------------
// Events

#[derive(Debug, PartialEq)]
enum Event<'a> {
    Adapter(bool),
    LinkUp {
        link: u64,
        central: bool,
        max_chunk: usize,
    },
    LinkDown(u64),
    Chunk(u64, &'a [u8]),
    Sent(u64, usize),
}

type Emit = Box<dyn FnMut(&Event) + Send>;

fn deliver(callback: EventFn, event: &Event) {
    let none = std::ptr::null();
    let id = |link: u64| i64::try_from(link).unwrap_or(i64::MAX);
    match *event {
        Event::Adapter(on) => callback(EVENT_ADAPTER, 0, i32::from(on), 0, none, 0),
        Event::LinkUp {
            link,
            central,
            max_chunk,
        } => callback(
            EVENT_LINK_UP,
            id(link),
            i32::from(central),
            max_chunk as i64,
            none,
            0,
        ),
        Event::LinkDown(link) => callback(EVENT_LINK_DOWN, id(link), 0, 0, none, 0),
        Event::Chunk(link, data) => {
            callback(EVENT_CHUNK, id(link), 0, 0, data.as_ptr(), data.len())
        }
        Event::Sent(link, count) => callback(EVENT_SENT, id(link), 0, count as i64, none, 0),
    }
}

/// `maxChunk` for an ATT MTU: MTU - 3, at least 20, at most 509.
fn chunk_from_mtu(mtu: usize) -> usize {
    if mtu < DEFAULT_ATT_MTU {
        MIN_CHUNK
    } else {
        (mtu - 3).clamp(MIN_CHUNK, MAX_CHUNK)
    }
}

// ---------------------------------------------------------------------------
// Link bookkeeping (no I/O)

struct LinkInfo {
    central: bool,
    addr: Address,
}

/// Links, connection attempts, bans and back-off.
struct Book {
    /// Increases within the process; numbers are never reused.
    next_link: u64,
    links: HashMap<u64, LinkInfo>,
    /// Central connection attempts in progress.
    connecting: HashSet<Address>,
    /// No central connection to these before the time given.
    backoff: HashMap<Address, Instant>,
    /// Neither direction before the time given.
    bans: HashMap<Address, Instant>,
    /// Addresses where a link was seen to be a member's, until the time
    /// given (the pairing agent lets them pair).
    members: HashMap<Address, Instant>,
    /// Devices FerryBeam has reason to treat as a member's: a link with the
    /// address was seen to be a member's, or the agent let a pairing with it
    /// through. Kept without expiry (the time is of the last sighting, so
    /// that the stalest makes room); only such a device is disconnected when
    /// it is paired and its last link ends ([`undo`]).
    member_devices: HashMap<Address, Instant>,
    /// Pairings the agent let through that have not settled yet.
    pairings: HashMap<Address, Pairing>,
    next_pairing: u64,
}

/// A pairing the agent let through, until [`after_pairing`] has seen how it
/// ended.
struct Pairing {
    /// Tells this pairing's watch from that of a later one with the device.
    serial: u64,
    generation: u64,
    /// FerryBeam itself ended a link or attempt with the device meanwhile.
    cut: bool,
    /// What becomes of the device's connection once the pairing has ended:
    /// a link or attempt that used it ended meanwhile.
    release: Option<Release>,
}

impl Book {
    fn new() -> Self {
        Self {
            next_link: 1,
            links: HashMap::new(),
            connecting: HashSet::new(),
            backoff: HashMap::new(),
            bans: HashMap::new(),
            members: HashMap::new(),
            member_devices: HashMap::new(),
            pairings: HashMap::new(),
            next_pairing: 0,
        }
    }

    /// The agent let a pairing with `addr` go on; returns the number of its
    /// watch. A release kept for an earlier pairing with it stays.
    fn pairing_started(&mut self, addr: Address, generation: u64) -> u64 {
        self.next_pairing += 1;
        let release = self.pairings.remove(&addr).and_then(|p| p.release);
        self.pairings.insert(
            addr,
            Pairing {
                serial: self.next_pairing,
                generation,
                cut: false,
                release,
            },
        );
        self.next_pairing
    }

    /// FerryBeam itself ended a link or attempt with `addr`: a pairing with
    /// it that then does not complete is not the other device's user
    /// declining.
    fn cut_pairing(&mut self, addr: Address) {
        if let Some(pairing) = self.pairings.get_mut(&addr) {
            pairing.cut = true;
        }
    }

    /// Whether undoing `addr`'s connection waits for a pairing with it to
    /// end (cutting the connection would fail the pairing, and the other
    /// device would ask its user again); if so, `how` is kept for then.
    fn hold(&mut self, addr: Address, how: Release) -> bool {
        let Some(pairing) = self.pairings.get_mut(&addr) else {
            return false;
        };
        // A connection this side made is undone more thoroughly: that wins.
        if pairing.release != Some(Release::Central { owned: true }) {
            pairing.release = Some(how);
        }
        true
    }

    /// The watch `serial` saw its pairing with `addr` end: the pairing's
    /// record, unless a later pairing with the device took over.
    fn pairing_ended(&mut self, addr: Address, serial: u64, generation: u64) -> Option<Pairing> {
        let current = self
            .pairings
            .get(&addr)
            .is_some_and(|p| p.serial == serial && p.generation == generation);
        if current {
            self.pairings.remove(&addr)
        } else {
            None
        }
    }

    /// A link with `addr` was seen to be a member's: the address may pair
    /// for 5 minutes, and the device counts as a member's from now on.
    fn saw_member(&mut self, addr: Address, now: Instant) {
        if self.members.len() >= MAX_MEMBERS && !self.members.contains_key(&addr) {
            self.members.retain(|_, until| *until > now);
            let oldest = self
                .members
                .iter()
                .min_by_key(|(_, until)| **until)
                .map(|(addr, _)| *addr);
            if let (true, Some(oldest)) = (self.members.len() >= MAX_MEMBERS, oldest) {
                self.members.remove(&oldest);
            }
        }
        self.members.insert(addr, now + MEMBER_MEMORY);
        self.mark_member_device(addr, now);
    }

    /// Remembers `addr` as a member's device (see `member_devices`).
    fn mark_member_device(&mut self, addr: Address, now: Instant) {
        if self.member_devices.len() >= MAX_MEMBER_DEVICES
            && !self.member_devices.contains_key(&addr)
        {
            let stalest = self
                .member_devices
                .iter()
                .min_by_key(|(_, seen)| **seen)
                .map(|(addr, _)| *addr);
            if let Some(stalest) = stalest {
                self.member_devices.remove(&stalest);
            }
        }
        self.member_devices.insert(addr, now);
    }

    fn member_device(&self, addr: Address) -> bool {
        self.member_devices.contains_key(&addr)
    }

    /// Forgets which addresses were members' (both kinds of memory).
    fn forget_members(&mut self) {
        self.members.clear();
        self.member_devices.clear();
    }

    /// A link with `addr` was a member's within the last 5 minutes.
    fn recent_member(&self, addr: Address, now: Instant) -> bool {
        self.members.get(&addr).is_some_and(|until| *until > now)
    }

    fn count(&self, central: bool) -> usize {
        self.links.values().filter(|l| l.central == central).count()
    }

    fn link_at(&self, addr: Address, central: bool) -> Option<u64> {
        self.links
            .iter()
            .find(|(_, l)| l.central == central && l.addr == addr)
            .map(|(id, _)| *id)
    }

    /// Every link with this device, in either direction.
    fn links_at(&self, addr: Address) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .links
            .iter()
            .filter(|(_, l)| l.addr == addr)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// A link or a connection attempt uses this device's connection.
    fn uses(&self, addr: Address) -> bool {
        self.connecting.contains(&addr) || self.links.values().any(|l| l.addr == addr)
    }

    fn banned(&self, addr: Address, now: Instant) -> bool {
        self.bans.get(&addr).is_some_and(|until| *until > now)
    }

    fn purge(&mut self, now: Instant) {
        if self.backoff.len() + self.bans.len() >= 64 {
            self.backoff.retain(|_, until| *until > now);
            self.bans.retain(|_, until| *until > now);
        }
    }

    fn may_connect(&mut self, addr: Address, now: Instant) -> bool {
        self.purge(now);
        !self.banned(addr, now)
            && !self.backoff.get(&addr).is_some_and(|until| *until > now)
            && !self.connecting.contains(&addr)
            && self.link_at(addr, true).is_none()
            && self.count(true) + self.connecting.len() < MAX_CENTRAL_LINKS
    }

    /// Whether a central that subscribed may become a link. A link that
    /// central already has is dropped by the caller first.
    fn may_accept(&mut self, addr: Address, now: Instant) -> bool {
        self.purge(now);
        !self.banned(addr, now) && self.count(false) < MAX_PERIPHERAL_LINKS
    }

    fn add(&mut self, central: bool, addr: Address) -> u64 {
        let id = self.next_link;
        self.next_link += 1;
        self.links.insert(id, LinkInfo { central, addr });
        id
    }

    /// The core closed the link: with `ban` neither direction for 10 minutes;
    /// a central link's address is also left alone for 30 seconds, so a link
    /// closed to save power is not reopened at once.
    fn closed_by_core(&mut self, id: u64, ban: bool, now: Instant) -> Option<LinkInfo> {
        let info = self.links.remove(&id)?;
        if ban {
            self.bans.insert(info.addr, now + BAN_TIME);
        }
        if info.central {
            self.backoff.insert(info.addr, now + RETRY_AFTER);
        }
        Some(info)
    }

    fn attempt_failed(&mut self, addr: Address, now: Instant) {
        self.connecting.remove(&addr);
        self.backoff.insert(addr, now + RETRY_AFTER);
    }
}

// ---------------------------------------------------------------------------
// State

/// Aborts its task when dropped.
struct TaskGuard(AbortHandle);

impl Drop for TaskGuard {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct LinkIo {
    queue: VecDeque<Vec<u8>>,
    wake: Arc<Notify>,
    task: Option<TaskGuard>,
    /// Central link whose connection this side made (it is undone when the
    /// link ends).
    owned: bool,
    /// Chunks received, for the log line when the link ends.
    received: u64,
    /// Peripheral link: a write socket opened for its central (before or
    /// during the link).
    writes: bool,
    /// Peripheral link: nothing is sent to its central until its write
    /// socket has opened (or [`FIRST_WRITE_WAIT`] passed); see
    /// [`State::first_write_seen`].
    held: bool,
}

/// What to do with a device's connection once its link is gone.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Release {
    /// Our central link; `owned` when this side connected.
    Central { owned: bool },
    /// A central that connected to us.
    Peripheral,
}

struct App {
    _handle: ApplicationHandle,
    _tasks: [TaskGuard; 2],
}

struct State {
    emit_to: Option<Emit>,
    book: Book,
    io: HashMap<u64, LinkIo>,
    /// RX writes per central address that arrived before it was a link.
    early: HashMap<Address, Vec<Vec<u8>>>,
    /// `start` is in effect.
    want: bool,
    /// The last `start` asked for scanning; true again after `reset`.
    want_scan: bool,
    ever_started: bool,
    /// BlueZ runs and the default adapter is powered.
    available: bool,
    /// What `adapter` last reported; `None` reports the next state anew.
    reported: Option<bool>,
    /// Bumped when everything registered with BlueZ or connected is thrown
    /// away (reset, adapter lost); work started before then is discarded.
    generation: u64,
    adapter: Option<Adapter>,
    app: Option<App>,
    adv: Option<AdvertisementHandle>,
    /// The running discovery and its number.
    scan: Option<(u64, TaskGuard)>,
    next_scan: u64,
    rx_tasks: Vec<TaskGuard>,
    /// Number of the registered service, or of the last one dropped: bumped
    /// when a service is registered and when it is dropped, so that events
    /// of an earlier registration find it changed.
    registration: u64,
    /// Why the service should be registered again once the peripheral side
    /// is idle (a paired central's link ended: BlueZ remembers its
    /// subscription and swallows the next one; or links received nothing:
    /// BlueZ's queue of writes is probably stuck).
    idle_reason: Option<&'static str>,
    /// When the service was last registered again for an idle reason.
    last_idle: Option<Instant>,
    /// Peripheral links in a row that ended without a write socket and
    /// without a chunk.
    quiet_links: u32,
    /// Centrals whose write socket opened while they had no link, and when.
    orphans: HashMap<Address, Instant>,
    /// Centrals that subscribed since the service was registered and were
    /// accepted as links: only their next subscription can be swallowed.
    served: HashSet<Address>,
    /// A paired central's subscription went missing: register again even
    /// though other peripheral links end.
    force: bool,
    last_forced: Option<Instant>,
    /// An application handle was dropped: the next registration not before
    /// then.
    app_not_before: Option<Instant>,
    /// A `RegisterApplication` call has not answered yet (also one that the
    /// supervisor stopped waiting for).
    app_in_flight: bool,
    /// The service's own registration failures in a row, and when to try
    /// again.
    app_failures: u32,
    app_retry_at: Option<Instant>,
    /// Advertising and scanning failures in a row, and when to try again.
    failures: u32,
    retry_at: Option<Instant>,
    kick: Arc<Notify>,
    supervising: bool,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let state = STATE.get_or_init(|| Mutex::new(State::new()));
    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard)
}

/// Runs `task`; it ends when the returned guard is dropped, at the latest.
fn spawn(task: impl std::future::Future<Output = ()> + Send + 'static) -> TaskGuard {
    TaskGuard(crate::runtime::runtime().spawn(task).abort_handle())
}

/// Runs `task` to its end.
fn detach(task: impl std::future::Future<Output = ()> + Send + 'static) {
    drop(crate::runtime::runtime().spawn(task));
}

impl State {
    fn new() -> Self {
        Self {
            emit_to: None,
            book: Book::new(),
            io: HashMap::new(),
            early: HashMap::new(),
            want: false,
            want_scan: true,
            ever_started: false,
            available: false,
            reported: None,
            generation: 0,
            adapter: None,
            app: None,
            adv: None,
            scan: None,
            next_scan: 0,
            rx_tasks: Vec::new(),
            registration: 0,
            idle_reason: None,
            last_idle: None,
            quiet_links: 0,
            orphans: HashMap::new(),
            served: HashSet::new(),
            force: false,
            last_forced: None,
            app_not_before: None,
            app_in_flight: false,
            app_failures: 0,
            app_retry_at: None,
            failures: 0,
            retry_at: None,
            kick: Arc::new(Notify::new()),
            supervising: false,
        }
    }

    fn emit(&mut self, event: Event) {
        if let Some(emit) = self.emit_to.as_mut() {
            emit(&event);
        }
    }

    fn supervise(&mut self) {
        if !self.supervising {
            self.supervising = true;
            // Runs for the life of the process.
            detach(supervise(self.kick.clone()));
        }
        self.kick.notify_one();
    }

    fn start(&mut self, scan: bool) {
        if !self.want {
            // The adapter state is reported again after stop / reset.
            self.reported = None;
            self.clear_back_off();
            tracing::info!("start (scan {})", if scan { "on" } else { "off" });
        } else if scan != self.want_scan {
            tracing::info!("scan {}", if scan { "on" } else { "off" });
        }
        self.want = true;
        self.want_scan = scan;
        self.ever_started = true;
    }

    fn stop(&mut self) {
        if self.want {
            self.want = false;
            tracing::info!("stop");
        }
    }

    /// Forgets everything (no `linkDown`) and unregisters from BlueZ. Returns
    /// the devices whose connections should be undone.
    fn reset(&mut self) -> Vec<(Address, Release)> {
        let released = self.drop_links(false);
        tracing::info!("reset ({} links forgotten)", released.len());
        self.drop_registrations();
        self.want = false;
        self.want_scan = true;
        self.reported = None;
        self.clear_back_off();
        let next_link = self.book.next_link;
        self.book = Book::new();
        self.book.next_link = next_link;
        self.generation += 1;
        released
    }

    fn drop_links(&mut self, report: bool) -> Vec<(Address, Release)> {
        let mut ids: Vec<u64> = self.book.links.keys().copied().collect();
        ids.sort_unstable();
        let mut released = Vec::new();
        for id in ids {
            if let Some(info) = self.book.links.remove(&id) {
                let io = self.io.remove(&id);
                if report {
                    self.emit(Event::LinkDown(id));
                }
                let how = if info.central {
                    Release::Central {
                        owned: io.is_some_and(|io| io.owned),
                    }
                } else {
                    Release::Peripheral
                };
                released.push((info.addr, how));
            }
        }
        self.book.connecting.clear();
        released
    }

    fn drop_registrations(&mut self) {
        if self.scan.take().is_some() {
            tracing::info!("scan stopped");
        }
        if self.adv.take().is_some() {
            tracing::info!("advertising stopped");
        }
        if self.app.take().is_some() {
            tracing::info!("service removed");
            self.app_gone(Instant::now());
        }
        self.rx_tasks.clear();
        self.early.clear();
    }

    /// The registered service was dropped, `now`: what belonged to it is
    /// void (BlueZ forgets every subscription it remembered for it, and its
    /// queue of writes), and the next registration waits ([`State::app_dropped`]).
    fn app_gone(&mut self, now: Instant) {
        self.registration += 1;
        self.idle_reason = None;
        self.quiet_links = 0;
        self.force = false;
        self.orphans.clear();
        self.served.clear();
        self.app_dropped(now);
    }

    /// An application handle was dropped, `now` (the registered service, or
    /// one that came when it was no longer wanted): the next registration
    /// waits [`REREGISTER_GAP`].
    fn app_dropped(&mut self, now: Instant) {
        self.app_not_before = Some(now + REREGISTER_GAP);
    }

    /// The service as BlueZ answered `RegisterApplication`, if it is still
    /// wanted (`generation` unchanged, adapter usable, none registered);
    /// returns the new registration's number. Otherwise the caller drops
    /// the handle, which unregisters it.
    fn app_registered(&mut self, generation: u64) -> Option<u64> {
        if self.generation != generation || !self.available || self.app.is_some() {
            return None;
        }
        self.registration += 1;
        // Nothing of the new registration has happened yet.
        self.idle_reason = None;
        self.quiet_links = 0;
        self.force = false;
        self.served.clear();
        self.app_not_before = None;
        Some(self.registration)
    }

    /// Clears the back-off of every registration.
    fn clear_back_off(&mut self) {
        self.failures = 0;
        self.retry_at = None;
        self.app_failures = 0;
        self.app_retry_at = None;
    }

    /// Applies what the supervisor found. `fresh`: BlueZ may have lost what
    /// was registered (it restarted, or the default adapter changed).
    fn set_available(&mut self, usable: bool, fresh: bool) {
        if (self.available && !usable) || fresh {
            // Every link is gone, then the adapter is reported off.
            self.drop_links(true);
            self.drop_registrations();
            self.book.backoff.clear();
            // Every connection is gone with BlueZ or the adapter, so no
            // device is left to disconnect; a member's next link marks its
            // device again.
            self.book.forget_members();
            // Their watches find the generation changed.
            self.book.pairings.clear();
            self.generation += 1;
        }
        if !usable {
            if self.available {
                tracing::info!("adapter unusable");
            }
            self.available = false;
            if self.ever_started && self.reported != Some(false) {
                self.reported = Some(false);
                self.emit(Event::Adapter(false));
            }
            return;
        }
        if !self.available {
            self.available = true;
            self.clear_back_off();
            tracing::info!("adapter usable");
        }
        if self.want && self.reported != Some(true) {
            self.reported = Some(true);
            self.emit(Event::Adapter(true));
        }
    }

    fn needs_polling(&self) -> bool {
        self.want
            || !self.book.links.is_empty()
            || self.app.is_some()
            || self.adv.is_some()
            || self.scan.is_some()
    }

    /// A pairing may come up: Bluetooth is in use.
    fn wants_agent(&self) -> bool {
        self.available && (self.want || !self.book.links.is_empty())
    }

    /// Drops what is no longer needed and says what to register.
    fn plan(&mut self, now: Instant) -> Plan {
        let adv = self.available && self.want;
        let scan = adv && self.want_scan;
        // Unregistering the service would cut off connected centrals.
        let app = self.available && (self.want || self.book.count(false) > 0);
        if !scan && self.scan.take().is_some() {
            tracing::info!("scan stopped");
        }
        if !adv && self.adv.take().is_some() {
            tracing::info!("advertising stopped");
        }
        if !app && self.app.take().is_some() {
            tracing::info!("service removed");
            self.app_gone(now);
        }
        if app && self.app.is_some() {
            if let Some(why) = self.reregistration(now) {
                self.register_again(why, now);
            }
        }
        if self.app_not_before.is_some_and(|at| now >= at) {
            self.app_not_before = None;
        }
        let missing_app = app && self.app.is_none();
        let missing_adv = adv && self.adv.is_none();
        let missing_scan = scan && self.scan.is_none();
        if !missing_app {
            self.app_failures = 0;
            self.app_retry_at = None;
        }
        if !missing_adv && !missing_scan {
            self.failures = 0;
            self.retry_at = None;
        }
        // The service waits only for itself: the gap after the last one was
        // dropped, a call still in flight, and its own failures.
        let plan_app = missing_app
            && self.app_not_before.is_none()
            && !self.app_in_flight
            && self.app_retry_at.is_none_or(|at| now >= at);
        let due = self.retry_at.is_none_or(|at| now >= at);
        Plan {
            generation: self.generation,
            app: plan_app,
            // Advertising a service that is not there would only bring
            // centrals that find nothing.
            adv: missing_adv && due && (self.app.is_some() || plan_app),
            scan: missing_scan && due,
        }
    }

    /// Why the registered service should be registered again now, if it
    /// should: BlueZ forgets the subscriptions it remembers for paired
    /// centrals (and a stuck queue of writes) only with the service.
    /// Without disturbing anyone, for an idle reason ([`State::idle_reason`]),
    /// once the peripheral side is idle: no peripheral link, and no central
    /// that wrote without a link for less than [`ORPHAN_WAIT`] (it may be
    /// subscribing right now); at most every [`IDLE_EVERY`]. By force, at
    /// most every [`FORCED_EVERY`], when a paired central's subscription went
    /// missing.
    fn reregistration(&mut self, now: Instant) -> Option<&'static str> {
        let idle = self.book.count(false) == 0
            && !self
                .orphans
                .values()
                .any(|since| now < *since + ORPHAN_WAIT);
        if let Some(why) = self.idle_reason {
            if idle && self.last_idle.is_none_or(|at| now >= at + IDLE_EVERY) {
                self.last_idle = Some(now);
                return Some(why);
            }
        }
        if self.force && self.last_forced.is_none_or(|at| now >= at + FORCED_EVERY) {
            self.last_forced = Some(now);
            return Some(REASON_SWALLOWED);
        }
        None
    }

    /// A peripheral link with `addr` ended (by itself or closed by the
    /// core), with what its central did: whether a write socket opened for
    /// it and how many chunks it received. [`QUIET_LINKS`] such links in a
    /// row with neither ask for a registration ([`REASON_QUIET`]): BlueZ
    /// asks for a central's write socket at its first write, and once such a
    /// request was answered after its connection had ended, BlueZ asks for
    /// none again and holds every later central's writes until the service
    /// is removed. A write socket that opens starts the count again
    /// ([`State::rx_socket`]); writes on an older one prove nothing.
    fn peripheral_ended(&mut self, addr: Address, writes: bool, received: u64) {
        if !writes && received == 0 {
            self.quiet_links += 1;
            if self.quiet_links >= QUIET_LINKS && self.idle_reason.is_none() {
                tracing::info!(
                    "{QUIET_LINKS} peripheral links in a row ended without receiving anything"
                );
                self.idle_reason = Some(REASON_QUIET);
            }
        }
        self.ask_paired(addr, false);
    }

    /// Whether BlueZ may remember a subscription of the device at `addr`
    /// to this registration once a link with it has ended: always after a
    /// peripheral link; after a `central` one if the device's subscription
    /// became a link since the service was registered (on first contact the
    /// core may keep this side's central link and close the device's own,
    /// whose subscription BlueZ then still holds).
    fn may_keep_subscription(&self, addr: Address, central: bool) -> bool {
        !central || self.served.contains(&addr)
    }

    /// After a link with `addr` ended (`central`: this side's): if BlueZ may
    /// remember the device's subscription, asks BlueZ whether the device is
    /// paired now ([`after_link`]); it may have paired during the link.
    fn ask_paired(&self, addr: Address, central: bool) {
        if !self.may_keep_subscription(addr, central) {
            return;
        }
        if let Some(adapter) = self.adapter.clone() {
            detach(after_link(adapter, addr, self.registration));
        }
    }

    /// BlueZ reports the device of a link of the registration
    /// `registration` that ended as paired ([`State::ask_paired`]): BlueZ
    /// keeps its subscription and would swallow the next one. Nothing if the
    /// service was registered again meanwhile (that forgot it).
    fn paired_link_ended(&mut self, registration: u64) {
        if registration == self.registration {
            self.idle_reason = Some(REASON_PAIRED);
            self.kick.notify_one();
        }
    }

    /// Removes the service so that it is registered again after
    /// [`REREGISTER_GAP`]. The peripheral links end with it (their sockets
    /// are the service's), and their devices' connections are dealt with as
    /// after any link, as are those of centrals that wrote without a link.
    fn register_again(&mut self, why: &str, now: Instant) {
        tracing::info!("service removed to register it again ({why})");
        let mut ids: Vec<u64> = self
            .book
            .links
            .iter()
            .filter(|(_, l)| !l.central)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        // Not counted as links that ended (the service goes with them).
        let mut released: Vec<(Address, Release)> = ids
            .into_iter()
            .filter_map(|id| self.end_link(id, "service registered again", false))
            .collect();
        released.extend(self.orphans.keys().map(|addr| (*addr, Release::Peripheral)));
        self.app = None;
        self.rx_tasks.clear();
        self.early.clear();
        self.app_gone(now);
        for (addr, how) in released {
            self.spawn_release(addr, how);
        }
    }

    /// When the supervisor has something to do next without being kicked.
    /// Only times still to come: what is due now was kicked for.
    fn wake_at(&self, now: Instant) -> Option<Instant> {
        let mut idle = Vec::new();
        if self.idle_reason.is_some() {
            idle.extend(self.orphans.values().map(|since| *since + ORPHAN_WAIT));
            idle.extend(self.last_idle.map(|at| at + IDLE_EVERY));
        }
        let forced = self
            .force
            .then(|| self.last_forced.map(|at| at + FORCED_EVERY))
            .flatten();
        [
            self.retry_at,
            self.app_retry_at,
            self.app_not_before,
            forced,
        ]
        .into_iter()
        .flatten()
        .chain(idle)
        .filter(|at| *at > now)
        .min()
    }

    /// Whether `addr` still has the write socket that opened without a link
    /// at `since` in the registration `registration`, and still no link.
    fn still_orphan(&self, addr: Address, since: Instant, registration: u64) -> bool {
        self.registration == registration
            && self.orphans.get(&addr) == Some(&since)
            && self.book.link_at(addr, false).is_none()
    }

    /// Whether a central's subscription to TX of the registration
    /// `registration`, `now`, becomes a link (the caller adds it). Not if
    /// that registration is gone (an event that waited for the state's lock
    /// while the service was removed: its socket is dead), and not if the
    /// central is refused (banned, or the limit is reached; it is then
    /// disconnected unless the user paired or trusted it). A link the central
    /// already has ends first.
    fn accept_subscriber(&mut self, addr: Address, registration: u64, now: Instant) -> bool {
        if self.registration != registration || !self.available {
            return false;
        }
        if let Some(old) = self.book.link_at(addr, false) {
            self.link_lost(old, "subscribed again");
        }
        if !self.book.may_accept(addr, now) {
            // Dropping the socket leaves it unserved; disconnecting frees
            // the central to try elsewhere. Not recorded as served: its
            // write socket without a link is no reason to register again.
            tracing::info!("subscriber refused (banned or {MAX_PERIPHERAL_LINKS} links)");
            self.spawn_release(addr, Release::Peripheral);
            return false;
        }
        self.subscribed_from(addr);
        true
    }

    /// A central's subscription became a link (BlueZ now remembers the
    /// subscription for it).
    fn subscribed_from(&mut self, addr: Address) {
        if self.served.len() < MAX_SERVED {
            self.served.insert(addr);
        }
    }

    /// The watch of a paired central's write socket without a link found it
    /// still so after [`ORPHAN_WAIT`], `now`. If the central's subscription
    /// became a link since the service was registered, BlueZ swallowed its
    /// next subscription. If not, registering again would change nothing for
    /// it (it keeps a link from before, which it alone can end), so nothing
    /// is forced; nor for a central that would be refused anyway.
    fn swallowed(&mut self, addr: Address, since: Instant, registration: u64, now: Instant) {
        if !self.still_orphan(addr, since, registration) {
            return;
        }
        let wait = ORPHAN_WAIT.as_secs();
        if !self.book.may_accept(addr, now) {
            tracing::info!(
                "write socket of a paired central without a link for {wait} s; \
                 it would be refused (banned or {MAX_PERIPHERAL_LINKS} links)"
            );
        } else if self.served.contains(&addr) {
            tracing::info!(
                "write socket of a paired central without a link for {wait} s: \
                 its subscription did not arrive"
            );
            self.force = true;
            self.kick.notify_one();
        } else {
            tracing::info!(
                "write socket of a paired central without a link for {wait} s; \
                 it has not subscribed since the service was registered"
            );
        }
    }

    fn failed(&mut self, what: &str, now: Instant) {
        let delay = self.back_off(now);
        tracing::warn!("{what} failed; again in {} s", delay.as_secs());
    }

    /// Registering and scanning wait a while (doubling each time) before
    /// they are tried again.
    fn back_off(&mut self, now: Instant) -> Duration {
        let delay = restart_delay(self.failures);
        self.failures += 1;
        self.retry_at = Some(now + delay);
        delay
    }

    /// The service's registration failed (or did not answer in time): it
    /// waits on its own back-off, which advertising and scanning do not
    /// share.
    fn app_failed(&mut self, now: Instant) {
        let delay = restart_delay(self.app_failures);
        self.app_failures += 1;
        self.app_retry_at = Some(now + delay);
        tracing::warn!(
            "service registration failed; again in {} s",
            delay.as_secs()
        );
    }

    fn add_link(
        &mut self,
        central: bool,
        addr: Address,
        max_chunk: usize,
        owned: bool,
    ) -> (u64, Arc<Notify>) {
        let id = self.book.add(central, addr);
        let wake = Arc::new(Notify::new());
        // A central whose write socket opened before its subscription.
        let writes = !central && self.orphans.contains_key(&addr);
        self.io.insert(
            id,
            LinkIo {
                queue: VecDeque::new(),
                wake: wake.clone(),
                task: None,
                owned,
                received: 0,
                writes,
                held: !central && !writes,
            },
        );
        tracing::info!(
            "link {id} up ({}, maxChunk {max_chunk})",
            if central { "central" } else { "peripheral" }
        );
        self.emit(Event::LinkUp {
            link: id,
            central,
            max_chunk,
        });
        if !central {
            self.orphans.remove(&addr);
            let early = self.early.remove(&addr).unwrap_or_default();
            if !early.is_empty() {
                tracing::info!("link {id}: {} earlier writes delivered", early.len());
            }
            for chunk in early {
                self.pass_on(id, &chunk);
            }
        }
        (id, wake)
    }

    /// Hands a received chunk of a live link to the core.
    fn pass_on(&mut self, id: u64, data: &[u8]) {
        if let Some(io) = self.io.get_mut(&id) {
            io.received += 1;
        }
        self.emit(Event::Chunk(id, data));
    }

    /// The end of a link's log line: how many chunks it received (none at
    /// all on a peripheral link means no write ever reached it).
    fn tally(io: Option<&LinkIo>) -> String {
        match io {
            Some(io) => format!("{} chunks received", io.received),
            None => "nothing received".to_string(),
        }
    }

    fn set_task(&mut self, id: u64, task: TaskGuard) {
        if let Some(io) = self.io.get_mut(&id) {
            io.task = Some(task);
        }
    }

    /// The link ended on its own (the other side, the system).
    fn link_lost(&mut self, id: u64, why: &str) -> Option<(Address, Release)> {
        self.end_link(id, why, true)
    }

    /// Ends a link that the core did not close; `counted`: as a link that
    /// ended, for the rules of registering again (not when the service
    /// is being removed anyway).
    fn end_link(&mut self, id: u64, why: &str, counted: bool) -> Option<(Address, Release)> {
        let info = self.book.links.remove(&id)?;
        let io = self.io.remove(&id);
        tracing::info!(
            "link {id} down ({}, {why}; {})",
            if info.central {
                "central"
            } else {
                "peripheral"
            },
            Self::tally(io.as_ref())
        );
        self.emit(Event::LinkDown(id));
        self.kick.notify_one();
        let how = if info.central {
            if counted {
                self.ask_paired(info.addr, true);
            }
            Release::Central {
                owned: io.is_some_and(|io| io.owned),
            }
        } else {
            if counted {
                let (writes, received) = io
                    .as_ref()
                    .map_or((false, 0), |io| (io.writes, io.received));
                self.peripheral_ended(info.addr, writes, received);
            }
            Release::Peripheral
        };
        Some((info.addr, how))
    }

    fn disconnect(&mut self, id: u64, ban: bool, now: Instant) -> Option<(Address, Release)> {
        let info = self.book.closed_by_core(id, ban, now)?;
        self.book.cut_pairing(info.addr);
        let io = self.io.remove(&id);
        tracing::info!(
            "link {id} disconnected{} ({})",
            if ban { " with ban" } else { "" },
            Self::tally(io.as_ref())
        );
        self.emit(Event::LinkDown(id));
        let how = if info.central {
            self.ask_paired(info.addr, true);
            Release::Central {
                owned: io.is_some_and(|io| io.owned),
            }
        } else {
            let (writes, received) = io
                .as_ref()
                .map_or((false, 0), |io| (io.writes, io.received));
            self.peripheral_ended(info.addr, writes, received);
            Release::Peripheral
        };
        Some((info.addr, how))
    }

    fn send(&mut self, id: u64, chunk: &[u8]) {
        if let Some(io) = self.io.get_mut(&id) {
            if io.queue.len() < MAX_QUEUED_CHUNKS {
                io.queue.push_back(chunk.to_vec());
                io.wake.notify_one();
            }
        }
    }

    /// What the link's task may write now (nothing while the link is held).
    fn take_queue(&mut self, id: u64) -> VecDeque<Vec<u8>> {
        self.io
            .get_mut(&id)
            .filter(|io| !io.held)
            .map(|io| std::mem::take(&mut io.queue))
            .unwrap_or_default()
    }

    /// A peripheral link's central has written (its write socket opened), or
    /// `waited` [`FIRST_WRITE_WAIT`] without: what the core queued for it
    /// goes out from now on.
    ///
    /// Why a peripheral link holds its chunks until then: BlueZ asks for a
    /// central's write socket at its first write and keeps writes that come
    /// in meanwhile in a queue, but keeps each of them as a pointer into its
    /// ATT receive buffer, which the next write overwrites
    /// (`pending_write_new` in `src/gatt-database.c`, 5.64 to 5.85). Two
    /// writes in that window reach the socket as the second one twice, the
    /// first cut to its own length. A central that has this side's `HELLO`
    /// sends its own `HELLO` and its `AUTH` back to back (an iPhone in the
    /// same connection event), and the `HELLO` is lost. Every FerryBeam
    /// central sends its `HELLO` as soon as it has subscribed and nothing
    /// else before it has this side's, so holding this side's `HELLO` until
    /// the first write went through keeps that write alone in the window.
    fn first_write_seen(&mut self, id: u64, waited: bool) {
        if let Some(io) = self.io.get_mut(&id).filter(|io| io.held) {
            io.held = false;
            io.wake.notify_one();
            if waited {
                tracing::info!(
                    "link {id}: no write from its central within {} s; sending anyway",
                    FIRST_WRITE_WAIT.as_secs()
                );
            }
        }
    }

    /// Puts back what could not be written yet, ahead of what was queued
    /// meanwhile.
    fn put_back(&mut self, id: u64, mut rest: VecDeque<Vec<u8>>) {
        if let Some(io) = self.io.get_mut(&id) {
            rest.append(&mut io.queue);
            io.queue = rest;
        }
    }

    fn has_queued(&self, id: u64) -> bool {
        self.io
            .get(&id)
            .is_some_and(|io| !io.held && !io.queue.is_empty())
    }

    fn sent(&mut self, id: u64, count: usize) {
        if self.book.links.contains_key(&id) {
            self.emit(Event::Sent(id, count));
        }
    }

    fn chunk(&mut self, id: u64, data: &[u8]) {
        if self.book.links.contains_key(&id) {
            self.pass_on(id, data);
        }
    }

    /// An RX write from a central, by its address.
    fn rx(&mut self, addr: Address, data: &[u8]) {
        if let Some(id) = self.book.link_at(addr, false) {
            self.pass_on(id, data);
            return;
        }
        // Beyond these bounds writes are dropped without a log line each: only
        // a misbehaving central gets there.
        if self.early.len() >= MAX_EARLY_DEVICES && !self.early.contains_key(&addr) {
            return;
        }
        let early = self.early.entry(addr).or_default();
        if early.len() < MAX_EARLY_CHUNKS {
            early.push(data.to_vec());
        }
    }

    /// A central's RX write socket opened (`open`) or closed, `now`. Writes
    /// kept for it that no link took are dropped with the socket. Returns
    /// when a socket opened for a central without a link (which is then
    /// watched: [`State::swallowed`]).
    fn rx_socket(&mut self, addr: Address, open: bool, now: Instant) -> Option<Instant> {
        let link = self.book.link_at(addr, false);
        let whose = link.map_or("a central without a link".to_string(), |id| {
            format!("link {id}")
        });
        if open {
            tracing::info!("write socket opened for {whose}");
            // BlueZ's queue of writes is not stuck.
            self.quiet_links = 0;
            if self.idle_reason == Some(REASON_QUIET) {
                self.idle_reason = None;
            }
            if let Some(id) = link {
                if let Some(io) = self.io.get_mut(&id) {
                    io.writes = true;
                }
                self.first_write_seen(id, false);
            }
            if link.is_some()
                || (self.orphans.len() >= MAX_ORPHANS && !self.orphans.contains_key(&addr))
            {
                return None;
            }
            self.orphans.insert(addr, now);
            return Some(now);
        }
        self.orphans.remove(&addr);
        let kept = self.early.remove(&addr).map_or(0, |early| early.len());
        if kept > 0 {
            tracing::info!("write socket closed for {whose}; {kept} earlier writes dropped");
        } else {
            tracing::info!("write socket closed for {whose}");
        }
        None
    }

    /// Whether a discovered device may be connected to now.
    fn may_connect(&mut self, addr: Address, generation: u64, now: Instant) -> bool {
        generation == self.generation
            && self.available
            && self.want
            && self.want_scan
            && self.book.may_connect(addr, now)
    }

    fn spawn_release(&self, addr: Address, how: Release) {
        if let Some(adapter) = self.adapter.clone() {
            detach(release(adapter, addr, how));
        }
    }

    /// The agent let a pairing with `addr` go on: watch how it ends. Until
    /// then the device's connection is not undone ([`release`]). Without an
    /// adapter nothing would settle it, so it is not recorded. The device
    /// counts as a member's from now on.
    fn paired_through_agent(&mut self, addr: Address) {
        self.book.mark_member_device(addr, Instant::now());
        if let Some(adapter) = self.adapter.clone() {
            let serial = self.book.pairing_started(addr, self.generation);
            detach(after_pairing(adapter, addr, serial, self.generation));
        }
    }

    /// The watch `serial` of a pairing with `addr` saw it end (`paired`, or
    /// not within [`PAIR_SETTLE`]). Bans the device when the pairing failed
    /// by itself, which is the other device's user declining: every new
    /// connection would ask that user again. Not when FerryBeam ended the
    /// device's link or attempt meanwhile, and nothing at all once the
    /// generation changed (reset clears bans; the adapter is another).
    /// Returns what to do with the device's connection now.
    fn pairing_settled(
        &mut self,
        addr: Address,
        serial: u64,
        generation: u64,
        paired: bool,
        now: Instant,
    ) -> Option<Release> {
        if generation != self.generation {
            tracing::info!("pairing watch ended: Bluetooth was reset or the adapter lost");
            return None;
        }
        // Otherwise a later pairing with the device has its own watch.
        let pairing = self.book.pairing_ended(addr, serial, generation)?;
        if paired {
            tracing::info!("paired");
        } else if pairing.cut {
            tracing::info!(
                "pairing did not complete after FerryBeam ended the device's link; no ban"
            );
        } else {
            tracing::info!(
                "pairing did not complete; leaving the device alone for {} min",
                BAN_TIME.as_secs() / 60
            );
            self.book.bans.insert(addr, now + BAN_TIME);
        }
        pairing.release
    }
}

/// The wait after `failures` earlier failures in a row: [`RESTART_DELAY`],
/// doubling up to about 5 minutes.
fn restart_delay(failures: u32) -> Duration {
    RESTART_DELAY * (1 << failures.min(6))
}

struct Plan {
    generation: u64,
    app: bool,
    adv: bool,
    scan: bool,
}

// ---------------------------------------------------------------------------
// Supervisor: BlueZ availability and registrations

/// The connections to the system bus and BlueZ, kept between probes.
#[derive(Default)]
struct Bus {
    names: Option<(Arc<SyncConnection>, TaskGuard)>,
    owner: Option<String>,
    session: Option<Session>,
    adapter: Option<Adapter>,
    agent: Option<AgentReg>,
    /// BlueZ went away while the agent was registered. bluetoothd does not
    /// reset the adapter's pairable flag when it starts, so until the agent
    /// is registered again that flag may still be this program's and says
    /// nothing about other agents.
    agent_lost: bool,
    /// Registration failures in a row, and when to try again.
    agent_failures: u32,
    agent_retry_at: Option<Instant>,
    /// What was last logged about the agent, so each state is logged once.
    agent_note: &'static str,
}

impl Bus {
    /// The unique bus name of BlueZ, if it runs. Asked of the bus itself, so
    /// a stopped `bluetooth` service is not started by D-Bus activation.
    async fn bluez_owner(&mut self) -> Option<String> {
        if self.names.is_none() {
            let (resource, connection) =
                tokio::task::spawn_blocking(dbus_tokio::connection::new_system_sync)
                    .await
                    .ok()?
                    .ok()?;
            let task = spawn(async move {
                let _ = resource.await;
            });
            self.names = Some((connection, task));
        }
        let connection = self.names.as_ref()?.0.clone();
        let proxy = dbus::nonblock::Proxy::new(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            DBUS_TIMEOUT,
            connection,
        );
        let reply: Result<(String,), dbus::Error> = proxy
            .method_call("org.freedesktop.DBus", "GetNameOwner", ("org.bluez",))
            .await;
        match reply {
            Ok((owner,)) => Some(owner),
            Err(e) => {
                if e.name() != Some("org.freedesktop.DBus.Error.NameHasNoOwner") {
                    // The bus connection itself may be gone: start over.
                    self.names = None;
                    self.session = None;
                }
                None
            }
        }
    }

    /// The default adapter if it is usable, and whether BlueZ may have lost
    /// what was registered since the last probe.
    async fn probe(&mut self) -> (Option<Adapter>, bool) {
        let owner = self.bluez_owner().await;
        let mut fresh = false;
        if owner != self.owner {
            fresh = self.owner.is_some() && owner.is_some();
            self.owner = owner.clone();
            self.adapter = None;
            // A BlueZ that (re)started may take the agent.
            self.agent_failures = 0;
            self.agent_retry_at = None;
        }
        if owner.is_none() {
            return (None, false);
        }
        if self.session.is_none() {
            match timeout(DBUS_TIMEOUT, Session::new()).await {
                Ok(Ok(session)) => self.session = Some(session),
                _ => return (None, fresh),
            }
        }
        if let Some(adapter) = &self.adapter {
            if let Ok(Ok(powered)) = timeout(DBUS_TIMEOUT, adapter.is_powered()).await {
                return (powered.then(|| adapter.clone()), fresh);
            }
        }
        let Some(session) = self.session.as_ref() else {
            return (None, fresh);
        };
        let adapter = match timeout(DBUS_TIMEOUT, session.default_adapter()).await {
            Ok(Ok(adapter)) => adapter,
            Ok(Err(_)) => {
                self.adapter = None;
                return (None, fresh);
            }
            Err(_) => {
                self.session = None;
                return (None, fresh);
            }
        };
        if self
            .adapter
            .as_ref()
            .is_some_and(|old| old.name() != adapter.name())
        {
            fresh = true;
        }
        self.adapter = Some(adapter.clone());
        match timeout(DBUS_TIMEOUT, adapter.is_powered()).await {
            Ok(Ok(true)) => (Some(adapter), fresh),
            _ => (None, fresh),
        }
    }
}

async fn supervise(kick: Arc<Notify>) {
    let mut bus = Bus::default();
    loop {
        step(&mut bus).await;
        let now = Instant::now();
        let (poll, wake_at) = with_state(|s| (s.needs_polling(), s.wake_at(now)));
        let mut wait = if poll {
            POLL_PERIOD
        } else {
            Duration::from_secs(3600)
        };
        if let Some(at) = wake_at {
            wait = wait.min(at.saturating_duration_since(now));
        }
        tokio::select! {
            () = kick.notified() => {}
            () = tokio::time::sleep(wait) => {}
        }
    }
}

async fn step(bus: &mut Bus) {
    if !with_state(|s| s.needs_polling()) {
        bus.sync_agent(None).await;
        return;
    }
    let (adapter, fresh) = bus.probe().await;
    let (plan, agent) = with_state(|s| {
        s.adapter = adapter.clone();
        s.set_available(adapter.is_some(), fresh);
        (s.plan(Instant::now()), s.wants_agent())
    });
    note_members();
    bus.sync_agent(adapter.as_ref().filter(|_| agent)).await;
    let Some(adapter) = adapter else { return };

    let app = !plan.app || register_app(&adapter, plan.generation).await;
    if plan.adv && app {
        register_adv(&adapter, plan.generation).await;
    }
    if plan.scan {
        start_scan(&adapter, plan.generation).await;
    }
}

/// What a registration attempt came to.
enum Served {
    Done(
        ApplicationHandle,
        CharacteristicControl,
        CharacteristicControl,
    ),
    /// BlueZ answered no, or the call failed.
    Refused,
}

/// Registers the service wherever BlueZ puts it (BlueZ takes the handles
/// after the highest it has given out; docs/architecture/bluetooth.md,
/// section 10). Not bounded in time: bluer's own D-Bus timeout ends it.
async fn serve(adapter: Adapter) -> Served {
    let (rx_control, rx_handle) = characteristic_control();
    let (tx_control, tx_handle) = characteristic_control();
    let app = Application {
        services: vec![Service {
            uuid: SERVICE_UUID,
            primary: true,
            characteristics: vec![
                Characteristic {
                    uuid: TX_UUID,
                    notify: Some(CharacteristicNotify {
                        notify: true,
                        method: CharacteristicNotifyMethod::Io,
                        ..Default::default()
                    }),
                    control_handle: tx_handle,
                    ..Default::default()
                },
                Characteristic {
                    uuid: RX_UUID,
                    write: Some(CharacteristicWrite {
                        write_without_response: true,
                        method: CharacteristicWriteMethod::Io,
                        ..Default::default()
                    }),
                    control_handle: rx_handle,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    match adapter.serve_gatt_application(app).await {
        Ok(handle) => Served::Done(handle, rx_control, tx_control),
        Err(_) => Served::Refused,
    }
}

/// Registers the service; returns whether it is registered (or no longer
/// wanted). The call runs in a task of its own and is waited for
/// [`DBUS_TIMEOUT`]: one that answers later may still have registered the
/// service (dropping bluer's future would leave that registration with
/// nothing to unregister it), so its handle is dropped when it comes, and
/// no other registration starts meanwhile.
async fn register_app(adapter: &Adapter, generation: u64) -> bool {
    with_state(|s| s.app_in_flight = true);
    let mut call = crate::runtime::runtime().spawn(serve(adapter.clone()));
    let served = match timeout(DBUS_TIMEOUT, &mut call).await {
        Ok(Ok(served)) => served,
        Ok(Err(_)) => Served::Refused,
        Err(_) => {
            detach(async move {
                let late = call.await;
                with_state(|s| {
                    s.app_in_flight = false;
                    if let Ok(Served::Done(handle, ..)) = late {
                        drop(handle);
                        tracing::info!("service registration answered late; dropped");
                        s.app_dropped(Instant::now());
                    }
                    s.kick.notify_one();
                });
            });
            with_state(|s| s.app_failed(Instant::now()));
            return false;
        }
    };
    with_state(|s| {
        s.app_in_flight = false;
        match served {
            Served::Done(handle, rx_control, tx_control) => {
                match s.app_registered(generation) {
                    Some(serial) => {
                        s.app = Some(App {
                            _handle: handle,
                            _tasks: [
                                spawn(serve_rx(rx_control, serial)),
                                spawn(serve_tx(tx_control, serial)),
                            ],
                        });
                        tracing::info!("service registered");
                    }
                    None => {
                        // Unregisters it.
                        drop(handle);
                        s.app_dropped(Instant::now());
                        s.kick.notify_one();
                    }
                }
                true
            }
            Served::Refused => {
                s.app_failed(Instant::now());
                false
            }
        }
    })
}

async fn register_adv(adapter: &Adapter, generation: u64) {
    // Only the service UUID: no name, nothing that tells devices apart.
    // `discoverable` only sets the advertisement's flags, not the adapter's.
    let advertisement = Advertisement {
        advertisement_type: bluer::adv::Type::Peripheral,
        service_uuids: BTreeSet::from([SERVICE_UUID]),
        discoverable: Some(true),
        ..Default::default()
    };
    let result = timeout(DBUS_TIMEOUT, adapter.advertise(advertisement)).await;
    with_state(|s| match result {
        Ok(Ok(handle)) => {
            if s.generation == generation && s.available && s.want && s.adv.is_none() {
                s.adv = Some(handle);
                tracing::info!("advertising started");
            }
        }
        _ => s.failed("advertising", Instant::now()),
    });
}

async fn start_scan(adapter: &Adapter, generation: u64) {
    let filter = DiscoveryFilter {
        uuids: HashSet::from([SERVICE_UUID]),
        transport: DiscoveryTransport::Le,
        ..Default::default()
    };
    let result = match adapter.set_discovery_filter(filter).await {
        Ok(()) => timeout(DBUS_TIMEOUT, adapter.discover_devices_with_changes())
            .await
            .ok()
            .and_then(Result::ok),
        Err(_) => None,
    };
    with_state(|s| match result {
        Some(events) => {
            if s.generation == generation
                && s.available
                && s.want
                && s.want_scan
                && s.scan.is_none()
            {
                s.next_scan += 1;
                let id = s.next_scan;
                s.scan = Some((id, spawn(discover(adapter.clone(), events, id, generation))));
                tracing::info!("scan started");
            }
        }
        None => s.failed("scan", Instant::now()),
    });
}

// ---------------------------------------------------------------------------
// Pairing agent
//
// BlueZ reads some things from every device it is connected to, whoever made
// the connection (its battery plugin reads the battery level). A device that
// answers "pair first" (an iPhone does) makes BlueZ start the system's
// pairing, and the phone asks its user. When that pairing fails, BlueZ
// disconnects the device two seconds later, and a pairing fails whenever no
// agent confirms it: without a default agent the adapter does not even take
// part in bonding. None of this can be switched off per device or per
// program, so the pairing has to succeed once; the bond then makes later
// connections encrypted from the start and nothing is asked again.

/// Says whether a link belongs to a member of the circle (the core knows).
pub(crate) type MemberCheck = Arc<dyn Fn(u32) -> bool + Send + Sync>;

static MEMBER_CHECK: Mutex<Option<MemberCheck>> = Mutex::new(None);
/// Bumped when BlueZ withdraws a request it made to the agent.
static AGENT_CANCELS: AtomicU64 = AtomicU64::new(0);

/// Sets who answers "is this link a member's". Without it no pairing is
/// accepted. The addresses and devices remembered as members' are
/// forgotten: they were another node's answers.
pub(crate) fn set_member_check(check: Option<MemberCheck>) {
    *MEMBER_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = check;
    with_state(|s| s.book.forget_members());
}

/// Remembers the addresses of the links the core recognizes as members' now.
/// The core tells nobody when it recognizes a link, so it is asked, outside
/// the state's lock.
fn note_members() {
    let (generation, links) = with_state(|s| {
        let links: Vec<(u64, Address)> = s.book.links.iter().map(|(id, l)| (*id, l.addr)).collect();
        (s.generation, links)
    });
    let members: Vec<Address> = links
        .into_iter()
        .filter(|(id, _)| is_member(*id))
        .map(|(_, addr)| addr)
        .collect();
    if members.is_empty() {
        return;
    }
    with_state(|s| {
        if s.generation == generation {
            let now = Instant::now();
            for addr in members {
                s.book.saw_member(addr, now);
            }
        }
    });
}

fn is_member(link: u64) -> bool {
    let check = MEMBER_CHECK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    match (check, u32::try_from(link)) {
        (Some(check), Ok(link)) => check(link),
        _ => false,
    }
}

fn rejected() -> MethodErr {
    MethodErr::from(("org.bluez.Error.Rejected", "Rejected"))
}

/// The address in a BlueZ device path of `adapter`
/// (`/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF`).
fn device_in_path(path: &str, adapter: &str) -> Option<Address> {
    let (name, device) = path.strip_prefix("/org/bluez/")?.split_once('/')?;
    if name != adapter {
        return None;
    }
    device.strip_prefix("dev_")?.replace('_', ":").parse().ok()
}

/// Answers BlueZ's question whether the pairing with `device` may go on:
/// yes once a link with that device is a member's, or one with its address
/// was within the last 5 minutes; no otherwise.
///
/// The memory is there because BlueZ starts the pairing a second or two
/// after connecting, usually before the link's handshake has finished, and
/// the handshake cannot finish while the pairing is pending (as a central the
/// phone sends nothing until paired; as a central this side has no sockets
/// yet). The first connection's link gets recognized but its pairing is torn
/// down with it; the next connection's pairing comes before its link is
/// recognized. The phone's address stays the same for about 15 minutes.
async fn decide(from_bluez: bool, adapter: &str, device: &str) -> Result<(), MethodErr> {
    // Only BlueZ asks (the bus lets only root call agents); anything else
    // gets no answer worth having.
    let addr = if from_bluez {
        device_in_path(device, adapter)
    } else {
        None
    };
    let Some(addr) = addr else {
        return Err(rejected());
    };
    let cancels = AGENT_CANCELS.load(Ordering::Relaxed);
    let asked = with_state(|s| s.generation);
    let deadline = Instant::now() + PAIR_WAIT;
    loop {
        let (generation, links) = with_state(|s| (s.generation, s.book.links_at(addr)));
        if let Some(link) = links.into_iter().find(|link| is_member(*link)) {
            // The link may have been forgotten while the core was asked.
            let accepted = with_state(|s| {
                if s.generation != generation {
                    return false;
                }
                s.book.saw_member(addr, Instant::now());
                s.paired_through_agent(addr);
                true
            });
            if accepted {
                tracing::info!("pairing accepted for the device of link {link}");
                return Ok(());
            }
            continue;
        }
        let accepted = with_state(|s| {
            let recent = s.book.recent_member(addr, Instant::now());
            if recent {
                s.paired_through_agent(addr);
            }
            recent
        });
        if accepted {
            tracing::info!(
                "pairing accepted: the address was a member's within the last {} min",
                MEMBER_MEMORY.as_secs() / 60
            );
            return Ok(());
        }
        if AGENT_CANCELS.load(Ordering::Relaxed) != cancels {
            tracing::info!("pairing request withdrawn");
            return Err(rejected());
        }
        if Instant::now() >= deadline {
            tracing::info!("pairing refused: no link of a member with that device");
            // BlueZ disconnects it now; do not connect right back (unless
            // a reset or the adapter's loss cleared the back-offs meanwhile).
            with_state(|s| {
                if s.generation == asked {
                    s.book.backoff.insert(addr, Instant::now() + RETRY_AFTER);
                }
            });
            return Err(rejected());
        }
        tokio::time::sleep(PAIR_POLL).await;
    }
}

/// Watches a pairing the agent let through (the watch `serial`, in
/// `generation`) until it completes or [`PAIR_SETTLE`] has passed, then
/// settles it ([`State::pairing_settled`]) and undoes the device's
/// connection if a link or attempt that used it ended meanwhile.
async fn after_pairing(adapter: Adapter, addr: Address, serial: u64, generation: u64) {
    let paired = match adapter.device(addr) {
        Ok(device) => completes(&device).await,
        Err(_) => false,
    };
    let held = with_state(|s| s.pairing_settled(addr, serial, generation, paired, Instant::now()));
    if let Some(how) = held {
        release(adapter, addr, how).await;
    }
}

/// Whether the device shows as paired within [`PAIR_SETTLE`].
async fn completes(device: &Device) -> bool {
    let start = Instant::now();
    loop {
        if let Ok(Ok(true)) = timeout(DBUS_TIMEOUT, device.is_paired()).await {
            return true;
        }
        let elapsed = start.elapsed();
        if elapsed >= PAIR_SETTLE {
            return false;
        }
        let poll = if elapsed < SETTLE_FAST_FOR {
            SETTLE_POLL_FAST
        } else {
            SETTLE_POLL
        };
        tokio::time::sleep(poll.min(PAIR_SETTLE - elapsed)).await;
    }
}

/// The agent as registered with BlueZ, on a bus connection of its own.
/// Dropped without [`AgentReg::close`] (a registration cut short), it closes
/// itself in a task of its own: the connection and the handler hold each
/// other until the handler is taken out, and an agent left registered, maybe
/// as the default one, would leave pairings nobody answers.
struct AgentReg {
    connection: Arc<SyncConnection>,
    /// Taken out on closing.
    receive: Option<dbus::channel::Token>,
    /// `RegisterAgent` may have reached BlueZ.
    registered: bool,
    /// BlueZ's bus name and the adapter this registration is for.
    bluez: String,
    adapter: String,
    /// The connection's I/O; it ends after the closing.
    io: Option<TaskGuard>,
}

impl Drop for AgentReg {
    fn drop(&mut self) {
        if let Some(closing) = self.closing() {
            detach(closing);
        }
    }
}

impl AgentReg {
    /// Registers the agent with the BlueZ at `bluez` and makes it the
    /// default one (the one asked about pairings nobody here started).
    /// Takes at most [`DBUS_TIMEOUT`] and twice [`AGENT_CALL_TIMEOUT`].
    async fn register(bluez: String, adapter: String) -> Option<AgentReg> {
        // A connection that comes after the wait is dropped unused, which
        // frees it: nothing holds it yet.
        let (resource, connection) = timeout(
            DBUS_TIMEOUT,
            tokio::task::spawn_blocking(dbus_tokio::connection::new_system_sync),
        )
        .await
        .ok()?
        .ok()?
        .ok()?;
        let io = spawn(async move {
            let _ = resource.await;
        });
        let mut crossroads = Crossroads::new();
        crossroads.set_async_support(Some((
            connection.clone(),
            Box::new(|task| drop(crate::runtime::runtime().spawn(task))),
        )));
        let interface = agent_interface(&mut crossroads, bluez.clone(), adapter.clone());
        crossroads.insert(AGENT_PATH, &[interface], ());
        let receive = connection.start_receive(
            MatchRule::new_method_call(),
            Box::new(move |message, connection| {
                let _ = crossroads.handle_message(message, connection);
                true
            }),
        );
        // From here on, whatever happens, the registration is closed.
        let mut agent = AgentReg {
            connection,
            receive: Some(receive),
            registered: false,
            bluez,
            adapter,
            io: Some(io),
        };
        let manager = agent.manager(AGENT_CALL_TIMEOUT);
        // Also when no answer comes in time: BlueZ may have registered it
        // (and the first agent registered becomes the default one at once).
        agent.registered = true;
        let registered: Result<(), dbus::Error> = manager
            .method_call(
                "org.bluez.AgentManager1",
                "RegisterAgent",
                (dbus::Path::from(AGENT_PATH), AGENT_CAPABILITY),
            )
            .await;
        if registered.is_err() {
            agent.close().await;
            return None;
        }
        let default: Result<(), dbus::Error> = manager
            .method_call(
                "org.bluez.AgentManager1",
                "RequestDefaultAgent",
                (dbus::Path::from(AGENT_PATH),),
            )
            .await;
        if default.is_err() {
            agent.close().await;
            return None;
        }
        Some(agent)
    }

    /// BlueZ's agent manager, addressed by BlueZ's own bus name so that a
    /// stopped `bluetooth` service is not started by the call.
    fn manager(&self, wait: Duration) -> dbus::nonblock::Proxy<'static, Arc<SyncConnection>> {
        dbus::nonblock::Proxy::new(
            self.bluez.clone(),
            "/org/bluez",
            wait,
            self.connection.clone(),
        )
    }

    /// Closes the registration; in a task of its own, so that it finishes
    /// even if the caller stops waiting.
    async fn close(mut self) {
        if let Some(closing) = self.closing() {
            let _ = crate::runtime::runtime().spawn(closing).await;
        }
    }

    /// The closing, once: unregistering if the agent may be registered,
    /// then taking the handler out (it holds the connection for its
    /// replies, so that lets both go), then ending the connection's I/O.
    fn closing(&mut self) -> Option<impl std::future::Future<Output = ()> + Send + 'static> {
        let receive = self.receive.take()?;
        let unregister = self.registered.then(|| self.manager(AGENT_CALL_TIMEOUT));
        let connection = self.connection.clone();
        let io = self.io.take();
        Some(async move {
            if let Some(manager) = unregister {
                let gone: Result<(), dbus::Error> = manager
                    .method_call(
                        "org.bluez.AgentManager1",
                        "UnregisterAgent",
                        (dbus::Path::from(AGENT_PATH),),
                    )
                    .await;
                drop(gone);
            }
            drop(connection.stop_receive(receive));
            drop(io);
        })
    }
}

/// `org.bluez.Agent1`: the two yes-or-no questions of a pairing (with a
/// code to compare, which is not compared, or without one) are answered by
/// [`decide`]; everything else is refused.
fn agent_interface(crossroads: &mut Crossroads, bluez: String, adapter: String) -> IfaceToken<()> {
    type Refused<T> = Result<T, MethodErr>;
    crossroads.register("org.bluez.Agent1", move |b: &mut IfaceBuilder<()>| {
        b.method("Release", (), (), |_, _, ()| Ok(()));
        b.method("Cancel", (), (), |_, _, ()| {
            AGENT_CANCELS.fetch_add(1, Ordering::Relaxed);
            Ok(())
        });
        let (owner, name) = (bluez.clone(), adapter.clone());
        b.method_with_cr_async(
            "RequestAuthorization",
            ("device",),
            (),
            move |mut ctx, _, (device,): (dbus::Path<'static>,)| {
                let from_bluez = ctx.message().sender().is_some_and(|s| *s == *owner);
                let name = name.clone();
                async move {
                    let answer = decide(from_bluez, &name, &device).await;
                    ctx.reply(answer)
                }
            },
        );
        let (owner, name) = (bluez, adapter);
        b.method_with_cr_async(
            "RequestConfirmation",
            ("device", "passkey"),
            (),
            move |mut ctx, _, (device, _passkey): (dbus::Path<'static>, u32)| {
                let from_bluez = ctx.message().sender().is_some_and(|s| *s == *owner);
                let name = name.clone();
                async move {
                    let answer = decide(from_bluez, &name, &device).await;
                    ctx.reply(answer)
                }
            },
        );
        b.method(
            "RequestPinCode",
            ("device",),
            ("pincode",),
            |_, _, (_,): (dbus::Path<'static>,)| -> Refused<(String,)> { Err(rejected()) },
        );
        b.method(
            "RequestPasskey",
            ("device",),
            ("passkey",),
            |_, _, (_,): (dbus::Path<'static>,)| -> Refused<(u32,)> { Err(rejected()) },
        );
        b.method(
            "DisplayPinCode",
            ("device", "pincode"),
            (),
            |_, _, (_, _): (dbus::Path<'static>, String)| -> Refused<()> { Err(rejected()) },
        );
        b.method(
            "DisplayPasskey",
            ("device", "passkey", "entered"),
            (),
            |_, _, (_, _, _): (dbus::Path<'static>, u32, u16)| -> Refused<()> { Err(rejected()) },
        );
        b.method(
            "AuthorizeService",
            ("device", "uuid"),
            (),
            |_, _, (_, _): (dbus::Path<'static>, String)| -> Refused<()> { Err(rejected()) },
        );
    })
}

impl Bus {
    fn note_agent(&mut self, note: &'static str) {
        if self.agent_note != note {
            self.agent_note = note;
            tracing::info!("{note}");
        }
    }

    /// Keeps the agent registered while `adapter` is given (Bluetooth is
    /// in use) and removes it otherwise.
    async fn sync_agent(&mut self, adapter: Option<&Adapter>) {
        let stale = self.agent.as_ref().is_some_and(|agent| {
            Some(&agent.bluez) != self.owner.as_ref()
                || adapter.is_none_or(|adapter| adapter.name() != agent.adapter)
        });
        if stale {
            if let Some(agent) = self.agent.take() {
                if Some(&agent.bluez) != self.owner.as_ref() {
                    self.agent_lost = true;
                }
                agent.close().await;
                self.note_agent("pairing agent removed");
            }
        }
        let (Some(adapter), Some(owner)) = (adapter, self.owner.clone()) else {
            return;
        };
        if self.agent.is_some() || self.agent_retry_at.is_some_and(|at| Instant::now() < at) {
            return;
        }
        // The adapter takes part in bonding only while some agent is the
        // default one (unless the system is set to always do so). Pairable
        // without an agent of this program: another program's agent (the
        // desktop's) is in charge and asks its user; it is not pushed aside.
        if !self.agent_lost {
            match timeout(DBUS_TIMEOUT, adapter.is_pairable()).await {
                Ok(Ok(false)) => {}
                Ok(Ok(true)) => {
                    self.note_agent("pairing is left to the system's agent");
                    return;
                }
                _ => return,
            }
        }
        match AgentReg::register(owner, adapter.name().to_string()).await {
            Some(agent) => {
                self.agent = Some(agent);
                self.agent_lost = false;
                self.agent_failures = 0;
                self.agent_retry_at = None;
                self.note_agent("pairing agent registered");
            }
            None => {
                let delay = restart_delay(self.agent_failures);
                self.agent_failures += 1;
                self.agent_retry_at = Some(Instant::now() + delay);
                // Logged each time: the next try is minutes away.
                self.agent_note = "";
                tracing::warn!(
                    "pairing agent could not be registered; again in {} s",
                    delay.as_secs()
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Central

async fn discover(
    adapter: Adapter,
    events: impl Stream<Item = AdapterEvent>,
    scan: u64,
    generation: u64,
) {
    let mut events = std::pin::pin!(events);
    let mut ours: HashSet<Address> = HashSet::new();
    let mut others: HashMap<Address, Instant> = HashMap::new();
    // Devices with the service that BlueZ reports as paired, until when they
    // are not asked again.
    let mut bonded: HashMap<Address, Instant> = HashMap::new();
    // DeviceAdded repeats on every property change (RSSI with each
    // advertisement), which is how a device is seen again.
    while let Some(event) = events.next().await {
        let AdapterEvent::DeviceAdded(addr) = event else {
            continue;
        };
        let now = Instant::now();
        if !with_state(|s| s.may_connect(addr, generation, now)) {
            continue;
        }
        if !ours.contains(&addr) {
            if others.get(&addr).is_some_and(|until| *until > now) {
                continue;
            }
            let uuids = match adapter.device(addr) {
                Ok(device) => timeout(DBUS_TIMEOUT, device.uuids())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten(),
                Err(_) => None,
            };
            if !uuids.is_some_and(|uuids| uuids.contains(&SERVICE_UUID)) {
                remember(&mut others, addr, now + RECHECK_AFTER);
                continue;
            }
            if ours.len() >= MAX_REMEMBERED {
                ours.clear();
            }
            ours.insert(addr);
        }
        // A paired device connects here instead (BlueZ's copy of its
        // services may be stale, and BlueZ may pick classic Bluetooth).
        if bonded.get(&addr).is_some_and(|until| *until > now) {
            continue;
        }
        if paired(&adapter, addr).await {
            if remember(&mut bonded, addr, Instant::now() + RECHECK_AFTER) {
                tracing::info!("not connecting to a paired device; it connects to this one");
            }
            continue;
        }
        bonded.remove(&addr);
        with_state(|s| {
            if s.may_connect(addr, generation, Instant::now()) {
                s.book.connecting.insert(addr);
                detach(connect(adapter.clone(), addr, generation));
            }
        });
    }
    // Discovery ended without being stopped here (adapter off, BlueZ gone).
    with_state(|s| {
        if s.scan.as_ref().is_some_and(|(id, _)| *id == scan) {
            // Dropping the guard aborts this task, which is ending anyway.
            // Usually the adapter was switched off, which the next probe
            // finds; otherwise scanning starts again after a pause.
            s.scan = None;
            let delay = s.back_off(Instant::now());
            tracing::info!(
                "scan ended by the system; again in {} s at the earliest",
                delay.as_secs()
            );
            s.kick.notify_one();
        }
    });
}

/// Notes that `addr` is not to be looked at again before `until`, in a map
/// of at most [`MAX_REMEMBERED`] devices (emptied when full). Returns
/// whether the device was not in the map before.
fn remember(map: &mut HashMap<Address, Instant>, addr: Address, until: Instant) -> bool {
    if map.len() >= MAX_REMEMBERED && !map.contains_key(&addr) {
        map.clear();
    }
    map.insert(addr, until).is_none()
}

type DeviceEvents = Pin<Box<dyn Stream<Item = DeviceEvent> + Send>>;

/// A set-up central link.
struct Central {
    reader: UnixDatagram,
    writer: UnixDatagram,
    mtu: usize,
    events: DeviceEvents,
}

async fn connect(adapter: Adapter, addr: Address, generation: u64) {
    let mut owned = false;
    let result = match adapter.device(addr) {
        Ok(device) => set_up(&device, &mut owned).await,
        Err(_) => Err("device"),
    };
    let up = match result {
        Ok(central) => with_state(|s| {
            if generation != s.generation {
                return false;
            }
            s.book.connecting.remove(&addr);
            if !s.available {
                return false;
            }
            let (id, wake) = s.add_link(true, addr, chunk_from_mtu(central.mtu), owned);
            let task = spawn(run_link(
                id,
                wake,
                central.writer,
                Some(central.reader),
                Some(central.events),
            ));
            s.set_task(id, task);
            true
        }),
        Err(step) => {
            tracing::info!("connect failed at {step}");
            with_state(|s| {
                if generation == s.generation {
                    s.book.attempt_failed(addr, Instant::now());
                    // Given up here, not failed by the device.
                    if step == CONNECT_TIMED_OUT || step == SET_UP_TIMED_OUT {
                        s.book.cut_pairing(addr);
                    }
                }
            });
            false
        }
    };
    if !up {
        // Also cancels a connection BlueZ is still making.
        release(adapter, addr, Release::Central { owned }).await;
    }
}

/// The steps at which an outgoing set-up is given up by its own time limits.
const CONNECT_TIMED_OUT: &str = "connect timeout";
const SET_UP_TIMED_OUT: &str = "set-up timeout";

/// How long the rest of an outgoing link's set-up may take once the radio
/// connection exists, `spent` after the start: with a paired device what is
/// left of [`CONNECT_TIMEOUT`]; with one that is not (it may be pairing),
/// [`PAIRING_SET_UP_TIMEOUT`] from then on, so its user always has the
/// kernel's 30 seconds.
fn time_left(paired: bool, spent: Duration) -> Duration {
    if paired {
        CONNECT_TIMEOUT.saturating_sub(spent)
    } else {
        PAIRING_SET_UP_TIMEOUT
    }
}

/// Connects (unless the device is connected already) and opens the link's
/// sockets: the connection within [`CONNECT_TIMEOUT`], the rest within
/// [`time_left`].
async fn set_up(device: &Device, owned: &mut bool) -> Result<Central, &'static str> {
    let start = Instant::now();
    let (events, paired) = timeout(CONNECT_TIMEOUT, reach(device, owned))
        .await
        .unwrap_or(Err(CONNECT_TIMED_OUT))?;
    let left = time_left(paired, start.elapsed());
    timeout(left, open(device, events))
        .await
        .unwrap_or(Err(SET_UP_TIMED_OUT))
}

/// The radio connection, and whether the device is paired.
async fn reach(device: &Device, owned: &mut bool) -> Result<(DeviceEvents, bool), &'static str> {
    let events = device.events().await.map_err(|_| "device")?;
    if !device.is_connected().await.map_err(|_| "device")? {
        *owned = true;
        device.connect().await.map_err(|_| "connect")?;
    }
    let paired = device.is_paired().await.map_err(|_| "device")?;
    Ok((Box::pin(events), paired))
}

/// The service's two sockets on a connected device.
async fn open(device: &Device, events: DeviceEvents) -> Result<Central, &'static str> {
    let mut rx = None;
    let mut tx = None;
    for service in device.services().await.map_err(|_| "services")? {
        if service.uuid().await.map_err(|_| "services")? != SERVICE_UUID {
            continue;
        }
        for characteristic in service
            .characteristics()
            .await
            .map_err(|_| "characteristics")?
        {
            let uuid = characteristic.uuid().await.map_err(|_| "characteristics")?;
            if uuid == RX_UUID {
                rx = Some(characteristic);
            } else if uuid == TX_UUID {
                tx = Some(characteristic);
            }
        }
    }
    let (Some(rx), Some(tx)) = (rx, tx) else {
        return Err("characteristics");
    };
    // Notifications first: the link is up only once the peer can reach us.
    // A device bonded over both kinds of Bluetooth may have been connected
    // over classic Bluetooth, where only the services cached from an earlier
    // LE connection show: this then fails at once, and the attempt with it
    // (BlueZ offers no way to ask for LE outside its experimental
    // interfaces; docs/architecture/bluetooth.md, section 10).
    let reader = tx.notify_io().await.map_err(|_| "subscribe")?;
    let writer = rx.write_io().await.map_err(|_| "write")?;
    let writer = raw_socket(writer.into_raw_fd()).map_err(|_| "write")?;
    let mtu = reader.mtu() + BLUER_MTU_SHORTFALL;
    // The socket itself, not bluer's reader: that one reads into a buffer of
    // the MTU it reports, 2 bytes short of the longest notification, and a
    // datagram socket drops what does not fit. The peer may send that
    // length: the link's chunk size is the larger of the two sides' values.
    let reader = raw_socket(reader.into_raw_fd()).map_err(|_| "subscribe")?;
    Ok(Central {
        mtu,
        reader,
        writer,
        events,
    })
}

/// The socket of one of bluer's readers or writers, used without bluer's
/// lengths (2 bytes less than BlueZ allows, see [`BLUER_MTU_SHORTFALL`]).
/// `fd` is what its `into_raw_fd` returned.
fn raw_socket(fd: io::Result<std::os::unix::io::RawFd>) -> io::Result<UnixDatagram> {
    let fd = fd?;
    // SAFETY: the reader or writer gave up `fd`; nothing else owns it.
    let socket = unsafe { std::os::unix::net::UnixDatagram::from_raw_fd(fd) };
    socket.set_nonblocking(true)?;
    UnixDatagram::from_std(socket)
}

/// What becomes of a device's connection once no link or attempt uses it.
#[derive(Debug, PartialEq)]
enum Undo {
    Nothing,
    Disconnect,
    /// Remove the device from BlueZ's list, which also disconnects it.
    Remove,
}

/// A paired device that is a member's (`member`: see `Book::member_devices`)
/// is disconnected, whoever made the connection: BlueZ keeps a paired
/// device's connection up by itself, and on such an idle connection BlueZ
/// may have stopped showing the device's services (`ServicesResolved`
/// false), so every later set-up on it waits for them in vain; a fresh
/// connection is encrypted from the start and asks nothing.
///
/// Any other device may be the user's own headset or phone, whose
/// connection a stranger could otherwise have FerryBeam cut (by connecting
/// from its address, or advertising so that FerryBeam connects, and letting
/// the link end). For it, a connection this side found already there is
/// left alone; one this side made is removed from BlueZ's list, or only
/// disconnected if the user paired or trusted the device; and a central
/// that connected in is disconnected unless the user paired or trusted it.
fn undo(how: &Release, paired: bool, trusted: bool, member: bool) -> Undo {
    if paired && member {
        return Undo::Disconnect;
    }
    let users = paired || trusted;
    match how {
        Release::Central { owned: false } => Undo::Nothing,
        Release::Central { owned: true } if users => Undo::Disconnect,
        Release::Central { owned: true } => Undo::Remove,
        Release::Peripheral if users => Undo::Nothing,
        Release::Peripheral => Undo::Disconnect,
    }
}

/// Undoes a device's connection after its link or attempt ended (see
/// [`undo`]), unless another link or attempt uses it. While a pairing the
/// agent let through is running, its watch does this when it ends
/// ([`Book::hold`]).
async fn release(adapter: Adapter, addr: Address, how: Release) {
    if with_state(|s| s.book.uses(addr) || s.book.hold(addr, how)) {
        return;
    }
    let Ok(device) = adapter.device(addr) else {
        return;
    };
    let (paired, trusted) = match (
        timeout(DBUS_TIMEOUT, device.is_paired()).await,
        timeout(DBUS_TIMEOUT, device.is_trusted()).await,
    ) {
        (Ok(Ok(paired)), Ok(Ok(trusted))) => (paired, trusted),
        _ => return, // gone already
    };
    // A link may have come up on the connection while BlueZ was asked, or a
    // pairing been let through (asked first, so that its watch undoes the
    // connection afterwards even where nothing is to be done now).
    let (busy, member) = with_state(|s| {
        (
            s.book.uses(addr) || s.book.hold(addr, how),
            s.book.member_device(addr),
        )
    });
    let undo = undo(&how, paired, trusted, member);
    if busy || undo == Undo::Nothing {
        return;
    }
    if paired && member {
        tracing::info!("disconnecting a member's paired device: no link uses its connection");
    }
    match undo {
        Undo::Remove => {
            let _ = timeout(DBUS_TIMEOUT, adapter.remove_device(addr)).await;
        }
        _ => {
            let _ = timeout(DBUS_TIMEOUT, device.disconnect()).await;
        }
    }
}

// ---------------------------------------------------------------------------
// Peripheral
//
// Registering again (docs/architecture/bluetooth.md, section 8.5). BlueZ
// keeps, per connected or paired central, the value it last wrote to TX's
// configuration descriptor, and calls the application only when a write
// changes it. For a paired central that value outlives the connection, so
// after its link has ended its next subscription (the same value) is
// answered "success" and never reaches FerryBeam. Closing the notify socket
// does not reset it; removing the service does, for every central (and also
// clears a queue of writes BlueZ may have left stuck). So the service is
// registered again once the peripheral side is idle after a paired
// central's link ended ([`after_link`]) or after links that never
// received anything ([`State::peripheral_ended`]), and by force when a
// paired central has a write socket but no link ([`watch_orphan`]). Each
// registration takes new handles in BlueZ's database, which BlueZ does not
// give back until it restarts, so it is done only for these reasons and
// never more often than [`IDLE_EVERY`] / [`FORCED_EVERY`].

async fn serve_tx(mut control: CharacteristicControl, registration: u64) {
    while let Some(event) = control.next().await {
        if let CharacteristicControlEvent::Notify(writer) = event {
            subscribed(writer, registration);
        }
    }
}

/// A central subscribed to TX of the registration `registration`: it
/// becomes a link, unless it is refused or that registration is gone (an
/// event that waited for the state's lock while the service was removed).
fn subscribed(writer: CharacteristicWriter, registration: u64) {
    let addr = writer.device_address();
    let mtu = writer.mtu() + BLUER_MTU_SHORTFALL;
    let Ok(out) = raw_socket(writer.into_raw_fd()) else {
        return;
    };
    with_state(|s| {
        if s.accept_subscriber(addr, registration, Instant::now()) {
            let (id, wake) = s.add_link(false, addr, chunk_from_mtu(mtu), false);
            let task = spawn(run_link(id, wake, out, None, None));
            s.set_task(id, task);
            if s.io.get(&id).is_some_and(|io| io.held) {
                detach(async move {
                    tokio::time::sleep(FIRST_WRITE_WAIT).await;
                    with_state(|s| s.first_write_seen(id, true));
                });
            }
        }
    });
}

async fn serve_rx(mut control: CharacteristicControl, registration: u64) {
    while let Some(event) = control.next().await {
        let CharacteristicControlEvent::Write(request) = event else {
            continue;
        };
        let addr = request.device_address();
        let Ok(reader) = request.accept() else {
            continue;
        };
        // The socket itself, not bluer's reader: that one reads into a
        // buffer of the MTU BlueZ had when the first write came, and a
        // datagram socket drops what does not fit.
        let Ok(socket) = raw_socket(reader.into_raw_fd()) else {
            continue;
        };
        // Logged before the reader starts, so its lines (and "closed") come
        // after this one.
        with_state(|s| {
            if s.registration == registration {
                let orphan = s.rx_socket(addr, true, Instant::now());
                s.rx_tasks.retain(|t| !t.0.is_finished());
                s.rx_tasks.push(spawn(read_rx(addr, socket)));
                if let (Some(since), Some(adapter)) = (orphan, s.adapter.clone()) {
                    detach(watch_orphan(adapter, addr, since, registration));
                }
            }
        });
    }
}

/// One central's RX writes (BlueZ keeps one socket per connection).
async fn read_rx(addr: Address, socket: UnixDatagram) {
    while let Ok(data) = datagram(&socket).await {
        if data.is_empty() {
            break;
        }
        with_state(|s| s.rx(addr, &data));
    }
    with_state(|s| s.rx_socket(addr, false, Instant::now()));
}

/// Whether BlueZ reports the device at `addr` as paired (no if it cannot
/// say).
async fn paired(adapter: &Adapter, addr: Address) -> bool {
    match adapter.device(addr) {
        Ok(device) => matches!(
            timeout(DBUS_TIMEOUT, device.is_paired()).await,
            Ok(Ok(true))
        ),
        Err(_) => false,
    }
}

/// After a link with `addr` of the registration `registration` ended
/// ([`State::ask_paired`]): if its device is paired now (also when it paired
/// during the link, as on first contact), BlueZ keeps its subscription
/// ([`State::paired_link_ended`]). A device that is not paired loses it with
/// its connection.
async fn after_link(adapter: Adapter, addr: Address, registration: u64) {
    if paired(&adapter, addr).await {
        with_state(|s| s.paired_link_ended(registration));
    }
}

/// Watches a central whose write socket opened at `since` while it had no
/// link. If it still has none after [`ORPHAN_WAIT`] and BlueZ reports it as
/// paired, BlueZ swallowed its subscription ([`State::swallowed`]).
async fn watch_orphan(adapter: Adapter, addr: Address, since: Instant, registration: u64) {
    tokio::time::sleep(ORPHAN_WAIT).await;
    if !with_state(|s| s.still_orphan(addr, since, registration)) {
        return;
    }
    if paired(&adapter, addr).await {
        with_state(|s| s.swallowed(addr, since, registration, Instant::now()));
    }
}

// ---------------------------------------------------------------------------
// Moving chunks

/// One notification from a central link's socket, or one write from a
/// central's RX socket, whole whatever its length.
async fn datagram(socket: &UnixDatagram) -> io::Result<Vec<u8>> {
    let mut buffer = [0u8; MAX_DATAGRAM];
    let length = socket.recv(&mut buffer).await?;
    Ok(buffer[..length].to_vec())
}

/// Sends a link's queue and, for a central link, receives its notifications
/// until the link ends. Aborted when the core or a reset drops the link.
async fn run_link(
    id: u64,
    wake: Arc<Notify>,
    out: UnixDatagram,
    inbound: Option<UnixDatagram>,
    mut events: Option<DeviceEvents>,
) {
    let why = loop {
        if let Err(why) = pump(id, &out) {
            break why;
        }
        let pending = with_state(|s| s.has_queued(id));
        tokio::select! {
            () = wake.notified() => {}
            ready = out.writable(), if pending => {
                if ready.is_err() {
                    break "socket error";
                }
            }
            // BlueZ never writes to this socket: readable means closed.
            ready = out.readable() => {
                if ready.is_err() {
                    break "socket error";
                }
                match out.try_recv(&mut [0u8; 1]) {
                    Ok(0) => break "closed",
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => break "closed",
                }
            }
            received = async {
                match &inbound {
                    Some(socket) => datagram(socket).await,
                    None => std::future::pending().await,
                }
            } => match received {
                Ok(data) if !data.is_empty() => with_state(|s| s.chunk(id, &data)),
                _ => break "closed",
            },
            event = async {
                match &mut events {
                    Some(events) => events.next().await,
                    None => std::future::pending().await,
                }
            } => match event {
                Some(DeviceEvent::PropertyChanged(DeviceProperty::Connected(false))) | None => {
                    break "disconnected";
                }
                Some(_) => {}
            },
        }
    };
    // Asked before the link is gone (outside the state's lock), so that a
    // member's link shorter than one look at BlueZ still marks its device.
    let member = is_member(id);
    with_state(|s| {
        if member {
            if let Some(info) = s.book.links.get(&id) {
                let addr = info.addr;
                s.book.saw_member(addr, Instant::now());
            }
        }
        if let Some((addr, how)) = s.link_lost(id, why) {
            s.spawn_release(addr, how);
        }
    });
}

/// Writes queued chunks until the socket is full, one chunk per write, and
/// reports them as sent. A chunk the socket refuses is counted as sent too:
/// the core must not wait for it, and QUIC resends what was lost.
fn pump(id: u64, out: &UnixDatagram) -> Result<(), &'static str> {
    let mut batch = with_state(|s| s.take_queue(id));
    let mut count = 0;
    let mut result = Ok(());
    while let Some(chunk) = batch.pop_front() {
        match out.try_send(&chunk) {
            Ok(_) => count += 1,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                batch.push_front(chunk);
                break;
            }
            Err(e) => {
                count += 1;
                if matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                        | io::ErrorKind::NotConnected
                ) {
                    result = Err("closed");
                    break;
                }
            }
        }
    }
    with_state(|s| {
        if !batch.is_empty() && result.is_ok() {
            s.put_back(id, batch);
        }
        if count > 0 {
            s.sent(id, count);
        }
    });
    result
}

#[cfg(test)]
mod tests {
    /// The longest notification an ATT MTU allows (MTU - 3) arrives whole,
    /// also where bluer's reader, sized MTU - 5, would cut it: 244 bytes at
    /// an MTU of 247, and 514 at the largest MTU.
    #[test]
    fn a_full_size_notification_is_read_whole() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (peer, socket) = tokio::net::UnixDatagram::pair().unwrap();
            for length in [1usize, 20, 244, 509, 514] {
                let sent: Vec<u8> = (0..length).map(|i| i as u8).collect();
                peer.send(&sent).await.unwrap();
                assert_eq!(super::datagram(&socket).await.unwrap(), sent);
            }
        });
    }

    /// What BlueZ hands out: a SOCK_SEQPACKET socket, taken over as
    /// production takes over a reader's or writer's descriptor
    /// ([`raw_socket`]). Returns the peer's (BlueZ's) end too.
    fn seqpacket_pair() -> (std::os::unix::net::UnixDatagram, UnixDatagram) {
        let mut fds = [0; 2];
        // SAFETY: `fds` has room for the two descriptors.
        let made = unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                0,
                fds.as_mut_ptr(),
            )
        };
        assert_eq!(made, 0, "{}", io::Error::last_os_error());
        // SAFETY: socketpair gave us `fds[0]`; nothing else owns it.
        let peer = unsafe { std::os::unix::net::UnixDatagram::from_raw_fd(fds[0]) };
        (peer, raw_socket(Ok(fds[1])).unwrap())
    }

    /// On the socket type production reads: full-size datagrams arrive
    /// whole, and the peer closing ends the reader (the path that logs
    /// "write socket closed").
    #[test]
    fn a_seqpacket_socket_is_read_whole_until_the_peer_closes() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (peer, socket) = seqpacket_pair();
            for length in [1usize, 20, 244, 509, 514] {
                let sent: Vec<u8> = (0..length).map(|i| i as u8).collect();
                assert_eq!(peer.send(&sent).unwrap(), length);
                assert_eq!(datagram(&socket).await.unwrap(), sent);
            }
            drop(peer);
            assert!(datagram(&socket).await.unwrap().is_empty(), "closed");

            // The RX reader of a central, at an address no other test uses
            // (its writes are kept as early ones, then dropped on closing).
            let central = Address([0x02, 0, 0, 0, 0x5E, 0x9A]);
            let (peer, socket) = seqpacket_pair();
            peer.send(b"one").unwrap();
            peer.send(&[7u8; 514]).unwrap();
            let reader = tokio::spawn(read_rx(central, socket));
            drop(peer);
            timeout(Duration::from_secs(5), reader)
                .await
                .expect("the reader ends when the peer closes")
                .unwrap();
            assert!(with_state(|s| !s.early.contains_key(&central)));
        });
    }

    use super::*;

    fn addr(n: u8) -> Address {
        Address([0x02, 0, 0, 0, 0, n])
    }

    #[test]
    fn a_device_path_gives_the_address_only_on_this_adapter() {
        let device = Address([0xAA, 0xBB, 0xCC, 0x0D, 0x0E, 0x0F]);
        assert_eq!(
            device_in_path("/org/bluez/hci0/dev_AA_BB_CC_0D_0E_0F", "hci0"),
            Some(device)
        );
        for (path, adapter) in [
            ("/org/bluez/hci1/dev_AA_BB_CC_0D_0E_0F", "hci0"),
            ("/org/bluez/hci0", "hci0"),
            ("/org/bluez/hci0/dev_AA_BB_CC_0D_0E", "hci0"),
            ("/org/bluez/hci0/dev_AA_BB_CC_0D_0E_0F/service0001", "hci0"),
            ("/org/bluez/hci0/AA_BB_CC_0D_0E_0F", "hci0"),
            ("/other/hci0/dev_AA_BB_CC_0D_0E_0F", "hci0"),
            ("", "hci0"),
        ] {
            assert_eq!(device_in_path(path, adapter), None, "{path}");
        }
    }

    #[test]
    fn links_at_lists_both_directions_of_one_device_only() {
        let mut book = Book::new();
        let central = book.add(true, addr(1));
        let other = book.add(true, addr(2));
        let peripheral = book.add(false, addr(1));
        assert_eq!(book.links_at(addr(1)), vec![central, peripheral]);
        assert_eq!(book.links_at(addr(2)), vec![other]);
        assert!(book.links_at(addr(3)).is_empty());
    }

    /// The member check decides alone; without one nothing is a member. The
    /// check is process-wide, so this is the only test that sets it.
    #[test]
    fn a_link_is_a_members_only_if_the_check_says_so() {
        set_member_check(None);
        assert!(!is_member(7));
        set_member_check(Some(Arc::new(|link| link == 7)));
        assert!(is_member(7));
        assert!(!is_member(8));
        // Not a link number the core can have.
        assert!(!is_member(u64::from(u32::MAX) + 8));
        set_member_check(None);
        assert!(!is_member(7));
    }

    /// Requests that did not come from BlueZ, or name no device of this
    /// adapter, are refused at once; one for a device without a member's
    /// link is refused when the wait is over (not waited for here).
    #[test]
    fn a_pairing_request_from_elsewhere_is_refused_at_once() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let path = "/org/bluez/hci0/dev_02_00_00_00_00_63";
            assert!(decide(false, "hci0", path).await.is_err());
            assert!(decide(true, "hci1", path).await.is_err());
            assert!(decide(true, "hci0", "/org/bluez/hci0").await.is_err());
        });
    }

    /// A state whose events are recorded as text.
    fn recorded() -> (State, Arc<Mutex<Vec<String>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut state = State::new();
        let sink = log.clone();
        state.emit_to = Some(Box::new(move |event: &Event| {
            sink.lock().unwrap().push(format!("{event:?}"));
        }));
        (state, log)
    }

    fn take(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        std::mem::take(&mut *log.lock().unwrap())
    }

    #[test]
    fn chunk_size_follows_the_mtu() {
        assert_eq!(chunk_from_mtu(0), 20);
        assert_eq!(chunk_from_mtu(22), 20);
        assert_eq!(chunk_from_mtu(23), 20);
        assert_eq!(chunk_from_mtu(185), 182);
        assert_eq!(chunk_from_mtu(247), 244);
        assert_eq!(chunk_from_mtu(512), 509);
        assert_eq!(chunk_from_mtu(517), 509);
    }

    #[test]
    fn central_links_are_limited_with_attempts_counted() {
        let now = Instant::now();
        let mut book = Book::new();
        book.add(true, addr(1));
        book.add(true, addr(2));
        book.connecting.insert(addr(3));
        assert!(!book.may_connect(addr(1), now), "already linked");
        assert!(!book.may_connect(addr(3), now), "already connecting");
        assert!(book.may_connect(addr(4), now));
        book.connecting.insert(addr(4));
        assert!(!book.may_connect(addr(5), now), "4 links or attempts");
        // Peripheral links do not count against central ones.
        let mut book = Book::new();
        for n in 0..8 {
            book.add(false, addr(n));
        }
        assert!(book.may_connect(addr(20), now));
        assert!(!book.may_accept(addr(20), now), "8 peripheral links");
    }

    #[test]
    fn closing_backs_off_and_bans() {
        let now = Instant::now();
        let mut book = Book::new();
        let central = book.add(true, addr(1));
        book.closed_by_core(central, false, now).unwrap();
        assert!(!book.may_connect(addr(1), now + Duration::from_secs(29)));
        assert!(book.may_connect(addr(1), now + Duration::from_secs(31)));

        let banned = book.add(true, addr(2));
        book.closed_by_core(banned, true, now).unwrap();
        assert!(!book.may_connect(addr(2), now + Duration::from_secs(599)));
        assert!(!book.may_accept(addr(2), now + Duration::from_secs(599)));
        assert!(book.may_connect(addr(2), now + Duration::from_secs(601)));
        assert!(book.may_accept(addr(2), now + Duration::from_secs(601)));

        // A peripheral link closed without a ban may come back at once.
        let peripheral = book.add(false, addr(3));
        book.closed_by_core(peripheral, false, now).unwrap();
        assert!(book.may_accept(addr(3), now));
        assert!(book.may_connect(addr(3), now));

        book.connecting.insert(addr(4));
        book.attempt_failed(addr(4), now);
        assert!(!book.connecting.contains(&addr(4)));
        assert!(!book.may_connect(addr(4), now + Duration::from_secs(29)));
        assert!(book.may_connect(addr(4), now + Duration::from_secs(31)));
    }

    #[test]
    fn a_set_up_waits_longer_only_for_a_device_that_is_not_paired() {
        let second = Duration::from_secs(1);
        assert_eq!(time_left(true, Duration::ZERO), 10 * second);
        assert_eq!(time_left(true, 4 * second), 6 * second);
        assert_eq!(time_left(true, 12 * second), Duration::ZERO);
        // Counted from the connection, however long that took, and longer
        // than the kernel gives a pairing.
        for spent in [Duration::ZERO, 4 * second, 10 * second] {
            assert_eq!(time_left(false, spent), 40 * second);
        }
        assert!(time_left(false, 10 * second) > 30 * second);
    }

    #[test]
    fn registrations_back_off_doubling_to_about_5_minutes() {
        let delays: Vec<u64> = (0..9).map(|n| restart_delay(n).as_secs()).collect();
        assert_eq!(delays, [5, 10, 20, 40, 80, 160, 320, 320, 320]);
    }

    /// The state of a started, usable adapter with a pairing let through
    /// for `addr(1)`; returns the pairing's watch number.
    fn pairing_state() -> (State, u64) {
        let (mut state, _) = recorded();
        state.start(true);
        state.set_available(true, false);
        let serial = state.book.pairing_started(addr(1), state.generation);
        (state, serial)
    }

    #[test]
    fn a_pairing_that_fails_by_itself_bans_and_then_releases() {
        let now = Instant::now();
        let (mut state, serial) = pairing_state();
        let (id, _) = state.add_link(false, addr(1), 20, false);
        // The link ends on its own (the phone, BlueZ): its connection is
        // left to the pairing's watch.
        let (_, how) = state.link_lost(id, "closed").unwrap();
        assert!(state.book.hold(addr(1), how));
        assert!(!state.book.hold(addr(2), how), "only that device");
        let generation = state.generation;
        assert_eq!(
            state.pairing_settled(addr(1), serial, generation, false, now),
            Some(Release::Peripheral)
        );
        assert!(state.book.banned(addr(1), now));
        assert!(!state.book.hold(addr(1), how), "settled");
    }

    #[test]
    fn a_completed_pairing_releases_without_a_ban() {
        let now = Instant::now();
        let (mut state, serial) = pairing_state();
        let generation = state.generation;
        // Nothing ended meanwhile: nothing to undo.
        assert_eq!(
            state.pairing_settled(addr(1), serial, generation, true, now),
            None
        );
        let serial = state.book.pairing_started(addr(1), generation);
        assert!(state.book.hold(addr(1), Release::Peripheral));
        assert_eq!(
            state.pairing_settled(addr(1), serial, generation, true, now),
            Some(Release::Peripheral)
        );
        assert!(!state.book.banned(addr(1), now));
    }

    #[test]
    fn a_pairing_cut_short_by_ferrybeam_bans_nothing() {
        let now = Instant::now();
        // The core closed the device's link.
        let (mut state, serial) = pairing_state();
        let generation = state.generation;
        let (id, _) = state.add_link(false, addr(1), 20, false);
        let (_, how) = state.disconnect(id, false, now).unwrap();
        assert!(state.book.hold(addr(1), how));
        assert_eq!(
            state.pairing_settled(addr(1), serial, generation, false, now),
            Some(Release::Peripheral)
        );
        assert!(!state.book.banned(addr(1), now));

        // An outgoing set-up timed out (connect marks it so).
        let (mut state, serial) = pairing_state();
        state.book.cut_pairing(addr(1));
        let generation = state.generation;
        assert_eq!(
            state.pairing_settled(addr(1), serial, generation, false, now),
            None
        );
        assert!(!state.book.banned(addr(1), now));
    }

    #[test]
    fn a_pairing_outlived_by_its_generation_changes_nothing() {
        let now = Instant::now();
        for lost in [false, true] {
            let (mut state, serial) = pairing_state();
            let generation = state.generation;
            assert!(state.book.hold(addr(1), Release::Peripheral));
            if lost {
                state.set_available(false, false);
            } else {
                state.reset();
            }
            // Its connection is undone at once from now on.
            assert!(!state.book.hold(addr(1), Release::Peripheral));
            state.start(true);
            state.set_available(true, false);
            // A pairing of the new generation is not the old watch's.
            let current = state.book.pairing_started(addr(1), state.generation);
            assert_eq!(
                state.pairing_settled(addr(1), serial, generation, false, now),
                None
            );
            assert!(state.book.bans.is_empty(), "no ban across a generation");
            assert!(state.book.hold(addr(1), Release::Peripheral));
            let generation = state.generation;
            assert_eq!(
                state.pairing_settled(addr(1), current, generation, true, now),
                Some(Release::Peripheral)
            );
        }
    }

    #[test]
    fn a_later_pairing_takes_over_the_watch_and_the_kept_release() {
        let now = Instant::now();
        let (mut state, first) = pairing_state();
        let generation = state.generation;
        // A connection this side made wins over a central's that came in.
        assert!(state.book.hold(addr(1), Release::Central { owned: true }));
        assert!(state.book.hold(addr(1), Release::Peripheral));
        let second = state.book.pairing_started(addr(1), generation);
        assert_eq!(
            state.pairing_settled(addr(1), first, generation, false, now),
            None
        );
        assert!(!state.book.banned(addr(1), now), "the later one decides");
        assert_eq!(
            state.pairing_settled(addr(1), second, generation, false, now),
            Some(Release::Central { owned: true })
        );
        assert!(state.book.banned(addr(1), now));
    }

    #[test]
    fn a_members_paired_device_is_always_disconnected() {
        let owned = Release::Central { owned: true };
        let found = Release::Central { owned: false };
        let central_in = Release::Peripheral;
        for how in [&owned, &found, &central_in] {
            for trusted in [false, true] {
                assert_eq!(undo(how, true, trusted, true), Undo::Disconnect, "{how:?}");
            }
        }
    }

    /// Every other case, member or not, keeps the user's own devices
    /// connected: (release, paired, trusted) -> what is done.
    #[test]
    fn any_other_device_is_tidied_without_touching_the_users_devices() {
        let owned = Release::Central { owned: true };
        let found = Release::Central { owned: false };
        let central_in = Release::Peripheral;
        let rows = [
            // A connection found already there: always left alone.
            (&found, false, false, Undo::Nothing),
            (&found, false, true, Undo::Nothing),
            (&found, true, false, Undo::Nothing),
            (&found, true, true, Undo::Nothing),
            // One this side made: removed unless paired or trusted.
            (&owned, false, false, Undo::Remove),
            (&owned, false, true, Undo::Disconnect),
            (&owned, true, false, Undo::Disconnect),
            (&owned, true, true, Undo::Disconnect),
            // A central that connected in: disconnected unless paired or
            // trusted.
            (&central_in, false, false, Undo::Disconnect),
            (&central_in, false, true, Undo::Nothing),
            (&central_in, true, false, Undo::Nothing),
            (&central_in, true, true, Undo::Nothing),
        ];
        for (how, paired, trusted, expected) in rows {
            assert_eq!(
                undo(how, paired, trusted, false),
                expected,
                "{how:?} paired {paired} trusted {trusted}"
            );
            // Being a member's device changes nothing for a device that is
            // not paired.
            if !paired {
                assert_eq!(undo(how, paired, trusted, true), expected, "{how:?}");
            }
        }
    }

    #[test]
    fn a_device_counts_as_a_members_once_seen_or_paired_through_the_agent() {
        let now = Instant::now();
        let (mut state, _) = recorded();
        state.start(true);
        state.set_available(true, false);
        assert!(!state.book.member_device(addr(1)));
        state.book.saw_member(addr(1), now);
        // Long after the address may no longer pair.
        assert!(!state.book.recent_member(addr(1), now + 2 * MEMBER_MEMORY));
        assert!(state.book.member_device(addr(1)));
        assert!(!state.book.member_device(addr(2)), "only that device");
        // A pairing the agent let through (also without an adapter).
        state.paired_through_agent(addr(3));
        assert!(state.book.member_device(addr(3)));
    }

    #[test]
    fn member_devices_are_bounded_and_forgotten_like_member_addresses() {
        let now = Instant::now();
        let mut book = Book::new();
        for n in 0..MAX_MEMBER_DEVICES {
            book.mark_member_device(addr(n as u8), now + Duration::from_secs(n as u64));
        }
        // Full: the one seen longest ago makes room; a known one takes none.
        book.mark_member_device(addr(200), now + Duration::from_secs(100));
        assert_eq!(book.member_devices.len(), MAX_MEMBER_DEVICES);
        assert!(!book.member_device(addr(0)));
        assert!(book.member_device(addr(1)) && book.member_device(addr(200)));
        book.mark_member_device(addr(1), now + Duration::from_secs(101));
        assert!(book.member_device(addr(2)));

        let (mut state, _) = recorded();
        state.start(true);
        state.set_available(true, false);
        state.book.saw_member(addr(1), now);
        state.set_available(true, false);
        assert!(state.book.member_device(addr(1)), "nothing changed");
        state.reset();
        assert!(!state.book.member_device(addr(1)), "reset");
        state.start(true);
        state.set_available(true, false);
        state.book.saw_member(addr(1), now);
        state.set_available(false, false);
        assert!(!state.book.member_device(addr(1)), "adapter lost");
        state.set_available(true, false);
        state.book.saw_member(addr(1), now);
        state.set_available(true, true);
        assert!(!state.book.member_device(addr(1)), "BlueZ restarted");
    }

    #[test]
    fn a_member_address_is_remembered_for_5_minutes_from_the_last_sighting() {
        let now = Instant::now();
        let minute = Duration::from_secs(60);
        let mut book = Book::new();
        assert!(!book.recent_member(addr(1), now));
        book.saw_member(addr(1), now);
        assert!(book.recent_member(addr(1), now + 4 * minute));
        assert!(!book.recent_member(addr(1), now + 5 * minute));
        assert!(!book.recent_member(addr(2), now), "only that address");
        // Seen again: five minutes from then.
        book.saw_member(addr(1), now + 4 * minute);
        assert!(book.recent_member(addr(1), now + 8 * minute));
        assert!(!book.recent_member(addr(1), now + 9 * minute));
    }

    #[test]
    fn remembered_member_addresses_are_bounded() {
        let now = Instant::now();
        let mut book = Book::new();
        for n in 0..MAX_MEMBERS {
            book.saw_member(addr(n as u8), now + Duration::from_secs(n as u64));
        }
        // Full: the one that expires first makes room.
        book.saw_member(addr(200), now + Duration::from_secs(100));
        assert_eq!(book.members.len(), MAX_MEMBERS);
        assert!(!book.recent_member(addr(0), now + Duration::from_secs(100)));
        assert!(book.recent_member(addr(1), now + Duration::from_secs(100)));
        assert!(book.recent_member(addr(200), now + Duration::from_secs(100)));
        // A known address takes no room.
        book.saw_member(addr(1), now + Duration::from_secs(101));
        assert!(book.recent_member(addr(2), now + Duration::from_secs(101)));
        // Expired ones go first (by then all of them are).
        let later = now + MEMBER_MEMORY + Duration::from_secs(150);
        book.saw_member(addr(201), later);
        assert_eq!(book.members.len(), 1);
        assert!(book.recent_member(addr(201), later));
    }

    #[test]
    fn member_addresses_are_forgotten_on_reset_and_adapter_loss() {
        let now = Instant::now();
        let (mut state, _) = recorded();
        state.start(true);
        state.set_available(true, false);
        state.book.saw_member(addr(1), now);
        state.set_available(true, false);
        assert!(state.book.recent_member(addr(1), now), "nothing changed");
        state.reset();
        assert!(!state.book.recent_member(addr(1), now));

        state.start(true);
        state.set_available(true, false);
        state.book.saw_member(addr(1), now);
        state.set_available(false, false);
        assert!(!state.book.recent_member(addr(1), now), "adapter lost");

        state.set_available(true, false);
        state.book.saw_member(addr(1), now);
        state.set_available(true, true);
        assert!(!state.book.recent_member(addr(1), now), "BlueZ restarted");
    }

    #[test]
    fn expired_entries_are_purged() {
        let now = Instant::now();
        let mut book = Book::new();
        for n in 0..70 {
            book.attempt_failed(addr(n), now);
        }
        assert!(book.may_connect(addr(200), now + Duration::from_secs(31)));
        assert!(book.backoff.is_empty());
    }

    #[test]
    fn link_numbers_are_never_reused() {
        let (mut state, _) = recorded();
        state.available = true;
        let (first, _) = state.add_link(true, addr(1), 182, true);
        state.reset();
        state.available = true;
        let (second, _) = state.add_link(false, addr(1), 182, false);
        assert!(second > first);
    }

    #[test]
    fn adapter_is_reported_on_changes_and_after_each_start() {
        let (mut state, log) = recorded();
        state.set_available(false, false);
        assert!(take(&log).is_empty(), "nothing before the first start");
        state.start(true);
        state.set_available(true, false);
        state.set_available(true, false);
        assert_eq!(take(&log), ["Adapter(true)"]);
        state.start(false);
        state.set_available(true, false);
        assert!(take(&log).is_empty(), "start while started");
        state.stop();
        state.start(true);
        state.set_available(true, false);
        assert_eq!(take(&log), ["Adapter(true)"]);
        state.set_available(false, false);
        state.set_available(false, false);
        assert_eq!(take(&log), ["Adapter(false)"]);
    }

    #[test]
    fn adapter_loss_reports_every_link_down_first() {
        let (mut state, log) = recorded();
        state.start(true);
        state.set_available(true, false);
        let (a, _) = state.add_link(true, addr(1), 182, true);
        let (b, _) = state.add_link(false, addr(2), 20, false);
        state.book.connecting.insert(addr(3));
        state
            .book
            .backoff
            .insert(addr(4), Instant::now() + RETRY_AFTER);
        let generation = state.generation;
        take(&log);
        state.set_available(false, false);
        assert_eq!(
            take(&log),
            [
                format!("LinkDown({a})"),
                format!("LinkDown({b})"),
                "Adapter(false)".to_string()
            ]
        );
        assert!(state.book.links.is_empty() && state.io.is_empty());
        assert!(state.book.connecting.is_empty() && state.book.backoff.is_empty());
        assert!(state.generation > generation, "attempts in flight are void");
    }

    #[test]
    fn bluez_restart_drops_links_but_keeps_the_adapter_on() {
        let (mut state, log) = recorded();
        state.start(true);
        state.set_available(true, false);
        let (a, _) = state.add_link(true, addr(1), 182, true);
        take(&log);
        state.set_available(true, true);
        assert_eq!(take(&log), [format!("LinkDown({a})")]);
    }

    #[test]
    fn reset_forgets_everything_silently() {
        let (mut state, log) = recorded();
        state.start(false);
        state.set_available(true, false);
        let (a, _) = state.add_link(true, addr(1), 182, true);
        let (b, _) = state.add_link(true, addr(2), 182, false);
        state.add_link(false, addr(3), 182, false);
        state.disconnect(b, true, Instant::now());
        take(&log);
        let released = state.reset();
        assert!(take(&log).is_empty(), "no linkDown on reset");
        assert_eq!(
            released,
            [
                (addr(1), Release::Central { owned: true }),
                (addr(3), Release::Peripheral)
            ]
        );
        assert!(!state.want && state.want_scan && state.reported.is_none());
        assert!(state.book.bans.is_empty() && state.book.backoff.is_empty());
        state.send(a, b"late");
        state.chunk(a, b"late");
        assert!(take(&log).is_empty(), "nothing of a forgotten link");
    }

    #[test]
    fn disconnect_reports_link_down_once() {
        let (mut state, log) = recorded();
        state.available = true;
        let (a, _) = state.add_link(true, addr(1), 182, true);
        take(&log);
        let now = Instant::now();
        assert_eq!(
            state.disconnect(a, false, now),
            Some((addr(1), Release::Central { owned: true }))
        );
        assert_eq!(state.disconnect(a, false, now), None);
        assert_eq!(state.link_lost(a, "late"), None);
        assert_eq!(take(&log), [format!("LinkDown({a})")]);
        assert!(!state.book.may_connect(addr(1), now), "30 s back-off");
    }

    #[test]
    fn send_queue_is_bounded_and_keeps_order() {
        let (mut state, _) = recorded();
        let (a, _) = state.add_link(true, addr(1), 182, true);
        for n in 0..(MAX_QUEUED_CHUNKS + 10) {
            state.send(a, &[n as u8]);
        }
        let mut queue = state.take_queue(a);
        assert_eq!(queue.len(), MAX_QUEUED_CHUNKS);
        assert_eq!(queue.front().unwrap(), &[0u8]);
        // Not written yet: back in front of what came meanwhile.
        let rest = queue.split_off(2);
        state.send(a, b"new");
        state.put_back(a, rest);
        let queue = state.take_queue(a);
        assert_eq!(queue.front().unwrap(), &[2u8]);
        assert_eq!(queue.back().unwrap(), b"new");
        state.send(99, b"no such link");
        assert!(!state.has_queued(99));
    }

    /// BlueZ corrupts a write that waits for the write socket when a second
    /// one follows (see `State::first_write_seen`): a peripheral link sends
    /// nothing, so the central's `HELLO` stays alone, until that socket opens.
    #[test]
    fn a_peripheral_link_sends_only_after_its_centrals_first_write() {
        let (mut state, log) = recorded();
        let (id, _) = state.add_link(false, addr(1), 182, false);
        state.send(id, b"hello");
        assert!(!state.has_queued(id), "held: the task must not spin");
        assert!(state.take_queue(id).is_empty());
        state.rx_socket(addr(1), true, Instant::now());
        assert!(state.has_queued(id));
        assert_eq!(state.take_queue(id), [b"hello".to_vec()]);
        // Back-to-back writes then reach the core whole and in order.
        take(&log);
        state.rx(addr(1), &[0x10, 1]);
        state.rx(addr(1), &[0x20, 2, 3]);
        assert_eq!(
            take(&log),
            [
                format!("Chunk({id}, [16, 1])"),
                format!("Chunk({id}, [32, 2, 3])")
            ]
        );

        // Without a write, after the wait.
        let (b, _) = state.add_link(false, addr(2), 182, false);
        state.send(b, b"x");
        assert!(!state.has_queued(b));
        state.first_write_seen(b, true);
        assert_eq!(state.take_queue(b), [b"x".to_vec()]);

        // A central whose write socket opened before it subscribed, and a
        // central link, are not held.
        state.rx_socket(addr(3), true, Instant::now());
        let (c, _) = state.add_link(false, addr(3), 182, false);
        state.send(c, b"y");
        assert!(state.has_queued(c));
        let (d, _) = state.add_link(true, addr(4), 182, true);
        state.send(d, b"z");
        assert!(state.has_queued(d));
    }

    #[test]
    fn early_writes_wait_for_the_subscription_within_bounds() {
        let (mut state, log) = recorded();
        for n in 0..(MAX_EARLY_CHUNKS + 5) {
            state.rx(addr(1), &[n as u8]);
        }
        for n in 0..(MAX_EARLY_DEVICES as u8 + 5) {
            state.rx(addr(100 + n), b"x");
        }
        assert_eq!(state.early.len(), MAX_EARLY_DEVICES);
        assert!(take(&log).is_empty());
        let (id, _) = state.add_link(false, addr(1), 20, false);
        let events = take(&log);
        assert_eq!(events.len(), 1 + MAX_EARLY_CHUNKS);
        assert!(events[0].starts_with("LinkUp"));
        assert_eq!(events[1], format!("Chunk({id}, [0])"));
        state.rx(addr(1), b"y");
        assert_eq!(take(&log), [format!("Chunk({id}, [121])")]);
        // Counted for the link's last log line.
        assert_eq!(state.io[&id].received, MAX_EARLY_CHUNKS as u64 + 1);
        // A closed write socket drops what was kept for its central only.
        state.rx(addr(2), b"z");
        state.rx_socket(addr(2), false, Instant::now());
        assert!(!state.early.contains_key(&addr(2)));
        assert!(state.early.contains_key(&addr(100)));
    }

    /// A started, usable state as the supervisor keeps it.
    fn started() -> (State, Arc<Mutex<Vec<String>>>) {
        let (mut state, log) = recorded();
        state.start(true);
        state.set_available(true, false);
        (state, log)
    }

    /// A peripheral link whose central opened its write socket (so its end
    /// is not a quiet one).
    fn used_link(state: &mut State, addr: Address, now: Instant) -> u64 {
        let (id, _) = state.add_link(false, addr, 182, false);
        assert_eq!(state.rx_socket(addr, true, now), None);
        id
    }

    #[test]
    fn the_service_is_registered_again_once_idle_after_a_paired_link_ended() {
        let now = Instant::now();
        let (mut state, _) = started();
        let a = used_link(&mut state, addr(1), now);
        let b = used_link(&mut state, addr(2), now);
        let central = state.add_link(true, addr(3), 182, true).0;
        assert_eq!(state.reregistration(now), None, "nothing ended yet");
        // BlueZ reports a's device as paired once its link has ended.
        let registration = state.registration;
        state.link_lost(a, "closed");
        state.paired_link_ended(registration);
        assert_eq!(
            state.reregistration(now),
            None,
            "another peripheral link is up"
        );
        // The central link stays up: central links do not count.
        state.disconnect(b, false, now);
        assert!(state.book.links.contains_key(&central));
        assert_eq!(state.reregistration(now), Some(REASON_PAIRED));

        // A link of a device that is not paired asks for nothing (BlueZ
        // forgets its subscription with its connection).
        let (mut state, _) = started();
        let a = used_link(&mut state, addr(1), now);
        state.link_lost(a, "closed");
        let b = used_link(&mut state, addr(2), now);
        state.disconnect(b, false, now);
        assert_eq!(state.idle_reason, None);
        assert_eq!(state.reregistration(now), None);
        assert_eq!(state.wake_at(now), None);

        // A central that wrote without a link may be subscribing right now:
        // it gets ORPHAN_WAIT.
        let (mut state, _) = started();
        let a = used_link(&mut state, addr(1), now);
        let registration = state.registration;
        state.link_lost(a, "closed");
        state.paired_link_ended(registration);
        assert_eq!(state.rx_socket(addr(2), true, now), Some(now));
        assert_eq!(state.reregistration(now), None);
        assert_eq!(state.wake_at(now), Some(now + ORPHAN_WAIT));
        let later = now + ORPHAN_WAIT;
        assert_eq!(state.reregistration(later), Some(REASON_PAIRED));
        // Its link coming up ends the wait at once.
        let (mut state, _) = started();
        let a = used_link(&mut state, addr(1), now);
        let registration = state.registration;
        state.link_lost(a, "closed");
        state.paired_link_ended(registration);
        state.rx_socket(addr(2), true, now);
        let (b, _) = state.add_link(false, addr(2), 182, false);
        assert!(state.orphans.is_empty());
        state.link_lost(b, "closed");
        assert_eq!(state.reregistration(now), Some(REASON_PAIRED));
        // A write socket of a link that exists is no orphan.
        let (mut state, _) = started();
        state.add_link(false, addr(1), 182, false);
        assert_eq!(state.rx_socket(addr(1), true, now), None);
        assert!(state.orphans.is_empty());
    }

    /// First contact: the device was not paired when its link came up and
    /// paired during the link. Whether it is paired is only asked once the
    /// link has ended, so it counts; unless the service was registered
    /// again meanwhile (which forgot its subscription).
    #[test]
    fn a_device_that_paired_during_its_link_counts_when_the_link_ends() {
        let now = Instant::now();
        let (mut state, _) = started();
        let a = used_link(&mut state, addr(1), now);
        // (The pairing ran here; nothing about it is recorded.)
        let registration = state.registration;
        state.link_lost(a, "closed");
        assert_eq!(state.registration, registration);
        state.paired_link_ended(registration);
        assert_eq!(state.reregistration(now), Some(REASON_PAIRED));

        // The core kept this side's central link and closed the device's
        // own: BlueZ still holds that subscription, so the end of the
        // central link asks too. A central link with a device whose
        // subscription never became a link does not.
        let (mut state, _) = started();
        assert!(state.may_keep_subscription(addr(1), false));
        assert!(!state.may_keep_subscription(addr(1), true));
        assert!(state.accept_subscriber(addr(1), state.registration, now));
        assert!(state.may_keep_subscription(addr(1), true));
        assert!(!state.may_keep_subscription(addr(2), true));
        state.register_again(REASON_SWALLOWED, now);
        assert!(!state.may_keep_subscription(addr(1), true), "forgotten");

        // The answer comes after the service was registered again: void.
        let (mut state, _) = started();
        let a = used_link(&mut state, addr(1), now);
        let registration = state.registration;
        state.link_lost(a, "closed");
        state.register_again(REASON_SWALLOWED, now);
        state.paired_link_ended(registration);
        assert_eq!(state.idle_reason, None);
        // Nor once a new registration is in place.
        assert!(state.app_registered(state.generation).is_some());
        state.paired_link_ended(registration);
        assert_eq!(state.idle_reason, None);
    }

    /// Two peripheral links in a row that ended without a write socket and
    /// without a chunk: BlueZ's queue of writes is probably stuck.
    #[test]
    fn links_that_receive_nothing_ask_for_a_registration_once_idle() {
        let now = Instant::now();
        let (mut state, _) = started();
        let (a, _) = state.add_link(false, addr(1), 182, false);
        state.link_lost(a, "closed");
        assert_eq!(state.idle_reason, None, "one is not enough");
        let (b, _) = state.add_link(false, addr(2), 182, false);
        state.disconnect(b, false, now);
        assert_eq!(state.reregistration(now), Some(REASON_QUIET));

        // A write socket that opens (any central's) starts the count again
        // and withdraws the reason.
        let (mut state, _) = started();
        let (a, _) = state.add_link(false, addr(1), 182, false);
        state.link_lost(a, "closed");
        state.rx_socket(addr(5), true, now);
        state.rx_socket(addr(5), false, now);
        let (b, _) = state.add_link(false, addr(2), 182, false);
        state.link_lost(b, "closed");
        assert_eq!(state.idle_reason, None);
        let (c, _) = state.add_link(false, addr(3), 182, false);
        state.link_lost(c, "closed");
        assert_eq!(state.idle_reason, Some(REASON_QUIET));
        state.rx_socket(addr(5), true, now);
        assert_eq!(state.idle_reason, None);
        assert_eq!(state.quiet_links, 0);

        // Writes on an older socket prove nothing: a link that received
        // chunks but whose socket opened before the quiet ones neither
        // counts nor starts the count again.
        let (mut state, _) = started();
        let old = used_link(&mut state, addr(1), now);
        state.rx(addr(1), b"data");
        let (a, _) = state.add_link(false, addr(2), 182, false);
        state.link_lost(a, "closed");
        state.link_lost(old, "closed");
        assert_eq!(state.quiet_links, 1);
        let (b, _) = state.add_link(false, addr(3), 182, false);
        state.link_lost(b, "closed");
        assert_eq!(state.idle_reason, Some(REASON_QUIET));

        // A central whose write socket opened before its subscription is
        // not quiet.
        let (mut state, _) = started();
        for n in 1..=3 {
            state.rx_socket(addr(n), true, now);
            let (id, _) = state.add_link(false, addr(n), 182, false);
            state.link_lost(id, "closed");
        }
        assert_eq!(state.quiet_links, 0);

        // Links that the service's removal ends are not counted.
        let (mut state, _) = started();
        state.add_link(false, addr(1), 182, false);
        state.add_link(false, addr(2), 182, false);
        state.register_again(REASON_SWALLOWED, now);
        assert_eq!((state.quiet_links, state.idle_reason), (0, None));
    }

    #[test]
    fn registrations_for_idle_reasons_come_at_most_every_10_s() {
        let now = Instant::now();
        let (mut state, _) = started();
        let a = used_link(&mut state, addr(1), now);
        let registration = state.registration;
        state.link_lost(a, "closed");
        state.paired_link_ended(registration);
        assert_eq!(state.reregistration(now), Some(REASON_PAIRED));
        state.register_again(REASON_PAIRED, now);
        assert!(state.app_registered(state.generation).is_some());
        // The next paired link ends 5 s later: it waits for the rest of the
        // 10 s, and the supervisor wakes for it.
        let soon = now + Duration::from_secs(5);
        let b = used_link(&mut state, addr(1), soon);
        let registration = state.registration;
        state.link_lost(b, "closed");
        state.paired_link_ended(registration);
        assert_eq!(state.reregistration(soon), None);
        assert_eq!(state.wake_at(soon), Some(now + IDLE_EVERY));
        assert_eq!(state.reregistration(now + IDLE_EVERY), Some(REASON_PAIRED));
        // The stuck-queue reason shares the limit.
        state.register_again(REASON_PAIRED, now + IDLE_EVERY);
        assert!(state.app_registered(state.generation).is_some());
        for n in 2..=3 {
            let (id, _) = state.add_link(false, addr(n), 182, false);
            state.link_lost(id, "closed");
        }
        assert_eq!(state.idle_reason, Some(REASON_QUIET));
        let later = now + IDLE_EVERY + Duration::from_secs(1);
        assert_eq!(state.reregistration(later), None);
        assert_eq!(
            state.reregistration(now + 2 * IDLE_EVERY),
            Some(REASON_QUIET)
        );
    }

    #[test]
    fn registering_again_ends_peripheral_links_and_waits_for_the_gap() {
        let now = Instant::now();
        let (mut state, log) = started();
        let (a, _) = state.add_link(false, addr(1), 182, false);
        let (b, _) = state.add_link(false, addr(2), 182, false);
        let (c, _) = state.add_link(true, addr(3), 182, true);
        state.rx_socket(addr(4), true, now);
        state.rx(addr(4), b"early");
        let registration = state.registration;
        take(&log);
        state.register_again(REASON_SWALLOWED, now);
        assert_eq!(
            take(&log),
            [format!("LinkDown({a})"), format!("LinkDown({b})")]
        );
        assert_eq!(state.book.links.keys().copied().collect::<Vec<_>>(), [c]);
        assert!(state.early.is_empty() && state.orphans.is_empty());
        assert!(state.registration > registration, "its events are void");
        // The links it ended do not ask for yet another registration.
        assert!(state.idle_reason.is_none() && !state.force);
        assert_eq!(state.wake_at(now), Some(now + REREGISTER_GAP));
        assert!(!state.plan(now).app, "the old service goes first");
        assert!(!state.plan(now + REREGISTER_GAP / 2).app);
        assert!(state.plan(now + REREGISTER_GAP).app);
        assert_eq!(state.wake_at(now + REREGISTER_GAP), None);
    }

    /// Events that waited for the state's lock while the service was
    /// removed belong to a dead registration and change nothing.
    #[test]
    fn events_of_an_earlier_registration_are_ignored() {
        let now = Instant::now();
        let (mut state, _) = started();
        let old = state.registration;
        let since = state.rx_socket(addr(2), true, now).unwrap();
        assert!(state.accept_subscriber(addr(1), old, now));
        state.register_again(REASON_SWALLOWED, now);
        assert!(!state.accept_subscriber(addr(1), old, now));
        assert!(!state.still_orphan(addr(2), since, old));
        let new = state.app_registered(state.generation).unwrap();
        assert!(!state.accept_subscriber(addr(1), old, now));
        assert!(state.served.is_empty());
        assert!(state.accept_subscriber(addr(1), new, now));
        // A registration that came when it was no longer wanted is not
        // taken (its handle is dropped, with the gap).
        let generation = state.generation;
        state.reset();
        state.start(true);
        state.set_available(true, false);
        assert_eq!(state.app_registered(generation), None);
        state.app_dropped(now);
        assert!(!state.plan(now).app);
        assert!(state.plan(now + REREGISTER_GAP).app);
    }

    #[test]
    fn a_swallowed_subscription_forces_a_registration_at_most_every_30_s() {
        let now = Instant::now();
        let (mut state, _) = started();
        let registration = state.registration;
        // Another central's link is up, so the idle rules do not apply.
        state.add_link(false, addr(1), 182, false);
        // A central that has not subscribed to this registration keeps a
        // link from before: registering again would not help it.
        let since = state.rx_socket(addr(2), true, now).unwrap();
        state.swallowed(addr(2), since, registration, now);
        assert!(!state.force);
        state.subscribed_from(addr(2));
        let later = now + ORPHAN_WAIT;
        assert!(state.still_orphan(addr(2), since, registration));
        // Another socket, registration or a link since: not this watch's.
        state.swallowed(
            addr(2),
            since + Duration::from_millis(1),
            registration,
            later,
        );
        state.swallowed(addr(2), since, registration + 1, later);
        assert!(!state.force);
        state.swallowed(addr(2), since, registration, later);
        assert!(state.force);
        assert_eq!(state.reregistration(later), Some(REASON_SWALLOWED));
        assert!(state.force, "cleared only with the service");
        state.app_gone(later);
        assert!(!state.force && state.orphans.is_empty());

        // Again within 30 s: it waits, and the supervisor wakes for it.
        assert!(state.served.is_empty(), "forgotten with the service");
        let registration = state.registration;
        state.add_link(false, addr(1), 182, false);
        state.subscribed_from(addr(2));
        let since = state.rx_socket(addr(2), true, later).unwrap();
        state.swallowed(addr(2), since, registration, later);
        let soon = later + Duration::from_secs(10);
        assert_eq!(state.reregistration(soon), None);
        assert_eq!(state.wake_at(soon), Some(later + FORCED_EVERY));
        assert_eq!(
            state.reregistration(later + FORCED_EVERY),
            Some(REASON_SWALLOWED)
        );

        // A closed socket or a link that came up ends the watch.
        let (mut state, _) = started();
        let registration = state.registration;
        let since = state.rx_socket(addr(2), true, now).unwrap();
        state.rx_socket(addr(2), false, now);
        assert!(!state.still_orphan(addr(2), since, registration));
        let since = state.rx_socket(addr(2), true, now).unwrap();
        state.subscribed_from(addr(2));
        state.add_link(false, addr(2), 182, false);
        state.swallowed(addr(2), since, registration, now);
        assert!(!state.force);
    }

    /// The first forced registration is due at once: `swallowed` kicks the
    /// supervisor, and `wake_at` names no time in the past (which would
    /// make it spin).
    #[test]
    fn a_first_forced_registration_is_kicked_not_scheduled() {
        let now = Instant::now();
        let (mut state, _) = started();
        state.add_link(false, addr(1), 182, false);
        state.force = true;
        assert_eq!(state.last_forced, None);
        assert_eq!(state.wake_at(now), None);
        assert_eq!(state.reregistration(now), Some(REASON_SWALLOWED));
        assert_eq!(state.last_forced, Some(now));
        // Still set (until the service goes): the next one is 30 s away.
        assert_eq!(state.wake_at(now), Some(now + FORCED_EVERY));
    }

    /// A subscriber that is refused is not recorded as served, and a
    /// central that would be refused never forces a registration.
    #[test]
    fn a_refused_subscriber_does_not_force_a_registration() {
        let now = Instant::now();
        let (mut state, _) = started();
        let registration = state.registration;
        state.book.bans.insert(addr(2), now + BAN_TIME);
        assert!(!state.accept_subscriber(addr(2), registration, now));
        assert!(!state.served.contains(&addr(2)));
        // Even when it was served before its ban.
        state.subscribed_from(addr(2));
        let since = state.rx_socket(addr(2), true, now).unwrap();
        state.swallowed(addr(2), since, registration, now + ORPHAN_WAIT);
        assert!(!state.force, "banned");

        // The limit of peripheral links.
        let (mut state, _) = started();
        let registration = state.registration;
        for n in 0..MAX_PERIPHERAL_LINKS {
            state.add_link(false, addr(10 + n as u8), 182, false);
        }
        assert!(!state.accept_subscriber(addr(2), registration, now));
        assert!(!state.served.contains(&addr(2)));
        state.subscribed_from(addr(2));
        let since = state.rx_socket(addr(2), true, now).unwrap();
        state.swallowed(addr(2), since, registration, now + ORPHAN_WAIT);
        assert!(!state.force, "8 links");
    }

    #[test]
    fn orphans_are_bounded() {
        let now = Instant::now();
        let (mut state, _) = started();
        for n in 0..(MAX_ORPHANS as u8 + 4) {
            state.rx_socket(addr(n), true, now);
        }
        assert_eq!(state.orphans.len(), MAX_ORPHANS);
        assert_eq!(state.rx_socket(addr(200), true, now), None);
        // One already known is renewed.
        assert!(state.rx_socket(addr(0), true, now).is_some());
    }

    #[test]
    fn remembered_devices_are_bounded_and_new_ones_reported() {
        let now = Instant::now();
        let mut map = HashMap::new();
        assert!(remember(&mut map, addr(1), now));
        assert!(!remember(&mut map, addr(1), now + RECHECK_AFTER), "known");
        for n in 2..=MAX_REMEMBERED {
            remember(
                &mut map,
                Address([0x02, 0, 0, 0, (n >> 8) as u8, n as u8]),
                now,
            );
        }
        assert_eq!(map.len(), MAX_REMEMBERED);
        assert!(
            !remember(&mut map, addr(1), now),
            "known: nothing forgotten"
        );
        assert_eq!(map.len(), MAX_REMEMBERED);
        assert!(remember(
            &mut map,
            Address([0x02, 0, 0, 0, 0x7F, 0x7F]),
            now
        ));
        assert_eq!(map.len(), 1, "full: emptied first");
    }

    #[test]
    fn scanning_follows_start() {
        let now = Instant::now();
        let (mut state, _) = recorded();
        let generation = state.generation;
        assert!(!state.may_connect(addr(1), generation, now), "not started");
        state.start(true);
        assert!(
            !state.may_connect(addr(1), generation, now),
            "adapter unknown"
        );
        state.set_available(true, false);
        assert!(state.may_connect(addr(1), generation, now));
        state.start(false);
        assert!(!state.may_connect(addr(1), generation, now), "scan off");
        state.start(true);
        assert!(
            !state.may_connect(addr(1), generation + 1, now),
            "other generation"
        );
        state.reset();
        assert!(state.want_scan, "scanning is the default after reset");
    }

    #[test]
    fn plan_keeps_the_service_for_peripheral_links() {
        let now = Instant::now();
        let (mut state, _) = recorded();
        state.start(true);
        state.set_available(true, false);
        let plan = state.plan(now);
        assert!(plan.app && plan.adv && plan.scan);
        state.stop();
        state.add_link(false, addr(1), 20, false);
        let plan = state.plan(now);
        assert!(plan.app && !plan.adv && !plan.scan);
        state.app_failed(now);
        let plan = state.plan(now);
        assert!(!plan.app, "waits for the retry time");
        assert!(state.plan(now + RESTART_DELAY).app);
    }

    /// The service waits only for its own back-off, the gap and a call in
    /// flight; advertising waits for the service too, scanning does not.
    #[test]
    fn the_service_waits_only_for_its_own_back_off() {
        let now = Instant::now();
        let (mut state, _) = started();
        // Scanning (or advertising) failed: the service is not held back.
        state.failed("scan", now);
        let plan = state.plan(now);
        assert!(plan.app && !plan.adv && !plan.scan);
        assert_eq!(state.wake_at(now), Some(now + RESTART_DELAY));
        let plan = state.plan(now + RESTART_DELAY);
        assert!(plan.app && plan.adv && plan.scan);
        // The service failed: scanning goes on, advertising waits for it.
        let (mut state, _) = started();
        state.app_failed(now);
        let plan = state.plan(now);
        assert!(!plan.app && !plan.adv && plan.scan);
        assert_eq!(state.wake_at(now), Some(now + RESTART_DELAY));
        assert!(state.plan(now + RESTART_DELAY).app);
        // A call still in flight: none other starts.
        let (mut state, _) = started();
        state.app_in_flight = true;
        let plan = state.plan(now);
        assert!(!plan.app && !plan.adv && plan.scan);
        state.app_in_flight = false;
        assert!(state.plan(now).app);
        // A start after a stop forgets the back-off.
        state.app_failed(now);
        state.stop();
        state.start(true);
        assert!(state.plan(now).app);
    }

    extern "C" fn record_event(
        event: i32,
        link: i64,
        flag: i32,
        number: i64,
        data: *const u8,
        length: usize,
    ) {
        let data = if data.is_null() {
            Vec::new()
        } else {
            // SAFETY: the library passes `length` readable bytes.
            unsafe { std::slice::from_raw_parts(data, length) }.to_vec()
        };
        EVENTS
            .lock()
            .unwrap()
            .push((event, link, flag, number, data));
    }

    type Recorded = (i32, i64, i32, i64, Vec<u8>);
    static EVENTS: Mutex<Vec<Recorded>> = Mutex::new(Vec::new());

    #[test]
    fn c_interface() {
        unsafe {
            assert_eq!(
                ferrybeam_ble_call(METHOD_PERMISSION, 0, 0, std::ptr::null(), 0),
                0
            );
            assert_eq!(
                ferrybeam_ble_call(METHOD_REQUEST_PERMISSION, 0, 0, std::ptr::null(), 0),
                0
            );
            assert_eq!(ferrybeam_ble_call(42, 0, 0, std::ptr::null(), 0), BAD_CALL);
            assert_eq!(
                ferrybeam_ble_call(METHOD_SEND, 1, 0, std::ptr::null(), 3),
                BAD_CALL
            );
            assert_eq!(
                ferrybeam_ble_call(METHOD_SEND, -1, 0, b"abc".as_ptr(), 3),
                0
            );
            assert_eq!(
                ferrybeam_ble_call(METHOD_DISCONNECT, 7, 1, std::ptr::null(), 0),
                0
            );
        }
        // A link (as the library makes them) reaches the callback with its
        // arguments.
        ferrybeam_ble_init(Some(record_event));
        let id = with_state(|s| {
            s.available = true;
            s.add_link(true, addr(1), 182, true).0
        });
        with_state(|s| {
            s.chunk(id, b"hi");
            s.sent(id, 3);
        });
        unsafe {
            assert_eq!(
                ferrybeam_ble_call(METHOD_DISCONNECT, id as i64, 1, std::ptr::null(), 0),
                0
            );
        }
        let link = id as i64;
        assert_eq!(
            std::mem::take(&mut *EVENTS.lock().unwrap()),
            [
                (EVENT_LINK_UP, link, 1, 182, vec![]),
                (EVENT_CHUNK, link, 0, 0, b"hi".to_vec()),
                (EVENT_SENT, link, 0, 3, vec![]),
                (EVENT_LINK_DOWN, link, 0, 0, vec![]),
            ]
        );
        assert!(with_state(|s| s.book.banned(addr(1), Instant::now())));
        // Without BlueZ (as in the build image, which has no system bus) a
        // start reports the adapter off.
        unsafe {
            assert_eq!(
                ferrybeam_ble_call(METHOD_START, 0, 1, std::ptr::null(), 0),
                0
            );
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        let adapter_off = loop {
            if EVENTS
                .lock()
                .unwrap()
                .iter()
                .any(|e| e.0 == EVENT_ADAPTER && e.2 == 0)
            {
                break true;
            }
            if Instant::now() > deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        unsafe {
            assert_eq!(
                ferrybeam_ble_call(METHOD_RESET, 0, 0, std::ptr::null(), 0),
                0
            );
        }
        ferrybeam_ble_init(None);
        assert!(adapter_off);
    }
}
