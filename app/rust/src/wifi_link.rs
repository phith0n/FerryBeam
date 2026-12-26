//! The core's Wi-Fi link driver as seen from the bridge: every command goes
//! into the Dart stream opened by `FbNode::wifi_link_attach`, which hands it
//! to the platform's `app.ferrybeam/wifi_link` channel
//! (docs/architecture/wifi-link.md, "Native contract").
//!
//! Kept out of `crate::api` so the codegen does not look at the trait impl.

use std::sync::Arc;

use ferrybeam_core::{WifiLinkCommand, WifiLinkDriver};

use crate::{api::node::FbWifiLinkCommand, frb_generated::StreamSink};

struct SinkDriver(StreamSink<FbWifiLinkCommand>);

impl WifiLinkDriver for SinkDriver {
    /// Posts to the Dart port; never blocks. A closed stream (Dart detached)
    /// just drops the command.
    fn command(&self, cmd: WifiLinkCommand) {
        let cmd = match cmd {
            WifiLinkCommand::Host { ssid, passphrase } => {
                FbWifiLinkCommand::Host { ssid, passphrase }
            }
            WifiLinkCommand::Join { ssid, passphrase } => {
                FbWifiLinkCommand::Join { ssid, passphrase }
            }
            WifiLinkCommand::Stop => FbWifiLinkCommand::Stop,
        };
        let _ = self.0.add(cmd);
    }
}

/// A driver that forwards into `sink`. Dropping the last reference (the core
/// lets go of it on detach or replacement) closes the Dart stream.
pub(crate) fn driver(sink: StreamSink<FbWifiLinkCommand>) -> Arc<dyn WifiLinkDriver> {
    Arc::new(SinkDriver(sink))
}
