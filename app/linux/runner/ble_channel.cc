#include "ble_channel.h"

#include <cstddef>
#include <cstdint>
#include <deque>
#include <mutex>
#include <vector>

// The bridge library (linked into the program); see
// app/rust/src/ble_linux.rs for the meaning of every argument.
extern "C" {
typedef void (*FbBleEventFn)(int32_t event, int64_t link, int32_t flag,
                             int64_t number, const uint8_t* data,
                             size_t length);
void ferrybeam_ble_init(FbBleEventFn callback);
int32_t ferrybeam_ble_call(int32_t method, int64_t link, int32_t flag,
                           const uint8_t* data, size_t length);
}

namespace {

constexpr char kChannel[] = "app.ferrybeam/ble";

// Methods of ferrybeam_ble_call.
constexpr int32_t kPermission = 0;
constexpr int32_t kRequestPermission = 1;
constexpr int32_t kStart = 2;
constexpr int32_t kStop = 3;
constexpr int32_t kReset = 4;
constexpr int32_t kSend = 5;
constexpr int32_t kDisconnect = 6;

// Events of FbBleEventFn (2 is linkDown, which has only the link number),
// named as the Dart methods they become.
constexpr int32_t kAdapter = 0;
constexpr int32_t kLinkUp = 1;
constexpr int32_t kChunk = 3;
constexpr int32_t kSent = 4;
const char* const kEventNames[] = {"adapter", "linkUp", "linkDown", "chunk",
                                   "sent"};

// Answers of `permission` / `requestPermission`, by return value.
const char* const kPermissionAnswers[] = {"granted", "needed", "denied",
                                          "unsupported"};

// Received chunks waiting for the main thread. Beyond this (the main thread
// stalled) new chunks are dropped, which the core treats like radio loss;
// other events are always kept.
constexpr size_t kMaxQueuedChunks = 4096;

struct Event {
  int32_t kind;
  int64_t link;
  int32_t flag;
  int64_t number;
  std::vector<uint8_t> data;
};

// Main thread only.
FlMethodChannel* channel = nullptr;

// Filled on the library's threads, drained on the main thread.
std::mutex mutex;
std::deque<Event> queue;
size_t queued_chunks = 0;
bool drain_scheduled = false;

gboolean drain_cb(gpointer) {
  std::deque<Event> events;
  {
    std::lock_guard<std::mutex> lock(mutex);
    events.swap(queue);
    queued_chunks = 0;
    drain_scheduled = false;
  }
  for (const Event& event : events) {
    if (channel == nullptr) break;
    g_autoptr(FlValue) args = fl_value_new_map();
    if (event.kind == kAdapter) {
      fl_value_set_string_take(args, "on", fl_value_new_bool(event.flag != 0));
    } else {
      fl_value_set_string_take(args, "link", fl_value_new_int(event.link));
    }
    if (event.kind == kLinkUp) {
      fl_value_set_string_take(args, "central",
                               fl_value_new_bool(event.flag != 0));
      fl_value_set_string_take(args, "maxChunk",
                               fl_value_new_int(event.number));
    } else if (event.kind == kChunk) {
      fl_value_set_string_take(
          args, "data",
          fl_value_new_uint8_list(event.data.data(), event.data.size()));
    } else if (event.kind == kSent) {
      fl_value_set_string_take(args, "count", fl_value_new_int(event.number));
    }
    fl_method_channel_invoke_method(channel, kEventNames[event.kind], args,
                                    nullptr, nullptr, nullptr);
  }
  return G_SOURCE_REMOVE;
}

// Any thread: copies the event and has the main thread deliver it, in order.
void event_cb(int32_t kind, int64_t link, int32_t flag, int64_t number,
              const uint8_t* data, size_t length) {
  if (kind < kAdapter || kind > kSent) return;
  std::lock_guard<std::mutex> lock(mutex);
  if (kind == kChunk) {
    if (queued_chunks >= kMaxQueuedChunks) return;
    queued_chunks++;
  }
  Event event{kind, link, flag, number, {}};
  if (data != nullptr && length > 0) event.data.assign(data, data + length);
  queue.push_back(std::move(event));
  if (!drain_scheduled) {
    drain_scheduled = true;
    g_idle_add_full(G_PRIORITY_DEFAULT, drain_cb, nullptr, nullptr);
  }
}

// After a reset, link events not yet delivered belong to links the core no
// longer knows; the library sends none for them after the reset returned.
void drop_queued_link_events() {
  std::lock_guard<std::mutex> lock(mutex);
  std::deque<Event> kept;
  for (Event& event : queue) {
    if (event.kind == kAdapter) kept.push_back(std::move(event));
  }
  queue.swap(kept);
  queued_chunks = 0;
}

FlValue* arg(FlValue* args, const char* key, FlValueType type) {
  if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    return nullptr;
  }
  FlValue* value = fl_value_lookup_string(args, key);
  if (value == nullptr || fl_value_get_type(value) != type) return nullptr;
  return value;
}

void respond(FlMethodCall* method_call, FlValue* result) {
  g_autoptr(GError) error = nullptr;
  if (!fl_method_call_respond_success(method_call, result, &error)) {
    g_warning("Failed to send a response: %s", error->message);
  }
}

void respond_bad_args(FlMethodCall* method_call) {
  g_autoptr(GError) error = nullptr;
  if (!fl_method_call_respond_error(method_call, "bad_args", nullptr, nullptr,
                                    &error)) {
    g_warning("Failed to send a response: %s", error->message);
  }
}

void method_call_cb(FlMethodChannel*, FlMethodCall* method_call, gpointer) {
  const gchar* name = fl_method_call_get_name(method_call);
  FlValue* args = fl_method_call_get_args(method_call);
  int32_t status = 0;
  if (g_strcmp0(name, "permission") == 0 ||
      g_strcmp0(name, "requestPermission") == 0) {
    status = ferrybeam_ble_call(g_strcmp0(name, "permission") == 0
                                    ? kPermission
                                    : kRequestPermission,
                                0, 0, nullptr, 0);
    if (status < 0 || status > 3) status = 3;
    g_autoptr(FlValue) answer = fl_value_new_string(kPermissionAnswers[status]);
    respond(method_call, answer);
    return;
  } else if (g_strcmp0(name, "start") == 0) {
    // A missing argument means scanning.
    FlValue* scan = arg(args, "scan", FL_VALUE_TYPE_BOOL);
    const bool scanning = scan == nullptr || fl_value_get_bool(scan);
    status = ferrybeam_ble_call(kStart, 0, scanning ? 1 : 0, nullptr, 0);
  } else if (g_strcmp0(name, "stop") == 0) {
    status = ferrybeam_ble_call(kStop, 0, 0, nullptr, 0);
  } else if (g_strcmp0(name, "reset") == 0) {
    status = ferrybeam_ble_call(kReset, 0, 0, nullptr, 0);
    drop_queued_link_events();
  } else if (g_strcmp0(name, "send") == 0) {
    FlValue* link = arg(args, "link", FL_VALUE_TYPE_INT);
    FlValue* data = arg(args, "data", FL_VALUE_TYPE_UINT8_LIST);
    if (link == nullptr || data == nullptr) {
      respond_bad_args(method_call);
      return;
    }
    status = ferrybeam_ble_call(kSend, fl_value_get_int(link), 0,
                                fl_value_get_uint8_list(data),
                                fl_value_get_length(data));
  } else if (g_strcmp0(name, "disconnect") == 0) {
    FlValue* link = arg(args, "link", FL_VALUE_TYPE_INT);
    FlValue* ban = arg(args, "ban", FL_VALUE_TYPE_BOOL);
    if (link == nullptr) {
      respond_bad_args(method_call);
      return;
    }
    status = ferrybeam_ble_call(kDisconnect, fl_value_get_int(link),
                                ban != nullptr && fl_value_get_bool(ban),
                                nullptr, 0);
  } else {
    g_autoptr(GError) error = nullptr;
    if (!fl_method_call_respond_not_implemented(method_call, &error)) {
      g_warning("Failed to send a response: %s", error->message);
    }
    return;
  }
  if (status < 0) {
    respond_bad_args(method_call);
  } else {
    respond(method_call, nullptr);
  }
}

}  // namespace

void fb_ble_channel_start(FlBinaryMessenger* messenger) {
  if (channel != nullptr) return;
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  channel =
      fl_method_channel_new(messenger, kChannel, FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method_call_cb, nullptr,
                                            nullptr);
  ferrybeam_ble_init(event_cb);
}

void fb_ble_channel_stop() {
  if (channel == nullptr) return;
  ferrybeam_ble_init(nullptr);
  ferrybeam_ble_call(kReset, 0, 0, nullptr, 0);
  fl_method_channel_set_method_call_handler(channel, nullptr, nullptr,
                                            nullptr);
  g_clear_object(&channel);
  std::lock_guard<std::mutex> lock(mutex);
  queue.clear();
  queued_chunks = 0;
}
