//! Process level behaviour: persistence across restarts.

mod common;

use common::{register, TestServer};
use ferrybeam_api::auth::DeviceKey;

#[tokio::test]
async fn registrations_and_mailbox_survive_a_restart() {
    let server = TestServer::start().await;
    let (ka, kb) = (DeviceKey::generate(), DeviceKey::generate());
    let (a, b) = (server.client_for(ka.clone()), server.client_for(kb.clone()));
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("b-token")).await;
    let id = a
        .post_envelope(b.device_id(), b"persisted".to_vec())
        .await
        .unwrap();

    let TestServer {
        server: running,
        dir,
        ..
    } = server;
    let config = running.state.config.clone();
    running.shutdown().await;

    let server = TestServer::start_in(dir, config).await;
    let (a, b) = (server.client_for(ka), server.client_for(kb));
    let page = b.fetch_mailbox(None).await.unwrap();
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].id, id);
    assert_eq!(page.messages[0].payload().unwrap(), b"persisted");

    // Allow list and push token are still there; new ids continue after the old ones.
    let next = a
        .post_envelope(b.device_id(), b"after restart".to_vec())
        .await
        .unwrap();
    assert!(next > id);
    assert!(a.wake(b.device_id()).await.unwrap().queued);
    assert_eq!(server.push.wait_for(2).await[1].token, "b-token");
}
