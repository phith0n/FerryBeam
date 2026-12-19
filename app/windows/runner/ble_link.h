#ifndef RUNNER_BLE_LINK_H_
#define RUNNER_BLE_LINK_H_

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <windows.h>

#include <memory>
#include <vector>

// Bluetooth LE (GATT) for the `app.ferrybeam/ble` method channel; the
// contract is in docs/architecture/bluetooth.md ("GATT service" and
// "Native contract").
//
// The native side only carries chunks: it advertises the FerryBeam service,
// scans for it (unless `start{scan:false}`: advertise only), connects
// (central / GATT client) and accepts connections
// (peripheral / GATT server), and moves opaque chunks over the RX and TX
// characteristics. It does not know who the other side is and never looks at
// the data; the core library does all of that.
//
// The WinRT work runs on the thread pool (BleLink::Core, in ble_link.cpp).
// Everything sent to Dart is queued there and handed over on the platform
// thread through a message-only window owned by this object.
class BleLink {
 public:
  explicit BleLink(flutter::BinaryMessenger* messenger);
  // Stops scanning and advertising, drops all links and waits briefly for
  // pending Bluetooth operations to finish.
  ~BleLink();

  BleLink(const BleLink&) = delete;
  BleLink& operator=(const BleLink&) = delete;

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
  // `permission` / `requestPermission` calls that arrived before the adapter
  // had been looked at.
  std::vector<std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>>>
      pending_permission_;
};

#endif  // RUNNER_BLE_LINK_H_
