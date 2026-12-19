#ifndef RUNNER_BLE_CHANNEL_H_
#define RUNNER_BLE_CHANNEL_H_

#include <flutter_linux/flutter_linux.h>

// The `app.ferrybeam/ble` method channel (docs/architecture/bluetooth.md,
// "Native contract"). Glue only: every call goes to the bridge library's C
// entry points and the library's events come back to Dart on the main
// thread. The Bluetooth work and the C interface are described in
// app/rust/src/ble_linux.rs.

// Registers the channel on [messenger]. Call once, before the engine runs.
void fb_ble_channel_start(FlBinaryMessenger* messenger);

// Drops every link, unregisters from BlueZ and removes the channel; events
// that arrive later are dropped.
void fb_ble_channel_stop();

#endif  // RUNNER_BLE_CHANNEL_H_
