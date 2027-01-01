//! Randomized concurrency and security-redaction walker for `pica-ipc`.
//!
//! Exercises:
//! 1. **Secret Redaction Monotonicity & Compound-Key Fuzzer**: random nested
//!    JSON trees with prefixed/suffixed credential keys vs harmless metadata fields.
//!    Verifies zero secret canary leaks anywhere in serialized JSON.
//! 2. **Concurrent SingleInstance Race Walker**:
//!    - Multiple threads racing `SingleInstance::acquire` against the same
//!      endpoint (exactly 1 winner per round; stale lock recovery).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Barrier};
use std::time::Duration;

use pica_ipc::{
    ClientKind, Endpoint, IpcClient, Request, Response, SingleInstance, redact_sensitive_json,
};
use serde_json::{Map, Value, json};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self((seed ^ 0x517C_C1B7_2722_0A95) ^ env_seed_salt())
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }

    fn coin(&mut self) -> bool {
        self.next_u64().is_multiple_of(2)
    }
}

#[test]
fn secret_redaction_monotonic_compound_key_fuzzer() {
    let sensitive_keys = [
        "api_key",
        "apiKey",
        "github_api_key",
        "oauthApiKey",
        "aws_access_key",
        "ssh_private_key",
        "vault_encryption_key",
        "user_session_key",
        "jwt_signing_key",
        "sync_master_key",
        "proxy_auth_header",
        "x_set_cookie",
        "auth_token",
        "refreshToken",
        "clientSecret",
        "db_password",
        "bearer",
        "authorization",
        "credentials",
        "cookie",
    ];
    let safe_keys = [
        "workspace",
        "token_count",
        "max_tokens",
        "shortcut_key",
        "public_key",
        "key_name",
        "revision",
        "document_title",
    ];

    for seed in [0xBEEF_0001u64, 0xBEEF_0002u64] {
        let mut rng = Rng::new(seed);
        for round in 0..40 {
            let mut canaries = Vec::new();
            let mut safe_values = Vec::new();
            let mut root = Map::new();

            for i in 0..8 {
                if rng.coin() {
                    let key = sensitive_keys[rng.range(sensitive_keys.len())];
                    let canary = format!("TOP_SECRET_{seed:x}_{round}_{i}");
                    let val = match rng.range(3) {
                        0 => Value::String(canary.clone()),
                        1 => json!({ "nested_plain": canary }),
                        _ => json!([canary, { "deep": "also-secret" }]),
                    };
                    canaries.push((key.to_owned(), canary));
                    root.insert(key.to_owned(), val);
                } else {
                    let key = safe_keys[rng.range(safe_keys.len())];
                    let safe_val = format!("SAFE_VAL_{seed:x}_{round}_{i}");
                    safe_values.push((key.to_owned(), safe_val.clone()));
                    root.insert(key.to_owned(), Value::String(safe_val));
                }
            }

            let nested_key = sensitive_keys[rng.range(sensitive_keys.len())];
            let nested_canary = format!("NESTED_SECRET_{seed:x}_{round}");
            canaries.push((nested_key.to_owned(), nested_canary.clone()));
            root.insert(
                "nested_box".to_owned(),
                json!([{ nested_key: nested_canary, "safe_label": "ok" }]),
            );

            let input = Value::Object(root);
            let sanitized = redact_sensitive_json(&input);
            let serialized = serde_json::to_string(&sanitized).expect("serialize sanitized");

            for (key, canary) in &canaries {
                assert!(
                    !serialized.contains(canary.as_str()),
                    "seed={seed} round={round}: sensitive key `{key}` LEAKED canary `{canary}` in {serialized}"
                );
            }
            for (key, val) in &safe_values {
                // Only assert safe value survived if the key wasn't overwritten by a later loop iteration.
                if input.get(key) == Some(&Value::String(val.clone())) {
                    assert_eq!(
                        sanitized.get(key),
                        Some(&Value::String(val.clone())),
                        "seed={seed} round={round}: harmless key `{key}` was over-redacted"
                    );
                }
            }
            // Idempotence: redacting twice produces identical JSON.
            assert_eq!(redact_sensitive_json(&sanitized), sanitized);
        }
    }
}

#[test]
fn concurrent_single_instance_election_walker() {
    // Multi-thread SingleInstance election race (exactly 1 winner per round).
    for round in 0..6 {
        let dir = tempfile::tempdir().expect("ipc dir");
        let endpoint = Endpoint::with_name(dir.path().to_path_buf(), format!("race-{round}"));
        let threads = 6usize;
        let barrier = Arc::new(Barrier::new(threads));
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let ep = endpoint.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    let instance = SingleInstance::acquire(ep).expect("acquire");
                    let won = instance.is_some();
                    if let Some(inst) = instance {
                        // Hold briefly so sibling threads see contention, then accept if pinged.
                        std::thread::sleep(Duration::from_millis(15));
                        let _ = inst.try_accept();
                        drop(inst);
                    }
                    won
                })
            })
            .collect();
        let winners: usize = handles
            .into_iter()
            .filter_map(|h| h.join().expect("election thread").then_some(()))
            .count();
        assert_eq!(
            winners, 1,
            "round {round}: expected exactly 1 SingleInstance primary winner, got {winners}"
        );
        // After primary drops, a fresh acquire + client Activate MUST succeed.
        let primary = SingleInstance::acquire(endpoint.clone())
            .expect("re-acquire")
            .expect("stale lock reclaimed");
        let ep_client = endpoint.clone();
        let client_handle = std::thread::spawn(move || {
            let mut client = IpcClient::connect(&ep_client, ClientKind::Desktop).expect("connect");
            client.request(&Request::Activate).expect("activate")
        });
        let mut accepted = None;
        for _ in 0..100 {
            if let Some(conn) = primary.try_accept().expect("accept") {
                accepted = Some(conn);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut conn = accepted.expect("accepted client");
        let req = conn.receive().expect("receive activate").expect("request");
        assert!(matches!(req, Request::Activate));
        conn.respond(&Response::Opened).expect("write opened");
        assert!(matches!(
            client_handle.join().expect("client"),
            Response::Opened
        ));
    }
}

fn env_seed_salt() -> u64 {
    std::env::var("PICA_SEED")
        .ok()
        .and_then(|s| {
            let t = s.trim();
            t.strip_prefix("0x")
                .or_else(|| t.strip_prefix("0X"))
                .and_then(|h| u64::from_str_radix(h, 16).ok())
                .or_else(|| t.parse::<u64>().ok())
        })
        .unwrap_or(0)
}
