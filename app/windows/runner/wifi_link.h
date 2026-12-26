#ifndef RUNNER_WIFI_LINK_H_
#define RUNNER_WIFI_LINK_H_

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <windows.h>

#include <memory>

// Hosts the temporary Wi-Fi network of the `app.ferrybeam/wifi_link` method
// channel; the contract is in docs/architecture/wifi-link.md ("Native
// contract"). It only brings the network up and down and reports this
// computer's address on it; it moves no data.
//
// The work runs on one thread of its own (WifiLink::Core, in wifi_link.cpp).
// Everything sent to Dart is queued there and handed over on the platform
// thread through a message-only window owned by this object.
class WifiLink {
 public:
  explicit WifiLink(flutter::BinaryMessenger* messenger);
  // Stops the network and waits briefly for it to go away.
  ~WifiLink();

  WifiLink(const WifiLink&) = delete;
  WifiLink& operator=(const WifiLink&) = delete;

  struct Core;

 private:
  static LRESULT CALLBACK WindowProc(HWND hwnd, UINT message, WPARAM wparam,
                                     LPARAM lparam);
  // Hands queued events to Dart (platform thread only).
  void Drain();
  void HandleMethodCall(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  std::shared_ptr<Core> core_;
  HWND window_ = nullptr;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
};

#endif  // RUNNER_WIFI_LINK_H_
