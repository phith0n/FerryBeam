//! Registers one device with a server, for manual testing.
//!
//! ```text
//! cargo run -p ferrybeam-api --features client --example register -- \
//!     http://127.0.0.1:8080 <64 hex secret key> [allowed device id ...]
//! ```
//!
//! Prints the device id. With `--delete` as the last argument the device is
//! unregistered instead.

use ferrybeam_api::{
    auth::DeviceKey,
    client::{Client, ClientError},
    types::{DeviceId, Platform, RegisterDeviceRequest},
};

#[tokio::main]
async fn main() -> Result<(), ClientError> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let delete = args.last().map(String::as_str) == Some("--delete");
    if delete {
        args.pop();
    }
    if args.len() < 2 {
        eprintln!(
            "usage: register <server url> <secret key hex> [allowed device id ...] [--delete]"
        );
        std::process::exit(2);
    }
    let mut secret = [0u8; 32];
    if hex::decode_to_slice(&args[1], &mut secret).is_err() {
        eprintln!("secret key must be 64 hex characters");
        std::process::exit(2);
    }
    let allow: Vec<DeviceId> = args[2..]
        .iter()
        .map(|s| {
            s.parse()
                .expect("device ids are 64 lowercase hex characters")
        })
        .collect();

    let client = Client::new(&args[0], DeviceKey::from_secret_bytes(&secret))?;
    println!("device id: {}", client.device_id());
    if delete {
        client.delete_device().await?;
        println!("unregistered");
    } else {
        let response = client
            .register_device(&RegisterDeviceRequest {
                platform: Platform::Cli,
                push: None,
                allow,
                removed: Vec::new(),
                left: false,
            })
            .await?;
        println!("registered (created: {})", response.created);
    }
    Ok(())
}
