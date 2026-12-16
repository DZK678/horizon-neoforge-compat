//! Independent offline tests for `neoforge:config_file` (`GOAL.md` step 14).
//! ModelConfigHost is a synthetic atomic config store for testing the host
//! enforcement contract, NOT a Horizon runtime host or production finish path.
use horizon_neoforge_compat::{
    codec::{Phase, MAX_BODY},
    config_files::{
        registration, validate_file_name, ConfigFileHost, ConfigFileLimits, ConfigFilePayload,
        ConfigFileState, ConfigFileTask, ConnectionLocality, NeoForgeServerConfig,
        NeoForgeServerConfigCapabilities, CHANNEL, MAX_CONFIG_FILES, MAX_FILE_NAME, MAX_TOML_KEY,
        NEOFORGE_SERVER_CONFIG, VERSION,
    },
    negotiation::Direction,
    Error, Result,
};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    panic::{catch_unwind, AssertUnwindSafe},
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedConfig {
    NeoForgeServer(NeoForgeServerConfig),
    CustomMod { enforced_flag: bool },
}

struct ModelConfigHost {
    known: BTreeSet<String>,
    shrunk_known: BTreeSet<String>,
    capabilities: NeoForgeServerConfigCapabilities,
    allow_custom_flag_true: bool,
    visible: BTreeMap<String, ParsedConfig>,
    visible_epoch: Option<u64>,
    cleared_epochs: Vec<u64>,
    validations: Cell<usize>,
    commits: usize,
    unavailable: Cell<bool>,
    become_unavailable_after_validation: bool,
    shrink_known_after_validation: bool,
    fail_commit: bool,
    panic_validate: bool,
    panic_commit: bool,
}

impl ModelConfigHost {
    fn new(capabilities: NeoForgeServerConfigCapabilities) -> Self {
        Self {
            known: BTreeSet::from([NEOFORGE_SERVER_CONFIG.into(), "demo-server.toml".into()]),
            shrunk_known: BTreeSet::from(["demo-server.toml".into()]),
            capabilities,
            allow_custom_flag_true: false,
            // Sentinel proves failure never clears or partially replaces prior visible state.
            visible: BTreeMap::from([(
                "previous-epoch.toml".into(),
                ParsedConfig::CustomMod {
                    enforced_flag: false,
                },
            )]),
            visible_epoch: Some(7),
            cleared_epochs: Vec::new(),
            validations: Cell::new(0),
            commits: 0,
            unavailable: Cell::new(false),
            become_unavailable_after_validation: false,
            shrink_known_after_validation: false,
            fail_commit: false,
            panic_validate: false,
            panic_commit: false,
        }
    }
}

impl ConfigFileHost for ModelConfigHost {
    type Prepared = ParsedConfig;

    fn known_files(&self) -> Result<&BTreeSet<String>> {
        if self.unavailable.get() {
            return Err(Error::Handler("config host unavailable".into()));
        }
        if self.shrink_known_after_validation && self.validations.get() > 0 {
            return Ok(&self.shrunk_known);
        }
        Ok(&self.known)
    }

    fn validate_config(
        &self,
        _epoch: u64,
        file_name: &str,
        contents: &[u8],
    ) -> Result<Self::Prepared> {
        self.validations.set(self.validations.get() + 1);
        assert!(!self.panic_validate, "validation panic before publication");
        let parsed = match file_name {
            NEOFORGE_SERVER_CONFIG => {
                let parsed = NeoForgeServerConfig::parse_toml(contents)?;
                parsed.enforce(self.capabilities)?;
                Ok(ParsedConfig::NeoForgeServer(parsed))
            }
            "demo-server.toml" => {
                let text = std::str::from_utf8(contents).map_err(|_| Error::Utf8)?;
                match text.trim() {
                    "enforced = false" => Ok(ParsedConfig::CustomMod {
                        enforced_flag: false,
                    }),
                    "enforced = true" if self.allow_custom_flag_true => {
                        Ok(ParsedConfig::CustomMod {
                            enforced_flag: true,
                        })
                    }
                    "enforced = true" => Err(Error::UnsupportedTask(
                        "demo-server.toml: enforced=true is not enforced by host".into(),
                    )),
                    _ => Err(Error::Invalid("demo-server.toml syntax")),
                }
            }
            other => Err(Error::UnsupportedTask(format!("unknown config {other}"))),
        };
        if self.become_unavailable_after_validation {
            self.unavailable.set(true);
        }
        parsed
    }

    fn commit_atomically(
        &mut self,
        epoch: u64,
        prepared: BTreeMap<String, Self::Prepared>,
    ) -> Result<()> {
        self.commits += 1;
        assert!(!self.panic_commit, "commit panic before publication");
        if self.fail_commit {
            return Err(Error::Handler("atomic config commit refused".into()));
        }
        self.visible = prepared;
        self.visible_epoch = Some(epoch);
        Ok(())
    }

    fn clear_epoch(&mut self, epoch: u64) {
        self.cleared_epochs.push(epoch);
        if self.visible_epoch == Some(epoch) {
            self.visible.clear();
            self.visible_epoch = None;
        }
    }
}

fn encode_payload(file_name: &str, contents: &[u8]) -> Vec<u8> {
    ConfigFilePayload {
        file_name: file_name.into(),
        contents: contents.to_vec(),
    }
    .encode()
    .unwrap()
}

fn stock_toml_default() -> &'static [u8] {
    b"# NeoForge server config\n\
      removeErroringBlockEntities = false\n\
      removeErroringEntities = false\n\
      fullBoundingBoxLadders = false\n\
      permissionHandler = \"neoforge:default_handler\"\n\
      advertiseDedicatedServerToLan = true\n"
}

fn assert_poisoned(task: &mut ConfigFileTask<ModelConfigHost>, first: Error) {
    assert_eq!(task.state(), ConfigFileState::Poisoned);
    assert_eq!(task.failure(), Some(&first));
    assert_eq!(task.staged_count(), 0);
    assert_eq!(
        task.receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            stock_toml_default()
        )),
        Err(first.clone())
    );
    assert_eq!(task.commit_for_epoch(), Err(first));
}

#[test]
fn literal_wire_layout_matches_neoforge_config_file_payload() {
    // ByteBufCodecs.STRING_UTF8("a.toml") + NeoForgeStreamCodecs.UNBOUNDED_BYTE_ARRAY(b"x=1")
    let wire = b"\x06a.toml\x03x=1";
    let decoded = ConfigFilePayload::decode(wire).unwrap();
    assert_eq!(decoded.file_name, "a.toml");
    assert_eq!(decoded.contents, b"x=1");
    assert_eq!(decoded.encode().unwrap(), wire);

    // Empty contents are valid raw byte arrays (length 0).
    let empty_wire = b"\x06a.toml\x00";
    let empty = ConfigFilePayload::decode(empty_wire).unwrap();
    assert_eq!(empty.file_name, "a.toml");
    assert!(empty.contents.is_empty());
    assert_eq!(empty.encode().unwrap(), empty_wire);

    // Arbitrary binary contents round-trip losslessly at the wire layer.
    let bin = ConfigFilePayload {
        file_name: "sub/mod-server.toml".into(),
        contents: vec![0x00, 0xff, 0x80, 0x7f],
    };
    assert_eq!(
        ConfigFilePayload::decode(&bin.encode().unwrap()).unwrap(),
        bin
    );
}

#[test]
fn every_prefix_truncation_trailing_and_malformed_wire_refused() {
    let wire = encode_payload(NEOFORGE_SERVER_CONFIG, b"fullBoundingBoxLadders = false\n");
    for n in 0..wire.len() {
        assert!(
            ConfigFilePayload::decode(&wire[..n]).is_err(),
            "prefix length {n} should fail"
        );
    }
    let mut trailing = wire.clone();
    trailing.push(0);
    assert_eq!(ConfigFilePayload::decode(&trailing), Err(Error::Trailing));

    // Negative counts, VarInt overflow, invalid UTF-8 file name, oversized body, truncated claimed length.
    for bad in [
        vec![],
        vec![255, 255, 255, 255, 15], // negative file_name length
        vec![128, 128, 128, 128, 16], // 5th-byte VarInt overflow
        vec![1, 0xff, 0],             // invalid UTF-8 in file_name
        vec![1, b'a', 255, 255, 255, 255, 15], // negative contents length
        vec![1, b'a', 0xff, 0xff, 1], // claims 32,767 bytes with 0 bytes left
        vec![0; MAX_BODY + 1],        // exceeds MAX_BODY
    ] {
        assert!(ConfigFilePayload::decode(&bad).is_err(), "case {bad:?}");
    }
}

#[test]
fn file_name_validation_rejects_traversal_and_control_chars() {
    for good in [
        "neoforge-server.toml",
        "subdir/mod-server.toml",
        "a/b/c.toml",
    ] {
        assert!(validate_file_name(good).is_ok(), "{good}");
    }
    let overlong = "a".repeat(MAX_FILE_NAME + 1);
    for bad in [
        "",
        ".",
        "..",
        "../secret.toml",
        "sub/../secret.toml",
        "sub/./a.toml",
        "/etc/passwd",
        "a/",
        "a//b.toml",
        "a\\b.toml",
        "C:neoforge-server.toml",
        "a\0b.toml",
        "a\nb.toml",
        overlong.as_str(),
    ] {
        assert!(validate_file_name(bad).is_err(), "{bad:?}");
        let encoded_bad_len = ConfigFilePayload {
            file_name: bad.into(),
            contents: Vec::new(),
        };
        assert!(encoded_bad_len.encode().is_err(), "encode {bad:?}");
    }
}

#[test]
fn registration_matches_neoforge_clientbound_optional_v1_with_no_ack() {
    let reg = registration().unwrap();
    assert_eq!(reg.phase, Phase::Configuration);
    assert_eq!(reg.id.as_str(), CHANNEL);
    assert_eq!(reg.version, VERSION);
    assert_eq!(reg.direction, Direction::Clientbound);
    assert!(reg.optional);
    assert_eq!(reg.max_body, MAX_BODY);
    assert!(reg.validate_send.is_none());
    let validate = reg.receive.expect("clientbound wire validator");
    assert!(validate(&encode_payload(
        NEOFORGE_SERVER_CONFIG,
        stock_toml_default()
    ))
    .is_ok());
    assert!(validate(&[]).is_err());
    assert!(validate(b"\x02..\x00").is_err());
}

#[test]
fn remote_sync_enforces_known_files_commits_atomically_and_emits_no_ack() {
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities {
        supports_full_bounding_box_ladders: true,
    });
    let mut task = ConfigFileTask::new(
        42,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();

    let nf_toml = b"fullBoundingBoxLadders = true\npermissionHandler = \"custom:perms\"\n";
    task.receive(&encode_payload(NEOFORGE_SERVER_CONFIG, nf_toml))
        .unwrap();
    task.receive(&encode_payload("demo-server.toml", b"enforced = false\n"))
        .unwrap();

    // Before commit, visible host state is still the previous epoch sentinel.
    assert_eq!(task.staged_count(), 2);
    assert_eq!(task.host().visible_epoch, Some(7));
    assert_eq!(task.host().commits, 0);

    let outcome = task.commit_for_epoch().unwrap();
    assert_eq!(outcome.epoch(), 42);
    assert_eq!(outcome.ack_channel(), None);
    assert_eq!(
        outcome.applied_files(),
        &BTreeSet::from([
            NEOFORGE_SERVER_CONFIG.to_owned(),
            "demo-server.toml".to_owned(),
        ])
    );
    assert_eq!(task.state(), ConfigFileState::Committed);
    assert_eq!(task.host().visible_epoch, Some(42));
    assert_eq!(task.host().commits, 1);
    assert_eq!(
        task.host().visible.get(NEOFORGE_SERVER_CONFIG),
        Some(&ParsedConfig::NeoForgeServer(NeoForgeServerConfig {
            full_bounding_box_ladders: true,
            permission_handler: "custom:perms".into(),
            ..NeoForgeServerConfig::default()
        }))
    );

    // Late delivery or duplicate commit after commit is terminal and poisons the task.
    let err = task
        .receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            stock_toml_default(),
        ))
        .unwrap_err();
    assert_eq!(err, Error::State("config sync task ordering"));
    assert_poisoned(&mut task, err);

    // Teardown revokes epoch-local host config state once and stays Closed.
    task.close();
    assert_eq!(task.state(), ConfigFileState::Closed);
    assert_eq!(task.host().visible_epoch, None);
    assert!(task.host().visible.is_empty());
    assert_eq!(task.host().cleared_epochs, vec![42]);

    // Double close is idempotent and does not call clear_epoch again.
    task.close();
    assert_eq!(task.host().cleared_epochs, vec![42]);
    assert_eq!(task.state(), ConfigFileState::Closed);

    // Post-close receive and commit return closed error without flipping state to Poisoned.
    assert_eq!(
        task.receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            stock_toml_default(),
        )),
        Err(Error::State("config sync task closed"))
    );
    assert_eq!(task.state(), ConfigFileState::Closed);
    assert_eq!(
        task.commit_for_epoch(),
        Err(Error::State("config sync task closed"))
    );
    assert_eq!(task.state(), ConfigFileState::Closed);
}

#[test]
fn empty_epoch_still_invokes_atomic_commit_and_emits_no_ack() {
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task = ConfigFileTask::new(
        11,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();
    let outcome = task.commit_for_epoch().unwrap();
    assert_eq!(outcome.epoch(), 11);
    assert_eq!(outcome.ack_channel(), None);
    assert!(outcome.applied_files().is_empty());
    assert_eq!(task.host().commits, 1);
    assert_eq!(task.host().visible_epoch, Some(11));
}

#[test]
fn unknown_file_name_is_refused_terminally_and_never_silently_ignored() {
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task = ConfigFileTask::new(
        9,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();
    // Stage one valid file first; failure on unknown file must discard it and leave visible untouched.
    task.receive(&encode_payload(
        NEOFORGE_SERVER_CONFIG,
        stock_toml_default(),
    ))
    .unwrap();
    let err = task
        .receive(&encode_payload("unknown-mod-server.toml", b"x = 1\n"))
        .unwrap_err();
    assert!(matches!(err, Error::UnsupportedTask(_)));
    assert_eq!(task.host().visible_epoch, Some(7));
    assert_eq!(task.host().commits, 0);
    assert_poisoned(&mut task, err);
}

#[test]
fn unenforceable_semantics_refused_without_partial_publication() {
    // Host does NOT implement fullBoundingBoxLadders.
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities {
        supports_full_bounding_box_ladders: false,
    });
    let mut task = ConfigFileTask::new(
        12,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();

    // First file is valid and enforceable.
    task.receive(&encode_payload("demo-server.toml", b"enforced = false\n"))
        .unwrap();
    // Second file enables fullBoundingBoxLadders = true which host cannot enforce.
    let err = task
        .receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            b"fullBoundingBoxLadders = true\n",
        ))
        .unwrap_err();
    assert!(matches!(err, Error::UnsupportedTask(_)));
    assert_eq!(task.host().visible_epoch, Some(7));
    assert_eq!(task.host().commits, 0);
    assert_poisoned(&mut task, err);
}

#[test]
fn duplicate_file_in_same_epoch_is_terminal() {
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task = ConfigFileTask::new(
        13,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();
    let body = encode_payload(NEOFORGE_SERVER_CONFIG, stock_toml_default());
    task.receive(&body).unwrap();
    let err = task.receive(&body).unwrap_err();
    assert_eq!(err, Error::Duplicate(NEOFORGE_SERVER_CONFIG.into()));
    assert_poisoned(&mut task, err);
}

#[test]
fn local_integrated_server_refuses_both_receive_and_commit() {
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task = ConfigFileTask::new(
        14,
        ConnectionLocality::LocalIntegrated,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();
    assert_eq!(task.locality(), ConnectionLocality::LocalIntegrated);
    let err = task
        .receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            stock_toml_default(),
        ))
        .unwrap_err();
    assert_eq!(
        err,
        Error::State("config sync refused on local integrated server")
    );
    assert_eq!(task.host().validations.get(), 0);
    assert_poisoned(&mut task, err);

    // Zero-file commit on LocalIntegrated must also fail closed without wiping host visible state.
    let host2 = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task2 = ConfigFileTask::new(
        15,
        ConnectionLocality::LocalIntegrated,
        host2,
        ConfigFileLimits::default(),
    )
    .unwrap();
    let err2 = task2.commit_for_epoch().unwrap_err();
    assert_eq!(
        err2,
        Error::State("config sync refused on local integrated server")
    );
    assert_eq!(task2.host().commits, 0);
    assert_eq!(task2.host().visible_epoch, Some(7));
    assert_poisoned(&mut task2, err2);
}

#[test]
fn commit_rechecks_host_availability_and_shrunk_known_files() {
    // Host becomes unavailable between receive() and commit_for_epoch().
    let mut host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    host.become_unavailable_after_validation = true;
    let mut task = ConfigFileTask::new(
        30,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();
    task.receive(&encode_payload(
        NEOFORGE_SERVER_CONFIG,
        stock_toml_default(),
    ))
    .unwrap();
    let err = task.commit_for_epoch().unwrap_err();
    assert_eq!(err, Error::Handler("config host unavailable".into()));
    assert_eq!(task.host().commits, 0);
    assert_eq!(task.host().visible_epoch, Some(7));
    assert_poisoned(&mut task, err);

    // Host known_files() shrinks to drop neoforge-server.toml before commit_for_epoch().
    let mut host2 = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    host2.shrink_known_after_validation = true;
    let mut task2 = ConfigFileTask::new(
        31,
        ConnectionLocality::Remote,
        host2,
        ConfigFileLimits::default(),
    )
    .unwrap();
    task2
        .receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            stock_toml_default(),
        ))
        .unwrap();
    let err2 = task2.commit_for_epoch().unwrap_err();
    assert!(matches!(err2, Error::UnsupportedTask(_)));
    assert_eq!(task2.host().commits, 0);
    assert_eq!(task2.host().visible_epoch, Some(7));
    assert_poisoned(&mut task2, err2);
}

#[test]
fn budgets_and_constructor_validation_are_enforced() {
    // Constructor rejects over-ceiling budgets.
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    assert!(ConfigFileTask::new(
        1,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits {
            max_files: MAX_CONFIG_FILES + 1,
            ..ConfigFileLimits::default()
        }
    )
    .is_err());

    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    assert!(ConfigFileTask::new(
        1,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits {
            max_file_bytes: MAX_BODY + 1,
            ..ConfigFileLimits::default()
        }
    )
    .is_err());

    // Constructor rejects unavailable host and invalid known file names.
    let unavail = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    unavail.unavailable.set(true);
    assert!(ConfigFileTask::new(
        1,
        ConnectionLocality::Remote,
        unavail,
        ConfigFileLimits::default()
    )
    .is_err());

    let mut bad_known = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    bad_known.known.insert("../escape.toml".into());
    assert!(ConfigFileTask::new(
        1,
        ConnectionLocality::Remote,
        bad_known,
        ConfigFileLimits::default()
    )
    .is_err());

    // File-count budget.
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task = ConfigFileTask::new(
        15,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits {
            max_files: 1,
            max_file_bytes: MAX_BODY,
            max_total_wire_bytes: 1024,
            max_total_content_bytes: 1024,
        },
    )
    .unwrap();
    task.receive(&encode_payload("demo-server.toml", b"enforced = false\n"))
        .unwrap();
    let err = task
        .receive(&encode_payload(NEOFORGE_SERVER_CONFIG, b""))
        .unwrap_err();
    assert_eq!(err, Error::Limit("config sync file count"));
    assert_poisoned(&mut task, err);

    // Per-file content byte budget (max_file_bytes) in receive().
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task = ConfigFileTask::new(
        16,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits {
            max_files: 4,
            max_file_bytes: 8,
            max_total_wire_bytes: 1024,
            max_total_content_bytes: 1024,
        },
    )
    .unwrap();
    let err = task
        .receive(&encode_payload("demo-server.toml", b"enforced = false\n"))
        .unwrap_err();
    assert_eq!(err, Error::Limit("config file contents"));
    assert_poisoned(&mut task, err);

    // Aggregate content byte budget (max_total_content_bytes < max_total_wire_bytes).
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task = ConfigFileTask::new(
        17,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits {
            max_files: 4,
            max_file_bytes: MAX_BODY,
            max_total_wire_bytes: 1024,
            max_total_content_bytes: 20,
        },
    )
    .unwrap();
    task.receive(&encode_payload("demo-server.toml", b"enforced = false\n"))
        .unwrap();
    let err = task
        .receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            b"fullBoundingBoxLadders = false\n",
        ))
        .unwrap_err();
    assert_eq!(err, Error::Limit("config sync total content bytes"));
    assert_poisoned(&mut task, err);

    // Wire-byte budget.
    let host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    let mut task = ConfigFileTask::new(
        18,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits {
            max_files: 4,
            max_file_bytes: MAX_BODY,
            max_total_wire_bytes: 10,
            max_total_content_bytes: 1024,
        },
    )
    .unwrap();
    let err = task
        .receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            stock_toml_default(),
        ))
        .unwrap_err();
    assert_eq!(err, Error::Limit("config sync total wire bytes"));
    assert_poisoned(&mut task, err);
}

#[test]
fn host_commit_failure_and_panics_poison_without_publishing() {
    // Commit error leaves visible state unchanged and poisons task.
    let mut host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    host.fail_commit = true;
    let mut task = ConfigFileTask::new(
        20,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();
    task.receive(&encode_payload(
        NEOFORGE_SERVER_CONFIG,
        stock_toml_default(),
    ))
    .unwrap();
    let err = task.commit_for_epoch().unwrap_err();
    assert_eq!(err, Error::Handler("atomic config commit refused".into()));
    assert_eq!(task.host().visible_epoch, Some(7));
    assert_poisoned(&mut task, err);

    // Closing a poisoned task clears epoch once and transitions to terminal Closed.
    task.close();
    assert_eq!(task.state(), ConfigFileState::Closed);
    assert_eq!(task.host().cleared_epochs, vec![20]);
    assert_eq!(
        task.commit_for_epoch(),
        Err(Error::State("config sync task closed"))
    );
    assert_eq!(task.state(), ConfigFileState::Closed);

    // Panic in validate_config poisons task so retries are refused.
    let mut host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    host.panic_validate = true;
    let mut task = ConfigFileTask::new(
        21,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _ = task.receive(&encode_payload(
            NEOFORGE_SERVER_CONFIG,
            stock_toml_default(),
        ));
    }));
    assert!(panicked.is_err());
    assert_eq!(task.state(), ConfigFileState::Poisoned);
    assert_eq!(task.failure(), None);
    assert_eq!(
        task.commit_for_epoch(),
        Err(Error::State("config sync poisoned by panic"))
    );

    // Panic in commit_atomically poisons task and discards staged configs.
    let mut host = ModelConfigHost::new(NeoForgeServerConfigCapabilities::default());
    host.panic_commit = true;
    let mut task = ConfigFileTask::new(
        22,
        ConnectionLocality::Remote,
        host,
        ConfigFileLimits::default(),
    )
    .unwrap();
    task.receive(&encode_payload(
        NEOFORGE_SERVER_CONFIG,
        stock_toml_default(),
    ))
    .unwrap();
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _ = task.commit_for_epoch();
    }));
    assert!(panicked.is_err());
    assert_eq!(task.state(), ConfigFileState::Poisoned);
    assert_eq!(task.staged_count(), 0);
    assert_eq!(task.host().visible_epoch, Some(7));
}

#[test]
fn neoforge_server_toml_parser_and_enforcement_rules() {
    // Empty file uses exact NeoForge 21.1.248 defaults.
    let defaults = NeoForgeServerConfig::parse_toml(b"").unwrap();
    assert_eq!(defaults, NeoForgeServerConfig::default());
    assert!(defaults
        .enforce(NeoForgeServerConfigCapabilities::default())
        .is_ok());

    // UTF-8 BOM, comments (including '#' inside double and single quotes), escapes, and CRLF.
    let raw = "\u{FEFF}# header comment\r\n\
        removeErroringBlockEntities = true # inline comment\r\n\
        permissionHandler = \"ns:handler#1\\\"ok\\\\\" # trailing\r\n\
        advertiseDedicatedServerToLan = false\r\n";
    let parsed = NeoForgeServerConfig::parse_toml(raw.as_bytes()).unwrap();
    assert!(parsed.remove_erroring_block_entities);
    assert!(!parsed.remove_erroring_entities);
    assert!(!parsed.full_bounding_box_ladders);
    assert_eq!(parsed.permission_handler, "ns:handler#1\"ok\\");
    assert!(!parsed.advertise_dedicated_server_to_lan);

    // Single-quoted TOML literal string preserves backslashes and '#' literally.
    let literal = b"permissionHandler = 'ns:literal#1\\raw' # comment\n";
    let parsed_literal = NeoForgeServerConfig::parse_toml(literal).unwrap();
    assert_eq!(parsed_literal.permission_handler, "ns:literal#1\\raw");

    // Untrusted unknown keys must not be reflected in the returned error string.
    let err = NeoForgeServerConfig::parse_toml(b"secretUnknownKey = true\n").unwrap_err();
    assert_eq!(
        err,
        Error::UnsupportedTask(format!("{NEOFORGE_SERVER_CONFIG}: unsupported key"))
    );

    // Overlong keys and non-identifier keys are rejected before matching.
    let overlong_key = format!("{} = true\n", "k".repeat(MAX_TOML_KEY + 1));
    assert_eq!(
        NeoForgeServerConfig::parse_toml(overlong_key.as_bytes()),
        Err(Error::Limit("neoforge-server.toml key"))
    );
    assert_eq!(
        NeoForgeServerConfig::parse_toml(b"bad key with spaces = true\n"),
        Err(Error::Invalid("neoforge-server.toml key"))
    );

    // Reject duplicate keys, TOML tables, bad booleans/strings, control chars, non-UTF8.
    for bad in [
        b"fullBoundingBoxLadders = false\nfullBoundingBoxLadders = false\n".as_slice(),
        b"[section]\nfullBoundingBoxLadders = false\n".as_slice(),
        b"fullBoundingBoxLadders = 1\n".as_slice(),
        b"permissionHandler = unquoted\n".as_slice(),
        b"permissionHandler = \"bad\\n\"\n".as_slice(),
        b"permissionHandler = 'inner'quote'\n".as_slice(),
        b"no_equals_sign\n".as_slice(),
        b"fullBoundingBoxLadders = false\x00\n".as_slice(),
        &[0xff, 0xfe],
    ] {
        assert!(
            NeoForgeServerConfig::parse_toml(bad).is_err(),
            "should reject {bad:?}"
        );
    }
}
