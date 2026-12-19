#include "ble_link.h"

#include <flutter/standard_method_codec.h>
#include <objbase.h>

#include <winrt/base.h>
#include <winrt/Windows.Devices.Bluetooth.Advertisement.h>
#include <winrt/Windows.Devices.Bluetooth.GenericAttributeProfile.h>
#include <winrt/Windows.Devices.Bluetooth.h>
#include <winrt/Windows.Devices.Radios.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Foundation.Metadata.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Storage.Streams.h>
#include <winrt/Windows.System.Threading.h>

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <deque>
#include <map>
#include <mutex>
#include <optional>
#include <set>
#include <string>
#include <utility>

// How this works (docs/architecture/bluetooth.md, "GATT service" and
// "Native contract"):
//
//  * Threads. WinRT calls and callbacks run on the thread pool (in the MTA,
//    kept alive with CoIncrementMTAUsage). Core's state is guarded by one
//    mutex, which is never held while calling into WinRT, so a callback that
//    waits for the mutex cannot deadlock a WinRT call that waits for that
//    callback. Calls from Dart arrive on the platform thread and only queue
//    work. Everything for Dart goes into Core::outbox in order; the first
//    entry posts kDrainMessage to a message-only window, and BleLink::Drain
//    (platform thread) delivers the batch.
//  * Adapter state (adapter present, LE roles, radio on/off) is applied by
//    Reconcile, which runs on one background worker at a time; callbacks only
//    record what changed and schedule it.
//  * Scanning follows `start{scan}` (want_scan): with scan false only the
//    watcher is stopped; advertising, links and connect attempts already in
//    progress are left alone, and nothing (restart timer, adapter coming
//    back) starts the watcher again until a `start{scan:true}`.
//  * Central: watcher (filtered on the service UUID) -> FromBluetoothAddress
//    -> GattSession (MaintainConnection) -> service -> RX / TX -> TX ValueChanged
//    handler -> CCCD notify -> linkUp. 10 s for all of it (timer cancels the
//    pending operation), 30 s before the same address is tried again.
//  * Peripheral: GattServiceProvider with RX (write without response) and TX
//    (notify). A client that subscribes to TX becomes a link; one that
//    unsubscribes or whose session closes is linkDown. Windows cannot drop a
//    connected client, so `disconnect` only abandons the link and ignores the
//    client until it unsubscribes (and for 10 minutes with `ban`).
//  * Lifetime: callbacks hold weak references to Core; coroutines hold strong
//    ones and count themselves in Core::active, so Shutdown can cancel what is
//    pending and wait (bounded) for them to finish.

namespace {

namespace wf = winrt::Windows::Foundation;
namespace bt = winrt::Windows::Devices::Bluetooth;
namespace adv = winrt::Windows::Devices::Bluetooth::Advertisement;
namespace gatt = winrt::Windows::Devices::Bluetooth::GenericAttributeProfile;
namespace radios = winrt::Windows::Devices::Radios;
namespace streams = winrt::Windows::Storage::Streams;
namespace threading = winrt::Windows::System::Threading;

using Clock = std::chrono::steady_clock;
using Bytes = std::vector<uint8_t>;

const winrt::guid kServiceUuid{"1271f6b1-9285-47cf-ad1e-f5071bd2fa4b"};
const winrt::guid kRxUuid{"d78143b4-326f-4bda-abe9-0c05a408d080"};
const winrt::guid kTxUuid{"71c1dcb9-ae6e-4734-bc2a-9b78960bdea9"};

constexpr char kChannel[] = "app.ferrybeam/ble";
constexpr wchar_t kWindowClass[] = L"FerryBeamBleSink";
constexpr UINT kDrainMessage = WM_APP + 0x40;

// Central links (including attempts in progress) and peripheral links are
// limited separately, so clients connecting to us cannot stop us from
// connecting out.
constexpr size_t kMaxCentralLinks = 4;
constexpr size_t kMaxPeripheralLinks = 8;
constexpr auto kConnectTimeout = std::chrono::seconds(10);
constexpr auto kRetryAfterFailure = std::chrono::seconds(30);
constexpr auto kBanTime = std::chrono::minutes(10);
// First delay before restarting a scan or advertisement that the system
// stopped with an error; doubles with each further failure (to ~5 minutes).
constexpr auto kRestartDelay = std::chrono::seconds(5);
// A client may subscribe before the MTU exchange; wait this long for a larger
// MTU before reporting the link.
constexpr auto kMtuWait = std::chrono::milliseconds(1000);
constexpr auto kMtuPoll = std::chrono::milliseconds(50);
constexpr auto kShutdownWait = std::chrono::seconds(3);
constexpr uint16_t kDefaultAttMtu = 23;
constexpr int64_t kMaxChunk = 509;
constexpr int64_t kMinChunk = 20;
constexpr size_t kMaxEarlyChunks = 64;
constexpr size_t kMaxQueuedChunks = 1024;
// Chunks per link handed to the stack and not yet completed. One at a time
// gives one chunk per connection interval (~18 KB/s); several let the stack
// fill each connection event.
constexpr int kMaxInFlight = 6;

// State changes only; never data.
void Log(const wchar_t* format, ...) {
  wchar_t text[256];
  va_list args;
  va_start(args, format);
  _vsnwprintf_s(text, _TRUNCATE, format, args);
  va_end(args);
  std::wstring line = L"[ferrybeam ble] ";
  line += text;
  line += L"\n";
  ::OutputDebugStringW(line.c_str());
}

int64_t ChunkFromPdu(uint32_t pdu) {
  if (pdu < kDefaultAttMtu) {
    return kMinChunk;
  }
  return std::clamp<int64_t>(static_cast<int64_t>(pdu) - 3, kMinChunk,
                             kMaxChunk);
}

Bytes CopyBuffer(streams::IBuffer const& buffer) {
  if (!buffer || buffer.Length() == 0) {
    return Bytes();
  }
  return Bytes(buffer.data(), buffer.data() + buffer.Length());
}

streams::Buffer MakeBuffer(const Bytes& bytes) {
  const uint32_t length = static_cast<uint32_t>(bytes.size());
  streams::Buffer buffer(length);
  if (length > 0) {
    std::memcpy(buffer.data(), bytes.data(), length);
  }
  buffer.Length(length);
  return buffer;
}

template <typename Duration>
wf::TimeSpan ToTimeSpan(Duration duration) {
  return std::chrono::duration_cast<wf::TimeSpan>(duration);
}

bool HasProperty(gatt::GattCharacteristicProperties properties,
                 gatt::GattCharacteristicProperties wanted) {
  return (static_cast<uint32_t>(properties) & static_cast<uint32_t>(wanted)) !=
         0;
}

// One entry for Dart. `method` empty: the answer to pending permission calls.
struct Outgoing {
  std::string method;
  int64_t link = 0;
  bool flag = false;    // adapter.on, linkUp.central
  int64_t number = 0;   // linkUp.maxChunk, sent.count
  Bytes data;           // chunk.data
  std::string answer;   // permission answer
};

struct Link {
  int64_t id = 0;
  bool central = false;
  bool up = false;    // linkUp reported
  bool dead = false;  // gone; linkDown reported if it was up
  bool issuing = false;  // a thread is starting sends (IssueChunks)
  int in_flight = 0;     // started, not yet completed
  bool send_error_logged = false;
  uint64_t address = 0;  // central: the peripheral's Bluetooth address
  std::wstring key;      // peripheral: the client's device id
  std::deque<Bytes> queue;
  std::vector<Bytes> early;  // received before linkUp

  // Central.
  bt::BluetoothLEDevice device{nullptr};
  gatt::GattDeviceService service{nullptr};
  gatt::GattCharacteristic rx{nullptr};
  gatt::GattCharacteristic tx{nullptr};
  // Throughput-optimized connection parameters (Windows 11); in force until
  // closed, so kept for the life of the link.
  bt::BluetoothLEPreferredConnectionParametersRequest parameters{nullptr};
  winrt::event_token value_token{};
  winrt::event_token connection_token{};
  // Both: the GATT session (central: ours; peripheral: the client's).
  gatt::GattSession session{nullptr};
  winrt::event_token session_token{};
  // Peripheral.
  gatt::GattSubscribedClient client{nullptr};
  gatt::GattLocalCharacteristic local_tx{nullptr};
};

// Asks for throughput-optimized connection parameters (shorter connection
// interval) on Windows 11 and later; skipped where the API does not exist.
void RequestThroughput(Link& link) {
  static const bool supported = [] {
    try {
      return winrt::Windows::Foundation::Metadata::ApiInformation::
          IsMethodPresent(L"Windows.Devices.Bluetooth.BluetoothLEDevice",
                          L"RequestPreferredConnectionParameters");
    } catch (...) {
      return false;
    }
  }();
  if (!supported || !link.device) return;
  try {
    link.parameters = link.device.RequestPreferredConnectionParameters(
        bt::BluetoothLEPreferredConnectionParameters::ThroughputOptimized());
    Log(L"connection parameters requested (status %d)",
        static_cast<int>(link.parameters.Status()));
  } catch (winrt::hresult_error const& e) {
    Log(L"connection parameters not set (0x%08X)",
        static_cast<unsigned>(e.code().value));
  }
}

// A central connection attempt; the timeout cancels whatever it waits for.
struct Attempt {
  std::mutex mu;
  bool aborted = false;
  wf::IAsyncInfo op{nullptr};
  bt::BluetoothLEDevice device{nullptr};

  void Track(wf::IAsyncInfo const& info) {
    std::lock_guard<std::mutex> lock(mu);
    op = info;
    if (aborted) {
      try {
        info.Cancel();
      } catch (...) {
      }
    }
  }
  void SetDevice(bt::BluetoothLEDevice const& value) {
    std::lock_guard<std::mutex> lock(mu);
    device = value;
  }
  void Abort() {
    wf::IAsyncInfo current{nullptr};
    bt::BluetoothLEDevice current_device{nullptr};
    {
      std::lock_guard<std::mutex> lock(mu);
      aborted = true;
      current = op;
      current_device = device;
    }
    try {
      if (current) current.Cancel();
    } catch (...) {
    }
    try {
      if (current_device) current_device.Close();
    } catch (...) {
    }
  }
  void ThrowIfAborted() {
    std::lock_guard<std::mutex> lock(mu);
    if (aborted) {
      throw winrt::hresult_canceled();
    }
  }
  void Finish() {
    std::lock_guard<std::mutex> lock(mu);
    op = nullptr;
    device = nullptr;
  }
};

// Order of writes from one client: GetRequestAsync can complete out of order,
// so each write takes a number when it arrives and is delivered in that order.
struct RxOrder {
  uint64_t next_in = 0;
  uint64_t next_out = 0;
  std::map<uint64_t, std::optional<Bytes>> ready;
};

struct WatcherParts {
  adv::BluetoothLEAdvertisementWatcher watcher{nullptr};
  winrt::event_token received{};
  winrt::event_token stopped{};
};

struct ProviderParts {
  gatt::GattServiceProvider provider{nullptr};
  gatt::GattLocalCharacteristic rx{nullptr};
  gatt::GattLocalCharacteristic tx{nullptr};
  winrt::event_token status{};
  winrt::event_token write{};
  winrt::event_token subscribers{};
};

// Revokes our handlers first, so stopping does not look like a failure.
void StopWatcherParts(WatcherParts& parts) {
  if (!parts.watcher) return;
  try {
    if (parts.received.value) parts.watcher.Received(parts.received);
    if (parts.stopped.value) parts.watcher.Stopped(parts.stopped);
    parts.watcher.Stop();
  } catch (...) {
  }
  parts = WatcherParts();
}

// Stops advertising and drops the service; dropping the last reference to
// the provider unpublishes it.
void ReleaseProviderParts(ProviderParts& parts) {
  if (!parts.provider) return;
  try {
    if (parts.status.value) parts.provider.AdvertisementStatusChanged(parts.status);
    if (parts.rx && parts.write.value) parts.rx.WriteRequested(parts.write);
    if (parts.tx && parts.subscribers.value) {
      parts.tx.SubscribedClientsChanged(parts.subscribers);
    }
    parts.provider.StopAdvertising();
  } catch (...) {
  }
  parts = ProviderParts();
}

}  // namespace

struct BleLink::Core : std::enable_shared_from_this<BleLink::Core> {
  explicit Core(HWND sink_window) : sink(sink_window) {
    CO_MTA_USAGE_COOKIE cookie = nullptr;
    // Thread-pool threads are then in the MTA without initializing COM
    // themselves. Never released: lives as long as the process.
    ::CoIncrementMTAUsage(&cookie);
  }

  // ---- Platform thread ----

  std::optional<std::string> PermissionAnswer() {
    std::lock_guard<std::mutex> lock(mu);
    if (!probed) return std::nullopt;
    return std::string(Usable() ? "granted" : "unsupported");
  }

  void EnsureProbe() {
    {
      std::lock_guard<std::mutex> lock(mu);
      if (shutdown || probing || probed) return;
      probing = true;
    }
    RunProbe(shared_from_this());
  }

  // `scan` false: advertise only (docs/architecture/bluetooth.md, "Native contract"). Calling it
  // again while started only switches scanning; the adapter state is not
  // reported again then.
  void Start(bool scan) {
    bool reprobe = false;
    bool scan_changed = false;
    {
      std::lock_guard<std::mutex> lock(mu);
      if (shutdown) return;
      if (!want) {
        // Report the adapter state again on every stop -> start.
        reported_on.reset();
        central_failures = 0;
        peripheral_failures = 0;
      } else {
        scan_changed = scan != want_scan;
      }
      want = true;
      want_scan = scan;
      ever_started = true;
      // Advertising that was kept on for peripheral links simply goes on
      // (restarting it would change the address and cut off subscribers).
      stop_advertising_pending = false;
      // No usable adapter last time: look again (a dongle may have been
      // plugged in since).
      if (probed && !Usable() && !probing) {
        probing = true;
        reprobe = true;
      }
    }
    if (scan_changed) Log(L"scan %s", scan ? L"on" : L"off");
    if (reprobe) RunProbe(shared_from_this());
    ScheduleReconcile();
  }

  void Stop() {
    {
      std::lock_guard<std::mutex> lock(mu);
      if (shutdown || !want) return;
      want = false;
    }
    ScheduleReconcile();
  }

  void Send(int64_t id, Bytes data) {
    std::shared_ptr<Link> link;
    bool spawn = false;
    {
      std::lock_guard<std::mutex> lock(mu);
      auto it = links.find(id);
      if (shutdown || it == links.end() || it->second->dead) return;
      link = it->second;
      if (link->queue.size() >= kMaxQueuedChunks) return;
      link->queue.push_back(std::move(data));
      if (!link->issuing && link->in_flight < kMaxInFlight) {
        link->issuing = true;
        spawn = true;
      }
    }
    if (spawn) RunIssue(shared_from_this(), link);
  }

  void Disconnect(int64_t id, bool ban) {
    std::shared_ptr<Link> link;
    bool release = false;
    {
      std::lock_guard<std::mutex> lock(mu);
      auto it = links.find(id);
      if (shutdown || it == links.end()) return;
      link = it->second;
      if (ban) {
        const auto until = Clock::now() + kBanTime;
        if (link->central) {
          banned_addresses[link->address] = until;
        } else {
          banned_clients[link->key] = until;
        }
      }
      if (!link->central) {
        // Still subscribed (Windows cannot drop it): ignore it from now on.
        ignored_clients.insert(link->key);
      }
      release = MarkDownLocked(link, /*back_off=*/true);
    }
    Log(L"link %lld disconnected%s", id, ban ? L" (ban)" : L"");
    if (release) ReleaseLater(link);
    if (!link->central) ScheduleReconcile();
  }

  // Forget everything from the previous node: no scanning or advertising,
  // no links (without linkDown), no bans or back-off. The service is dropped
  // too, so clients still subscribed from before are gone with it; it is
  // created again on the next `start`.
  void Reset() {
    std::vector<std::shared_ptr<Link>> all;
    std::vector<std::shared_ptr<Attempt>> pending;
    WatcherParts old_watcher;
    ProviderParts old_provider;
    {
      std::lock_guard<std::mutex> lock(mu);
      if (shutdown) return;
      want = false;
      want_scan = true;
      reported_on.reset();
      central_failures = 0;
      peripheral_failures = 0;
      // Connect attempts in flight are discarded when they finish.
      ++generation;
      std::set<Link*> seen;
      auto forget = [&](const std::shared_ptr<Link>& link) {
        if (!seen.insert(link.get()).second) return;
        link->dead = true;
        link->queue.clear();
        link->early.clear();
        all.push_back(link);
      };
      for (auto& entry : links) forget(entry.second);
      for (auto& entry : peripheral_links) forget(entry.second);
      links.clear();
      peripheral_links.clear();
      ignored_clients.clear();
      rx_order.clear();
      for (auto& entry : attempts) pending.push_back(entry.second);
      attempts.clear();
      backoff.clear();
      banned_addresses.clear();
      banned_clients.clear();
      old_watcher = TakeWatcherLocked();
      old_provider = TakeProviderLocked();
      // Link events Dart has not had yet belong to the previous node.
      for (auto it = outbox.begin(); it != outbox.end();) {
        const bool link_event = !it->method.empty() && it->method != "adapter";
        it = link_event ? outbox.erase(it) : std::next(it);
      }
    }
    for (auto& attempt : pending) attempt->Abort();
    StopWatcherParts(old_watcher);
    ReleaseProviderParts(old_provider);
    for (auto& link : all) ReleaseLater(link);
    Log(L"reset (%zu links forgotten)", all.size());
  }

  WatcherParts TakeWatcherLocked() {
    WatcherParts parts{watcher, watcher_received, watcher_stopped};
    watcher = nullptr;
    watcher_received = {};
    watcher_stopped = {};
    watcher_failed = false;
    return parts;
  }

  ProviderParts TakeProviderLocked() {
    ProviderParts parts{provider,      rx_char,     tx_char,
                        provider_status_token, write_token,
                        subscribers_token};
    provider = nullptr;
    rx_char = nullptr;
    tx_char = nullptr;
    provider_status_token = {};
    write_token = {};
    subscribers_token = {};
    advertising = false;
    stop_advertising_pending = false;
    return parts;
  }

  std::deque<Outgoing> TakeOutbox() {
    std::lock_guard<std::mutex> lock(mu);
    std::deque<Outgoing> items;
    items.swap(outbox);
    posted = false;
    return items;
  }

  void Shutdown();

  // ---- Shared ----

  bool Usable() const { return has_le && (central_ok || peripheral_ok); }

  void PushLocked(Outgoing item) {
    if (shutdown) return;
    outbox.push_back(std::move(item));
    if (!posted && sink) {
      posted = ::PostMessageW(sink, kDrainMessage, 0, 0) != FALSE;
    }
  }
  void PushAdapterLocked(bool on) {
    Outgoing item;
    item.method = "adapter";
    item.flag = on;
    PushLocked(std::move(item));
  }
  void PushLinkUpLocked(Link& link, int64_t max_chunk) {
    Outgoing item;
    item.method = "linkUp";
    item.link = link.id;
    item.flag = link.central;
    item.number = max_chunk;
    PushLocked(std::move(item));
    for (Bytes& chunk : link.early) {
      PushChunkLocked(link.id, std::move(chunk));
    }
    link.early.clear();
  }
  void PushLinkDownLocked(int64_t id) {
    Outgoing item;
    item.method = "linkDown";
    item.link = id;
    PushLocked(std::move(item));
  }
  void PushChunkLocked(int64_t id, Bytes data) {
    Outgoing item;
    item.method = "chunk";
    item.link = id;
    item.data = std::move(data);
    PushLocked(std::move(item));
  }
  void PushSentLocked(int64_t id) {
    if (!outbox.empty() && outbox.back().method == "sent" &&
        outbox.back().link == id) {
      ++outbox.back().number;
      return;
    }
    Outgoing item;
    item.method = "sent";
    item.link = id;
    item.number = 1;
    PushLocked(std::move(item));
  }
  void PushPermissionAnswerLocked() {
    Outgoing item;
    item.answer = Usable() ? "granted" : "unsupported";
    PushLocked(std::move(item));
  }

  // Marks a link gone and reports linkDown if it had been reported up.
  // Returns whether the caller should release the link's WinRT objects
  // (a central link that never came up is released by its connect attempt).
  // `back_off`: the core asked for the disconnect, so the address waits 30 s
  // before it is tried again. A central link lost on its own (timeout, the
  // other side went away) may be reconnected at once; failed connect
  // attempts back off in RunConnect.
  bool MarkDownLocked(const std::shared_ptr<Link>& link,
                      bool back_off = false) {
    if (link->dead) return false;
    link->dead = true;
    link->queue.clear();
    link->early.clear();
    if (link->central) {
      if (back_off && !shutdown) {
        backoff[link->address] = Clock::now() + kRetryAfterFailure;
      }
    } else {
      auto it = peripheral_links.find(link->key);
      if (it != peripheral_links.end() && it->second == link) {
        peripheral_links.erase(it);
      }
    }
    if (link->up) {
      links.erase(link->id);
      PushLinkDownLocked(link->id);
      return true;
    }
    return !link->central;
  }

  void OnLinkLost(const std::shared_ptr<Link>& link, const wchar_t* why) {
    bool release = false;
    bool was_up = false;
    {
      std::lock_guard<std::mutex> lock(mu);
      was_up = link->up && !link->dead;
      release = MarkDownLocked(link);
    }
    if (was_up) {
      Log(L"link %lld down (%s, %s)", link->id,
          link->central ? L"central" : L"peripheral", why);
    }
    if (release) ReleaseLater(link);
    if (!link->central) ScheduleReconcile();
  }

  void OnData(const std::shared_ptr<Link>& link, Bytes data) {
    std::lock_guard<std::mutex> lock(mu);
    if (link->dead) return;
    if (link->up) {
      PushChunkLocked(link->id, std::move(data));
    } else if (link->early.size() < kMaxEarlyChunks) {
      link->early.push_back(std::move(data));
    }
  }

  void PurgeLocked(Clock::time_point now) {
    if (backoff.size() + banned_addresses.size() + banned_clients.size() <
        64) {
      return;
    }
    auto purge = [now](auto& map) {
      for (auto it = map.begin(); it != map.end();) {
        it = it->second <= now ? map.erase(it) : std::next(it);
      }
    };
    purge(backoff);
    purge(banned_addresses);
    purge(banned_clients);
  }

  // ---- Reconcile: apply want / adapter / radio state ----

  void ScheduleReconcile() {
    {
      std::lock_guard<std::mutex> lock(mu);
      if (shutdown) return;
      reconcile_queued = true;
      if (reconcile_running) return;
      reconcile_running = true;
    }
    RunReconcile(shared_from_this());
  }

  void ScheduleRestart(int failures) {
    const auto delay = kRestartDelay * (1 << std::min(failures, 6));
    std::lock_guard<std::mutex> lock(mu);
    if (shutdown || restart_timer) return;
    std::weak_ptr<Core> weak = weak_from_this();
    try {
      restart_timer = threading::ThreadPoolTimer::CreateTimer(
          [weak](threading::ThreadPoolTimer const&) {
            if (auto core = weak.lock()) {
              {
                std::lock_guard<std::mutex> lock(core->mu);
                core->restart_timer = nullptr;
              }
              core->ScheduleReconcile();
            }
          },
          ToTimeSpan(delay));
    } catch (...) {
    }
  }

  void ReconcileOnce();
  void EnsureWatcher();
  void StopWatcher();
  void EnsureAdvertising();
  void StopAdvertising();
  gatt::GattServiceProvider CreateProvider();

  // ---- Callbacks ----

  void OnRadioState(radios::Radio const& sender);
  void OnAdvertisement(adv::BluetoothLEAdvertisementReceivedEventArgs const& args);
  void OnWatcherStopped(adv::BluetoothLEAdvertisementWatcher const& sender,
                        bt::BluetoothError error);
  void OnAdvertisementStatus(
      gatt::GattServiceProvider const& sender,
      gatt::GattServiceProviderAdvertisementStatusChangedEventArgs const& args);
  void OnSubscribers(gatt::GattLocalCharacteristic const& sender);
  void DeliverWriteLocked(const std::wstring& key, uint64_t seq,
                          std::optional<Bytes> data);

  void ReleaseLater(std::shared_ptr<Link> link) {
    RunRelease(shared_from_this(), std::move(link));
  }
  void ReleaseLinkObjects(Link& link);

  // ---- Coroutines (each holds a strong reference and counts in `active`) ----

  static winrt::fire_and_forget RunProbe(std::shared_ptr<Core> self);
  static winrt::fire_and_forget RunReconcile(std::shared_ptr<Core> self);
  static winrt::fire_and_forget RunConnect(
      std::shared_ptr<Core> self, uint64_t address,
      std::optional<bt::BluetoothAddressType> type, uint64_t generation);
  static winrt::fire_and_forget RunActivate(std::shared_ptr<Core> self,
                                            std::shared_ptr<Link> link);
  static winrt::fire_and_forget RunWrite(
      std::shared_ptr<Core> self, gatt::GattWriteRequestedEventArgs args);
  void IssueChunks(const std::shared_ptr<Link>& link);
  void OnChunkDone(const std::shared_ptr<Link>& link, bool ok);
  static winrt::fire_and_forget RunIssue(std::shared_ptr<Core> self,
                                        std::shared_ptr<Link> link);
  static winrt::fire_and_forget RunRelease(std::shared_ptr<Core> self,
                                           std::shared_ptr<Link> link);

  // ---- State (guarded by mu) ----

  std::mutex mu;
  std::condition_variable idle;
  int active = 0;
  bool shutdown = false;

  HWND sink;
  std::deque<Outgoing> outbox;
  bool posted = false;

  // Adapter.
  bool probing = false;
  bool probed = false;
  bool has_le = false;
  bool central_ok = false;
  bool peripheral_ok = false;
  radios::Radio radio{nullptr};
  winrt::event_token radio_token{};
  bool radio_on = false;
  // Bumped whenever the radio goes off or on; connect attempts started
  // before that are discarded.
  uint64_t generation = 0;
  std::optional<bool> reported_on;

  bool want = false;
  // The last `start` asked for scanning too (`scan`, missing = true). Only
  // matters while `want`; back to true on `reset`.
  bool want_scan = true;
  bool ever_started = false;
  bool reconcile_queued = false;
  bool reconcile_running = false;
  threading::ThreadPoolTimer restart_timer{nullptr};
  int central_failures = 0;
  int peripheral_failures = 0;

  // Central.
  adv::BluetoothLEAdvertisementWatcher watcher{nullptr};
  winrt::event_token watcher_received{};
  winrt::event_token watcher_stopped{};
  bool watcher_failed = false;
  std::set<uint64_t> connecting;
  std::map<uint64_t, std::shared_ptr<Attempt>> attempts;
  std::map<uint64_t, Clock::time_point> backoff;
  std::map<uint64_t, Clock::time_point> banned_addresses;

  // Peripheral.
  gatt::GattServiceProvider provider{nullptr};
  gatt::GattLocalCharacteristic rx_char{nullptr};
  gatt::GattLocalCharacteristic tx_char{nullptr};
  winrt::event_token provider_status_token{};
  winrt::event_token write_token{};
  winrt::event_token subscribers_token{};
  bool advertising = false;
  // `stop` came while peripheral links were up; see StopAdvertising.
  bool stop_advertising_pending = false;
  // Subscribed clients that are links (up or coming up), by device id.
  std::map<std::wstring, std::shared_ptr<Link>> peripheral_links;
  // Subscribed clients that are not links (abandoned or banned).
  std::set<std::wstring> ignored_clients;
  std::map<std::wstring, Clock::time_point> banned_clients;
  std::map<std::wstring, RxOrder> rx_order;

  int64_t next_link = 1;
  std::map<int64_t, std::shared_ptr<Link>> links;  // reported up, not down
};

namespace {

class Activity {
 public:
  explicit Activity(std::shared_ptr<BleLink::Core> core)
      : core_(std::move(core)) {
    std::lock_guard<std::mutex> lock(core_->mu);
    ++core_->active;
  }
  ~Activity() {
    std::lock_guard<std::mutex> lock(core_->mu);
    if (--core_->active == 0) {
      core_->idle.notify_all();
    }
  }
  Activity(const Activity&) = delete;
  Activity& operator=(const Activity&) = delete;

 private:
  std::shared_ptr<BleLink::Core> core_;
};

}  // namespace

// ---------------------------------------------------------------------------
// Adapter and radio

winrt::fire_and_forget BleLink::Core::RunProbe(std::shared_ptr<Core> self) {
  Activity activity(self);
  co_await winrt::resume_background();

  bool le = false, central = false, peripheral = false, on = false;
  radios::Radio radio{nullptr};
  try {
    bt::BluetoothAdapter adapter = co_await bt::BluetoothAdapter::GetDefaultAsync();
    if (adapter) {
      le = adapter.IsLowEnergySupported();
      central = adapter.IsCentralRoleSupported();
      peripheral = adapter.IsPeripheralRoleSupported();
      radio = co_await adapter.GetRadioAsync();
    }
  } catch (...) {
    Log(L"adapter lookup failed");
  }

  winrt::event_token token{};
  if (radio) {
    try {
      on = radio.State() == radios::RadioState::On;
      std::weak_ptr<Core> weak = self;
      token = radio.StateChanged(
          [weak](radios::Radio const& sender, wf::IInspectable const&) {
            if (auto core = weak.lock()) core->OnRadioState(sender);
          });
    } catch (...) {
    }
  } else {
    // No radio object (should not happen with an adapter): assume it is on
    // and let scanning / advertising report errors.
    on = le;
  }

  radios::Radio old_radio{nullptr};
  winrt::event_token old_token{};
  bool stale = false;
  {
    std::lock_guard<std::mutex> lock(self->mu);
    if (self->shutdown) {
      stale = true;
    } else {
      old_radio = self->radio;
      old_token = self->radio_token;
      self->radio = radio;
      self->radio_token = token;
      if (on != self->radio_on) ++self->generation;
      self->radio_on = on;
      self->has_le = le;
      self->central_ok = central;
      self->peripheral_ok = peripheral;
      self->probed = true;
      self->probing = false;
      self->PushPermissionAnswerLocked();
    }
  }
  if (stale) {
    if (radio && token.value) {
      try {
        radio.StateChanged(token);
      } catch (...) {
      }
    }
    co_return;
  }
  if (old_radio && old_token.value) {
    try {
      old_radio.StateChanged(old_token);
    } catch (...) {
    }
  }
  Log(L"adapter: le=%d central=%d peripheral=%d radio=%s", le ? 1 : 0,
      central ? 1 : 0, peripheral ? 1 : 0, on ? L"on" : L"off");
  self->ScheduleReconcile();
}

void BleLink::Core::OnRadioState(radios::Radio const& sender) {
  bool on = false;
  try {
    on = sender.State() == radios::RadioState::On;
  } catch (...) {
  }
  {
    std::lock_guard<std::mutex> lock(mu);
    if (shutdown || sender != radio || on == radio_on) return;
    radio_on = on;
    ++generation;
    if (on) {
      central_failures = 0;
      peripheral_failures = 0;
    }
  }
  Log(L"radio %s", on ? L"on" : L"off");
  ScheduleReconcile();
}

winrt::fire_and_forget BleLink::Core::RunReconcile(
    std::shared_ptr<Core> self) {
  Activity activity(self);
  co_await winrt::resume_background();
  while (true) {
    bool again = false;
    {
      std::lock_guard<std::mutex> lock(self->mu);
      if (!self->shutdown && self->reconcile_queued) {
        self->reconcile_queued = false;
        again = true;
      } else {
        self->reconcile_running = false;
      }
    }
    if (!again) break;
    try {
      self->ReconcileOnce();
    } catch (...) {
      Log(L"reconcile failed");
    }
  }
}

// Runs on the reconcile worker only (one at a time), on the thread pool, so
// it may block on WinRT operations.
void BleLink::Core::ReconcileOnce() {
  std::vector<std::shared_ptr<Link>> dropped;
  std::vector<std::shared_ptr<Attempt>> aborted;
  WatcherParts old_watcher;
  ProviderParts old_provider;
  bool available = false, wanted = false, scan = false, central = false,
       peripheral = false;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (shutdown || !probed) return;
    available = Usable() && radio_on;
    wanted = want;
    scan = want_scan;
    central = central_ok;
    peripheral = peripheral_ok;
    if (!available) {
      // Every link is gone, then the adapter is reported off.
      std::vector<std::shared_ptr<Link>> all;
      for (auto& entry : links) all.push_back(entry.second);
      for (auto& entry : peripheral_links) all.push_back(entry.second);
      for (auto& link : all) {
        if (MarkDownLocked(link) || !link->central) dropped.push_back(link);
      }
      ignored_clients.clear();
      rx_order.clear();
      for (auto& entry : attempts) aborted.push_back(entry.second);
      backoff.clear();
      old_watcher = TakeWatcherLocked();
      old_provider = TakeProviderLocked();
      if (ever_started && reported_on != false) {
        reported_on = false;
        PushAdapterLocked(false);
      }
    } else if (wanted && reported_on != true) {
      reported_on = true;
      PushAdapterLocked(true);
    }
  }

  if (!available) {
    for (auto& attempt : aborted) attempt->Abort();
    for (auto& link : dropped) ReleaseLinkObjects(*link);
    if (old_watcher.watcher) {
      StopWatcherParts(old_watcher);
      Log(L"scan stopped (adapter unavailable)");
    }
    if (old_provider.provider) {
      ReleaseProviderParts(old_provider);
      Log(L"service removed (adapter unavailable)");
    }
    return;
  }

  if (wanted) {
    if (central && scan) {
      EnsureWatcher();
    } else {
      StopWatcher();
    }
    if (peripheral) EnsureAdvertising();
  } else {
    StopWatcher();
    StopAdvertising();
  }
}

// ---------------------------------------------------------------------------
// Central

void BleLink::Core::EnsureWatcher() {
  WatcherParts old_watcher;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (!want_scan || (watcher && !watcher_failed)) return;
    old_watcher = TakeWatcherLocked();
  }
  StopWatcherParts(old_watcher);

  WatcherParts fresh_parts;
  adv::BluetoothLEAdvertisementWatcher fresh{nullptr};
  winrt::event_token received{}, stopped{};
  try {
    fresh = adv::BluetoothLEAdvertisementWatcher();
    fresh_parts.watcher = fresh;
    // Active: also picks up advertisers that put the service UUID in the
    // scan response.
    fresh.ScanningMode(adv::BluetoothLEScanningMode::Active);
    fresh.AdvertisementFilter().Advertisement().ServiceUuids().Append(
        kServiceUuid);
    std::weak_ptr<Core> weak = weak_from_this();
    received = fresh.Received(
        [weak](adv::BluetoothLEAdvertisementWatcher const&,
               adv::BluetoothLEAdvertisementReceivedEventArgs const& args) {
          if (auto core = weak.lock()) core->OnAdvertisement(args);
        });
    stopped = fresh.Stopped(
        [weak](adv::BluetoothLEAdvertisementWatcher const& sender,
               adv::BluetoothLEAdvertisementWatcherStoppedEventArgs const&
                   args) {
          if (auto core = weak.lock()) {
            bt::BluetoothError error = bt::BluetoothError::OtherError;
            try {
              error = args.Error();
            } catch (...) {
            }
            core->OnWatcherStopped(sender, error);
          }
        });
    fresh_parts.received = received;
    fresh_parts.stopped = stopped;
    fresh.Start();
  } catch (winrt::hresult_error const& e) {
    Log(L"scan start failed (0x%08X)", static_cast<unsigned>(e.code().value));
    fresh_parts.received = received;
    fresh_parts.stopped = stopped;
    StopWatcherParts(fresh_parts);
    int failures = 0;
    {
      std::lock_guard<std::mutex> lock(mu);
      failures = central_failures++;
    }
    ScheduleRestart(failures);
    return;
  }

  bool keep = false;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (!shutdown && want && want_scan) {
      watcher = fresh;
      watcher_received = received;
      watcher_stopped = stopped;
      watcher_failed = false;
      keep = true;
    }
  }
  if (keep) {
    Log(L"scan started");
  } else {
    StopWatcherParts(fresh_parts);
  }
}

void BleLink::Core::StopWatcher() {
  WatcherParts old_watcher;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (!watcher) return;
    old_watcher = TakeWatcherLocked();
  }
  StopWatcherParts(old_watcher);
  Log(L"scan stopped");
}

void BleLink::Core::OnWatcherStopped(
    adv::BluetoothLEAdvertisementWatcher const& sender,
    bt::BluetoothError error) {
  int failures = 0;
  {
    std::lock_guard<std::mutex> lock(mu);
    // Our own stops revoke this handler first; this is the system stopping
    // the scan (radio off, or an error).
    if (shutdown || !watcher || sender != watcher) return;
    watcher_failed = true;
    // Scanning is being switched off (Reconcile drops the watcher): not a
    // failure to retry.
    if (!want || !want_scan) return;
    failures = central_failures++;
  }
  Log(L"scan stopped by the system (error %d)", static_cast<int>(error));
  ScheduleRestart(failures);
}

void BleLink::Core::OnAdvertisement(
    adv::BluetoothLEAdvertisementReceivedEventArgs const& args) {
  uint64_t address = 0;
  std::optional<bt::BluetoothAddressType> type;
  try {
    const auto kind = args.AdvertisementType();
    if (kind == adv::BluetoothLEAdvertisementType::NonConnectableUndirected ||
        kind == adv::BluetoothLEAdvertisementType::ScannableUndirected) {
      return;
    }
    address = args.BluetoothAddress();
  } catch (...) {
    return;
  }
  try {
    // Windows 10 2004 and later. Phones advertise from random addresses;
    // without the type, Windows would try a public address.
    type = args.BluetoothAddressType();
  } catch (...) {
  }

  uint64_t generation_now = 0;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (shutdown || !want || !want_scan || !watcher || watcher_failed) return;
    const auto now = Clock::now();
    PurgeLocked(now);
    auto ban = banned_addresses.find(address);
    if (ban != banned_addresses.end() && ban->second > now) return;
    auto wait = backoff.find(address);
    if (wait != backoff.end() && wait->second > now) return;
    if (connecting.count(address)) return;
    for (const auto& entry : links) {
      if (entry.second->central && entry.second->address == address) return;
    }
    size_t central_links = 0;
    for (const auto& entry : links) {
      if (entry.second->central) ++central_links;
    }
    if (central_links + connecting.size() >= kMaxCentralLinks) return;
    connecting.insert(address);
    generation_now = generation;
  }
  RunConnect(shared_from_this(), address, type, generation_now);
}

winrt::fire_and_forget BleLink::Core::RunConnect(
    std::shared_ptr<Core> self, uint64_t address,
    std::optional<bt::BluetoothAddressType> type, uint64_t generation) {
  Activity activity(self);
  co_await winrt::resume_background();

  auto attempt = std::make_shared<Attempt>();
  {
    std::lock_guard<std::mutex> lock(self->mu);
    if (self->shutdown || self->generation != generation) {
      attempt->aborted = true;
    } else {
      self->attempts[address] = attempt;
    }
  }

  threading::ThreadPoolTimer timer{nullptr};
  try {
    std::weak_ptr<Attempt> weak_attempt = attempt;
    timer = threading::ThreadPoolTimer::CreateTimer(
        [weak_attempt](threading::ThreadPoolTimer const&) {
          if (auto a = weak_attempt.lock()) a->Abort();
        },
        ToTimeSpan(kConnectTimeout));
  } catch (...) {
  }

  auto link = std::make_shared<Link>();
  link->central = true;
  link->address = address;
  std::weak_ptr<Core> weak_core = self;
  std::weak_ptr<Link> weak_link = link;
  const wchar_t* step = L"device";
  int32_t error = 0;
  bool ok = false;
  try {
    attempt->ThrowIfAborted();
    auto device_op =
        type ? bt::BluetoothLEDevice::FromBluetoothAddressAsync(address, *type)
             : bt::BluetoothLEDevice::FromBluetoothAddressAsync(address);
    attempt->Track(device_op);
    link->device = co_await device_op;
    attempt->ThrowIfAborted();
    if (!link->device) throw winrt::hresult_error(E_FAIL);
    attempt->SetDevice(link->device);

    // The session keeps the connection up while the link lives; asking for
    // it is also what makes Windows connect.
    step = L"session";
    auto session_op =
        gatt::GattSession::FromDeviceIdAsync(link->device.BluetoothDeviceId());
    attempt->Track(session_op);
    link->session = co_await session_op;
    attempt->ThrowIfAborted();
    if (!link->session) throw winrt::hresult_error(E_FAIL);
    if (link->session.CanMaintainConnection()) {
      link->session.MaintainConnection(true);
    }

    step = L"service";
    auto services_op = link->device.GetGattServicesForUuidAsync(
        kServiceUuid, bt::BluetoothCacheMode::Uncached);
    attempt->Track(services_op);
    auto services = co_await services_op;
    attempt->ThrowIfAborted();
    if (services.Status() != gatt::GattCommunicationStatus::Success ||
        services.Services().Size() == 0) {
      throw winrt::hresult_error(E_FAIL);
    }
    link->service = services.Services().GetAt(0);
    for (uint32_t i = 1; i < services.Services().Size(); ++i) {
      services.Services().GetAt(i).Close();
    }

    step = L"characteristics";
    auto rx_op = link->service.GetCharacteristicsForUuidAsync(
        kRxUuid, bt::BluetoothCacheMode::Uncached);
    attempt->Track(rx_op);
    auto rx = co_await rx_op;
    attempt->ThrowIfAborted();
    auto tx_op = link->service.GetCharacteristicsForUuidAsync(
        kTxUuid, bt::BluetoothCacheMode::Uncached);
    attempt->Track(tx_op);
    auto tx = co_await tx_op;
    attempt->ThrowIfAborted();
    if (rx.Status() != gatt::GattCommunicationStatus::Success ||
        tx.Status() != gatt::GattCommunicationStatus::Success ||
        rx.Characteristics().Size() == 0 || tx.Characteristics().Size() == 0) {
      throw winrt::hresult_error(E_FAIL);
    }
    link->rx = rx.Characteristics().GetAt(0);
    link->tx = tx.Characteristics().GetAt(0);
    if (!HasProperty(link->rx.CharacteristicProperties(),
                     gatt::GattCharacteristicProperties::WriteWithoutResponse) ||
        !HasProperty(link->tx.CharacteristicProperties(),
                     gatt::GattCharacteristicProperties::Notify)) {
      throw winrt::hresult_error(E_UNEXPECTED);
    }

    // Handler before subscribing, so nothing sent right after is missed
    // (held in `early` until linkUp).
    link->value_token = link->tx.ValueChanged(
        [weak_core, weak_link](gatt::GattCharacteristic const&,
                               gatt::GattValueChangedEventArgs const& args) {
          auto core = weak_core.lock();
          auto l = weak_link.lock();
          if (!core || !l) return;
          Bytes data;
          try {
            data = CopyBuffer(args.CharacteristicValue());
          } catch (...) {
            return;
          }
          core->OnData(l, std::move(data));
        });

    step = L"subscribe";
    auto cccd_op =
        link->tx.WriteClientCharacteristicConfigurationDescriptorWithResultAsync(
            gatt::GattClientCharacteristicConfigurationDescriptorValue::Notify);
    attempt->Track(cccd_op);
    auto cccd = co_await cccd_op;
    attempt->ThrowIfAborted();
    if (cccd.Status() != gatt::GattCommunicationStatus::Success) {
      throw winrt::hresult_error(E_FAIL);
    }

    link->connection_token = link->device.ConnectionStatusChanged(
        [weak_core, weak_link](bt::BluetoothLEDevice const& sender,
                               wf::IInspectable const&) {
          auto core = weak_core.lock();
          auto l = weak_link.lock();
          if (!core || !l) return;
          bool disconnected = true;
          try {
            disconnected = sender.ConnectionStatus() ==
                           bt::BluetoothConnectionStatus::Disconnected;
          } catch (...) {
          }
          if (disconnected) core->OnLinkLost(l, L"disconnected");
        });
    link->session_token = link->session.SessionStatusChanged(
        [weak_core, weak_link](
            gatt::GattSession const&,
            gatt::GattSessionStatusChangedEventArgs const& args) {
          auto core = weak_core.lock();
          auto l = weak_link.lock();
          if (!core || !l) return;
          bool closed = true;
          try {
            closed = args.Status() == gatt::GattSessionStatus::Closed;
          } catch (...) {
          }
          if (closed) core->OnLinkLost(l, L"session closed");
        });
    step = L"connection";
    if (link->device.ConnectionStatus() !=
        bt::BluetoothConnectionStatus::Connected) {
      throw winrt::hresult_error(E_FAIL);
    }
    ok = true;
    RequestThroughput(*link);
  } catch (winrt::hresult_error const& e) {
    error = e.code().value;
  } catch (...) {
    error = E_FAIL;
  }
  if (timer) {
    try {
      timer.Cancel();
    } catch (...) {
    }
  }
  attempt->Finish();

  uint32_t pdu = 0;
  if (ok) {
    try {
      pdu = link->session.MaxPduSize();
    } catch (...) {
    }
  }
  bool up = false;
  {
    std::lock_guard<std::mutex> lock(self->mu);
    auto it = self->attempts.find(address);
    if (it != self->attempts.end() && it->second == attempt) {
      self->attempts.erase(it);
    }
    self->connecting.erase(address);
    const bool current = !self->shutdown && self->generation == generation;
    if (ok && current && !link->dead) {
      link->id = self->next_link++;
      link->up = true;
      self->links[link->id] = link;
      self->PushLinkUpLocked(*link, ChunkFromPdu(pdu));
      up = true;
    } else {
      link->dead = true;
      if (current) {
        self->backoff[address] = Clock::now() + kRetryAfterFailure;
      }
    }
  }
  if (up) {
    Log(L"link %lld up (central, mtu %u)", link->id, pdu);
  } else {
    Log(L"connect failed at %s (0x%08X)", step, static_cast<unsigned>(error));
    self->ReleaseLinkObjects(*link);
  }
}

// ---------------------------------------------------------------------------
// Peripheral

gatt::GattServiceProvider BleLink::Core::CreateProvider() {
  gatt::GattServiceProvider created{nullptr};
  gatt::GattLocalCharacteristic rx{nullptr}, tx{nullptr};
  winrt::event_token status{}, write{}, subscribers{};
  try {
    auto result = gatt::GattServiceProvider::CreateAsync(kServiceUuid).get();
    if (result.Error() != bt::BluetoothError::Success) {
      Log(L"service create failed (error %d)",
          static_cast<int>(result.Error()));
      return nullptr;
    }
    created = result.ServiceProvider();

    gatt::GattLocalCharacteristicParameters rx_params;
    rx_params.CharacteristicProperties(
        gatt::GattCharacteristicProperties::WriteWithoutResponse);
    rx_params.WriteProtectionLevel(gatt::GattProtectionLevel::Plain);
    auto rx_result =
        created.Service().CreateCharacteristicAsync(kRxUuid, rx_params).get();
    gatt::GattLocalCharacteristicParameters tx_params;
    tx_params.CharacteristicProperties(gatt::GattCharacteristicProperties::Notify);
    tx_params.ReadProtectionLevel(gatt::GattProtectionLevel::Plain);
    auto tx_result =
        created.Service().CreateCharacteristicAsync(kTxUuid, tx_params).get();
    if (rx_result.Error() != bt::BluetoothError::Success ||
        tx_result.Error() != bt::BluetoothError::Success) {
      Log(L"characteristic create failed (error %d / %d)",
          static_cast<int>(rx_result.Error()),
          static_cast<int>(tx_result.Error()));
      return nullptr;
    }
    rx = rx_result.Characteristic();
    tx = tx_result.Characteristic();

    std::weak_ptr<Core> weak = weak_from_this();
    write = rx.WriteRequested(
        [weak](gatt::GattLocalCharacteristic const&,
               gatt::GattWriteRequestedEventArgs const& args) {
          if (auto core = weak.lock()) RunWrite(core, args);
        });
    subscribers = tx.SubscribedClientsChanged(
        [weak](gatt::GattLocalCharacteristic const& sender,
               wf::IInspectable const&) {
          if (auto core = weak.lock()) core->OnSubscribers(sender);
        });
    status = created.AdvertisementStatusChanged(
        [weak](gatt::GattServiceProvider const& sender,
               gatt::GattServiceProviderAdvertisementStatusChangedEventArgs const&
                   args) {
          if (auto core = weak.lock()) core->OnAdvertisementStatus(sender, args);
        });
  } catch (winrt::hresult_error const& e) {
    Log(L"service create failed (0x%08X)",
        static_cast<unsigned>(e.code().value));
    return nullptr;
  }

  bool keep = false;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (!shutdown && Usable() && radio_on) {
      provider = created;
      rx_char = rx;
      tx_char = tx;
      provider_status_token = status;
      write_token = write;
      subscribers_token = subscribers;
      keep = true;
    }
  }
  if (!keep) {
    try {
      created.AdvertisementStatusChanged(status);
      rx.WriteRequested(write);
      tx.SubscribedClientsChanged(subscribers);
    } catch (...) {
    }
    return nullptr;
  }
  Log(L"service created");
  return created;
}

void BleLink::Core::EnsureAdvertising() {
  gatt::GattServiceProvider current{nullptr};
  {
    std::lock_guard<std::mutex> lock(mu);
    if (advertising) return;
    current = provider;
  }
  if (!current) {
    current = CreateProvider();
    if (!current) {
      int failures = 0;
      {
        std::lock_guard<std::mutex> lock(mu);
        failures = peripheral_failures++;
      }
      ScheduleRestart(failures);
      return;
    }
  }
  try {
    gatt::GattServiceProviderAdvertisingParameters parameters;
    parameters.IsConnectable(true);
    parameters.IsDiscoverable(true);
    current.StartAdvertising(parameters);
  } catch (winrt::hresult_error const& e) {
    Log(L"advertising failed (0x%08X)", static_cast<unsigned>(e.code().value));
    int failures = 0;
    {
      std::lock_guard<std::mutex> lock(mu);
      failures = peripheral_failures++;
    }
    ScheduleRestart(failures);
    return;
  }
  bool undo = false;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (shutdown || !want || provider != current) {
      undo = true;
    } else {
      advertising = true;
    }
  }
  if (undo) {
    try {
      current.StopAdvertising();
    } catch (...) {
    }
  }
}

void BleLink::Core::StopAdvertising() {
  gatt::GattServiceProvider current{nullptr};
  {
    std::lock_guard<std::mutex> lock(mu);
    if (!advertising) return;
    // StopAdvertising also unpublishes the service, which cuts off clients
    // that are subscribed. While there are peripheral links, advertising
    // stays on; it is stopped (by Reconcile) once the last one ends.
    if (!peripheral_links.empty()) {
      if (!stop_advertising_pending) {
        stop_advertising_pending = true;
        Log(L"advertising kept for %zu peripheral links",
            peripheral_links.size());
      }
      return;
    }
    stop_advertising_pending = false;
    advertising = false;
    current = provider;
  }
  try {
    if (current) current.StopAdvertising();
  } catch (...) {
  }
  Log(L"advertising stopped");
}

void BleLink::Core::OnAdvertisementStatus(
    gatt::GattServiceProvider const& sender,
    gatt::GattServiceProviderAdvertisementStatusChangedEventArgs const& args) {
  gatt::GattServiceProviderAdvertisementStatus status{};
  bt::BluetoothError error = bt::BluetoothError::Success;
  try {
    status = args.Status();
    error = args.Error();
  } catch (...) {
    return;
  }
  Log(L"advertising status %d (error %d)", static_cast<int>(status),
      static_cast<int>(error));
  if (status != gatt::GattServiceProviderAdvertisementStatus::Aborted) return;
  int failures = 0;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (shutdown || sender != provider || !advertising) return;
    advertising = false;
    failures = peripheral_failures++;
  }
  ScheduleRestart(failures);
}

void BleLink::Core::OnSubscribers(gatt::GattLocalCharacteristic const& sender) {
  std::vector<std::pair<std::wstring, gatt::GattSubscribedClient>> current;
  try {
    for (auto const& client : sender.SubscribedClients()) {
      current.emplace_back(std::wstring(client.Session().DeviceId().Id()),
                           client);
    }
  } catch (...) {
    return;
  }

  std::vector<std::shared_ptr<Link>> lost, fresh;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (shutdown || !tx_char || sender != tx_char) return;
    std::set<std::wstring> keys;
    for (const auto& entry : current) keys.insert(entry.first);

    std::vector<std::shared_ptr<Link>> gone;
    for (const auto& entry : peripheral_links) {
      if (!keys.count(entry.first)) gone.push_back(entry.second);
    }
    for (auto& link : gone) {
      const bool was_up = link->up;
      if (MarkDownLocked(link)) {
        if (was_up) {
          Log(L"link %lld down (peripheral, unsubscribed)", link->id);
        }
        lost.push_back(link);
      }
    }
    for (auto it = ignored_clients.begin(); it != ignored_clients.end();) {
      it = keys.count(*it) ? std::next(it) : ignored_clients.erase(it);
    }
    for (auto it = rx_order.begin(); it != rx_order.end();) {
      const bool idle_order = it->second.next_in == it->second.next_out;
      it = (!keys.count(it->first) && idle_order) ? rx_order.erase(it)
                                                  : std::next(it);
    }

    const auto now = Clock::now();
    PurgeLocked(now);
    for (auto& entry : current) {
      const std::wstring& key = entry.first;
      if (peripheral_links.count(key) || ignored_clients.count(key)) continue;
      auto ban = banned_clients.find(key);
      if (ban != banned_clients.end() && ban->second > now) {
        ignored_clients.insert(key);
        continue;
      }
      // Over the limit: this client is not taken until it subscribes again.
      if (peripheral_links.size() >= kMaxPeripheralLinks) {
        ignored_clients.insert(key);
        Log(L"subscriber ignored (peripheral links full)");
        continue;
      }
      auto link = std::make_shared<Link>();
      link->central = false;
      link->key = key;
      link->client = entry.second;
      link->local_tx = tx_char;
      link->id = next_link++;
      peripheral_links[key] = link;
      fresh.push_back(link);
    }
  }
  for (auto& link : lost) ReleaseLater(link);
  if (!lost.empty()) ScheduleReconcile();
  for (auto& link : fresh) RunActivate(shared_from_this(), link);
}

winrt::fire_and_forget BleLink::Core::RunActivate(std::shared_ptr<Core> self,
                                                  std::shared_ptr<Link> link) {
  Activity activity(self);
  co_await winrt::resume_background();

  gatt::GattSubscribedClient client{nullptr};
  {
    std::lock_guard<std::mutex> lock(self->mu);
    client = link->client;
  }
  if (!client) co_return;

  gatt::GattSession session{nullptr};
  winrt::event_token token{};
  try {
    session = client.Session();
    std::weak_ptr<Core> weak_core = self;
    std::weak_ptr<Link> weak_link = link;
    token = session.SessionStatusChanged(
        [weak_core, weak_link](
            gatt::GattSession const&,
            gatt::GattSessionStatusChangedEventArgs const& args) {
          auto core = weak_core.lock();
          auto l = weak_link.lock();
          if (!core || !l) return;
          bool closed = true;
          try {
            closed = args.Status() == gatt::GattSessionStatus::Closed;
          } catch (...) {
          }
          if (closed) core->OnLinkLost(l, L"session closed");
        });
  } catch (...) {
  }
  bool dead = false;
  {
    std::lock_guard<std::mutex> lock(self->mu);
    dead = link->dead || self->shutdown;
    if (!dead) {
      link->session = session;
      link->session_token = token;
    }
  }
  if (dead) {
    if (session && token.value) {
      try {
        session.SessionStatusChanged(token);
      } catch (...) {
      }
    }
    co_return;
  }

  auto read_pdu = [&]() -> uint32_t {
    try {
      return session ? session.MaxPduSize() : 0;
    } catch (...) {
      return 0;
    }
  };
  // The subscription can arrive before the MTU exchange; give the exchange
  // a moment so the first maxChunk is not stuck at 20.
  uint32_t pdu = read_pdu();
  const auto deadline = Clock::now() + kMtuWait;
  while (pdu <= kDefaultAttMtu && Clock::now() < deadline) {
    co_await winrt::resume_after(kMtuPoll);
    {
      std::lock_guard<std::mutex> lock(self->mu);
      if (link->dead || self->shutdown) break;
    }
    pdu = read_pdu();
  }
  int64_t max_chunk = ChunkFromPdu(pdu);
  try {
    const int64_t notify_max = client.MaxNotificationSize();
    if (notify_max >= kMinChunk) max_chunk = std::min(max_chunk, notify_max);
  } catch (...) {
  }

  bool up = false;
  {
    std::lock_guard<std::mutex> lock(self->mu);
    if (!link->dead && !self->shutdown) {
      link->up = true;
      self->links[link->id] = link;
      self->PushLinkUpLocked(*link, max_chunk);
      up = true;
    }
  }
  if (up) Log(L"link %lld up (peripheral, mtu %u)", link->id, pdu);
}

winrt::fire_and_forget BleLink::Core::RunWrite(
    std::shared_ptr<Core> self, gatt::GattWriteRequestedEventArgs args) {
  Activity activity(self);
  // Runs on the event's thread up to the first co_await, so `seq` follows
  // the order in which the writes were raised.
  wf::Deferral deferral{nullptr};
  std::wstring key;
  try {
    deferral = args.GetDeferral();
    key = std::wstring(args.Session().DeviceId().Id());
  } catch (...) {
  }
  uint64_t seq = 0;
  bool tracked = false;
  {
    std::lock_guard<std::mutex> lock(self->mu);
    if (!self->shutdown && !key.empty()) {
      seq = self->rx_order[key].next_in++;
      tracked = true;
    }
  }

  std::optional<Bytes> data;
  try {
    gatt::GattWriteRequest request = co_await args.GetRequestAsync();
    if (request) {
      if (request.Offset() == 0) data = CopyBuffer(request.Value());
      if (request.Option() == gatt::GattWriteOption::WriteWithResponse) {
        request.Respond();
      }
    }
  } catch (...) {
  }
  try {
    if (deferral) deferral.Complete();
  } catch (...) {
  }
  if (tracked) {
    std::lock_guard<std::mutex> lock(self->mu);
    self->DeliverWriteLocked(key, seq, std::move(data));
  }
}

void BleLink::Core::DeliverWriteLocked(const std::wstring& key, uint64_t seq,
                                       std::optional<Bytes> data) {
  auto order_it = rx_order.find(key);
  if (order_it == rx_order.end()) return;  // cleared (adapter went off)
  RxOrder& order = order_it->second;
  order.ready.emplace(seq, std::move(data));
  while (true) {
    auto it = order.ready.find(order.next_out);
    if (it == order.ready.end()) break;
    std::optional<Bytes> chunk = std::move(it->second);
    order.ready.erase(it);
    ++order.next_out;
    if (!chunk) continue;
    auto link_it = peripheral_links.find(key);
    // Writes from a client that is not a link (never subscribed, abandoned,
    // banned) are dropped.
    if (link_it == peripheral_links.end()) continue;
    Link& link = *link_it->second;
    if (link.dead) continue;
    if (link.up) {
      PushChunkLocked(link.id, std::move(*chunk));
    } else if (link.early.size() < kMaxEarlyChunks) {
      link.early.push_back(std::move(*chunk));
    }
  }
  if (order.next_in == order.next_out && !peripheral_links.count(key)) {
    rx_order.erase(order_it);
  }
}

// ---------------------------------------------------------------------------
// Sending and releasing

winrt::fire_and_forget BleLink::Core::RunIssue(std::shared_ptr<Core> self,
                                               std::shared_ptr<Link> link) {
  Activity activity(self);
  co_await winrt::resume_background();
  self->IssueChunks(link);
}

// Starts writes / notifications in queue order without waiting for earlier
// ones, up to kMaxInFlight per link. Only the holder of `link->issuing` runs
// this, so calls are made one after another, in queue order; Windows queues
// writes without response / notifications for a characteristic in call order.
void BleLink::Core::IssueChunks(const std::shared_ptr<Link>& link) {
  std::weak_ptr<Core> weak = weak_from_this();
  while (true) {
    Bytes chunk;
    gatt::GattCharacteristic rx{nullptr};
    gatt::GattLocalCharacteristic tx{nullptr};
    gatt::GattSubscribedClient client{nullptr};
    {
      std::lock_guard<std::mutex> lock(mu);
      if (shutdown || link->dead || link->queue.empty() ||
          link->in_flight >= kMaxInFlight) {
        link->issuing = false;
        if (link->dead) link->queue.clear();
        return;
      }
      chunk = std::move(link->queue.front());
      link->queue.pop_front();
      ++link->in_flight;
      rx = link->rx;
      tx = link->local_tx;
      client = link->client;
    }

    // The completion can run on this thread before the call returns; it
    // then only counts the chunk, since this thread holds `issuing`.
    bool started = false;
    try {
      streams::Buffer buffer = MakeBuffer(chunk);
      if (link->central) {
        if (rx) {
          auto op = rx.WriteValueWithResultAsync(
              buffer, gatt::GattWriteOption::WriteWithoutResponse);
          started = true;
          op.Completed(
              [weak, link](
                  wf::IAsyncOperation<gatt::GattWriteResult> const& done,
                  wf::AsyncStatus status) {
                bool ok = false;
                try {
                  ok = status == wf::AsyncStatus::Completed &&
                       done.GetResults().Status() ==
                           gatt::GattCommunicationStatus::Success;
                } catch (...) {
                }
                if (auto core = weak.lock()) core->OnChunkDone(link, ok);
              });
        }
      } else if (tx && client) {
        auto op = tx.NotifyValueAsync(buffer, client);
        started = true;
        op.Completed(
            [weak, link](
                wf::IAsyncOperation<gatt::GattClientNotificationResult> const&
                    done,
                wf::AsyncStatus status) {
              bool ok = false;
              try {
                ok = status == wf::AsyncStatus::Completed &&
                     done.GetResults().Status() ==
                         gatt::GattCommunicationStatus::Success;
              } catch (...) {
              }
              if (auto core = weak.lock()) core->OnChunkDone(link, ok);
            });
      }
    } catch (...) {
      // Started but the handler could not be attached: the chunk is still
      // counted below so the window does not shrink for good.
      started = false;
    }
    if (!started) OnChunkDone(link, false);
  }
}

void BleLink::Core::OnChunkDone(const std::shared_ptr<Link>& link, bool ok) {
  bool log_error = false;
  bool take_over = false;
  {
    std::lock_guard<std::mutex> lock(mu);
    if (link->in_flight > 0) --link->in_flight;
    if (!link->dead) {
      // Counted as handed over even when the stack refused it: the core
      // must not wait for it, and QUIC resends what was lost.
      PushSentLocked(link->id);
      if (!ok && !link->send_error_logged) {
        link->send_error_logged = true;
        log_error = true;
      }
      if (!shutdown && !link->issuing && !link->queue.empty()) {
        link->issuing = true;
        take_over = true;
      }
    }
  }
  if (log_error) Log(L"link %lld: a chunk could not be sent", link->id);
  if (take_over) IssueChunks(link);
}

winrt::fire_and_forget BleLink::Core::RunRelease(std::shared_ptr<Core> self,
                                                 std::shared_ptr<Link> link) {
  Activity activity(self);
  co_await winrt::resume_background();
  self->ReleaseLinkObjects(*link);
}

// Revokes the link's handlers and lets go of the connection. Idempotent.
void BleLink::Core::ReleaseLinkObjects(Link& link) {
  bt::BluetoothLEDevice device{nullptr};
  gatt::GattDeviceService service{nullptr};
  gatt::GattCharacteristic rx{nullptr}, tx{nullptr};
  gatt::GattSession session{nullptr};
  winrt::event_token value_token{}, connection_token{}, session_token{};
  bt::BluetoothLEPreferredConnectionParametersRequest parameters{nullptr};
  {
    std::lock_guard<std::mutex> lock(mu);
    std::swap(device, link.device);
    std::swap(service, link.service);
    std::swap(rx, link.rx);
    std::swap(tx, link.tx);
    std::swap(session, link.session);
    std::swap(value_token, link.value_token);
    std::swap(connection_token, link.connection_token);
    std::swap(session_token, link.session_token);
    std::swap(parameters, link.parameters);
    link.client = nullptr;
    link.local_tx = nullptr;
  }
  try {
    if (tx && value_token.value) tx.ValueChanged(value_token);
  } catch (...) {
  }
  try {
    if (device && connection_token.value) {
      device.ConnectionStatusChanged(connection_token);
    }
  } catch (...) {
  }
  try {
    if (session && session_token.value) {
      session.SessionStatusChanged(session_token);
    }
  } catch (...) {
  }
  if (!link.central) return;  // the client's session is not ours to close
  try {
    if (parameters) parameters.Close();
  } catch (...) {
  }
  try {
    if (session) {
      if (session.CanMaintainConnection()) session.MaintainConnection(false);
      session.Close();
    }
  } catch (...) {
  }
  rx = nullptr;
  tx = nullptr;
  try {
    if (service) service.Close();
  } catch (...) {
  }
  try {
    if (device) device.Close();
  } catch (...) {
  }
}

// ---------------------------------------------------------------------------
// Shutdown (platform thread, from ~BleLink)

void BleLink::Core::Shutdown() {
  std::vector<std::shared_ptr<Link>> all;
  std::vector<std::shared_ptr<Attempt>> pending;
  WatcherParts old_watcher;
  ProviderParts old_provider;
  radios::Radio old_radio{nullptr};
  winrt::event_token old_radio_token{};
  threading::ThreadPoolTimer timer{nullptr};
  {
    std::lock_guard<std::mutex> lock(mu);
    if (shutdown) return;
    shutdown = true;
    sink = nullptr;
    outbox.clear();
    for (auto& entry : links) all.push_back(entry.second);
    for (auto& entry : peripheral_links) {
      if (!entry.second->up) all.push_back(entry.second);
    }
    for (auto& link : all) link->dead = true;
    links.clear();
    peripheral_links.clear();
    for (auto& entry : attempts) pending.push_back(entry.second);
    attempts.clear();
    old_watcher = TakeWatcherLocked();
    old_provider = TakeProviderLocked();
    old_radio = radio;
    old_radio_token = radio_token;
    radio = nullptr;
    timer = restart_timer;
    restart_timer = nullptr;
  }
  try {
    if (timer) timer.Cancel();
  } catch (...) {
  }
  for (auto& attempt : pending) attempt->Abort();
  StopWatcherParts(old_watcher);
  ReleaseProviderParts(old_provider);
  try {
    if (old_radio && old_radio_token.value) {
      old_radio.StateChanged(old_radio_token);
    }
  } catch (...) {
  }
  for (auto& link : all) ReleaseLinkObjects(*link);

  // Pending operations were cancelled above; let their coroutines unwind
  // before the process goes on to tear down.
  std::unique_lock<std::mutex> lock(mu);
  if (!idle.wait_for(lock, kShutdownWait, [this] { return active == 0; })) {
    Log(L"shutdown: %d operations still pending", active);
  }
}

// ---------------------------------------------------------------------------
// BleLink (platform thread)

namespace {

std::optional<int64_t> IntArg(const flutter::EncodableMap& map,
                              const char* key) {
  auto it = map.find(flutter::EncodableValue(key));
  if (it == map.end()) return std::nullopt;
  if (const auto* v = std::get_if<int32_t>(&it->second)) return *v;
  if (const auto* v = std::get_if<int64_t>(&it->second)) return *v;
  return std::nullopt;
}

std::optional<bool> BoolArg(const flutter::EncodableMap& map,
                            const char* key) {
  auto it = map.find(flutter::EncodableValue(key));
  if (it == map.end()) return std::nullopt;
  if (const auto* v = std::get_if<bool>(&it->second)) return *v;
  return std::nullopt;
}

}  // namespace

BleLink::BleLink(flutter::BinaryMessenger* messenger) {
  HINSTANCE instance = ::GetModuleHandleW(nullptr);
  WNDCLASSEXW window_class = {};
  window_class.cbSize = sizeof(window_class);
  window_class.lpfnWndProc = WindowProc;
  window_class.hInstance = instance;
  window_class.lpszClassName = kWindowClass;
  ::RegisterClassExW(&window_class);  // fails harmlessly if already there
  window_ = ::CreateWindowExW(0, kWindowClass, L"", 0, 0, 0, 0, 0,
                              HWND_MESSAGE, nullptr, instance, nullptr);
  if (window_) {
    ::SetWindowLongPtrW(window_, GWLP_USERDATA,
                        reinterpret_cast<LONG_PTR>(this));
  } else {
    Log(L"could not create the message window; Bluetooth events are lost");
  }

  core_ = std::make_shared<Core>(window_);

  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, kChannel, &flutter::StandardMethodCodec::GetInstance());
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    HandleMethodCall(call, std::move(result));
  });

  // Look at the adapter now, so `permission` can usually answer at once.
  core_->EnsureProbe();
}

BleLink::~BleLink() {
  if (channel_) {
    channel_->SetMethodCallHandler(nullptr);
  }
  core_->Shutdown();
  if (window_) {
    ::SetWindowLongPtrW(window_, GWLP_USERDATA, 0);
    ::DestroyWindow(window_);
    window_ = nullptr;
  }
  pending_permission_.clear();
  channel_ = nullptr;
}

LRESULT CALLBACK BleLink::WindowProc(HWND hwnd, UINT message, WPARAM wparam,
                                     LPARAM lparam) {
  if (message == kDrainMessage) {
    auto* self =
        reinterpret_cast<BleLink*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (self) self->Drain();
    return 0;
  }
  return ::DefWindowProcW(hwnd, message, wparam, lparam);
}

void BleLink::Drain() {
  std::deque<Outgoing> items = core_->TakeOutbox();
  using flutter::EncodableMap;
  using flutter::EncodableValue;
  for (Outgoing& item : items) {
    if (item.method.empty()) {
      auto pending = std::move(pending_permission_);
      pending_permission_.clear();
      for (auto& result : pending) result->Success(EncodableValue(item.answer));
      continue;
    }
    if (!channel_) continue;
    EncodableMap args;
    if (item.method == "adapter") {
      args[EncodableValue("on")] = EncodableValue(item.flag);
    } else {
      args[EncodableValue("link")] = EncodableValue(item.link);
      if (item.method == "linkUp") {
        args[EncodableValue("central")] = EncodableValue(item.flag);
        args[EncodableValue("maxChunk")] = EncodableValue(item.number);
      } else if (item.method == "chunk") {
        args[EncodableValue("data")] = EncodableValue(std::move(item.data));
      } else if (item.method == "sent") {
        args[EncodableValue("count")] = EncodableValue(item.number);
      }
    }
    channel_->InvokeMethod(item.method,
                           std::make_unique<EncodableValue>(std::move(args)));
  }
}

void BleLink::HandleMethodCall(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const std::string& method = call.method_name();
  // Windows has no Bluetooth permission for desktop programs: the answer is
  // only whether there is an adapter that can do LE.
  if (method == "permission" || method == "requestPermission") {
    std::optional<std::string> answer = core_->PermissionAnswer();
    if (answer) {
      result->Success(flutter::EncodableValue(*answer));
    } else {
      pending_permission_.push_back(std::move(result));
      core_->EnsureProbe();
    }
  } else if (method == "start") {
    // {scan: bool}; missing (or no arguments) means scan.
    const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
    std::optional<bool> scan = args ? BoolArg(*args, "scan") : std::nullopt;
    core_->Start(scan.value_or(true));
    result->Success();
  } else if (method == "stop") {
    core_->Stop();
    result->Success();
  } else if (method == "reset") {
    core_->Reset();
    result->Success();
  } else if (method == "send") {
    const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
    std::optional<int64_t> link = args ? IntArg(*args, "link") : std::nullopt;
    const std::vector<uint8_t>* data = nullptr;
    if (args) {
      auto it = args->find(flutter::EncodableValue("data"));
      if (it != args->end()) data = std::get_if<std::vector<uint8_t>>(&it->second);
    }
    if (!link || !data) {
      result->Error("bad_args", "send expects {link:int, data:Uint8List}");
      return;
    }
    core_->Send(*link, *data);
    result->Success();
  } else if (method == "disconnect") {
    const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
    std::optional<int64_t> link = args ? IntArg(*args, "link") : std::nullopt;
    if (!link) {
      result->Error("bad_args", "disconnect expects {link:int, ban:bool}");
      return;
    }
    core_->Disconnect(*link, BoolArg(*args, "ban").value_or(false));
    result->Success();
  } else {
    result->NotImplemented();
  }
}
