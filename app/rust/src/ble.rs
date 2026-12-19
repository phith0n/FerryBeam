//! The core's Bluetooth driver as seen from the bridge: every command goes
//! into the Dart stream opened by `FbNode::ble_attach`, which hands it to the
//! platform's `app.ferrybeam/ble` channel (docs/architecture/bluetooth.md,
//! "Bridge and Dart" and "Native contract").
//!
//! Kept out of `crate::api` so the codegen does not look at the trait impl.

use std::sync::Arc;

use ferrybeam_core::{BleCommand, BleDriver};

use crate::{api::node::FbBleCommand, frb_generated::StreamSink};

struct SinkDriver(StreamSink<FbBleCommand>);

impl BleDriver for SinkDriver {
    /// Posts to the Dart port; never blocks. A closed stream (Dart detached)
    /// just drops the command.
    fn command(&self, cmd: BleCommand) {
        let cmd = match cmd {
            BleCommand::Start { scan } => FbBleCommand::Start { scan },
            BleCommand::Stop => FbBleCommand::Stop,
            BleCommand::Send { link, data } => FbBleCommand::Send { link, data },
            BleCommand::Disconnect { link, ban } => FbBleCommand::Disconnect { link, ban },
        };
        let _ = self.0.add(cmd);
    }
}

/// A driver that forwards into `sink`. Dropping the last reference (the core
/// lets go of it on detach or replacement) closes the Dart stream.
pub(crate) fn driver(sink: StreamSink<FbBleCommand>) -> Arc<dyn BleDriver> {
    Arc::new(SinkDriver(sink))
}
