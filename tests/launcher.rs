use horizon_neoforge_compat::{
    codec::Id,
    launcher::{
        classify_disconnect, parse_cli_profile_path, ConnectionIntent, DisconnectClass,
        DisconnectOutcome, LaunchProfile, LauncherRuntime, ReconnectPolicy, RuntimeState,
        ServerTarget, TransferPolicy, DEFAULT_MINECRAFT_PORT, DEFAULT_RECONNECT_ATTEMPTS,
        MAX_ADAPTERS, MAX_COOKIES, MAX_COOKIE_BYTES, MAX_PROFILE_LINES, MAX_PROFILE_TEXT_BYTES,
        MAX_RECONNECT_ATTEMPTS, MAX_TRANSFER_HOPS, MAX_TRANSFER_TARGETS,
    },
    task_order::{ConfigurationTaskBundle, TaskGraphPolicy, TaskOrderDeadlines},
    Error,
};
use std::collections::BTreeSet;

fn id(s: &str) -> Id {
    Id::parse(s).unwrap()
}

fn target(s: &str) -> ServerTarget {
    ServerTarget::parse(s).unwrap()
}

fn digest(byte: u8) -> [u8; 32] {
    [byte; 32]
}

fn base_profile() -> LaunchProfile {
    LaunchProfile::new("1.21.1", 767, "21.1.248", digest(0x5a), vec![]).unwrap()
}

fn empty_bundle(_epoch: u64) -> horizon_neoforge_compat::Result<ConfigurationTaskBundle> {
    Ok(ConfigurationTaskBundle::new())
}

#[test]
fn exact_baseline_only_rejects_other_versions() {
    assert!(LaunchProfile::new("1.21.1", 767, "21.1.249", digest(1), vec![]).is_err());
    assert!(LaunchProfile::new("1.21.2", 767, "21.1.248", digest(1), vec![]).is_err());
    assert!(LaunchProfile::new("1.21.1", 768, "21.1.248", digest(1), vec![]).is_err());
    assert!(matches!(
        LaunchProfile::new("1.21.1", 767, "21.1.248", [0; 32], vec![]).unwrap_err(),
        Error::Invalid(_)
    ));
}

#[test]
fn defaults_keep_transfer_refused_and_split_opted_out() {
    let profile = base_profile();
    assert_eq!(profile.transfer_policy(), &TransferPolicy::Refuse);
    assert!(!profile.split_opt_in());
    assert_eq!(
        profile.reconnect_policy().max_attempts,
        DEFAULT_RECONNECT_ATTEMPTS
    );
    assert_eq!(profile.deadlines(), TaskOrderDeadlines::default());
    assert!(profile.validate().is_ok());
}

#[test]
fn debug_and_summary_redact_full_fingerprint() {
    let profile = LaunchProfile::new(
        "1.21.1",
        767,
        "21.1.248",
        digest(0xab),
        vec![id("demo:chan")],
    )
    .unwrap();
    let full_hex = profile.pack_sha256_hex();
    let dbg = format!("{profile:?}");
    let sum = profile.summary();
    assert!(dbg.contains(&full_hex[..16]));
    assert!(!dbg.contains(&full_hex));
    assert!(sum.contains(&full_hex[..16]));
    assert!(!sum.contains(&full_hex));
    assert!(sum.contains("adapters=1"));
}

#[test]
fn adapter_limits_duplicates_and_reserved_namespaces_fail_closed() {
    for reserved in [
        "minecraft:brand",
        "neoforge:split",
        "c:version",
        "horizon:payloads",
    ] {
        assert!(
            LaunchProfile::new("1.21.1", 767, "21.1.248", digest(1), vec![id(reserved)]).is_err()
        );
    }
    assert!(matches!(
        LaunchProfile::new(
            "1.21.1",
            767,
            "21.1.248",
            digest(1),
            vec![id("demo:a"), id("demo:a")],
        )
        .unwrap_err(),
        Error::Duplicate(_)
    ));
    let exact: Vec<Id> = (0..MAX_ADAPTERS)
        .map(|i| id(&format!("demo:c{i}")))
        .collect();
    assert!(LaunchProfile::new("1.21.1", 767, "21.1.248", digest(1), exact).is_ok());
    let over: Vec<Id> = (0..=MAX_ADAPTERS)
        .map(|i| id(&format!("demo:c{i}")))
        .collect();
    assert!(matches!(
        LaunchProfile::new("1.21.1", 767, "21.1.248", digest(1), over).unwrap_err(),
        Error::Limit(_)
    ));
}

#[test]
fn server_target_parses_ipv4_domain_and_ipv6() {
    let t = ServerTarget::parse("Play.Example.COM").unwrap();
    assert_eq!(t.host(), "play.example.com");
    assert_eq!(t.port(), DEFAULT_MINECRAFT_PORT);
    assert_eq!(t.to_address(), "play.example.com:25565");

    let v4 = ServerTarget::parse("127.0.0.1:25570").unwrap();
    assert_eq!(v4.host(), "127.0.0.1");
    assert_eq!(v4.port(), 25570);
    assert_eq!(v4.to_address(), "127.0.0.1:25570");

    let v6 = ServerTarget::parse("[2001:DB8::1]:25580").unwrap();
    assert_eq!(v6.host(), "2001:db8::1");
    assert_eq!(v6.port(), 25580);
    assert_eq!(v6.to_address(), "[2001:db8::1]:25580");

    let v6_default = ServerTarget::parse("[::1]").unwrap();
    assert_eq!(v6_default.host(), "::1");
    assert_eq!(v6_default.port(), DEFAULT_MINECRAFT_PORT);
    assert_eq!(v6_default.to_address(), "[::1]:25565");

    let from_wire = ServerTarget::from_wire("[::1]", 25566).unwrap();
    assert_eq!(from_wire.host(), "::1");
    assert_eq!(from_wire.port(), 25566);
}

#[test]
fn server_target_rejects_malformed_and_forbidden_inputs() {
    for bad in [
        "",
        " ",
        "host:0",
        "host:65536",
        "host:abc",
        "host:",
        ":25565",
        "::1",
        "[::1",
        "::1]",
        "[example.com]:25565",
        "friend:ABCD-1234",
        "user@example.com:25565",
        "example.com/path",
        "example.com?x=1",
        "example.com#frag",
        "bad host:25565",
        "bad\nhost:25565",
        "[::1]extra",
        "example.com[1]:25565",
    ] {
        assert!(
            ServerTarget::parse(bad).is_err(),
            "expected error for {bad:?}"
        );
    }
    assert!(ServerTarget::new("example.com", 0).is_err());
    assert!(ServerTarget::from_wire("example.com", -1).is_err());
    assert!(ServerTarget::from_wire("example.com", 70_000).is_err());
    let too_long = "a".repeat(256);
    assert!(ServerTarget::new(&too_long, 25565).is_err());
}

#[test]
fn transfer_policy_bounds_and_validation() {
    assert!(TransferPolicy::retain_exact_profile(vec![], 1).is_err());
    assert!(TransferPolicy::retain_exact_profile(vec![target("a.example:25565")], 0).is_err());
    assert!(TransferPolicy::retain_exact_profile(
        vec![target("a.example:25565")],
        MAX_TRANSFER_HOPS + 1
    )
    .is_err());
    assert!(matches!(
        TransferPolicy::retain_exact_profile(
            vec![target("a.example:25565"), target("A.EXAMPLE:25565")],
            1,
        )
        .unwrap_err(),
        Error::Duplicate(_)
    ));

    let too_many: Vec<ServerTarget> = (0..=MAX_TRANSFER_TARGETS)
        .map(|i| target(&format!("h{i}.example:25565")))
        .collect();
    assert!(matches!(
        TransferPolicy::retain_exact_profile(too_many, 2).unwrap_err(),
        Error::Limit(_)
    ));

    let policy = TransferPolicy::retain_exact_profile(vec![target("b.example:25566")], 2).unwrap();
    assert_eq!(policy.allows(&target("b.example:25566"), 0).unwrap(), 1);
    assert_eq!(policy.allows(&target("b.example:25566"), 1).unwrap(), 2);
    assert!(matches!(
        policy.allows(&target("b.example:25566"), 2).unwrap_err(),
        Error::Limit(_)
    ));
    assert!(matches!(
        policy.allows(&target("c.example:25566"), 0).unwrap_err(),
        Error::Invalid(_)
    ));
    assert!(matches!(
        TransferPolicy::Refuse
            .allows(&target("b.example:25566"), 0)
            .unwrap_err(),
        Error::State(_)
    ));
}

#[test]
fn reconnect_policy_and_deadlines_validate() {
    assert!(ReconnectPolicy::new(0).is_ok());
    assert!(ReconnectPolicy::new(MAX_RECONNECT_ATTEMPTS).is_ok());
    assert!(ReconnectPolicy::new(MAX_RECONNECT_ATTEMPTS + 1).is_err());
    assert!(base_profile()
        .with_deadlines(TaskOrderDeadlines {
            epoch_lifetime_ms: 0,
            task_timeout_ms: 100,
        })
        .is_err());
}

#[test]
fn kv_round_trip_preserves_every_field() {
    let policy = TransferPolicy::retain_exact_profile(
        vec![target("node1.example:25566"), target("[::1]:25567")],
        3,
    )
    .unwrap();
    let original = LaunchProfile::new(
        "1.21.1",
        767,
        "21.1.248",
        digest(0x3c),
        vec![id("demo:alpha"), id("demo:beta")],
    )
    .unwrap()
    .with_transfer_policy(policy)
    .unwrap()
    .with_reconnect_policy(ReconnectPolicy::new(4).unwrap())
    .unwrap()
    .with_deadlines(TaskOrderDeadlines {
        epoch_lifetime_ms: 60_000,
        task_timeout_ms: 10_000,
    })
    .unwrap()
    .with_split_opt_in(true);

    let kv = original.to_kv();
    let parsed = LaunchProfile::parse_kv(&kv).unwrap();
    assert_eq!(parsed, original);
    assert_eq!(parsed.to_kv(), kv);
}

#[test]
fn kv_rejects_unknown_keys_duplicates_oversized_and_inconsistent_fields() {
    let hex = "11".repeat(32);
    let good = format!("minecraft=1.21.1\nprotocol=767\nneoforge=21.1.248\npack_sha256={hex}\n");
    assert!(LaunchProfile::parse_kv(&good).is_ok());

    for bad in [
        format!("{good}test_profile=true\n"),
        format!("{good}skip_finish_refusal=true\n"),
        format!("{good}allow_vanilla_fallback=true\n"),
        format!("{good}unknown_key=1\n"),
        format!("{good}minecraft=1.21.1\n"),
        format!("{good}pack_sha256=1234\n"),
        format!("{good}pack_sha256={}\n", "zz".repeat(32)),
        format!("{good}transfer_policy=retain\ntransfer_max_hops=1\n"),
        format!("{good}transfer_policy=retain\ntransfer_target=a.example:25565\n"),
        format!("{good}transfer_policy=refuse\ntransfer_target=a.example:25565\n"),
        format!("{good}transfer_policy=refuse\ntransfer_max_hops=1\n"),
        format!("{good}transfer_policy=maybe\n"),
        format!("{good}split_opt_in=yes\n"),
        format!("{good}reconnect_max_attempts=99\n"),
        format!("{good}badline\n"),
        format!("{good}adapter=\n"),
        format!("{good}\x01minecraft=1.21.1\n"),
        "minecraft=1.21.1\nprotocol=767\nneoforge=21.1.248\n".to_owned(),
    ] {
        assert!(LaunchProfile::parse_kv(&bad).is_err(), "accepted: {bad:?}");
    }

    let huge = "a".repeat(MAX_PROFILE_TEXT_BYTES + 1);
    assert!(matches!(
        LaunchProfile::parse_kv(&huge).unwrap_err(),
        Error::Limit(_)
    ));

    let many_lines = "\n".repeat(MAX_PROFILE_LINES + 1);
    assert!(matches!(
        LaunchProfile::parse_kv(&many_lines).unwrap_err(),
        Error::Limit(_)
    ));
}

#[test]
fn cli_profile_parser_rejects_bypass_and_malformed_flags() {
    let args = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse_cli_profile_path(&args(&["--server", "a:1"])).unwrap(),
        None
    );
    assert_eq!(
        parse_cli_profile_path(&args(&["--neoforge-profile", "nf.profile"])).unwrap(),
        Some("nf.profile".into())
    );
    assert!(parse_cli_profile_path(&args(&["--neoforge-profile"])).is_err());
    assert!(parse_cli_profile_path(&args(&["--neoforge-profile", "--help"])).is_err());
    assert!(parse_cli_profile_path(&args(&[
        "--neoforge-profile",
        "a.profile",
        "--neoforge-profile",
        "b.profile"
    ]))
    .is_err());
    for forbidden in [
        "--test-profile",
        "--skip-finish-refusal",
        "--allow-vanilla-fallback",
    ] {
        assert!(parse_cli_profile_path(&args(&[forbidden])).is_err());
    }
}

#[test]
fn disconnect_classification_fails_closed_on_neoforge_and_policy_errors() {
    for reason in [
        "configuration/finish: modded_play_boundary_not_implemented",
        "configuration/transfer: explicit NeoForge profile must be reselected",
        "play/transfer: unattested_transfer_target",
        "play/split: incomplete_split_at_transfer",
        "play/policy: budget exceeded",
        "play/order: stale fence",
        "play/plug: plug_payload_refused",
        "play/batch: allocation failed",
        "play/admission: closed",
        "play/encode: overflow",
        "connection/login: login lifetime exceeded",
        "connection/policy: epoch limit",
        "connection/transfer: transfer_hop_limit",
        "connection/profile: friend invites are not supported",
        "launcher/transfer: refused profile-less transfer event",
        "unsupported_baseline",
        "inventory_mismatch",
        "compatibility_tasks_or_content_incomplete",
        "Kicked by an operator",
        "You are banned",
        "Not on whitelist",
    ] {
        assert_eq!(
            classify_disconnect(reason, None, false),
            DisconnectClass::NonRetryablePolicyOrProtocol,
            "reason={reason}"
        );
        assert_eq!(
            classify_disconnect(reason, None, true),
            DisconnectClass::NonRetryablePolicyOrProtocol,
            "reason={reason}"
        );
    }

    assert_eq!(
        classify_disconnect("Transferring", Some("disconnect.transfer"), true),
        DisconnectClass::NonRetryablePolicyOrProtocol
    );
    for key in [
        "neoforge.network.negotiation.failure.mod",
        "neoforge.network.adhoc_channels.too_many",
        "neoforge.network.packet_splitter.invalid_packet",
        "neoforge.network.registries.sync.missing",
        "neoforge.network.data_maps.missing",
        "neoforge.network.extensible_enums.mismatch",
        "neoforge.network.feature_flags.mismatch",
    ] {
        for from_server in [false, true] {
            assert_eq!(
                classify_disconnect("Timed out", Some(key), from_server),
                DisconnectClass::NonRetryablePolicyOrProtocol,
                "key={key} from_server={from_server}"
            );
        }
    }
    for from_server in [false, true] {
        assert_eq!(
            classify_disconnect("Unsupported common network version: 2", None, from_server),
            DisconnectClass::NonRetryablePolicyOrProtocol,
            "unsupported common network version from_server={from_server}"
        );
    }
    assert_eq!(
        classify_disconnect("Connection reset by peer", None, false),
        DisconnectClass::RetryableTransport
    );
    assert_eq!(
        classify_disconnect("Server closed", None, true),
        DisconnectClass::RetryableTransport
    );
    assert_eq!(
        classify_disconnect(
            "opaque",
            Some("multiplayer.disconnect.server_shutdown"),
            true
        ),
        DisconnectClass::RetryableTransport
    );
    assert_eq!(
        classify_disconnect("unknown server message", None, true),
        DisconnectClass::NonRetryablePolicyOrProtocol
    );
}

#[test]
fn runtime_full_lifecycle_reconfig_transfer_cookies_and_reconnect() {
    let profile = base_profile()
        .with_transfer_policy(
            TransferPolicy::retain_exact_profile(
                vec![target("hub.example:25566"), target("arena.example:25567")],
                2,
            )
            .unwrap(),
        )
        .unwrap()
        .with_reconnect_policy(ReconnectPolicy::new(2).unwrap())
        .unwrap();

    let mut rt = LauncherRuntime::new(profile.clone(), target("origin.example:25565")).unwrap();
    assert_eq!(rt.state(), RuntimeState::Idle);

    let initial = rt
        .begin_initial_connection(empty_bundle, TaskGraphPolicy::default(), 0)
        .unwrap();
    assert_eq!(initial.connection_id, 1);
    assert_eq!(initial.epoch, 1);
    assert_eq!(initial.intent, ConnectionIntent::Login);
    assert_eq!(initial.target, target("origin.example:25565"));
    assert_eq!(initial.profile, profile);
    assert!(initial.cookies.is_empty());

    // Production finish refusal remains intact on the live runner.
    assert!(rt
        .active_runner_mut()
        .unwrap()
        .finish_configuration(10)
        .is_err());

    // Reconfiguration keeps connection_id, target, cookies, and profile with a fresh epoch.
    rt.store_cookie(id("proxy:session"), vec![1, 2, 3, 4])
        .unwrap();
    let reconf = rt
        .on_reconfiguration(empty_bundle, TaskGraphPolicy::default(), 100)
        .unwrap();
    assert_eq!(reconf.connection_id, 1);
    assert_eq!(reconf.epoch, 2);
    assert_eq!(reconf.intent, ConnectionIntent::Login);
    assert_eq!(reconf.profile, profile);
    assert_eq!(
        reconf.cookies.get(&id("proxy:session")).unwrap(),
        &vec![1, 2, 3, 4]
    );
    assert_eq!(rt.closed_epochs(), 1);
    assert!(rt
        .active_runner_mut()
        .unwrap()
        .finish_configuration(110)
        .is_err());

    // Attested transfer #1 carries cookies and exact profile into hop 1.
    let d1 = rt.on_transfer("HUB.EXAMPLE", 25566).unwrap();
    assert_eq!(d1.target, target("hub.example:25566"));
    assert_eq!(d1.next_hop, 1);
    assert_eq!(d1.cookie_count, 1);
    assert_eq!(rt.state(), RuntimeState::AwaitingTransfer);
    assert!(rt.active_runner().is_none());

    let t1 = rt
        .begin_transferred_connection(empty_bundle, TaskGraphPolicy::default(), 200)
        .unwrap();
    assert_eq!(t1.connection_id, 2);
    assert_eq!(t1.epoch, 3);
    assert_eq!(t1.intent, ConnectionIntent::Transfer { hop: 1 });
    assert_eq!(t1.target, target("hub.example:25566"));
    assert_eq!(t1.profile, profile);
    assert_eq!(
        t1.cookies.get(&id("proxy:session")).unwrap(),
        &vec![1, 2, 3, 4]
    );
    assert_eq!(rt.transfer_hops(), 1);

    // Chained transfer #2 reaches max_hops = 2.
    let d2 = rt.on_transfer("arena.example", 25567).unwrap();
    assert_eq!(d2.next_hop, 2);
    let t2 = rt
        .begin_transferred_connection(empty_bundle, TaskGraphPolicy::default(), 300)
        .unwrap();
    assert_eq!(t2.connection_id, 3);
    assert_eq!(t2.epoch, 4);
    assert_eq!(t2.intent, ConnectionIntent::Transfer { hop: 2 });
    assert_eq!(rt.transfer_hops(), 2);

    // Transient disconnect wipes cookies and hops, preserves profile & current target.
    let outcome = rt.on_disconnect("Connection reset by peer", None, false, false);
    let DisconnectOutcome::Reconnect(plan) = outcome else {
        panic!("expected retry plan");
    };
    assert_eq!(plan.target, target("arena.example:25567"));
    assert_eq!(plan.attempt, 1);
    assert_eq!(plan.max_attempts, 2);
    assert_eq!(plan.profile, profile);
    assert!(rt.cookies().is_empty());
    assert_eq!(rt.transfer_hops(), 0);
    assert!(rt.active_runner().is_none());

    let rc = rt
        .begin_reconnect(empty_bundle, TaskGraphPolicy::default(), 400)
        .unwrap();
    assert_eq!(rc.connection_id, 4);
    assert_eq!(rc.epoch, 5);
    assert_eq!(rc.intent, ConnectionIntent::Login);
    assert_eq!(rc.target, target("arena.example:25567"));
    assert_eq!(rc.profile, profile);
    assert!(rc.cookies.is_empty());
    assert!(rt
        .active_runner_mut()
        .unwrap()
        .finish_configuration(410)
        .is_err());

    // Marking stable resets consecutive attempt count.
    rt.mark_stable_connection();
    assert_eq!(rt.reconnect_attempts(), 0);

    // Exceeding reconnect attempts stops cleanly.
    assert!(matches!(
        rt.on_disconnect("Server closed", None, true, false),
        DisconnectOutcome::Reconnect(p) if p.attempt == 1
    ));
    rt.begin_reconnect(empty_bundle, TaskGraphPolicy::default(), 500)
        .unwrap();
    assert!(matches!(
        rt.on_disconnect("Server closed", None, true, false),
        DisconnectOutcome::Reconnect(p) if p.attempt == 2
    ));
    rt.begin_reconnect(empty_bundle, TaskGraphPolicy::default(), 600)
        .unwrap();
    assert_eq!(
        rt.on_disconnect("Server closed", None, true, false),
        DisconnectOutcome::Stopped {
            class: DisconnectClass::RetryableTransport
        }
    );
}

#[test]
fn runtime_refuses_hop_overflow_unattested_and_default_refuse_transfers() {
    // Default Refuse policy.
    let mut default_rt = LauncherRuntime::new(base_profile(), target("a.example:25565")).unwrap();
    default_rt
        .begin_initial_connection(empty_bundle, TaskGraphPolicy::default(), 0)
        .unwrap();
    default_rt.store_cookie(id("proxy:tok"), vec![9]).unwrap();
    assert!(matches!(
        default_rt.on_transfer("b.example", 25566).unwrap_err(),
        Error::State(_)
    ));
    assert!(default_rt.cookies().is_empty());
    assert!(default_rt.active_runner().is_none());
    assert_eq!(default_rt.state(), RuntimeState::Idle);

    // Hop limit overflow and unattested target.
    let profile = base_profile()
        .with_transfer_policy(
            TransferPolicy::retain_exact_profile(vec![target("b.example:25566")], 1).unwrap(),
        )
        .unwrap();
    let mut rt = LauncherRuntime::new(profile, target("a.example:25565")).unwrap();
    rt.begin_initial_connection(empty_bundle, TaskGraphPolicy::default(), 0)
        .unwrap();
    assert!(matches!(
        rt.on_transfer("evil.example", 25566).unwrap_err(),
        Error::Invalid(_)
    ));
    assert!(rt.active_runner().is_none());

    rt.begin_initial_connection(empty_bundle, TaskGraphPolicy::default(), 10)
        .unwrap();
    rt.store_cookie(id("proxy:tok"), vec![7]).unwrap();
    rt.on_transfer("b.example", 25566).unwrap();
    rt.begin_transferred_connection(empty_bundle, TaskGraphPolicy::default(), 20)
        .unwrap();
    assert!(matches!(
        rt.on_transfer("b.example", 25566).unwrap_err(),
        Error::Limit(_)
    ));
    assert!(rt.cookies().is_empty());
    assert_eq!(rt.transfer_hops(), 0);
}

#[test]
fn runtime_non_retryable_and_close_poison_further_operations() {
    let mut rt = LauncherRuntime::new(base_profile(), target("a.example:25565")).unwrap();
    rt.begin_initial_connection(empty_bundle, TaskGraphPolicy::default(), 0)
        .unwrap();
    assert_eq!(
        rt.on_disconnect(
            "configuration/finish: modded_play_boundary_not_implemented",
            None,
            false,
            false,
        ),
        DisconnectOutcome::Stopped {
            class: DisconnectClass::NonRetryablePolicyOrProtocol
        }
    );

    // User-initiated disconnect never retries.
    rt.begin_initial_connection(empty_bundle, TaskGraphPolicy::default(), 10)
        .unwrap();
    assert_eq!(
        rt.on_disconnect("Connection reset", None, false, true),
        DisconnectOutcome::Stopped {
            class: DisconnectClass::NonRetryablePolicyOrProtocol
        }
    );

    // Deadline loosening beyond profile ceiling fails closed.
    let tight = base_profile()
        .with_deadlines(TaskOrderDeadlines {
            epoch_lifetime_ms: 5_000,
            task_timeout_ms: 2_000,
        })
        .unwrap();
    let mut tight_rt = LauncherRuntime::new(tight, target("a.example:25565")).unwrap();
    let loose = TaskGraphPolicy {
        deadlines: TaskOrderDeadlines {
            epoch_lifetime_ms: 10_000,
            task_timeout_ms: 2_000,
        },
        required_tasks: BTreeSet::new(),
    };
    assert!(tight_rt
        .begin_initial_connection(empty_bundle, loose, 0)
        .is_err());

    // Terminal close is idempotent and prevents further connections.
    tight_rt
        .begin_initial_connection(
            empty_bundle,
            TaskGraphPolicy::default().with_tight_deadlines(),
            0,
        )
        .unwrap();
    tight_rt.close();
    tight_rt.close();
    assert_eq!(tight_rt.state(), RuntimeState::Closed);
    assert!(tight_rt.active_runner().is_none());
    assert!(tight_rt
        .begin_initial_connection(
            empty_bundle,
            TaskGraphPolicy::default().with_tight_deadlines(),
            1
        )
        .is_err());
    assert!(tight_rt.on_transfer("a.example", 25565).is_err());
}

trait PolicyExt {
    fn with_tight_deadlines(self) -> Self;
}

impl PolicyExt for TaskGraphPolicy {
    fn with_tight_deadlines(mut self) -> Self {
        self.deadlines = TaskOrderDeadlines {
            epoch_lifetime_ms: 5_000,
            task_timeout_ms: 2_000,
        };
        self
    }
}

#[test]
fn runtime_enforces_cookie_bounds() {
    let mut rt = LauncherRuntime::new(base_profile(), target("a.example:25565")).unwrap();
    assert!(rt.store_cookie(id("proxy:early"), vec![1]).is_err());
    rt.begin_initial_connection(empty_bundle, TaskGraphPolicy::default(), 0)
        .unwrap();
    assert!(rt
        .store_cookie(id("proxy:big"), vec![0u8; MAX_COOKIE_BYTES + 1])
        .is_err());
    for i in 0..MAX_COOKIES {
        rt.store_cookie(id(&format!("proxy:k{i}")), vec![i as u8])
            .unwrap();
    }
    // Overwriting an existing key stays within MAX_COOKIES.
    rt.store_cookie(id("proxy:k0"), vec![42]).unwrap();
    assert!(matches!(
        rt.store_cookie(id("proxy:overflow"), vec![0]).unwrap_err(),
        Error::Limit(_)
    ));
}

#[test]
fn kv_round_trip_enforces_serialized_size_ceiling_near_limit() {
    let header = format!(
        "minecraft=1.21.1\nprotocol=767\nneoforge=21.1.248\npack_sha256={}\n",
        "11".repeat(32)
    );
    let defaults_tail = "transfer_policy=refuse\nreconnect_max_attempts=5\nepoch_lifetime_ms=30000\ntask_timeout_ms=15000\nsplit_opt_in=false\n";
    let budget = MAX_PROFILE_TEXT_BYTES - header.len() - defaults_tail.len();

    // Build valid adapter lines whose canonical to_kv() hits MAX_PROFILE_TEXT_BYTES exactly.
    let mut adapter_lines = String::new();
    let mut ids = Vec::new();
    let mut idx = 0usize;
    while adapter_lines.len() + 210 < budget {
        let ch = format!("demo:c{idx:03}_{}", "a".repeat(180));
        adapter_lines.push_str(&format!("adapter={ch}\n"));
        ids.push(id(&ch));
        idx += 1;
    }
    let remaining = budget - adapter_lines.len();
    // "adapter=demo:pad_" (17 bytes) + pad + "\n" (1 byte) = remaining
    assert!(remaining > 18 && remaining <= 250, "remaining={remaining}");
    let exact_pad = "p".repeat(remaining - 18);
    let exact_id = format!("demo:pad_{exact_pad}");
    adapter_lines.push_str(&format!("adapter={exact_id}\n"));
    ids.push(id(&exact_id));

    // Omitting optional keys keeps raw input below MAX_PROFILE_TEXT_BYTES, while
    // canonical to_kv() lands on the exact 65,536-byte boundary.
    let raw_exact = format!("{header}{adapter_lines}");
    assert!(raw_exact.len() < MAX_PROFILE_TEXT_BYTES);
    let parsed = LaunchProfile::parse_kv(&raw_exact).unwrap();
    let canonical = parsed.to_kv();
    assert_eq!(canonical.len(), MAX_PROFILE_TEXT_BYTES);
    assert_eq!(LaunchProfile::parse_kv(&canonical).unwrap(), parsed);

    // Growing by 1 byte still parses under raw limit when optional keys are omitted,
    // but canonical to_kv() would be 65,537 bytes and must fail closed.
    let mut ids_over = ids.clone();
    ids_over.pop();
    let over_id = format!("demo:pad_{exact_pad}x");
    ids_over.push(id(&over_id));
    let raw_over = raw_exact.replace(&exact_id, &over_id);
    assert!(raw_over.len() < MAX_PROFILE_TEXT_BYTES);
    assert!(matches!(
        LaunchProfile::parse_kv(&raw_over).unwrap_err(),
        Error::Limit(_)
    ));

    // Constructing the same oversized profile directly also fails closed.
    assert!(matches!(
        LaunchProfile::new("1.21.1", 767, "21.1.248", digest(0x11), ids_over).unwrap_err(),
        Error::Limit(_)
    ));
}
