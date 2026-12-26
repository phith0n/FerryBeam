// The socket headers must come before windows.h.
#include <winsock2.h>
#include <ws2ipdef.h>
#include <iphlpapi.h>

#include "wifi_link.h"

#include <cfgmgr32.h>
#include <flutter/standard_method_codec.h>
#include <objbase.h>

#include <winrt/base.h>
#include <winrt/Windows.Devices.Enumeration.h>
#include <winrt/Windows.Devices.Radios.h>
#include <winrt/Windows.Devices.WiFiDirect.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Security.Credentials.h>

#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <deque>
#include <mutex>
#include <optional>
#include <string>
#include <thread>
#include <utility>
#include <vector>

// How this works (docs/architecture/wifi-link.md, "Native contract"):
//
//  * The network is a Wi-Fi Direct group this computer owns, with "legacy
//    settings": to other devices it is an ordinary WPA2 network. It runs next
//    to the computer's own Wi-Fi connection, on a virtual adapter.
//  * Threads. Core has one worker thread that does everything, one step at a
//    time; it starts with the first `attach`. Calls from Dart arrive on the
//    platform thread and only record what is wanted. System callbacks only
//    record what happened. Both wake the worker. No mutex is held while
//    calling into WinRT.
//  * What is wanted is a single value (Core::wanted), not a queue: a `host`
//    or `stop` replaces it, and the worker closes the old network completely
//    before it starts the next, so there are never two. Results of a replaced
//    `host` are dropped.
//  * Admitting. Windows drops a client after two minutes unless the program
//    has a WiFiDirectConnectionListener, turns each request into a
//    WiFiDirectDevice and keeps that object. The same client can ask again in
//    the middle of a transfer; letting go of its earlier object then breaks
//    the connection. So Network keeps every object until it is closed, and
//    nothing is concluded from their status, which is only logged.
//  * The adapter is one of the devices the Wi-Fi Direct miniport creates
//    (kMiniport), specifically the one that is up now and was not before the
//    network started.

namespace {

namespace wf = winrt::Windows::Foundation;
namespace wfd = winrt::Windows::Devices::WiFiDirect;
namespace radios = winrt::Windows::Devices::Radios;
namespace credentials = winrt::Windows::Security::Credentials;

using Clock = std::chrono::steady_clock;

constexpr char kChannel[] = "app.ferrybeam/wifi_link";
constexpr wchar_t kWindowClass[] = L"FerryBeamWifiLinkSink";
constexpr UINT kDrainMessage = WM_APP + 0x41;

// Hardware ID of the "Microsoft Wi-Fi Direct Virtual Adapter" devices, which
// Windows creates for a Wi-Fi adapter that supports Wi-Fi Direct. (The
// adapter's display name is translated and numbered.)
constexpr wchar_t kMiniport[] =
    L"{5d624f94-8850-40c3-a3fa-a4fd2080baf3}\\vwifimp_wfd";

// From starting the network to having a usable address (usually 1 s).
constexpr auto kUpTimeout = std::chrono::seconds(10);
constexpr auto kPoll = std::chrono::milliseconds(100);
// For a stopped network to be gone (usually 1 s).
constexpr auto kStopTimeout = std::chrono::seconds(3);
constexpr auto kShutdownWait = std::chrono::seconds(4);

// State changes only, with the time; never the passphrase.
void Log(const wchar_t* format, ...) {
  SYSTEMTIME now;
  ::GetLocalTime(&now);
  wchar_t time[16];
  _snwprintf_s(time, _TRUNCATE, L"%02u:%02u:%02u.%03u ", now.wHour,
               now.wMinute, now.wSecond, now.wMilliseconds);
  wchar_t text[256];
  va_list args;
  va_start(args, format);
  _vsnwprintf_s(text, _TRUNCATE, format, args);
  va_end(args);
  std::wstring line = L"[ferrybeam wifi] ";
  line += time;
  line += text;
  line += L"\n";
  ::OutputDebugStringW(line.c_str());
}

struct Address {
  std::vector<uint8_t> bytes;  // 16, network order
  uint32_t scope = 0;
};

struct Adapter {
  std::wstring guid;
  bool up = false;
  std::optional<Address> address;  // usable link-local address
};

// Interface GUIDs ("{...}") of the Wi-Fi Direct adapters in this computer.
std::vector<std::wstring> WifiDirectGuids() {
  std::vector<std::wstring> guids;
  constexpr ULONG kFilter =
      CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
  ULONG size = 0;
  if (::CM_Get_Device_ID_List_SizeW(&size, kMiniport, kFilter) != CR_SUCCESS ||
      size < 2) {
    return guids;
  }
  std::vector<wchar_t> ids(size, L'\0');
  if (::CM_Get_Device_ID_ListW(kMiniport, ids.data(), size, kFilter) !=
      CR_SUCCESS) {
    return guids;
  }
  ids.back() = L'\0';
  for (wchar_t* id = ids.data(); *id; id += ::wcslen(id) + 1) {
    DEVINST device = 0;
    if (::CM_Locate_DevNodeW(&device, id, CM_LOCATE_DEVNODE_NORMAL) !=
        CR_SUCCESS) {
      continue;
    }
    HKEY key = nullptr;
    if (::CM_Open_DevNode_Key(device, KEY_QUERY_VALUE, 0,
                              RegDisposition_OpenExisting, &key,
                              CM_REGISTRY_SOFTWARE) != CR_SUCCESS) {
      continue;
    }
    wchar_t guid[64] = {};
    DWORD bytes = sizeof(guid);
    if (::RegGetValueW(key, nullptr, L"NetCfgInstanceId", RRF_RT_REG_SZ,
                       nullptr, guid, &bytes) == ERROR_SUCCESS) {
      guids.emplace_back(guid);
    }
    ::RegCloseKey(key);
  }
  return guids;
}

// The Wi-Fi Direct adapters with their current state.
std::vector<Adapter> WifiDirectAdapters() {
  std::vector<Adapter> found;
  const std::vector<std::wstring> guids = WifiDirectGuids();
  if (guids.empty()) return found;

  constexpr ULONG kFlags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST |
                           GAA_FLAG_SKIP_DNS_SERVER;
  ULONG size = 16 * 1024;
  std::vector<uint8_t> buffer;
  ULONG result = ERROR_BUFFER_OVERFLOW;
  // The list can grow between two calls.
  for (int i = 0; i < 4 && result == ERROR_BUFFER_OVERFLOW; ++i) {
    buffer.resize(size);
    result = ::GetAdaptersAddresses(
        AF_INET6, kFlags, nullptr,
        reinterpret_cast<IP_ADAPTER_ADDRESSES*>(buffer.data()), &size);
  }
  if (result != ERROR_SUCCESS) return found;

  for (auto* entry = reinterpret_cast<IP_ADAPTER_ADDRESSES*>(buffer.data());
       entry; entry = entry->Next) {
    const std::string name = entry->AdapterName;  // the GUID, ASCII
    const std::wstring guid(name.begin(), name.end());
    if (std::none_of(guids.begin(), guids.end(), [&](const std::wstring& g) {
          return ::_wcsicmp(g.c_str(), guid.c_str()) == 0;
        })) {
      continue;
    }
    Adapter adapter;
    adapter.guid = guid;
    adapter.up = entry->OperStatus == IfOperStatusUp;
    for (auto* unicast = entry->FirstUnicastAddress; unicast;
         unicast = unicast->Next) {
      // "Preferred": Windows has finished checking it; it cannot be bound
      // before that.
      if (unicast->DadState != IpDadStatePreferred ||
          unicast->Address.lpSockaddr->sa_family != AF_INET6) {
        continue;
      }
      const auto* socket_address = reinterpret_cast<const sockaddr_in6*>(
          unicast->Address.lpSockaddr);
      const uint8_t* bytes = socket_address->sin6_addr.s6_addr;
      if (bytes[0] != 0xfe || (bytes[1] & 0xc0) != 0x80) continue;
      adapter.address = Address{std::vector<uint8_t>(bytes, bytes + 16),
                                entry->Ipv6IfIndex};
      break;
    }
    found.push_back(std::move(adapter));
  }
  return found;
}

// One entry for Dart: "able" (flag = host), "up" (address) or "down".
struct Outgoing {
  std::string method;
  bool flag = false;
  Address address;
};

struct Wanted {
  uint64_t serial = 0;
  std::string ssid;
  std::string passphrase;
};

// One network. The first part belongs to the worker; `mu` guards the rest.
struct Network {
  uint64_t serial = 0;
  wfd::WiFiDirectAdvertisementPublisher publisher{nullptr};
  wfd::WiFiDirectConnectionListener listener{nullptr};
  winrt::event_token status_token{};
  winrt::event_token request_token{};
  std::vector<std::wstring> up_before;
  std::wstring guid;  // our adapter, once found
  Clock::time_point deadline;
  bool start_called = false;
  bool reported_up = false;

  std::mutex mu;
  std::condition_variable changed;
  bool started = false;
  bool ended = false;   // stopped or failed, whoever did it
  bool closing = false;  // admit nobody any more
  int requests = 0;  // connection requests so far, to number them in the log
  // One object per request, all kept until the network is closed.
  std::vector<wfd::WiFiDirectDevice> devices;
};

}  // namespace

struct WifiLink::Core : std::enable_shared_from_this<WifiLink::Core> {
  explicit Core(HWND sink_window) : sink(sink_window) {
    CO_MTA_USAGE_COOKIE cookie = nullptr;
    // Threads are then in the MTA without initializing COM themselves. Never
    // released: lives as long as the process.
    ::CoIncrementMTAUsage(&cookie);
  }

  // ---- Platform thread ----

  void Attach() {
    std::lock_guard<std::mutex> lock(mu);
    wanted.reset();
    outbox.clear();
    attached = true;
    reported_host.reset();
    if (!running) {
      running = true;
      std::thread([self = shared_from_this()] { self->Run(); }).detach();
    }
    WakeLocked();
  }

  void Detach() {
    std::lock_guard<std::mutex> lock(mu);
    wanted.reset();
    outbox.clear();
    attached = false;
    WakeLocked();
  }

  void Host(std::string ssid, std::string passphrase) {
    std::lock_guard<std::mutex> lock(mu);
    DropResultsLocked();
    wanted = Wanted{++last_serial, std::move(ssid), std::move(passphrase)};
    WakeLocked();
  }

  void Stop() {
    std::lock_guard<std::mutex> lock(mu);
    DropResultsLocked();
    wanted.reset();
    WakeLocked();
  }

  // `join`: a computer only hosts, and says so (`able`).
  void Refuse() {
    std::lock_guard<std::mutex> lock(mu);
    PushLocked(Outgoing{"down"});
  }

  std::deque<Outgoing> TakeOutbox() {
    std::lock_guard<std::mutex> lock(mu);
    std::deque<Outgoing> items;
    items.swap(outbox);
    posted = false;
    return items;
  }

  void Shutdown() {
    std::unique_lock<std::mutex> lock(mu);
    shutdown = true;
    sink = nullptr;
    wanted.reset();
    outbox.clear();
    WakeLocked();
    if (!stopped.wait_for(lock, kShutdownWait, [this] { return !running; })) {
      Log(L"shutdown: the network may still be up");
    }
  }

  // ---- Any thread ----

  void Wake() {
    std::lock_guard<std::mutex> lock(mu);
    WakeLocked();
  }

  void WakeLocked() {
    awake = true;
    wake.notify_all();
  }

  void DropResultsLocked() {
    outbox.erase(std::remove_if(
                     outbox.begin(), outbox.end(),
                     [](const Outgoing& item) { return item.method != "able"; }),
                 outbox.end());
  }

  void PushLocked(Outgoing item) {
    if (shutdown || !attached) return;
    outbox.push_back(std::move(item));
    if (!posted && sink) {
      posted = ::PostMessageW(sink, kDrainMessage, 0, 0) != FALSE;
    }
  }

  // ---- Worker ----

  void Run();
  void RefreshAble();
  void RefreshRadios();
  void Open(const Wanted& request);
  void Check();
  void Fail(const wchar_t* why);
  void Close();

  static void CALLBACK OnInterfaceChange(void* context, MIB_IPINTERFACE_ROW*,
                                         MIB_NOTIFICATION_TYPE) {
    // Valid: Run cancels the notification before it lets go of the Core.
    static_cast<Core*>(context)->Wake();
  }

  std::mutex mu;
  std::condition_variable wake;
  std::condition_variable stopped;
  HWND sink;
  bool shutdown = false;
  bool running = false;
  bool awake = false;
  bool attached = false;
  bool posted = false;
  std::deque<Outgoing> outbox;
  std::optional<bool> reported_host;
  // The network the core asked for; empty after `stop` and after `down`.
  std::optional<Wanted> wanted;
  uint64_t last_serial = 0;

  // Worker only.
  std::shared_ptr<Network> network;
  std::vector<std::wstring> known_guids;
  std::vector<std::pair<radios::Radio, winrt::event_token>> wifi_radios;
};

namespace {

// Accepts one connection request. `request` stays alive until the device
// object exists.
winrt::fire_and_forget Admit(std::shared_ptr<Network> network,
                             wfd::WiFiDirectConnectionRequest request) {
  int number = 0;
  {
    std::lock_guard<std::mutex> lock(network->mu);
    number = ++network->requests;
  }
  Log(L"connection request %d", number);
  try {
    wfd::WiFiDirectDevice device = co_await wfd::WiFiDirectDevice::FromIdAsync(
        request.DeviceInformation().Id());
    if (!device) co_return;
    device.ConnectionStatusChanged(
        [number](wfd::WiFiDirectDevice const& sender,
                 wf::IInspectable const&) {
          try {
            Log(L"client %d: status %d", number,
                static_cast<int>(sender.ConnectionStatus()));
          } catch (...) {
          }
        });
    bool late = false;
    {
      std::lock_guard<std::mutex> lock(network->mu);
      late = network->closing;
      if (!late) network->devices.push_back(device);
    }
    if (late) {
      device.Close();
    } else {
      Log(L"client %d admitted, status %d", number,
          static_cast<int>(device.ConnectionStatus()));
    }
  } catch (winrt::hresult_error const& e) {
    Log(L"client %d not admitted (0x%08X)", number,
        static_cast<unsigned>(e.code().value));
  } catch (...) {
    Log(L"client %d not admitted", number);
  }
}

}  // namespace

void WifiLink::Core::Run() {
  HANDLE notification = nullptr;
  ::NotifyIpInterfaceChange(AF_UNSPEC, &Core::OnInterfaceChange, this, FALSE,
                            &notification);
  while (true) {
    std::optional<Wanted> request;
    {
      std::unique_lock<std::mutex> lock(mu);
      if (network && !network->reported_up) {
        wake.wait_for(lock, kPoll, [this] { return awake; });
      } else {
        wake.wait(lock, [this] { return awake; });
      }
      awake = false;
      if (shutdown) break;
      request = wanted;
    }
    if (network && (!request || request->serial != network->serial)) {
      Close();
    }
    if (request && !network) Open(*request);
    if (network) Check();
    RefreshAble();
  }
  Close();
  if (notification) ::CancelMibChangeNotify2(notification);
  for (auto& [radio, token] : wifi_radios) {
    try {
      radio.StateChanged(token);
    } catch (...) {
    }
  }
  wifi_radios.clear();
  std::lock_guard<std::mutex> lock(mu);
  running = false;
  stopped.notify_all();
}

// `able`: there is a Wi-Fi Direct adapter and Wi-Fi is on.
void WifiLink::Core::RefreshAble() {
  {
    std::lock_guard<std::mutex> lock(mu);
    if (!attached) return;
  }
  std::vector<std::wstring> guids = WifiDirectGuids();
  if (guids != known_guids || wifi_radios.empty()) {
    known_guids = std::move(guids);
    RefreshRadios();
  }
  bool host = false;
  if (!known_guids.empty()) {
    // No radio object (should not happen with an adapter): assume it is on
    // and let starting the network report the error.
    host = wifi_radios.empty();
    for (auto& entry : wifi_radios) {
      try {
        host = host || entry.first.State() == radios::RadioState::On;
      } catch (...) {
      }
    }
  }
  std::lock_guard<std::mutex> lock(mu);
  if (!attached || reported_host == host) return;
  reported_host = host;
  Log(L"able to host: %s", host ? L"yes" : L"no");
  PushLocked(Outgoing{"able", host});
}

// Looks up the Wi-Fi radios again (an adapter was added or removed).
void WifiLink::Core::RefreshRadios() {
  for (auto& [radio, token] : wifi_radios) {
    try {
      radio.StateChanged(token);
    } catch (...) {
    }
  }
  wifi_radios.clear();
  if (known_guids.empty()) return;
  try {
    std::weak_ptr<Core> weak = weak_from_this();
    for (radios::Radio const& radio : radios::Radio::GetRadiosAsync().get()) {
      if (radio.Kind() != radios::RadioKind::WiFi) continue;
      winrt::event_token token = radio.StateChanged(
          [weak](radios::Radio const&, wf::IInspectable const&) {
            if (auto core = weak.lock()) core->Wake();
          });
      wifi_radios.emplace_back(radio, token);
    }
  } catch (...) {
    Log(L"radio lookup failed");
  }
}

void WifiLink::Core::Open(const Wanted& request) {
  network = std::make_shared<Network>();
  network->serial = request.serial;
  network->deadline = Clock::now() + kUpTimeout;
  for (Adapter& adapter : WifiDirectAdapters()) {
    if (adapter.up) network->up_before.push_back(std::move(adapter.guid));
  }
  Log(L"starting the network");
  try {
    std::weak_ptr<Core> weak = weak_from_this();
    std::weak_ptr<Network> weak_network = network;

    network->listener = wfd::WiFiDirectConnectionListener();
    network->request_token = network->listener.ConnectionRequested(
        [weak_network](
            wfd::WiFiDirectConnectionListener const&,
            wfd::WiFiDirectConnectionRequestedEventArgs const& args) {
          if (auto strong = weak_network.lock()) {
            Admit(strong, args.GetConnectionRequest());
          }
        });

    network->publisher = wfd::WiFiDirectAdvertisementPublisher();
    network->status_token = network->publisher.StatusChanged(
        [weak, weak_network](
            wfd::WiFiDirectAdvertisementPublisher const&,
            wfd::WiFiDirectAdvertisementPublisherStatusChangedEventArgs const&
                args) {
          auto strong = weak_network.lock();
          if (!strong) return;
          const auto status = args.Status();
          Log(L"network status %d, error %d", static_cast<int>(status),
              static_cast<int>(args.Error()));
          {
            std::lock_guard<std::mutex> lock(strong->mu);
            using Status = wfd::WiFiDirectAdvertisementPublisherStatus;
            if (status == Status::Started) strong->started = true;
            if (status == Status::Stopped || status == Status::Aborted) {
              strong->ended = true;
            }
            strong->changed.notify_all();
          }
          if (auto core = weak.lock()) core->Wake();
        });

    credentials::PasswordCredential passphrase;
    passphrase.Password(winrt::to_hstring(request.passphrase));
    wfd::WiFiDirectAdvertisement advertisement =
        network->publisher.Advertisement();
    advertisement.IsAutonomousGroupOwnerEnabled(true);
    // Other Wi-Fi Direct devices have no use for it.
    advertisement.ListenStateDiscoverability(
        wfd::WiFiDirectAdvertisementListenStateDiscoverability::None);
    wfd::WiFiDirectLegacySettings legacy = advertisement.LegacySettings();
    legacy.IsEnabled(true);
    legacy.Ssid(winrt::to_hstring(request.ssid));
    legacy.Passphrase(passphrase);
    network->publisher.Start();
    network->start_called = true;
  } catch (winrt::hresult_error const& e) {
    Log(L"could not start (0x%08X)", static_cast<unsigned>(e.code().value));
    Fail(L"not started");
  } catch (...) {
    Fail(L"not started");
  }
}

// Reports `up` once the network has an address, and `down` when it is gone.
// Whether anybody is connected to it does not matter here.
void WifiLink::Core::Check() {
  bool started = false;
  bool ended = false;
  {
    std::lock_guard<std::mutex> lock(network->mu);
    started = network->started;
    ended = network->ended;
  }
  if (ended) {
    Fail(L"ended by the system");
    return;
  }

  const std::vector<Adapter> adapters = WifiDirectAdapters();
  if (network->reported_up) {
    if (std::none_of(adapters.begin(), adapters.end(), [this](auto& adapter) {
          return adapter.up && adapter.guid == network->guid;
        })) {
      Fail(L"adapter down");
    }
    return;
  }
  const auto& before = network->up_before;
  for (const Adapter& adapter : adapters) {
    if (!started || !adapter.up || !adapter.address ||
        std::find(before.begin(), before.end(), adapter.guid) != before.end()) {
      continue;
    }
    network->guid = adapter.guid;
    network->reported_up = true;
    Log(L"network up on interface %u", adapter.address->scope);
    std::lock_guard<std::mutex> lock(mu);
    if (wanted && wanted->serial == network->serial) {
      PushLocked(Outgoing{"up", false, *adapter.address});
    }
    return;
  }
  if (Clock::now() >= network->deadline) Fail(L"no address in time");
}

// The network is gone or did not start: says so, then cleans up.
void WifiLink::Core::Fail(const wchar_t* why) {
  Log(L"network down (%s)", why);
  {
    std::lock_guard<std::mutex> lock(mu);
    if (wanted && wanted->serial == network->serial) {
      wanted.reset();
      PushLocked(Outgoing{"down"});
    }
  }
  Close();
}

// Stops the network and waits (bounded) until it is gone, so that the next
// one starts from nothing and its adapter can be told apart.
void WifiLink::Core::Close() {
  if (!network) return;
  std::shared_ptr<Network> old = std::move(network);
  network = nullptr;
  std::vector<wfd::WiFiDirectDevice> devices;
  {
    std::lock_guard<std::mutex> lock(old->mu);
    old->closing = true;
    devices.swap(old->devices);
  }
  try {
    if (old->listener) old->listener.ConnectionRequested(old->request_token);
  } catch (...) {
  }
  for (wfd::WiFiDirectDevice const& device : devices) {
    try {
      device.Close();
    } catch (...) {
    }
  }
  const auto deadline = Clock::now() + kStopTimeout;
  try {
    if (old->start_called) {
      std::unique_lock<std::mutex> lock(old->mu);
      // Still starting: let that finish, so the stop is not lost.
      old->changed.wait_until(lock, deadline,
                              [&] { return old->started || old->ended; });
      lock.unlock();
      old->publisher.Stop();
      lock.lock();
      old->changed.wait_until(lock, deadline, [&] { return old->ended; });
    }
    if (old->publisher) old->publisher.StatusChanged(old->status_token);
  } catch (...) {
  }
  // Every network gets new ones. Explicitly: an Admit still waiting for the
  // system keeps `old` itself alive.
  old->listener = nullptr;
  old->publisher = nullptr;
  const auto& before = old->up_before;
  while (old->start_called && Clock::now() < deadline) {
    const std::vector<Adapter> adapters = WifiDirectAdapters();
    if (std::none_of(adapters.begin(), adapters.end(), [&](auto& adapter) {
          return adapter.up && std::find(before.begin(), before.end(),
                                         adapter.guid) == before.end();
        })) {
      break;
    }
    std::this_thread::sleep_for(kPoll);
  }
  Log(L"network closed");
}

// ---------------------------------------------------------------------------
// WifiLink (platform thread)

namespace {

std::optional<std::string> StringArg(const flutter::EncodableValue* arguments,
                                     const char* key) {
  const auto* map =
      arguments ? std::get_if<flutter::EncodableMap>(arguments) : nullptr;
  if (!map) return std::nullopt;
  auto it = map->find(flutter::EncodableValue(key));
  if (it == map->end()) return std::nullopt;
  if (const auto* v = std::get_if<std::string>(&it->second)) return *v;
  return std::nullopt;
}

}  // namespace

WifiLink::WifiLink(flutter::BinaryMessenger* messenger) {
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
    Log(L"could not create the message window; events are lost");
  }

  core_ = std::make_shared<Core>(window_);

  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, kChannel, &flutter::StandardMethodCodec::GetInstance());
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    HandleMethodCall(call, std::move(result));
  });
}

WifiLink::~WifiLink() {
  if (channel_) {
    channel_->SetMethodCallHandler(nullptr);
  }
  core_->Shutdown();
  if (window_) {
    ::SetWindowLongPtrW(window_, GWLP_USERDATA, 0);
    ::DestroyWindow(window_);
    window_ = nullptr;
  }
  channel_ = nullptr;
}

LRESULT CALLBACK WifiLink::WindowProc(HWND hwnd, UINT message, WPARAM wparam,
                                      LPARAM lparam) {
  if (message == kDrainMessage) {
    auto* self =
        reinterpret_cast<WifiLink*>(::GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (self) self->Drain();
    return 0;
  }
  return ::DefWindowProcW(hwnd, message, wparam, lparam);
}

void WifiLink::Drain() {
  std::deque<Outgoing> items = core_->TakeOutbox();
  using flutter::EncodableMap;
  using flutter::EncodableValue;
  for (Outgoing& item : items) {
    if (!channel_) continue;
    EncodableMap args;
    if (item.method == "able") {
      args[EncodableValue("host")] = EncodableValue(item.flag);
      args[EncodableValue("join")] = EncodableValue(false);
    } else if (item.method == "up") {
      args[EncodableValue("addr")] =
          EncodableValue(std::move(item.address.bytes));
      args[EncodableValue("scope")] =
          EncodableValue(static_cast<int64_t>(item.address.scope));
    }
    channel_->InvokeMethod(item.method,
                           std::make_unique<EncodableValue>(std::move(args)));
  }
}

void WifiLink::HandleMethodCall(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const std::string& method = call.method_name();
  if (method == "attach") {
    core_->Attach();
  } else if (method == "detach") {
    core_->Detach();
  } else if (method == "host") {
    std::optional<std::string> ssid = StringArg(call.arguments(), "ssid");
    std::optional<std::string> passphrase =
        StringArg(call.arguments(), "passphrase");
    if (!ssid || !passphrase) {
      result->Error("bad_args", "host expects {ssid, passphrase}");
      return;
    }
    core_->Host(std::move(*ssid), std::move(*passphrase));
  } else if (method == "join") {
    core_->Refuse();
  } else if (method == "stop") {
    core_->Stop();
  } else {
    result->NotImplemented();
    return;
  }
  result->Success();
}
