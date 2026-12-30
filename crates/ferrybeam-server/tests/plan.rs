//! Plans: which devices one covers as groups change, activation codes, and
//! what devices and the relay are told ("Plans" in
//! `docs/reference/server-api.md`).

mod common;

use common::{pair, register, TestServer, RELAY_TOKEN};
use ferrybeam_api::{
    auth::DeviceKey,
    client::{Client, ClientError},
    types::{DeviceId, Plan, Platform, RegisterDeviceRequest},
    ErrorCode, HEADER_RELAY_RX_BURST, HEADER_RELAY_RX_RATE,
};
use ferrybeam_server::{
    config::Config,
    db::Db,
    plan::{format_code, generate_code, normalize_code, CodeRow, NewCodes, PlanRow},
    run_cleanup,
};

const DAY_MS: u64 = 86_400_000;

/// Creates one code and returns it as an operator would hand it out.
async fn code(server: &TestServer, days: u32, max_uses: u32, redeem_by_ms: Option<u64>) -> String {
    let code = generate_code().unwrap();
    let batch = NewCodes {
        codes: vec![code.clone()],
        days,
        max_uses,
        redeem_by_ms,
        note: None,
    };
    let db = &server.server.state.db;
    db.create_codes(batch, server.now_ms()).await.unwrap();
    format_code(&code)
}

/// Starts a 30-day plan on `client`.
async fn cover(server: &TestServer, client: &Client) -> u64 {
    let code = code(server, 30, 1, None).await;
    client.redeem_code(&code).await.unwrap().plan.expires_at_ms
}

fn request(allow: &[&Client], removed: &[&Client], left: bool) -> RegisterDeviceRequest {
    let ids = |devices: &[&Client]| devices.iter().map(|c| c.device_id()).collect();
    RegisterDeviceRequest {
        platform: Platform::Cli,
        push: None,
        allow: ids(allow),
        removed: ids(removed),
        left,
    }
}

/// Registers with the given list and returns the plan in the answer.
async fn plan_on_register(client: &Client, allow: &[&Client]) -> Option<Plan> {
    report(client, allow, &[]).await
}

/// Like [`plan_on_register`], and reports devices as removed.
async fn report(client: &Client, allow: &[&Client], removed: &[&Client]) -> Option<Plan> {
    let request = request(allow, removed, false);
    client
        .register_device(&request)
        .await
        .expect("register")
        .plan
}

/// Registers on its own, saying that it left its group.
async fn leave(client: &Client) -> Option<Plan> {
    let request = request(&[], &[], true);
    client
        .register_device(&request)
        .await
        .expect("register")
        .plan
}

/// Registers every device with all the others in its list.
async fn group(devices: &[&Client]) {
    for device in devices {
        let others: Vec<DeviceId> = devices
            .iter()
            .map(|d| d.device_id())
            .filter(|id| *id != device.device_id())
            .collect();
        register(device, &others, None).await;
    }
}

/// Whether a plan covers each device, without changing anything.
async fn covered<const N: usize>(server: &TestServer, devices: [&Client; N]) -> [bool; N] {
    let mut out = [false; N];
    for (slot, device) in out.iter_mut().zip(devices) {
        let db = &server.server.state.db;
        let expiry = db.plan_expiry(device.device_id(), server.now_ms()).await;
        *slot = expiry.unwrap().is_some();
    }
    out
}

/// Everything stored about plans and codes; every request touches when a
/// device was last seen, so that is left out.
async fn plans_and_codes(server: &TestServer) -> (Vec<PlanRow>, Vec<CodeRow>) {
    let db = &server.server.state.db;
    let mut plans = db.list_plans().await.unwrap();
    for member in plans.iter_mut().flat_map(|p| &mut p.members) {
        member.last_seen_ms = None;
    }
    (plans, db.list_codes().await.unwrap())
}

fn error(result: Result<impl std::fmt::Debug, ClientError>) -> ErrorCode {
    result.expect_err("an error").code().expect("an API error")
}

/// Status, body and the two rate headers of the relay callback.
async fn relay_check(
    server: &TestServer,
    device: DeviceId,
) -> (u16, String, Option<String>, Option<String>) {
    let bearer = format!("Bearer {RELAY_TOKEN}");
    let headers = [
        ("Authorization", bearer.as_str()),
        ("X-Iroh-Endpoint-Id", &device.to_hex()),
    ];
    let response = server
        .raw()
        .send("POST", "/internal/relay-auth", &headers, vec![])
        .await;
    let header = |name: &str| {
        let value = response.headers.get(name)?;
        Some(value.to_str().unwrap().to_string())
    };
    (
        response.status,
        response.text(),
        header(HEADER_RELAY_RX_RATE),
        header(HEADER_RELAY_RX_BURST),
    )
}

// ------------------------------------------------------------------ joining

#[tokio::test]
async fn new_device_joins_when_the_covered_one_registers_first() {
    let server = TestServer::start().await;
    let (a, b) = (server.new_client(), server.new_client());
    register(&a, &[], None).await;
    let until = cover(&server, &a).await;

    // One side alone is not enough.
    assert!(plan_on_register(&a, &[&b]).await.is_some());
    assert_eq!(covered(&server, [&a, &b]).await, [true, false]);
    let plan = plan_on_register(&b, &[&a]).await.expect("b is covered");
    assert_eq!(plan.expires_at_ms, until);
}

#[tokio::test]
async fn new_device_joins_when_it_registers_first() {
    let server = TestServer::start().await;
    let (a, b) = (server.new_client(), server.new_client());
    register(&a, &[], None).await;
    let until = cover(&server, &a).await;

    assert_eq!(plan_on_register(&b, &[&a]).await, None);
    let plan = plan_on_register(&a, &[&b]).await.expect("a stays covered");
    assert_eq!(plan.expires_at_ms, until);
    // The covered device brought the new one in; it learns so next time.
    assert_eq!(covered(&server, [&b]).await, [true]);
    assert_eq!(plan_on_register(&b, &[&a]).await, Some(plan));
}

#[tokio::test]
async fn listing_a_covered_device_that_does_not_list_back_gives_nothing() {
    let server = TestServer::start().await;
    let (a, stranger) = (server.new_client(), server.new_client());
    register(&a, &[], None).await;
    cover(&server, &a).await;
    assert_eq!(plan_on_register(&stranger, &[&a]).await, None);
    assert!(plan_on_register(&a, &[]).await.is_some());
    assert_eq!(covered(&server, [&stranger]).await, [false]);
}

#[tokio::test]
async fn redeeming_covers_the_whole_group_at_once() {
    let server = TestServer::start().await;
    let [a, b, c] = [(); 3].map(|_| server.new_client());
    group(&[&a, &b, &c]).await;
    cover(&server, &b).await;
    assert_eq!(covered(&server, [&a, &b, &c]).await, [true; 3]);
}

#[tokio::test]
async fn device_added_to_a_group_of_three_joins_its_plan() {
    let server = TestServer::start().await;
    let [a, b, c, d] = [(); 4].map(|_| server.new_client());
    group(&[&a, &b, &c]).await;
    cover(&server, &a).await;

    // Only b, which did not redeem, knows the new device so far.
    assert_eq!(plan_on_register(&d, &[&a, &b, &c]).await, None);
    register(&b, &[a.device_id(), c.device_id(), d.device_id()], None).await;
    assert_eq!(covered(&server, [&a, &b, &c, &d]).await, [true; 4]);
    // The lists of a and c catch up; nobody falls out on the way.
    group(&[&a, &b, &c, &d]).await;
    assert_eq!(covered(&server, [&a, &b, &c, &d]).await, [true; 4]);
    assert_eq!(server.server.state.db.list_plans().await.unwrap().len(), 1);
}

#[tokio::test]
async fn two_groups_with_running_plans_keep_their_own_until_one_ends() {
    let server = TestServer::start().await;
    let (a, b) = (server.new_client(), server.new_client());
    register(&a, &[], None).await;
    register(&b, &[], None).await;
    let short = cover(&server, &a).await;
    let long_code = code(&server, 90, 1, None).await;
    let long = b.redeem_code(&long_code).await.unwrap().plan.expires_at_ms;

    group(&[&a, &b]).await;
    let plan = plan_on_register(&a, &[&b]).await.unwrap();
    assert_eq!(plan.expires_at_ms, short);
    server.clock.advance_ms(31 * DAY_MS);
    let plan = plan_on_register(&a, &[&b]).await.unwrap();
    assert_eq!(plan.expires_at_ms, long);
}

// ------------------------------------------------------- removed and leaving

#[tokio::test]
async fn lists_alone_take_nobody_out_of_a_plan() {
    let server = TestServer::start().await;
    let [a, b, c] = [(); 3].map(|_| server.new_client());
    group(&[&a, &b, &c]).await;
    cover(&server, &a).await;
    for device in [&a, &b, &c] {
        assert!(plan_on_register(device, &[]).await.is_some());
    }
    assert_eq!(covered(&server, [&a, &b, &c]).await, [true; 3]);
}

#[tokio::test]
async fn device_that_removes_its_switched_off_devices_keeps_the_plan() {
    let server = TestServer::start().await;
    let [pc, old1, old2] = [(); 3].map(|_| server.new_client());
    group(&[&pc, &old1, &old2]).await;
    cover(&server, &old1).await;
    // The old devices never register again; their lists stay as they are.
    assert!(report(&pc, &[&old2], &[&old1]).await.is_some());
    assert_eq!(
        covered(&server, [&pc, &old1, &old2]).await,
        [true, false, true]
    );
    assert!(report(&pc, &[], &[&old1, &old2]).await.is_some());
    assert_eq!(
        covered(&server, [&pc, &old1, &old2]).await,
        [true, false, false]
    );
}

#[tokio::test]
async fn of_two_devices_the_one_that_leaves_loses_the_plan() {
    for redeemer in 0..2 {
        let server = TestServer::start().await;
        let devices = <[Client; 2]>::from(pair(&server).await);
        let [stays, leaver] = &devices;
        let until = cover(&server, &devices[redeemer]).await;
        // The one that stays has not heard of it and still lists the leaver.
        assert_eq!(leave(leaver).await, None, "redeemed by {redeemer}");
        let plan = plan_on_register(stays, &[leaver]).await.unwrap();
        assert_eq!(plan.expires_at_ms, until);
        assert_eq!(covered(&server, [stays, leaver]).await, [true, false]);
        assert_eq!(plan_on_register(leaver, &[]).await, None);
    }
}

#[tokio::test]
async fn removed_device_is_out_whichever_registers_first() {
    // An old client on the removed device sends an empty list and no fields.
    for removed_first in [true, false] {
        let server = TestServer::start().await;
        let (a, lost) = pair(&server).await;
        cover(&server, &lost).await;
        if removed_first {
            assert!(plan_on_register(&lost, &[]).await.is_some());
            assert_eq!(covered(&server, [&a, &lost]).await, [true, true]);
            assert!(report(&a, &[], &[&lost]).await.is_some());
        } else {
            assert!(report(&a, &[], &[&lost]).await.is_some());
            assert_eq!(plan_on_register(&lost, &[]).await, None);
        }
        assert_eq!(covered(&server, [&a, &lost]).await, [true, false]);
        // Nor does it get back in by listing the device that removed it.
        assert_eq!(plan_on_register(&lost, &[&a]).await, None);
    }
}

#[tokio::test]
async fn member_that_has_not_heard_of_a_removal_brings_the_device_back_until_it_reports() {
    let server = TestServer::start().await;
    let [a, b, lost] = [(); 3].map(|_| server.new_client());
    group(&[&a, &b, &lost]).await;
    cover(&server, &a).await;
    report(&a, &[&b], &[&lost]).await;
    assert_eq!(covered(&server, [&a, &b, &lost]).await, [true, true, false]);
    plan_on_register(&b, &[&a, &lost]).await;
    assert_eq!(covered(&server, [&a, &b, &lost]).await, [true; 3]);
    report(&b, &[&a], &[&lost]).await;
    assert_eq!(covered(&server, [&a, &b, &lost]).await, [true, true, false]);
    assert_eq!(plan_on_register(&lost, &[&a, &b]).await, None);
}

#[tokio::test]
async fn report_reaches_only_the_plan_of_the_caller() {
    let server = TestServer::start().await;
    let [a, b, none] = [(); 3].map(|_| server.new_client());
    for device in [&a, &b, &none] {
        register(device, &[], None).await;
    }
    cover(&server, &a).await;
    cover(&server, &b).await;
    // Another plan's device, and the caller itself.
    assert!(report(&a, &[], &[&b, &a]).await.is_some());
    // A caller without a plan.
    assert_eq!(report(&none, &[], &[&a, &b]).await, None);
    assert_eq!(covered(&server, [&a, &b, &none]).await, [true, true, false]);
}

#[tokio::test]
async fn device_that_leaves_takes_only_itself_out() {
    let server = TestServer::start().await;
    let [a, b, leaver] = [(); 3].map(|_| server.new_client());
    group(&[&a, &b, &leaver]).await;
    cover(&server, &a).await;
    let both = request(&[], &[&a, &b], true);
    assert_eq!(leaver.register_device(&both).await.unwrap().plan, None);
    assert_eq!(
        covered(&server, [&a, &b, &leaver]).await,
        [true, true, false]
    );
    // Leaving without a plan is no error.
    assert_eq!(leave(&leaver).await, None);
}

#[tokio::test]
async fn device_that_left_one_group_joins_the_plan_of_its_new_one_in_the_same_request() {
    let server = TestServer::start().await;
    let (_old, mover) = pair(&server).await;
    cover(&server, &mover).await;
    let new = server.new_client();
    register(&new, &[mover.device_id()], None).await;
    let long = code(&server, 90, 1, None).await;
    let until = new.redeem_code(&long).await.unwrap().plan.expires_at_ms;
    let moving = request(&[&new], &[], true);
    let plan = mover.register_device(&moving).await.unwrap().plan;
    assert_eq!(plan.unwrap().expires_at_ms, until);
}

#[tokio::test]
async fn removed_device_joins_again_when_it_is_paired_again() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    cover(&server, &a).await;
    report(&a, &[], &[&b]).await;
    leave(&b).await;
    assert_eq!(covered(&server, [&a, &b]).await, [true, false]);
    group(&[&a, &b]).await;
    assert_eq!(covered(&server, [&a, &b]).await, [true, true]);
}

#[tokio::test]
async fn too_many_removed_entries_are_refused_and_change_nothing() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    cover(&server, &a).await;
    let mut long = request(&[], &[&b], false);
    long.removed
        .resize_with(513, || DeviceKey::generate().device_id());
    assert_eq!(error(a.register_device(&long).await), ErrorCode::BadRequest);
    assert_eq!(covered(&server, [&a, &b]).await, [true, true]);
    long.removed.pop();
    assert!(a.register_device(&long).await.unwrap().plan.is_some());
    assert_eq!(covered(&server, [&a, &b]).await, [true, false]);
}

// ---------------------------------------------------------------- restarting

/// How a plan is given more days.
#[derive(Clone, Copy, Debug)]
enum More {
    Code,
    Grant,
}

async fn add_days(server: &TestServer, client: &Client, how: More) {
    match how {
        More::Code => {
            cover(server, client).await;
        }
        More::Grant => {
            let db = &server.server.state.db;
            let now = server.now_ms();
            db.grant_plan(client.device_id(), 30, None, now)
                .await
                .unwrap();
        }
    }
}

#[tokio::test]
async fn ended_plan_starts_again_without_a_removed_device_nobody_reported() {
    for how in [More::Code, More::Grant] {
        let server = TestServer::start().await;
        let (a, lost) = pair(&server).await;
        let until = cover(&server, &a).await;
        // Old clients: a drops the other device without a report, and that
        // one brings a stranger in.
        let stranger = server.new_client();
        register(&a, &[], None).await;
        group(&[&lost, &stranger]).await;
        assert_eq!(covered(&server, [&a, &lost, &stranger]).await, [true; 3]);

        server.clock.set_ms(until);
        add_days(&server, &a, how).await;
        let only_a = [true, false, false];
        assert_eq!(
            covered(&server, [&a, &lost, &stranger]).await,
            only_a,
            "{how:?}"
        );
        assert_eq!(plan_on_register(&lost, &[&a, &stranger]).await, None);
        assert_eq!(plan_on_register(&stranger, &[&lost]).await, None);
        assert_eq!(covered(&server, [&a, &lost, &stranger]).await, only_a);
    }
}

#[tokio::test]
async fn ended_plan_starts_again_for_the_whole_group() {
    for how in [More::Code, More::Grant] {
        let server = TestServer::start().await;
        let (a, b) = pair(&server).await;
        let until = cover(&server, &a).await;
        server.clock.set_ms(until);
        add_days(&server, &b, how).await;
        assert_eq!(covered(&server, [&a, &b]).await, [true, true], "{how:?}");
        assert_eq!(plan_size(&server).await, 2);
    }
}

#[tokio::test]
async fn extending_a_running_plan_keeps_everyone_it_covers() {
    for how in [More::Code, More::Grant] {
        let server = TestServer::start().await;
        let (a, b) = pair(&server).await;
        let until = cover(&server, &a).await;
        // Not in the list any more, but not reported either.
        register(&a, &[], None).await;
        server.clock.set_ms(until - 1);
        add_days(&server, &a, how).await;
        server.clock.set_ms(until);
        assert_eq!(covered(&server, [&a, &b]).await, [true, true], "{how:?}");
    }
}

#[tokio::test]
async fn code_stays_used_when_its_plan_starts_again() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    let first = code(&server, 30, 5, None).await;
    let until = a.redeem_code(&first).await.unwrap().plan.expires_at_ms;
    let db = &server.server.state.db;
    let id = db.list_plans().await.unwrap()[0].id;
    server.clock.set_ms(until);
    let second = cover(&server, &a).await;
    let plans = db.list_plans().await.unwrap();
    assert_eq!((plans.len(), plans[0].id), (1, id), "the same plan");

    // While the plan runs the old code answers but adds nothing.
    let plan = a.redeem_code(&first).await.unwrap().plan;
    assert_eq!(plan.expires_at_ms, second);
    server.clock.set_ms(second);
    for device in [&a, &b] {
        assert_eq!(
            error(device.redeem_code(&first).await),
            ErrorCode::InvalidCode
        );
    }
}

#[tokio::test]
async fn device_that_joins_with_a_report_applies_it_at_once() {
    let server = TestServer::start().await;
    let (b, removed) = pair(&server).await;
    cover(&server, &b).await;
    let new = server.new_client();
    register(&b, &[new.device_id(), removed.device_id()], None).await;
    // The removed device and the caller itself, in the request that joins.
    assert!(report(&new, &[&b], &[&removed, &new]).await.is_some());
    assert_eq!(
        covered(&server, [&new, &b, &removed]).await,
        [true, true, false]
    );
}

// ---------------------------------------------------------------- the limit

/// How many devices the only plan covers.
async fn plan_size(server: &TestServer) -> usize {
    let plans = server.server.state.db.list_plans().await.unwrap();
    assert_eq!(plans.len(), 1);
    plans[0].members.len()
}

#[tokio::test]
async fn plan_covers_65_devices_and_a_freed_place_goes_to_the_next() {
    let server = TestServer::start().await;
    let hub = server.new_client();
    let others: Vec<Client> = (0..64).map(|_| server.new_client()).collect();
    for device in &others {
        register(device, &[hub.device_id()], None).await;
    }
    let all: Vec<&Client> = others.iter().collect();
    plan_on_register(&hub, &all).await;
    cover(&server, &hub).await;
    assert_eq!(plan_size(&server).await, 65);

    let waiting = server.new_client();
    let door = &others[0];
    register(door, &[hub.device_id(), waiting.device_id()], None).await;
    assert_eq!(plan_on_register(&waiting, &[door]).await, None);
    assert_eq!(plan_size(&server).await, 65);

    assert!(report(&hub, &all[..63], &[all[63]]).await.is_some());
    assert_eq!(plan_size(&server).await, 64);
    assert!(plan_on_register(&waiting, &[door]).await.is_some());
    assert_eq!(plan_size(&server).await, 65);
}

#[tokio::test]
async fn full_plan_swaps_a_removed_device_for_a_new_one_in_one_request() {
    let server = TestServer::start().await;
    let hub = server.new_client();
    let others: Vec<Client> = (0..64).map(|_| server.new_client()).collect();
    for device in &others {
        register(device, &[hub.device_id()], None).await;
    }
    let all: Vec<&Client> = others.iter().collect();
    plan_on_register(&hub, &all).await;
    cover(&server, &hub).await;
    assert_eq!(plan_size(&server).await, 65);

    // The new device lists the hub; the hub lists it and reports an old one.
    let new = server.new_client();
    assert_eq!(plan_on_register(&new, &[&hub]).await, None);
    let mut now: Vec<&Client> = all[..63].to_vec();
    now.push(&new);
    assert!(report(&hub, &now, &[all[63]]).await.is_some());
    assert_eq!(plan_size(&server).await, 65);
    assert_eq!(covered(&server, [&new, all[63]]).await, [true, false]);
}

#[tokio::test]
async fn chain_of_devices_cannot_grow_a_plan_beyond_the_limit() {
    let server = TestServer::start().await;
    let chain: Vec<Client> = (0..70).map(|_| server.new_client()).collect();
    register(&chain[0], &[], None).await;
    cover(&server, &chain[0]).await;
    for _ in 0..2 {
        for (i, device) in chain.iter().enumerate() {
            let before = i.checked_sub(1).map(|i| &chain[i]);
            let neighbours: Vec<&Client> = before.into_iter().chain(chain.get(i + 1)).collect();
            plan_on_register(device, &neighbours).await;
        }
    }
    assert_eq!(plan_size(&server).await, 65);
}

// ------------------------------------------- registrations that come and go

#[tokio::test]
async fn unregistered_device_is_covered_again_when_it_comes_back() {
    let server = TestServer::start().await;
    let alone = server.new_client();
    register(&alone, &[], None).await;
    cover(&server, &alone).await;
    alone.delete_device().await.unwrap();
    assert!(plan_on_register(&alone, &[]).await.is_some());

    // In a group, also when the others registered in between.
    let (a, b) = pair(&server).await;
    cover(&server, &a).await;
    a.delete_device().await.unwrap();
    assert!(plan_on_register(&b, &[&a]).await.is_some());
    assert!(plan_on_register(&a, &[&b]).await.is_some());
    assert_eq!(covered(&server, [&a, &b]).await, [true, true]);
}

#[tokio::test]
async fn device_unregistered_for_inactivity_is_covered_again_when_it_comes_back() {
    let server = TestServer::start_with(|c| c.limits.device_inactive_days = 10).await;
    let (a, b) = pair(&server).await;
    cover(&server, &a).await;
    server.clock.advance_ms(11 * DAY_MS);
    // b is still in use, a is not.
    register(&b, &[a.device_id()], None).await;
    let stats = run_cleanup(&server.server.state).await.unwrap();
    assert_eq!(stats.inactive_devices, 1);
    register(&b, &[a.device_id()], None).await;
    assert!(plan_on_register(&a, &[&b]).await.is_some());
    assert_eq!(covered(&server, [&a, &b]).await, [true, true]);
}

// ----------------------------------------------------------- ends, extending

#[tokio::test]
async fn ended_plan_covers_nobody_and_takes_nobody_in() {
    let server = TestServer::start_with(|c| c.plan.relay_rx_bytes_per_second = 1000).await;
    let (a, b) = pair(&server).await;
    let until = cover(&server, &a).await;

    server.clock.set_ms(until - 1);
    assert_eq!(covered(&server, [&a, &b]).await, [true, true]);
    server.clock.set_ms(until);
    assert_eq!(covered(&server, [&a, &b]).await, [false, false]);
    assert_eq!(plan_on_register(&a, &[&b]).await, None);
    assert_eq!(
        relay_check(&server, a.device_id()).await,
        (200, "true".into(), None, None)
    );
    let c = server.new_client();
    group(&[&a, &b, &c]).await;
    let plans = server.server.state.db.list_plans().await.unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].members.len(), 2, "c did not join");
}

#[tokio::test]
async fn second_code_adds_to_a_running_plan_and_restarts_an_ended_one() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    let start = server.now_ms();
    let first = cover(&server, &a).await;
    assert_eq!(first, start + 30 * DAY_MS);
    // From another device of the group, and before the end.
    let second = cover(&server, &b).await;
    assert_eq!(second, first + 30 * DAY_MS);

    let c = server.new_client();
    server.clock.set_ms(second + 5 * DAY_MS);
    group(&[&a, &b, &c]).await;
    let third = cover(&server, &a).await;
    assert_eq!(third, second + 35 * DAY_MS, "counted from now");
    assert_eq!(covered(&server, [&a, &b, &c]).await, [true; 3]);
    assert_eq!(server.server.state.db.list_plans().await.unwrap().len(), 1);
}

// -------------------------------------------------------------------- codes

#[tokio::test]
async fn invalid_codes_change_nothing() {
    let server = TestServer::start_with(|c| c.rate_limit.redeem_per_minute = 0).await;
    let (a, _b) = pair(&server).await;
    let other = server.new_client();
    register(&other, &[], None).await;

    let deadline = server.now_ms() + DAY_MS;
    let used_up = code(&server, 30, 1, None).await;
    let late = code(&server, 30, 5, Some(deadline)).await;
    a.redeem_code(&used_up).await.unwrap();
    // One millisecond before the deadline is in time.
    server.clock.set_ms(deadline - 1);
    other.redeem_code(&late).await.unwrap();
    server.clock.set_ms(deadline);

    let before = plans_and_codes(&server).await;
    let too_long = "A".repeat(65);
    for (who, code, why) in [
        (&a, "ABCDE-FGH1J-KMNPQ", "unknown"),
        (&a, "", "empty"),
        (&a, " - ", "nothing left"),
        (&a, "ABCDE_FGHJK", "a character no code has"),
        (&a, too_long.as_str(), "too long"),
        (&other, &used_up, "used up"),
        (&a, &late, "past its redeem-by date"),
    ] {
        assert_eq!(
            error(who.redeem_code(code).await),
            ErrorCode::InvalidCode,
            "{why}"
        );
    }
    assert_eq!(before, plans_and_codes(&server).await);
}

#[tokio::test]
async fn code_used_again_for_its_running_plan_answers_the_same_and_adds_nothing() {
    let server = TestServer::start_with(|c| c.rate_limit.redeem_per_minute = 0).await;
    let (a, b) = pair(&server).await;
    let deadline = server.now_ms() + DAY_MS;
    let once = code(&server, 30, 1, None).await;
    let many = code(&server, 30, 5, Some(deadline)).await;
    a.redeem_code(&once).await.unwrap();
    let plan = a.redeem_code(&many).await.unwrap().plan;
    let before = plans_and_codes(&server).await;
    // Past the redeem-by date and used up, and from either device.
    server.clock.set_ms(deadline);
    for (who, code) in [(&a, &once), (&a, &many), (&b, &once), (&b, &many)] {
        assert_eq!(who.redeem_code(code).await.unwrap().plan, plan);
    }
    assert_eq!(before, plans_and_codes(&server).await);

    // Once that plan has ended the code does not start it again.
    server.clock.set_ms(plan.expires_at_ms);
    for code in [&once, &many] {
        assert_eq!(error(a.redeem_code(code).await), ErrorCode::InvalidCode);
    }
    assert_eq!(before, plans_and_codes(&server).await);
}

#[tokio::test]
async fn code_with_two_uses_serves_two_groups_and_no_third() {
    let server = TestServer::start().await;
    let (a, a2) = pair(&server).await;
    let (b, b2) = pair(&server).await;
    let third = server.new_client();
    register(&third, &[], None).await;
    let shared = code(&server, 30, 2, None).await;
    a.redeem_code(&shared).await.unwrap();
    b.redeem_code(&shared).await.unwrap();
    assert_eq!(
        error(third.redeem_code(&shared).await),
        ErrorCode::InvalidCode
    );
    assert_eq!(
        covered(&server, [&a, &a2, &b, &b2, &third]).await,
        [true, true, true, true, false]
    );
    let db = &server.server.state.db;
    assert_eq!(db.list_plans().await.unwrap().len(), 2, "separate plans");
    let codes = db.list_codes().await.unwrap();
    assert_eq!((codes[0].uses, codes[0].max_uses), (2, 2));
}

#[tokio::test]
async fn code_is_accepted_the_way_people_type_it() {
    let server = TestServer::start().await;
    let a = server.new_client();
    register(&a, &[], None).await;
    let batch = NewCodes {
        codes: vec!["10ABC10DEF10GHJ".into()],
        days: 30,
        max_uses: 1,
        redeem_by_ms: None,
        note: None,
    };
    let db = &server.server.state.db;
    db.create_codes(batch, server.now_ms()).await.unwrap();
    a.redeem_code(" ioabc-LOdef loGHJ\n").await.unwrap();
}

#[tokio::test]
async fn unregistered_caller_cannot_redeem_and_the_code_stays_usable() {
    let server = TestServer::start().await;
    let a = server.new_client();
    let good = code(&server, 30, 1, None).await;
    assert_eq!(error(a.redeem_code(&good).await), ErrorCode::NotFound);
    register(&a, &[], None).await;
    a.redeem_code(&good).await.unwrap();
}

#[tokio::test]
async fn redeem_needs_a_signature_and_a_json_body() {
    let server = TestServer::start().await;
    let raw = server.raw();
    raw.send("POST", "/v1/plan/redeem", &[], b"{}".to_vec())
        .await
        .assert_error(401, "unauthorized");
    for body in ["", "{}", r#"{"code":5}"#] {
        raw.send_signed_now(
            &DeviceKey::generate(),
            "POST",
            "/v1/plan/redeem",
            body.into(),
        )
        .await
        .assert_error(400, "bad_request");
    }
}

#[tokio::test]
async fn attempts_to_redeem_are_limited_per_device() {
    let server = TestServer::start().await;
    let key = DeviceKey::generate();
    let (a, b) = (server.client_for(key.clone()), server.new_client());
    register(&a, &[], None).await;
    register(&b, &[], None).await;
    let good = code(&server, 30, 1, None).await;
    for _ in 0..5 {
        assert_eq!(error(a.redeem_code("WRONG").await), ErrorCode::InvalidCode);
    }
    // Then not even a good code, and the answer says how long to wait.
    let response = server
        .raw()
        .send_signed_now(
            &key,
            "POST",
            "/v1/plan/redeem",
            format!(r#"{{"code":"{good}"}}"#).into_bytes(),
        )
        .await;
    response.assert_error(429, "rate_limited");
    let wait: u64 = response.headers["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
    // Other devices and other requests are not affected.
    assert_eq!(error(b.redeem_code("WRONG").await), ErrorCode::InvalidCode);
    a.fetch_mailbox(None).await.unwrap();
    server.clock.advance_ms(wait * 1000);
    a.redeem_code(&good).await.unwrap();
}

#[test]
fn normalized_codes_ignore_case_separators_and_lookalikes() {
    let same = Some("10ABC".to_string());
    for typed in [
        "10ABC",
        "10abc",
        "io-abc",
        "LO ABC",
        "\t1o-A-b-C\r\n",
        "10\u{2013}A\u{a0}B\u{2010}\u{2015}C\u{3000}",
    ] {
        assert_eq!(normalize_code(typed), same, "{typed:?}");
    }
    for bad in ["", "--", "ABC_D", "AB.C", "ÄBC", "ＡＢＣ", "A\u{2212}B"] {
        assert_eq!(normalize_code(bad), None, "{bad:?}");
    }
    assert_eq!(normalize_code(&"A".repeat(64)), Some("A".repeat(64)));
    assert_eq!(normalize_code(&"A".repeat(65)), None);
}

#[test]
fn generated_codes_are_random_and_survive_formatting_and_typing() {
    let mut seen = std::collections::HashSet::new();
    let mut characters = std::collections::HashSet::new();
    for _ in 0..500 {
        let code = generate_code().unwrap();
        assert_eq!(code.len(), 15);
        characters.extend(code.chars());
        let shown = format_code(&code);
        assert_eq!(shown.len(), 17);
        assert_eq!(shown.split('-').count(), 3);
        assert_eq!(normalize_code(&shown), Some(code.clone()));
        assert_eq!(normalize_code(&shown.to_lowercase()), Some(code.clone()));
        assert!(seen.insert(code), "a repeated code");
    }
    // All 32 characters appear, and none that people confuse.
    let mut characters: Vec<char> = characters.into_iter().collect();
    characters.sort();
    assert_eq!(
        characters.iter().collect::<String>(),
        "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
    );
    assert_eq!(format_code("ABCDEFG"), "ABCDE-FG");
}

// ----------------------------------------- what devices and the relay learn

#[tokio::test]
async fn registration_answer_names_the_plan_and_the_file_cap_only_when_there_is_one() {
    for cap in [0, 5_000_000_000u64] {
        let server = TestServer::start_with(|c| c.plan.relay_file_cap_bytes = cap).await;
        let key = DeviceKey::generate();
        let a = server.client_for(key.clone());
        let body = || br#"{"platform":"cli","push":null,"allow":[]}"#.to_vec();
        let raw = server.raw();
        let answer = raw
            .send_signed_now(&key, "PUT", "/v1/device", body())
            .await
            .json();
        assert!(answer.get("plan").is_none(), "{answer}");

        let until = cover(&server, &a).await;
        let answer = raw
            .send_signed_now(&key, "PUT", "/v1/device", body())
            .await
            .json();
        let mut expected = serde_json::json!({ "expires_at_ms": until });
        if cap > 0 {
            expected["relay_file_cap_bytes"] = cap.into();
        }
        assert_eq!(answer["plan"], expected);
    }
}

#[tokio::test]
async fn mailbox_answer_says_when_the_plan_ends() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    let hint = async |c: &Client| c.fetch_mailbox(None).await.unwrap().plan_expires_at_ms;
    assert_eq!(hint(&b).await, Some(0));
    let until = cover(&server, &a).await;
    assert_eq!(hint(&b).await, Some(until));
    server.clock.set_ms(until);
    assert_eq!(hint(&b).await, Some(0));
}

#[test]
fn plan_rate_the_relay_cannot_apply_is_refused() {
    let mut config = Config::default();
    for (rate, valid) in [(0, true), (1, false), (9, false), (10, true)] {
        config.plan.relay_rx_bytes_per_second = rate;
        assert_eq!(config.validate().is_ok(), valid, "{rate}");
    }
}

#[tokio::test]
async fn relay_gets_a_rate_for_covered_devices_only() {
    let server = TestServer::start_with(|c| {
        c.plan.relay_rx_bytes_per_second = 1_048_576;
        c.plan.relay_rx_burst_bytes = 2_097_152;
    })
    .await;
    let (a, b) = pair(&server).await;
    let plain = server.new_client();
    register(&plain, &[], None).await;
    cover(&server, &a).await;

    let fast = (
        200,
        "true".to_string(),
        Some("1048576".to_string()),
        Some("2097152".to_string()),
    );
    assert_eq!(relay_check(&server, a.device_id()).await, fast);
    assert_eq!(relay_check(&server, b.device_id()).await, fast);
    assert_eq!(
        relay_check(&server, plain.device_id()).await,
        (200, "true".into(), None, None)
    );
    // Covered but not registered: refused, without a rate.
    b.delete_device().await.unwrap();
    assert_eq!(
        relay_check(&server, b.device_id()).await,
        (200, "false".into(), None, None)
    );
}

#[tokio::test]
async fn relay_headers_are_left_out_when_not_configured() {
    for (rate, burst, headers) in [(0, 500, (None, None)), (1000, 0, (Some("1000"), None))] {
        let server = TestServer::start_with(|c| {
            c.plan.relay_rx_bytes_per_second = rate;
            c.plan.relay_rx_burst_bytes = burst;
        })
        .await;
        let a = server.new_client();
        register(&a, &[], None).await;
        cover(&server, &a).await;
        assert_eq!(
            relay_check(&server, a.device_id()).await,
            (
                200,
                "true".into(),
                headers.0.map(str::to_string),
                headers.1.map(str::to_string)
            )
        );
    }
}

// ----------------------------------------------------- operator, old files

#[tokio::test]
async fn granted_plan_covers_the_group_and_revoking_ends_it_for_all() {
    let server = TestServer::start().await;
    let db = &server.server.state.db;
    let (a, b) = pair(&server).await;
    let now = server.now_ms();
    let first = db
        .grant_plan(a.device_id(), 10, Some("a friend".into()), now)
        .await
        .unwrap();
    assert_eq!(first, now + 10 * DAY_MS);
    // Granting to another device of the group adds to the same plan.
    let second = db.grant_plan(b.device_id(), 5, None, now).await.unwrap();
    assert_eq!(second, now + 15 * DAY_MS);
    let plans = db.list_plans().await.unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].source, "grant");
    assert_eq!(plans[0].note.as_deref(), Some("a friend"));
    assert_eq!(plans[0].members.len(), 2);

    assert!(db.revoke_plan(b.device_id()).await.unwrap());
    assert_eq!(covered(&server, [&a, &b]).await, [false, false]);
    assert_eq!(plan_on_register(&a, &[&b]).await, None);
    assert!(!db.revoke_plan(a.device_id()).await.unwrap());
}

#[tokio::test]
async fn plan_granted_before_the_device_registers_waits_for_it() {
    let server = TestServer::start().await;
    let db = &server.server.state.db;
    let a = server.new_client();
    db.grant_plan(a.device_id(), 10, None, server.now_ms())
        .await
        .unwrap();
    let plans = db.list_plans().await.unwrap();
    assert_eq!(plans[0].members[0].platform, None);
    assert!(plan_on_register(&a, &[]).await.is_some());
}

#[tokio::test]
async fn creating_an_existing_code_creates_none_of_the_batch() {
    let server = TestServer::start().await;
    let db = &server.server.state.db;
    let batch = |codes: &[&str]| NewCodes {
        codes: codes.iter().map(|c| c.to_string()).collect(),
        days: 1,
        max_uses: 1,
        redeem_by_ms: None,
        note: None,
    };
    db.create_codes(batch(&["AAA"]), 0).await.unwrap();
    assert!(db.create_codes(batch(&["BBB", "AAA"]), 0).await.is_err());
    assert_eq!(db.list_codes().await.unwrap().len(), 1);
}

#[tokio::test]
async fn plans_survive_a_server_restart() {
    let server = TestServer::start().await;
    let key = DeviceKey::generate();
    let a = server.client_for(key.clone());
    register(&a, &[], None).await;
    let until = cover(&server, &a).await;
    let TestServer {
        server: running,
        dir,
        ..
    } = server;
    let config = running.state.config.clone();
    running.shutdown().await;
    let server = TestServer::start_in(dir, config).await;
    let plan = plan_on_register(&server.client_for(key), &[]).await;
    assert_eq!(plan.unwrap().expires_at_ms, until);
}

/// The tables as they were before plans existed.
const OLD_SCHEMA: &str = r#"
CREATE TABLE devices (
    id BLOB PRIMARY KEY, platform TEXT NOT NULL, push_provider TEXT, push_token TEXT,
    created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL, last_seen_ms INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE allow (
    device BLOB NOT NULL, sender BLOB NOT NULL, PRIMARY KEY (device, sender)
) WITHOUT ROWID;
CREATE TABLE mailbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT, recipient BLOB NOT NULL, sender BLOB NOT NULL,
    received_at_ms INTEGER NOT NULL, payload BLOB NOT NULL
);
CREATE TABLE nonces (
    device BLOB NOT NULL, nonce BLOB NOT NULL, expires_at_ms INTEGER NOT NULL,
    PRIMARY KEY (device, nonce)
) WITHOUT ROWID;
PRAGMA user_version = 1;
"#;

#[tokio::test]
async fn database_from_before_plans_opens_keeps_its_data_and_its_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.sqlite");
    let (a, b) = (
        DeviceKey::generate().device_id(),
        DeviceKey::generate().device_id(),
    );
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(OLD_SCHEMA).unwrap();
        for (device, other) in [(a, b), (b, a)] {
            conn.execute(
                "INSERT INTO devices VALUES (?1, 'cli', NULL, NULL, 1, 1, 1)",
                [device.as_bytes().as_slice()],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO allow VALUES (?1, ?2)",
                [device.as_bytes().as_slice(), other.as_bytes().as_slice()],
            )
            .unwrap();
        }
    }
    {
        let db = Db::open(&path).unwrap();
        assert_eq!(db.counts().await.unwrap().0, 2);
        // The lists that were already there make the group.
        let until = db.grant_plan(a, 1, None, 1000).await.unwrap();
        assert_eq!(db.plan_expiry(b, 1000).await.unwrap(), Some(until));
    }
    let conn = rusqlite::Connection::open(&path).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1, "an older server still opens the file");
}
