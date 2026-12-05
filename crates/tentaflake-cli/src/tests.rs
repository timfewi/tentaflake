use super::*;

#[test]
fn parses_config_and_defaults_agents_path() {
    let config =
            parse_config("backend=podman\nflake_dir=/etc/nixos\nhost_name=renamed-host\nconfiguration_name=agent-host\n").unwrap();
    assert_eq!(config.backend, "podman");
    assert_eq!(config.agents_file, PathBuf::from(DEFAULT_AGENTS));
    assert_eq!(config.host_name, "renamed-host");
    assert_eq!(config.configuration_name, "agent-host");
}

#[test]
fn rejects_unknown_backend() {
    let result = parse_config("backend=lxc\nflake_dir=/tmp\nhost_name=test\n");
    assert!(
        result
            .unwrap_err()
            .contains("unsupported container backend")
    );
}

#[test]
fn rejects_unknown_security_profile() {
    let result =
        parse_config("backend=docker\nflake_dir=/tmp\nhost_name=test\nsecurity_profile=unsafe\n");
    assert!(result.unwrap_err().contains("unsupported security profile"));
}

#[test]
fn parses_agent_records() {
    let agents = parse_agents(
            "generic\tcoding\tagent-coding\tdocker-agent-coding.service\t/var/lib/tentaflake/agents/coding\ttrue\n",
        )
        .unwrap();
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0].name, "coding");
    assert_eq!(
        agents[0].state_dir,
        PathBuf::from("/var/lib/tentaflake/agents/coding")
    );
}

#[test]
fn adapter_inventory_preserves_explicit_identity_and_unit() {
    let agents = parse_agents(
            "future-runtime\tassistant\tagent-assistant\tpodman-agent-assistant.service\t/var/lib/custom-state\tfalse\n\
             generic\tcoding\tagent-coding\tdocker-agent-coding.service\t/var/lib/existing-state\ttrue\n",
        )
        .unwrap();
    let agent = find_agent(&agents, Some(&"assistant".into())).unwrap();
    assert_eq!(agent.runtime, "future-runtime");
    assert_eq!(agent.container, "agent-assistant");
    assert_eq!(agent.unit, "podman-agent-assistant.service");
    assert_eq!(agent.state_dir, PathBuf::from("/var/lib/custom-state"));
    assert_eq!(
        find_agent(&agents, Some(&"agent-coding".into()))
            .unwrap()
            .name,
        "coding"
    );
}

#[test]
fn rejects_malformed_agent_records() {
    assert!(parse_agents("generic\tmissing\tfields\n").is_err());
    let legacy = "generic\tcoding\tagent-coding\tdocker-agent-coding.service\t/var/lib/tentaflake/agents/coding";
    assert!(parse_agents(legacy).is_err());
    assert!(parse_agents(&format!("{legacy}\tmaybe")).is_err());
    assert!(!parse_agents(&format!("{legacy}\tfalse")).unwrap()[0].runnable);
}

#[test]
fn finds_agent_by_name_or_container() {
    let agents = parse_agents(
            "generic\tassistant\tagent-assistant\tdocker-agent-assistant.service\t/var/lib/tentaflake/agents/assistant\ttrue\n",
        )
        .unwrap();
    assert_eq!(
        find_agent(&agents, Some(&"assistant".into())).unwrap().name,
        "assistant"
    );
    assert_eq!(
        find_agent(&agents, Some(&"agent-assistant".into()))
            .unwrap()
            .name,
        "assistant"
    );
}

#[test]
fn exact_container_identity_wins_over_another_agents_display_name() {
    let agents = parse_agents(
            "generic\tagent-coding\tagent-agent-coding\tdocker-agent-agent-coding.service\t/var/lib/tentaflake/agents/agent-coding\ttrue\n\
             future-runtime\tcoding\tagent-coding\tdocker-agent-coding.service\t/var/lib/tentaflake/agents/coding\ttrue\n",
        )
        .unwrap();
    assert_eq!(
        find_agent(&agents, Some(&"agent-coding".into()))
            .unwrap()
            .runtime,
        "future-runtime"
    );
}

#[test]
fn ambiguous_display_names_require_a_canonical_identity() {
    let agents = parse_agents(
            "generic\tassistant\tagent-assistant\tdocker-agent-assistant.service\t/var/lib/tentaflake/agents/assistant\ttrue\n\
             unmanaged\tassistant\texternal-assistant\tdocker-external-assistant.service\t/var/lib/external-assistant\ttrue\n",
        )
        .unwrap();
    assert!(
        find_agent(&agents, Some(&"assistant".into()))
            .unwrap_err()
            .contains("ambiguous")
    );
    assert_eq!(
        find_agent(&agents, Some(&"agent-assistant".into()))
            .unwrap()
            .runtime,
        "generic"
    );
}

#[test]
fn escapes_json_control_characters() {
    assert_eq!(json_escape("a\"b\\c\n"), "a\\\"b\\\\c\\n");
}

#[test]
fn canonicalizes_exact_github_https_remotes() {
    assert_eq!(
        canonical_github_remote("https://GitHub.com/Owner/Repo.git").unwrap(),
        "https://github.com/owner/repo"
    );
    assert_eq!(
        canonical_github_remote("https://github.com/owner/repo").unwrap(),
        "https://github.com/owner/repo"
    );
}

#[test]
fn rejects_malicious_remote_variants() {
    for remote in [
        "http://github.com/owner/repo",
        "ssh://git@github.com/owner/repo",
        "git@github.com:owner/repo.git",
        "https://github.com.evil.test/owner/repo",
        "https://github.com@evil.test/owner/repo",
        "https://github.com/owner/repo/extra",
        "https://github.com/owner/../repo",
        "https://github.com/owner/repo.git.git",
        "https://github.com/owner/repo?x=1",
        "https://github.com/owner/repo#main",
        "https://github.com/owner/repo/",
        "https://github.com/owner%2frepo/x",
    ] {
        assert!(
            canonical_github_remote(remote).is_err(),
            "accepted malicious remote: {remote}"
        );
    }
}

#[test]
fn remote_check_requires_an_exact_allowlist_match() {
    let allowed = "https://github.com/example/allowed.git".to_owned();
    assert_eq!(
        remote_check(&[
            "https://github.com/EXAMPLE/allowed".to_owned(),
            allowed.clone(),
        ])
        .unwrap(),
        0
    );
    assert_eq!(
        remote_check(&["https://github.com/example/other".to_owned(), allowed]).unwrap(),
        1
    );
}

#[test]
fn parses_security_manifest_and_reports_fail_closed_broker_gap() {
    let state = parse_security_state(
            "manifest\t2\nhost\tbalanced\tfalse\tfalse\ttrue\ttrue\ttrue\t36\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy\n\
             agent\tcoding\tbalanced\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\tfalse\t-\tfalse\t-\n",
        )
        .unwrap();
    let findings = security_findings(&state);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "TFSEC-013");
    assert_eq!(findings[0].severity, "warning");
}

#[test]
fn security_findings_have_stable_ids_for_unsafe_fixture() {
    let state = parse_security_state(
            "manifest\t2\nhost\tdev\ttrue\tfalse\tfalse\tfalse\tfalse\t36\nmanagement\ttailscale\tfalse\tfalse\tdisabled\n\
             agent\tcoding\tdev\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\t-\tfalse\t-\n",
        )
        .unwrap();
    let ids: Vec<&str> = security_findings(&state)
        .iter()
        .map(|finding| finding.id)
        .collect();
    for expected in [
        "TFSEC-001",
        "TFSEC-002",
        "TFSEC-003",
        "TFSEC-004",
        "TFSEC-005",
        "TFSEC-006",
        "TFSEC-007",
        "TFSEC-008",
        "TFSEC-009",
        "TFSEC-010",
        "TFSEC-011",
        "TFSEC-012",
        "TFSEC-014",
        "TFSEC-015",
    ] {
        assert!(ids.contains(&expected), "missing finding {expected}");
    }
}

#[test]
fn secure_profile_requires_disposable_worker() {
    let state = parse_security_state(
            "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy\n\
             agent\tcoding\tbalanced\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\t-\ttrue\t10.0.0.1:7811\n",
        )
        .unwrap();
    let findings = security_findings(&state);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "TFSEC-020");
    assert_eq!(findings[0].severity, "high");
}

#[test]
fn secure_profile_requires_workspace_quota() {
    let state = parse_security_state(
            "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy\n\
             agent\tcoding\tbalanced\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\ttrue\ttrue\ttrue\ttrue\tfalse\t-\ttrue\t10.0.0.1:7811\n",
        )
        .unwrap();
    let findings = security_findings(&state);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "TFSEC-021");
    assert_eq!(findings[0].severity, "high");
}

#[test]
fn secure_profile_requires_seccomp_and_apparmor() {
    let state = parse_security_state(
            "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy\n\
             agent\tcoding\tbalanced\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\tfalse\ttrue\ttrue\tfalse\t-\ttrue\t10.0.0.1:7811\n",
        )
        .unwrap();
    let ids: Vec<_> = security_findings(&state)
        .iter()
        .map(|finding| finding.id)
        .collect();
    assert_eq!(ids, ["TFSEC-022", "TFSEC-023"]);
}

#[test]
fn rejects_malformed_security_manifest() {
    assert!(
        parse_security_state("manifest\t2\nhost\tbalanced\tmaybe\tfalse\ttrue\ttrue\tfalse\t36\n")
            .is_err()
    );
    assert!(parse_security_state("agent\tonly\ttwo\n").is_err());
}

#[test]
fn management_contract_parses_as_declaration_without_remote_policy_evidence() {
    let state = parse_security_state(
        "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\n\
             management\ttailscale\ttrue\ttrue\ttailnet-policy\n",
    )
    .unwrap();
    assert_eq!(
        state.management,
        Some(ManagementState {
            transport: ManagementTransport::Tailscale,
            enabled: true,
            private_connectivity: true,
            ssh_policy: ManagementSshPolicy::TailnetPolicy,
        })
    );
    assert!(security_findings(&state).is_empty());
}

#[test]
fn legacy_and_incomplete_management_contracts_remain_unknown() {
    for manifest in [
        "host\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\ttrue\t36\n",
        "host\tbalanced\tfalse\ttrue\tfalse\ttrue\ttrue\ttrue\t36\n",
        "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\n",
    ] {
        let state = parse_security_state(manifest).unwrap();
        assert!(state.management.is_none());
        let findings = security_findings(&state);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].id, "TFSEC-038");
        assert_eq!(findings[0].severity, "warning");
    }
    assert!(
        parse_security_state("host\tbalanced\tfalse\ttrue\tinvalid\ttrue\ttrue\ttrue\t36\n")
            .is_err()
    );
    let development =
        parse_security_state("host\tdev\tfalse\ttrue\ttrue\ttrue\ttrue\ttrue\t36\n").unwrap();
    assert!(
        security_findings(&development)
            .iter()
            .any(|finding| finding.id == "TFSEC-038")
    );
}

#[test]
fn management_capabilities_fail_closed_when_disabled() {
    for profile in ["balanced", "strict"] {
        for (record, expected) in [
            (
                "management\ttailscale\tfalse\ttrue\ttailnet-policy",
                vec!["TFSEC-019"],
            ),
            (
                "management\ttailscale\ttrue\tfalse\ttailnet-policy",
                vec!["TFSEC-019"],
            ),
            (
                "management\ttailscale\ttrue\ttrue\tdisabled",
                vec!["TFSEC-039"],
            ),
            (
                "management\ttailscale\tfalse\tfalse\tdisabled",
                vec!["TFSEC-019", "TFSEC-039"],
            ),
        ] {
            let state = parse_security_state(&format!(
                "manifest\t2\nhost\t{profile}\tfalse\ttrue\ttrue\ttrue\ttrue\t36\n{record}\n"
            ))
            .unwrap();
            let findings = security_findings(&state);
            assert_eq!(
                findings
                    .iter()
                    .map(|finding| finding.id)
                    .collect::<Vec<_>>(),
                expected
            );
            assert!(
                findings
                    .iter()
                    .all(|finding| finding.severity == "critical")
            );
        }
    }
}

#[test]
fn rejects_unknown_or_duplicate_management_records_without_echoing_values() {
    let host = "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\n";
    for record in [
        "management\tprivate-fixture-value\ttrue\ttrue\ttailnet-policy",
        "management\ttailscale\ttrue\ttrue\tprivate-fixture-value",
        "management\ttailscale\tprivate-fixture-value\ttrue\ttailnet-policy",
        "management\ttailscale\ttrue\tprivate-fixture-value\ttailnet-policy",
        "management\ttailscale\ttrue\ttrue\ttailnet-policy\tprivate-fixture-value",
        "management\ttailscale\ttrue\ttrue\ttailnet-policy\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy",
    ] {
        let error = parse_security_state(&format!("{host}{record}\n")).unwrap_err();
        assert!(!error.contains("private-fixture-value"), "{error}");
    }
    assert!(
        parse_security_state(
            "host\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\ttrue\t36\n\
             management\ttailscale\ttrue\ttrue\ttailnet-policy\n"
        )
        .is_err()
    );
}

#[test]
fn rejects_unknown_duplicate_or_misplaced_manifest_headers() {
    for manifest in [
        "manifest\tprivate-fixture-value\n",
        "manifest\t1\n",
        "manifest\t3\n",
        "manifest\t2\tprivate-fixture-value\n",
        "manifest\t2\nmanifest\t2\n",
        "host\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\ttrue\t36\nmanifest\t2\n",
        "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\ttrue\t36\n",
        "host\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\n",
    ] {
        let error = parse_security_state(manifest).unwrap_err();
        assert!(!error.contains("private-fixture-value"), "{error}");
    }
}

#[test]
fn secure_profile_reports_missing_image_signature_gate() {
    let state = parse_security_state(
            "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy\n\
             agent\tcoding\tbalanced\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\ttrue\tfalse\t-\ttrue\t10.0.0.1:7811\n",
        )
        .unwrap();
    let findings = security_findings(&state);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "TFSEC-024");
    assert_eq!(findings[0].severity, "warning");
}

#[test]
fn parses_live_security_evidence_without_assuming_unknown_is_green() {
    assert_eq!(
        parse_disk_percent(
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/vda 100 91 9 91% /\n"
        ),
        Some(91)
    );
    assert_eq!(parse_disk_percent("malformed\n"), None);

    let funnel: serde_json::Value =
        serde_json::from_str(r#"{"TCP":{"443":{"HTTPS":true}},"AllowFunnel":{"443":true}}"#)
            .unwrap();
    assert!(json_has_truthy_key(&funnel, "funnel"));
    assert!(json_is_nonempty(&funnel));
    assert!(!json_is_nonempty(&serde_json::json!({})));
}

#[test]
fn broker_health_requires_an_explicit_ready_response() {
    fn serve_once(response: &'static [u8]) -> SocketAddr {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request).unwrap();
            stream.write_all(response).unwrap();
        });
        address
    }

    let ready = serve_once(
        b"HTTP/1.1 200 OK\r\nContent-Length: 18\r\nConnection: close\r\n\r\n{\"status\":\"ready\"}",
    );
    assert_eq!(probe_broker_health(ready), BrokerHealth::Ready);

    let unhealthy = serve_once(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{\"error\":\"audit\"}",
        );
    assert_eq!(probe_broker_health(unhealthy), BrokerHealth::Unhealthy);
}

#[test]
fn broker_health_probes_preserve_one_result_per_endpoint() {
    let endpoints = (0..=MAX_PARALLEL_BROKER_HEALTH_PROBES)
        .map(|_| "127.0.0.1:0".parse::<SocketAddr>().unwrap())
        .collect::<Vec<_>>();
    let result = probe_broker_health_bounded(&endpoints);
    assert_eq!(result.len(), endpoints.len());
    assert!(
        result
            .iter()
            .all(|health| *health == BrokerHealth::Unavailable)
    );
}

#[test]
fn live_inspection_captures_json_and_stderr() {
    let mut command = Command::new("sh");
    command.args(["-c", r#"printf '%s' '[{"Config":{"Env":["SECRET=fixture-only"]}}]'; printf diagnostic >&2; exit 7"#]);
    let result = output_with_timeout(&mut command, Duration::from_secs(2)).unwrap();
    assert_eq!(result.status.code(), Some(7));
    assert_eq!(result.stderr, b"diagnostic");
    assert_eq!(
        result.stdout,
        br#"[{"Config":{"Env":["SECRET=fixture-only"]}}]"#
    );
}

#[test]
fn live_inspection_drains_both_streams_beyond_pipe_capacity() {
    let mut command = Command::new("sh");
    command.args(["-c", "i=0; while [ $i -lt 20000 ]; do printf 0123456789abcdef; printf fedcba9876543210 >&2; i=$((i+1)); done"]);
    let result = output_with_timeout(&mut command, Duration::from_secs(10)).unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, b"0123456789abcdef".repeat(20000));
    assert_eq!(result.stderr, b"fedcba9876543210".repeat(20000));
}

#[test]
fn live_inspection_rejects_output_over_byte_budget() {
    for script in [
        "head -c 8388609 /dev/zero",
        "head -c 8388609 /dev/zero >&2",
        "head -c 5242880 /dev/zero; head -c 5242880 /dev/zero >&2",
    ] {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        match output_with_timeout(&mut command, Duration::from_secs(5)) {
            Err(error) => assert!(error.contains("output limit"), "{error}"),
            Ok(result) => panic!(
                "oversized inspection was accepted: {} stdout and {} stderr bytes",
                result.stdout.len(),
                result.stderr.len()
            ),
        }
    }
}

#[test]
fn live_inspection_deadline_includes_inherited_output_handles() {
    let mut command = Command::new("sh");
    // A descendant retains the output handles after the direct child exits.
    command.args(["-c", "sleep 1 & exit 0"]);
    let started = Instant::now();
    let error = output_with_timeout(&mut command, Duration::from_millis(50)).unwrap_err();
    assert!(error.contains("inspection timeout"), "{error}");
    assert!(started.elapsed() < Duration::from_millis(750));
}

#[test]
fn live_inspection_command_times_out_and_reaps_the_child() {
    let pid_file = env::temp_dir().join(format!(
        "tentaflake-inspect-pid-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            "printf '%s' $$ > \"$INSPECT_PID_FILE\"; while :; do :; done",
        ])
        .env("INSPECT_PID_FILE", &pid_file);
    let error = output_with_timeout(&mut command, Duration::from_secs(1)).unwrap_err();
    assert!(error.contains("inspection timeout"), "{error}");
    let pid = fs::read_to_string(&pid_file).unwrap();
    fs::remove_file(pid_file).unwrap();
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "child was not reaped"
    );
}

#[test]
fn broker_manifest_modes_must_match_the_network_label() {
    let state = parse_security_state(
            "manifest\t2\nhost\tbalanced\tfalse\ttrue\ttrue\ttrue\ttrue\t36\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy\n\
             agent\tcoding\tbalanced\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\t-\tfalse\t-\n",
        )
        .unwrap();
    let findings = security_findings(&state);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].id, "TFSEC-037");
    assert_eq!(findings[0].severity, "critical");
}

#[test]
fn security_inspection_targets_the_manifest_container_name() {
    let state = parse_security_state(
            "manifest\t2\nhost\tbalanced\tfalse\tfalse\ttrue\ttrue\ttrue\t36\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy\n\
             agent\tagent-fixture\tbalanced\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\tfalse\t-\tfalse\t-\n",
        )
        .unwrap();
    let agent = &state.agents[0];

    assert_eq!(agent.name, "agent-fixture");
    assert!(agent.declared_ports_absent.is_none());
    assert!(agent.declared_live_resources.is_none());
    assert_eq!(
        live_container_security_from_manifest(
            agent,
            Some(&serde_json::json!([])),
            "docker",
            Some("none"),
        ),
        LiveContainerState::Unknown
    );
    assert_eq!(
        inspect_arguments_for_agent("docker", agent),
        ["-n", "docker", "inspect", "agent-fixture"]
    );
}

#[test]
fn parses_current_live_evidence_manifest_fields() {
    let state = parse_security_state(concat!(
            "manifest\t2\nhost\tbalanced\tfalse\tfalse\ttrue\ttrue\ttrue\t36\nmanagement\ttailscale\ttrue\ttrue\ttailnet-policy\n",
            "agent\tagent-fixture\tbalanced\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\ttrue\tfalse\tfalse\t-\tfalse\t-",
            "\tnone\t[]\t",
            r#"{"/run":67108864,"/tmp":268435456,"/var/tmp":268435456}"#,
            "\ttrue\t",
            r#"{"memoryBytes":2147483648,"memorySwapBytes":2147483648,"nanoCpus":2000000000,"pidsLimit":512,"nofile":4096,"nproc":512}"#,
            "\t",
            r#"{"name":"runsc","path":"/nix/store/fixture/bin/runsc"}"#,
            "\n"
        ))
        .unwrap();
    let agent = &state.agents[0];

    assert_eq!(agent.broker_network.as_deref(), Some("none"));
    assert_eq!(
        agent.declared_mounts.as_deref(),
        Some(&[] as &[DeclaredMount])
    );
    assert_eq!(agent.declared_tmpfs, Some(test_declared_tmpfs()));
    assert_eq!(agent.declared_ports_absent, Some(true));
    assert_eq!(
        agent.declared_live_resources,
        Some(test_declared_live_resources())
    );
    assert_eq!(agent.declared_runtime, Some(test_declared_runtime("runsc")));
    let mut without_runtime = agent.clone();
    without_runtime.declared_runtime = None;
    assert_eq!(
        live_container_security_from_manifest(
            &without_runtime,
            Some(&serde_json::json!([])),
            "docker",
            Some("none"),
        ),
        LiveContainerState::Unknown
    );
    let privileged = serde_json::json!([{
        "State": {"Running": true},
        "HostConfig": {"Privileged": true}
    }]);
    assert_eq!(
        live_container_security_from_manifest(
            &without_runtime,
            Some(&privileged),
            "docker",
            Some("none"),
        ),
        LiveContainerState::Unsafe
    );

    let mut ports_declared = agent.clone();
    ports_declared.declared_ports_absent = Some(false);
    assert_eq!(
        live_container_security_from_manifest(&ports_declared, None, "docker", Some("none"),),
        LiveContainerState::Unsafe
    );
}

#[test]
fn dev_manifest_omits_strict_live_desired_fields() {
    let state = parse_security_state(
            "manifest\t2\nhost\tdev\ttrue\tfalse\tfalse\tfalse\tfalse\t36\nmanagement\ttailscale\tfalse\tfalse\tdisabled\n\
             agent\tdev-fixture\tdev\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\tfalse\t-\tfalse\t-\t-\t-\t-\t-\t-\n",
        )
        .unwrap();
    let agent = &state.agents[0];

    assert!(agent.broker_network.is_none());
    assert!(agent.declared_mounts.is_none());
    assert!(agent.declared_tmpfs.is_none());
    assert!(agent.declared_ports_absent.is_none());
    assert!(agent.declared_live_resources.is_none());
    assert_eq!(
        live_container_security_from_manifest(
            agent,
            Some(&serde_json::json!([])),
            "docker",
            Some("none"),
        ),
        LiveContainerState::Unknown
    );
}

#[test]
fn research_mount_requires_exact_readonly_declaration() {
    let declared = vec![DeclaredMount {
        source: "/run/tentaflake-research/agent-coding".into(),
        destination: "/run/tentaflake-research".into(),
        writable: false,
    }];
    let mounts = serde_json::json!([{"Type":"bind", "Source":declared[0].source, "Destination":declared[0].destination, "RW":false}]);
    assert_eq!(
        live_mounts_security(Some(&mounts), &declared),
        LiveContainerState::Secure
    );
    assert_eq!(
        live_mounts_security(Some(&mounts), &[]),
        LiveContainerState::Unsafe
    );
    for (field, value) in [
        (
            "Source",
            serde_json::json!("/run/tentaflake-research/agent-other"),
        ),
        (
            "Source",
            serde_json::json!("/run/tentaflake-research/agent-coding/.."),
        ),
        ("Destination", serde_json::json!("/run/other")),
        ("RW", serde_json::json!(true)),
    ] {
        let mut modified = mounts.clone();
        modified[0][field] = value;
        assert_eq!(
            live_mounts_security(Some(&modified), &declared),
            LiveContainerState::Unsafe
        );
    }
}

#[test]
fn declared_mount_manifest_is_closed_and_typed() {
    assert_eq!(
        parse_declared_mounts(
            r#"["/var/lib/tentaflake/agents/coding:/state:rw","/nix/store/config:/config:ro"]"#,
            2,
        )
        .unwrap(),
        Some(vec![
            DeclaredMount {
                source: "/nix/store/config".into(),
                destination: "/config".into(),
                writable: false,
            },
            DeclaredMount {
                source: "/var/lib/tentaflake/agents/coding".into(),
                destination: "/state".into(),
                writable: true,
            },
        ])
    );
    assert_eq!(parse_declared_mounts("-", 2).unwrap(), None);
    assert!(parse_declared_mounts(r#"["relative:/target:ro"]"#, 2).is_err());
    assert!(parse_declared_mounts(r#"["/source:/target:shared"]"#, 2).is_err());
}

fn test_declared_tmpfs() -> BTreeMap<String, u64> {
    BTreeMap::from([
        ("/run".into(), 64 * 1024 * 1024),
        ("/tmp".into(), 256 * 1024 * 1024),
        ("/var/tmp".into(), 256 * 1024 * 1024),
    ])
}

fn test_declared_live_resources() -> DeclaredLiveResources {
    DeclaredLiveResources {
        memory_bytes: 2 * 1024 * 1024 * 1024,
        memory_swap_bytes: 2 * 1024 * 1024 * 1024,
        nano_cpus: 2_000_000_000,
        pids_limit: 512,
        nofile: 4096,
        nproc: 512,
    }
}

fn test_declared_runtime(name: &str) -> DeclaredRuntime {
    DeclaredRuntime { name: name.into() }
}

#[test]
fn declared_runtime_is_exact_typed_and_never_inferred_from_a_name() {
    assert_eq!(parse_declared_runtime("-", 2).unwrap(), None);
    for name in ["runsc", "runsc-research", "runsc-pi-durable"] {
        let declared = test_declared_runtime(name);
        let path = format!("/nix/store/fixture/bin/{name}");
        let encoded = serde_json::json!({"name":name,"path":path}).to_string();
        assert_eq!(
            parse_declared_runtime(&encoded, 2).unwrap(),
            Some(declared.clone())
        );
        assert_eq!(
            live_runtime_security(Some(name), "docker", &declared),
            LiveContainerState::Secure
        );
        assert_eq!(
            live_runtime_security(Some(&path), "podman", &declared),
            LiveContainerState::Unknown
        );
        assert_eq!(
            live_runtime_security(None, "docker", &declared),
            LiveContainerState::Unknown
        );
        assert_eq!(
            live_runtime_security(Some(name), "unknown", &declared),
            LiveContainerState::Unknown
        );
        for other in [
            "runsc",
            "runsc-research",
            "runsc-pi-durable",
            "runc",
            "arbitrary",
        ] {
            if other != name {
                assert_eq!(
                    live_runtime_security(Some(other), "docker", &declared),
                    LiveContainerState::Unsafe
                );
                assert_eq!(
                    live_runtime_security(Some(other), "podman", &declared),
                    LiveContainerState::Unsafe
                );
            }
        }
        let unpinned = format!("/tmp/{name}");
        assert_eq!(
            live_runtime_security(Some(&unpinned), "podman", &declared),
            LiveContainerState::Unknown
        );
        let other_store = format!("/nix/store/other/bin/{name}");
        assert_eq!(
            live_runtime_security(Some(&other_store), "podman", &declared),
            LiveContainerState::Unknown
        );
        assert_eq!(
            live_runtime_security(Some(name), "podman", &declared),
            LiveContainerState::Unknown
        );
    }
    for encoded in [
        r#"{"name":"arbitrary","path":"/nix/store/fixture/bin/arbitrary"}"#,
        r#"{"name":"runsc-research","path":"/nix/store/fixture/bin/runsc"}"#,
        r#"{"name":"runsc","path":"/tmp/runsc"}"#,
        r#"{"name":"runsc","path":"/nix/store/../bin/runsc"}"#,
        r#"{"name":"runsc","path":"/nix/store/fixture/bin/runsc","args":["--host-uds=all"]}"#,
    ] {
        assert!(parse_declared_runtime(encoded, 2).is_err());
    }
}

#[test]
fn declared_tmpfs_manifest_is_closed_and_typed() {
    assert_eq!(
        parse_declared_tmpfs(
            r#"{"/run":67108864,"/tmp":268435456,"/var/tmp":268435456}"#,
            2,
        )
        .unwrap(),
        Some(test_declared_tmpfs())
    );
    assert_eq!(parse_declared_tmpfs("-", 2).unwrap(), None);
    assert!(parse_declared_tmpfs(r#"{"/run":1,"/tmp":1}"#, 2).is_err());
    assert!(parse_declared_tmpfs(r#"{"/run":1,"/tmp":1,"/var/tmp":0}"#, 2,).is_err());
}

#[test]
fn declared_live_resource_manifest_is_closed_and_typed() {
    let encoded = r#"{"memoryBytes":2147483648,"memorySwapBytes":2147483648,"nanoCpus":2000000000,"pidsLimit":512,"nofile":4096,"nproc":512}"#;
    assert_eq!(
        parse_declared_live_resources(encoded, 2).unwrap(),
        Some(test_declared_live_resources())
    );
    assert_eq!(parse_declared_live_resources("-", 2).unwrap(), None);
    assert!(
            parse_declared_live_resources(
                r#"{"memoryBytes":2147483648,"memorySwapBytes":2147483648,"nanoCpus":2000000000,"pidsLimit":512,"nofile":4096,"nproc":512,"extra":1}"#,
                2,
            )
            .is_err()
        );
    assert!(
            parse_declared_live_resources(
                r#"{"memoryBytes":2147483648,"memorySwapBytes":2147483648,"nanoCpus":2000000001,"pidsLimit":512,"nofile":4096,"nproc":512}"#,
                2,
            )
            .is_err()
        );
    assert!(
            parse_declared_live_resources(
                r#"{"memoryBytes":2147483648,"memorySwapBytes":2147483648,"nanoCpus":2000000000,"pidsLimit":512,"nofile":0,"nproc":512}"#,
                2,
            )
            .is_err()
        );
}

#[test]
fn rejects_insecure_live_container_inspect_state() {
    let declared_mounts = vec![DeclaredMount {
        source: "/var/lib/tentaflake/agents/coding".into(),
        destination: "/state".into(),
        writable: true,
    }];
    let declared_tmpfs = test_declared_tmpfs();
    let declared_live_resources = test_declared_live_resources();
    let mut inspect = serde_json::json!([{
        "AppArmorProfile": "docker-default",
        "State": { "Running": true },
        "Config": { "User": "10000:10000" },
        "NetworkSettings": {
            "Networks": { "none": {} },
            "Ports": {}
        },
        "HostConfig": {
            "Privileged": false,
            "PublishAllPorts": false,
            "PortBindings": {},
            "ReadonlyRootfs": true,
            "NetworkMode": "none",
            "Runtime": "runsc",
            "CapAdd": null,
            "CapDrop": ["ALL"],
            "SecurityOpt": ["no-new-privileges"],
            "Memory": 2147483648_u64,
            "MemorySwap": 2147483648_i64,
            "NanoCpus": 2000000000_i64,
            "PidsLimit": 512,
            "Ulimits": [
                { "Name": "nofile", "Soft": 4096, "Hard": 4096 },
                { "Name": "nproc", "Soft": 512, "Hard": 512 }
            ],
            "Tmpfs": {
                "/run": "rw,nosuid,nodev,noexec,size=64m",
                "/tmp": "rw,nosuid,nodev,noexec,size=256m",
                "/var/tmp": "rw,nosuid,nodev,noexec,size=256m"
            }
        },
        "Mounts": [
            {
                "Type": "bind",
                "Source": "/var/lib/tentaflake/agents/coding",
                "Destination": "/state",
                "RW": true
            }
        ]
    }]);
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Secure
    );
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            None,
        ),
        LiveContainerState::Unknown
    );
    let mut privileged_without_runtime = inspect.clone();
    privileged_without_runtime[0]["HostConfig"]["Privileged"] = serde_json::json!(true);
    assert_eq!(
        live_container_security(
            &privileged_without_runtime,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            None,
        ),
        LiveContainerState::Unsafe
    );
    let mut empty_none_network = inspect.clone();
    empty_none_network[0]["NetworkSettings"]["Networks"] = serde_json::json!({});
    assert_eq!(
        live_container_security(
            &empty_none_network,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Secure
    );

    let mut multiple_containers = inspect.clone();
    multiple_containers
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({}));
    assert_eq!(
        live_container_security(
            &multiple_containers,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );

    let mut published_all = inspect.clone();
    published_all[0]["HostConfig"]["PublishAllPorts"] = serde_json::json!(true);
    assert_eq!(
        live_container_security(
            &published_all,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let binding = serde_json::json!({
        "8080/tcp": [{ "HostIp": "0.0.0.0", "HostPort": "8080" }]
    });
    for (scope, field) in [("HostConfig", "PortBindings"), ("NetworkSettings", "Ports")] {
        let mut published_port = inspect.clone();
        published_port[0][scope][field] = binding.clone();
        assert_eq!(
            live_container_security(
                &published_port,
                "docker",
                "none",
                &declared_mounts,
                &declared_tmpfs,
                &declared_live_resources,
                Some(&test_declared_runtime("runsc")),
            ),
            LiveContainerState::Unsafe,
            "published port in {scope}.{field} was not rejected"
        );
    }
    let mut exposed_unpublished = inspect.clone();
    exposed_unpublished[0]["HostConfig"]["PortBindings"]["80/tcp"] = serde_json::Value::Null;
    exposed_unpublished[0]["NetworkSettings"]["Ports"]["80/tcp"] = serde_json::json!([]);
    assert_eq!(
        live_container_security(
            &exposed_unpublished,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Secure
    );
    for (scope, field) in [("HostConfig", "PortBindings"), ("NetworkSettings", "Ports")] {
        let mut missing_port_field = inspect.clone();
        missing_port_field[0][scope]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert_eq!(
            live_container_security(
                &missing_port_field,
                "docker",
                "none",
                &declared_mounts,
                &declared_tmpfs,
                &declared_live_resources,
                Some(&test_declared_runtime("runsc")),
            ),
            LiveContainerState::Unknown,
            "missing {scope}.{field} was not treated as unknown"
        );
    }
    let mut malformed_port_field = inspect.clone();
    malformed_port_field[0]["NetworkSettings"]["Ports"]["80/tcp"] = serde_json::json!("unexpected");
    assert_eq!(
        live_container_security(
            &malformed_port_field,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );

    let mut missing_publish_all = inspect.clone();
    missing_publish_all[0]["HostConfig"]
        .as_object_mut()
        .unwrap()
        .remove("PublishAllPorts");
    assert_eq!(
        live_container_security(
            &missing_publish_all,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );
    let mut missing_publish_with_binding = missing_publish_all.clone();
    missing_publish_with_binding[0]["NetworkSettings"]["Ports"] = binding.clone();
    assert_eq!(
        live_container_security(
            &missing_publish_with_binding,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );

    for (field, value) in [
        ("Memory", serde_json::json!(2147483649_u64)),
        ("MemorySwap", serde_json::json!(2147483649_u64)),
        ("NanoCpus", serde_json::json!(2000000001_u64)),
        ("PidsLimit", serde_json::json!(513_u64)),
    ] {
        let mut drifted_resource = inspect.clone();
        drifted_resource[0]["HostConfig"][field] = value;
        assert_eq!(
            live_container_security(
                &drifted_resource,
                "docker",
                "none",
                &declared_mounts,
                &declared_tmpfs,
                &declared_live_resources,
                Some(&test_declared_runtime("runsc")),
            ),
            LiveContainerState::Unsafe,
            "resource drift in {field} was not rejected"
        );
    }
    let mut missing_memory_with_pids_drift = inspect.clone();
    missing_memory_with_pids_drift[0]["HostConfig"]
        .as_object_mut()
        .unwrap()
        .remove("Memory");
    missing_memory_with_pids_drift[0]["HostConfig"]["PidsLimit"] = serde_json::json!(513);
    assert_eq!(
        live_container_security(
            &missing_memory_with_pids_drift,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );

    let mut drifted_nofile = inspect.clone();
    drifted_nofile[0]["HostConfig"]["Ulimits"][0]["Soft"] = serde_json::json!(4097);
    assert_eq!(
        live_container_security(
            &drifted_nofile,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let mut missing_ulimits = inspect.clone();
    missing_ulimits[0]["HostConfig"]
        .as_object_mut()
        .unwrap()
        .remove("Ulimits");
    assert_eq!(
        live_container_security(
            &missing_ulimits,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );
    let mut missing_ulimits_privileged = missing_ulimits.clone();
    missing_ulimits_privileged[0]["HostConfig"]["Privileged"] = serde_json::json!(true);
    assert_eq!(
        live_container_security(
            &missing_ulimits_privileged,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    for field in ["PidsLimit", "Ulimits"] {
        let mut null_resource_evidence = inspect.clone();
        null_resource_evidence[0]["HostConfig"][field] = serde_json::Value::Null;
        assert_eq!(
            live_container_security(
                &null_resource_evidence,
                "docker",
                "none",
                &declared_mounts,
                &declared_tmpfs,
                &declared_live_resources,
                Some(&test_declared_runtime("runsc")),
            ),
            LiveContainerState::Unsafe,
            "explicit null {field} evidence was not rejected"
        );
    }

    let mut false_nnp_without_options = inspect.clone();
    false_nnp_without_options[0]["HostConfig"]
        .as_object_mut()
        .unwrap()
        .remove("SecurityOpt");
    false_nnp_without_options[0]["HostConfig"]["NoNewPrivileges"] = serde_json::json!(false);
    assert_eq!(
        live_container_security(
            &false_nnp_without_options,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let mut true_nnp_without_options = false_nnp_without_options.clone();
    true_nnp_without_options[0]["HostConfig"]["NoNewPrivileges"] = serde_json::json!(true);
    assert_eq!(
        live_container_security(
            &true_nnp_without_options,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );
    let mut null_security_options = inspect.clone();
    null_security_options[0]["HostConfig"]["SecurityOpt"] = serde_json::Value::Null;
    assert_eq!(
        live_container_security(
            &null_security_options,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    for option in ["no-new-privileges:false", "seccomp:unconfined"] {
        let mut unsafe_security_option = inspect.clone();
        unsafe_security_option[0]["HostConfig"]["SecurityOpt"] =
            serde_json::json!(["no-new-privileges", option]);
        assert_eq!(
            live_container_security(
                &unsafe_security_option,
                "docker",
                "none",
                &declared_mounts,
                &declared_tmpfs,
                &declared_live_resources,
                Some(&test_declared_runtime("runsc")),
            ),
            LiveContainerState::Unsafe,
            "unsafe security option was not rejected: {option}"
        );
    }

    let mut missing_tmpfs = inspect.clone();
    missing_tmpfs[0]["HostConfig"]["Tmpfs"]
        .as_object_mut()
        .unwrap()
        .remove("/run");
    assert_eq!(
        live_container_security(
            &missing_tmpfs,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let mut extra_tmpfs = inspect.clone();
    extra_tmpfs[0]["HostConfig"]["Tmpfs"]["/cache"] =
        serde_json::json!("rw,nosuid,nodev,noexec,size=1m");
    assert_eq!(
        live_container_security(
            &extra_tmpfs,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    for options in [
        "rw,nosuid,nodev,exec,size=64m",
        "rw,suid,nodev,noexec,size=64m",
        "rw,nosuid,noexec,size=64m",
        "rw,nosuid,nodev,noexec,size=65m",
    ] {
        let mut drifted_tmpfs = inspect.clone();
        drifted_tmpfs[0]["HostConfig"]["Tmpfs"]["/run"] = serde_json::json!(options);
        assert_eq!(
            live_container_security(
                &drifted_tmpfs,
                "docker",
                "none",
                &declared_mounts,
                &declared_tmpfs,
                &declared_live_resources,
                Some(&test_declared_runtime("runsc")),
            ),
            LiveContainerState::Unsafe,
            "tmpfs drift was not rejected: {options}"
        );
    }
    let mut malformed_tmpfs = inspect.clone();
    malformed_tmpfs[0]["HostConfig"]["Tmpfs"]["/run"] =
        serde_json::json!("rw,nosuid,nodev,noexec,mystery,size=64m");
    assert_eq!(
        live_container_security(
            &malformed_tmpfs,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );
    let mut unknown_then_unsafe_tmpfs = inspect.clone();
    unknown_then_unsafe_tmpfs[0]["HostConfig"]["Tmpfs"]["/run"] =
        serde_json::json!(["unrecognized"]);
    unknown_then_unsafe_tmpfs[0]["HostConfig"]["Tmpfs"]["/tmp"] =
        serde_json::json!("rw,nosuid,nodev,exec,size=256m");
    assert_eq!(
        live_container_security(
            &unknown_then_unsafe_tmpfs,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let mut unknown_option_then_exec = inspect.clone();
    unknown_option_then_exec[0]["HostConfig"]["Tmpfs"]["/run"] =
        serde_json::json!("mystery,exec,rw,nosuid,nodev,noexec,size=64m");
    assert_eq!(
        live_container_security(
            &unknown_option_then_exec,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let mut null_tmpfs = inspect.clone();
    null_tmpfs[0]["HostConfig"]["Tmpfs"] = serde_json::Value::Null;
    assert_eq!(
        live_container_security(
            &null_tmpfs,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );

    inspect[0]["State"]["Running"] = serde_json::json!(false);
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );
    inspect[0]["State"]["Running"] = serde_json::json!(true);
    let mut missing_state = inspect.clone();
    missing_state[0].as_object_mut().unwrap().remove("State");
    assert_eq!(
        live_container_security(
            &missing_state,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );

    inspect[0]["HostConfig"]["NetworkMode"] = serde_json::json!("tf-unreviewed");
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    inspect[0]["HostConfig"]["NetworkMode"] = serde_json::json!("none");
    inspect[0]["HostConfig"]["Privileged"] = serde_json::json!(true);
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    inspect[0]["HostConfig"]["Privileged"] = serde_json::json!(false);
    let mut missing_readonly_privileged = inspect.clone();
    missing_readonly_privileged[0]["HostConfig"]
        .as_object_mut()
        .unwrap()
        .remove("ReadonlyRootfs");
    missing_readonly_privileged[0]["HostConfig"]["Privileged"] = serde_json::json!(true);
    assert_eq!(
        live_container_security(
            &missing_readonly_privileged,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );

    inspect[0]["Config"]["User"] = serde_json::json!("0:10000");
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    inspect[0]["Config"]["User"] = serde_json::json!("10000:10000");

    inspect[0]["NetworkSettings"]["Networks"]["unexpected"] = serde_json::json!({});
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    inspect[0]["NetworkSettings"]["Networks"]
        .as_object_mut()
        .unwrap()
        .remove("unexpected");

    inspect[0]["Mounts"][0]["Destination"] = serde_json::json!("/unexpected");
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    inspect[0]["Mounts"][0]["Destination"] = serde_json::json!("/state");
    inspect[0]["Mounts"][0]["RW"] = serde_json::json!(false);
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    inspect[0]["Mounts"][0]["RW"] = serde_json::json!(true);

    inspect[0]["Mounts"][0]["Source"] = serde_json::json!("/var/run/docker.sock");
    assert_eq!(
        live_container_security(
            &inspect,
            "docker",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
}

#[test]
fn parses_podman_live_container_security_state() {
    let declared_mounts = vec![DeclaredMount {
        source: "/var/lib/tentaflake/agents/assistant".into(),
        destination: "/state".into(),
        writable: true,
    }];
    let declared_tmpfs = test_declared_tmpfs();
    let declared_live_resources = test_declared_live_resources();
    let mut inspect = serde_json::json!([{
        "AppArmorProfile": "containers-default-0.57.0",
        "OCIRuntime": "runsc",
        "EffectiveCaps": [],
        "BoundingCaps": [],
        "State": { "Running": true },
        "Config": { "User": "65534:65534" },
        "NetworkSettings": {
            "Networks": { "tf-agent-assistant": {} },
            "Ports": {}
        },
        "HostConfig": {
            "Privileged": false,
            "PublishAllPorts": false,
            "PortBindings": {},
            "ReadonlyRootfs": true,
            "NetworkMode": "bridge",
            "CapAdd": null,
            "CapDrop": ["ALL"],
            "SecurityOpt": ["no-new-privileges"],
            "Memory": 2147483648_u64,
            "MemorySwap": 2147483648_i64,
            "CpuPeriod": 100000_i64,
            "CpuQuota": 200000_i64,
            "NanoCpus": 2000000000_i64,
            "PidsLimit": 512,
            "Ulimits": [
                { "Name": "RLIMIT_NOFILE", "Soft": 4096, "Hard": 4096 },
                { "Name": "RLIMIT_NPROC", "Soft": 512, "Hard": 512 }
            ],
            "Tmpfs": {
                "/run": "rw,nosuid,nodev,noexec,size=64m,rprivate,tmpcopyup",
                "/tmp": "rw,nosuid,nodev,noexec,size=256m,rprivate,tmpcopyup",
                "/var/tmp": "rw,nosuid,nodev,noexec,size=256m,rprivate,tmpcopyup"
            }
        },
        "Mounts": [
            {
                "Type": "bind",
                "Source": "/var/lib/tentaflake/agents/assistant",
                "Destination": "/state",
                "RW": true
            }
        ]
    }]);
    assert_eq!(
        live_container_security(
            &inspect,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );
    let mut missing_podman_propagation = inspect.clone();
    missing_podman_propagation[0]["HostConfig"]["Tmpfs"]["/run"] =
        serde_json::json!("rw,nosuid,nodev,noexec,size=64m,tmpcopyup");
    assert_eq!(
        live_container_security(
            &missing_podman_propagation,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let mut conflicting_podman_propagation = inspect.clone();
    conflicting_podman_propagation[0]["HostConfig"]["Tmpfs"]["/run"] =
        serde_json::json!("rw,nosuid,nodev,noexec,size=64m,shared,tmpcopyup");
    assert_eq!(
        live_container_security(
            &conflicting_podman_propagation,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );

    let mut missing_named_networks = inspect.clone();
    missing_named_networks[0]["NetworkSettings"]
        .as_object_mut()
        .unwrap()
        .remove("Networks");
    assert_eq!(
        live_container_security(
            &missing_named_networks,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );
    let mut additional_named_network = inspect.clone();
    additional_named_network[0]["NetworkSettings"]["Networks"]["unexpected"] =
        serde_json::json!({});
    assert_eq!(
        live_container_security(
            &additional_named_network,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let mut isolated_podman = inspect.clone();
    isolated_podman[0]["HostConfig"]["NetworkMode"] = serde_json::json!("none");
    isolated_podman[0]["NetworkSettings"]
        .as_object_mut()
        .unwrap()
        .remove("Networks");
    assert_eq!(
        live_container_security(
            &isolated_podman,
            "podman",
            "none",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );

    let mut inconsistent_podman_cpu = inspect.clone();
    inconsistent_podman_cpu[0]["HostConfig"]["CpuQuota"] = serde_json::json!(199999);
    assert_eq!(
        live_container_security(
            &inconsistent_podman_cpu,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    let mut drifted_podman_nproc = inspect.clone();
    drifted_podman_nproc[0]["HostConfig"]["Ulimits"][1]["Hard"] = serde_json::json!(513);
    assert_eq!(
        live_container_security(
            &drifted_podman_nproc,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );

    inspect[0]["EffectiveCaps"] = serde_json::json!(["CAP_NET_RAW"]);
    assert_eq!(
        live_container_security(
            &inspect,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unsafe
    );
    inspect[0]["EffectiveCaps"] = serde_json::json!([]);
    inspect[0]
        .as_object_mut()
        .unwrap()
        .remove("AppArmorProfile");
    assert_eq!(
        live_container_security(
            &inspect,
            "podman",
            "tf-agent-assistant",
            &declared_mounts,
            &declared_tmpfs,
            &declared_live_resources,
            Some(&test_declared_runtime("runsc")),
        ),
        LiveContainerState::Unknown
    );
}

#[test]
fn broker_network_inspect_must_be_exact_internal_bridge() {
    let docker = serde_json::json!([{
        "Name": "tf-coding",
        "Internal": true,
        "Driver": "bridge"
    }]);
    assert_eq!(
        live_broker_network_security(&docker, "docker", "tf-coding"),
        LiveContainerState::Secure
    );
    assert_eq!(
        network_inspect_arguments("docker", "tf-coding"),
        ["-n", "docker", "network", "inspect", "tf-coding"]
    );

    let mut external = docker.clone();
    external[0]["Internal"] = serde_json::json!(false);
    assert_eq!(
        live_broker_network_security(&external, "docker", "tf-coding"),
        LiveContainerState::Unsafe
    );
    let mut missing_internal = docker.clone();
    missing_internal[0]
        .as_object_mut()
        .unwrap()
        .remove("Internal");
    assert_eq!(
        live_broker_network_security(&missing_internal, "docker", "tf-coding"),
        LiveContainerState::Unknown
    );
    let mut missing_name_external = docker.clone();
    missing_name_external[0]
        .as_object_mut()
        .unwrap()
        .remove("Name");
    missing_name_external[0]["Internal"] = serde_json::json!(false);
    assert_eq!(
        live_broker_network_security(&missing_name_external, "docker", "tf-coding"),
        LiveContainerState::Unsafe
    );
    let mut missing_name_wrong_driver = docker.clone();
    missing_name_wrong_driver[0]
        .as_object_mut()
        .unwrap()
        .remove("Name");
    missing_name_wrong_driver[0]["Driver"] = serde_json::json!("host");
    assert_eq!(
        live_broker_network_security(&missing_name_wrong_driver, "docker", "tf-coding"),
        LiveContainerState::Unsafe
    );
    let mut wrong_name = docker.clone();
    wrong_name[0]["Name"] = serde_json::json!("tf-attacker");
    assert_eq!(
        live_broker_network_security(&wrong_name, "docker", "tf-coding"),
        LiveContainerState::Unsafe
    );
    let mut multiple = docker.clone();
    multiple.as_array_mut().unwrap().push(serde_json::json!({
        "Name": "tf-coding",
        "Internal": true,
        "Driver": "bridge"
    }));
    assert_eq!(
        live_broker_network_security(&multiple, "docker", "tf-coding"),
        LiveContainerState::Unsafe
    );

    let podman = serde_json::json!([{
        "name": "tf-coding",
        "internal": true,
        "driver": "bridge"
    }]);
    assert_eq!(
        live_broker_network_security(&podman, "podman", "tf-coding"),
        LiveContainerState::Secure
    );
}
