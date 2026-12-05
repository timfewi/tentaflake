//! `security doctor`: declared manifest parsing and bounded live OCI inspection.
use super::*;

pub(crate) fn security_doctor(config: &Config, mode: OutputMode) -> Result<u8, String> {
    let text = fs::read_to_string(&config.security_file)
        .map_err(|error| format!("cannot read {}: {error}", config.security_file.display()))?;
    let state = parse_security_state(&text)?;
    if state.profile != config.security_profile {
        return Err(format!(
            "security profile mismatch: cli.conf={}, manifest={}",
            config.security_profile, state.profile
        ));
    }
    let mut findings = security_findings(&state);
    findings.extend(security_live_findings(config, &state));
    if mode.json {
        print!(
            "{{\"profile\":\"{}\",\"findings\":[",
            json_escape(&state.profile)
        );
        for (index, finding) in findings.iter().enumerate() {
            if index != 0 {
                print!(",");
            }
            let agent = finding.agent.as_ref().map(|name| {
                if mode.hide {
                    "redacted".to_owned()
                } else {
                    name.clone()
                }
            });
            print!(
                "{{\"id\":\"{}\",\"severity\":\"{}\",\"agent\":{},\"explanation\":\"{}\",\"remediation\":\"{}\"}}",
                finding.id,
                finding.severity,
                agent.map_or("null".into(), |name| format!("\"{}\"", json_escape(&name))),
                json_escape(finding.explanation),
                json_escape(finding.remediation)
            );
        }
        println!("]}}");
    } else {
        println!("Tentaflake security doctor — {}", state.profile);
        if findings.is_empty() {
            println!("  ✓ no security findings");
        }
        for finding in &findings {
            let agent = finding.agent.as_deref().map_or(String::new(), |name| {
                format!(" [{}]", if mode.hide { "redacted" } else { name })
            });
            println!(
                "  {} {}{}: {}",
                finding.severity, finding.id, agent, finding.explanation
            );
            println!("    remediation: {}", finding.remediation);
        }
    }
    Ok(
        if findings
            .iter()
            .any(|finding| matches!(finding.severity, "critical" | "high"))
        {
            1
        } else {
            0
        },
    )
}

pub(crate) fn parse_security_state(text: &str) -> Result<SecurityState, String> {
    let mut state = None;
    let mut agents = Vec::new();
    let mut versioned = false;
    let mut record_seen = false;
    let mut management = None;
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.first() == Some(&"manifest") {
            if record_seen {
                return Err("security manifest header must be first and unique".into());
            }
            if fields.len() != 2 || fields[1] != "2" {
                return Err("unsupported security manifest version".into());
            }
            versioned = true;
            record_seen = true;
            continue;
        }
        record_seen = true;
        match fields.first().copied() {
            Some("host") if fields.len() == if versioned { 8 } else { 9 } => {
                if state.is_some() {
                    return Err("security manifest contains multiple host records".into());
                }
                let apparmor_index = if versioned {
                    4
                } else {
                    // Old manifests provide no typed management contract. Validate
                    // their local enable flag without treating it as proof.
                    parse_bool(fields[4], index + 1)?;
                    5
                };
                state = Some(SecurityState {
                    profile: fields[1].into(),
                    openssh_enabled: parse_bool(fields[2], index + 1)?,
                    broker_configured: parse_bool(fields[3], index + 1)?,
                    management: None,
                    apparmor_enabled: parse_bool(fields[apparmor_index], index + 1)?,
                    docker_group_absent: parse_bool(fields[apparmor_index + 1], index + 1)?,
                    backup_enabled: parse_bool(fields[apparmor_index + 2], index + 1)?,
                    backup_max_age_hours: fields[apparmor_index + 3].parse().map_err(|_| {
                        format!("invalid backup age on security manifest line {}", index + 1)
                    })?,
                    agents: Vec::new(),
                });
            }
            Some("management") if versioned && fields.len() == 5 => {
                if management.is_some() {
                    return Err("security manifest contains multiple management records".into());
                }
                let transport = match fields[1] {
                    "tailscale" => ManagementTransport::Tailscale,
                    _ => return Err("unsupported security manifest management transport".into()),
                };
                let ssh_policy = match fields[4] {
                    "tailnet-policy" => ManagementSshPolicy::TailnetPolicy,
                    "disabled" => ManagementSshPolicy::Disabled,
                    _ => return Err("unsupported security manifest management SSH policy".into()),
                };
                management = Some(ManagementState {
                    transport,
                    enabled: parse_bool(fields[2], index + 1)?,
                    private_connectivity: parse_bool(fields[3], index + 1)?,
                    ssh_policy,
                });
            }
            Some("agent") if (25..=31).contains(&fields.len()) => agents.push(SecurityAgent {
                name: fields[1].into(),
                profile: fields[2].into(),
                network_isolated: parse_bool(fields[3], index + 1)?,
                ports_private: parse_bool(fields[4], index + 1)?,
                unprivileged: parse_bool(fields[5], index + 1)?,
                non_root: parse_bool(fields[6], index + 1)?,
                capabilities_empty: parse_bool(fields[7], index + 1)?,
                no_new_privileges: parse_bool(fields[8], index + 1)?,
                read_only_root: parse_bool(fields[9], index + 1)?,
                mounts_safe: parse_bool(fields[10], index + 1)?,
                runsc: parse_bool(fields[11], index + 1)?,
                resources_limited: parse_bool(fields[12], index + 1)?,
                image_pinned: parse_bool(fields[13], index + 1)?,
                env_files_absent: parse_bool(fields[14], index + 1)?,
                disposable_worker: parse_bool(fields[15], index + 1)?,
                workspace_quota: parse_bool(fields[16], index + 1)?,
                seccomp_confined: parse_bool(fields[17], index + 1)?,
                apparmor_confined: parse_bool(fields[18], index + 1)?,
                provenance_gate_configured: parse_bool(fields[19], index + 1)?,
                brokered_egress: parse_bool(fields[20], index + 1)?,
                llm_broker_enabled: parse_bool(fields[21], index + 1)?,
                llm_broker_endpoint: parse_optional_socket(fields[22], index + 1)?,
                fetch_broker_enabled: parse_bool(fields[23], index + 1)?,
                fetch_broker_endpoint: parse_optional_socket(fields[24], index + 1)?,
                broker_network: fields
                    .get(25)
                    .map_or(Ok(None), |value| parse_optional_network(value, index + 1))?,
                declared_mounts: fields
                    .get(26)
                    .map(|value| parse_declared_mounts(value, index + 1))
                    .transpose()?
                    .flatten(),
                declared_tmpfs: fields
                    .get(27)
                    .map(|value| parse_declared_tmpfs(value, index + 1))
                    .transpose()?
                    .flatten(),
                declared_ports_absent: fields
                    .get(28)
                    .map(|value| parse_optional_bool(value, index + 1))
                    .transpose()?
                    .flatten(),
                declared_live_resources: fields
                    .get(29)
                    .map(|value| parse_declared_live_resources(value, index + 1))
                    .transpose()?
                    .flatten(),
                declared_runtime: fields
                    .get(30)
                    .map(|value| parse_declared_runtime(value, index + 1))
                    .transpose()?
                    .flatten(),
            }),
            _ => {
                return Err(format!(
                    "invalid security manifest record on line {}",
                    index + 1
                ));
            }
        }
    }
    let mut state = state.ok_or("security manifest has no host record")?;
    state.management = management;
    state.agents = agents;
    Ok(state)
}

pub(crate) fn parse_bool(value: &str, line: usize) -> Result<bool, String> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(format!("invalid boolean on security manifest line {line}")),
    }
}

pub(crate) fn parse_optional_bool(value: &str, line: usize) -> Result<Option<bool>, String> {
    if value == "-" {
        Ok(None)
    } else {
        parse_bool(value, line).map(Some)
    }
}

pub(crate) fn parse_optional_socket(
    value: &str,
    line: usize,
) -> Result<Option<SocketAddr>, String> {
    if value == "-" {
        Ok(None)
    } else {
        value
            .parse()
            .map(Some)
            .map_err(|_| format!("invalid broker endpoint on security manifest line {line}"))
    }
}

pub(crate) fn parse_optional_network(value: &str, line: usize) -> Result<Option<String>, String> {
    if value == "-" {
        return Ok(None);
    }
    let valid = !value.is_empty()
        && value.len() <= 63
        && value.bytes().enumerate().all(|(index, byte)| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || (index > 0 && byte == b'-')
        });
    if valid {
        Ok(Some(value.to_owned()))
    } else {
        Err(format!(
            "invalid broker network on security manifest line {line}"
        ))
    }
}

pub(crate) fn parse_declared_mounts(
    value: &str,
    line: usize,
) -> Result<Option<Vec<DeclaredMount>>, String> {
    if value == "-" {
        return Ok(None);
    }
    let volumes: Vec<String> = serde_json::from_str(value)
        .map_err(|_| format!("invalid declared-mount JSON on security manifest line {line}"))?;
    let mut mounts = Vec::with_capacity(volumes.len());
    for volume in volumes {
        let fields = volume.split(':').collect::<Vec<_>>();
        if !(2..=3).contains(&fields.len())
            || !fields[0].starts_with('/')
            || !fields[1].starts_with('/')
        {
            return Err(format!(
                "invalid declared mount on security manifest line {line}"
            ));
        }
        let writable = match fields.get(2).copied() {
            None | Some("rw") => true,
            Some("ro") => false,
            Some(_) => {
                return Err(format!(
                    "unsupported declared mount mode on security manifest line {line}"
                ));
            }
        };
        mounts.push(DeclaredMount {
            source: fields[0].to_owned(),
            destination: fields[1].to_owned(),
            writable,
        });
    }
    mounts.sort();
    if mounts.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(format!(
            "duplicate declared mount on security manifest line {line}"
        ));
    }
    Ok(Some(mounts))
}

pub(crate) fn parse_declared_tmpfs(
    value: &str,
    line: usize,
) -> Result<Option<BTreeMap<String, u64>>, String> {
    if value == "-" {
        return Ok(None);
    }
    let tmpfs: BTreeMap<String, u64> = serde_json::from_str(value)
        .map_err(|_| format!("invalid declared-tmpfs JSON on security manifest line {line}"))?;
    let expected_destinations = ["/run", "/tmp", "/var/tmp"];
    if tmpfs.len() != expected_destinations.len()
        || expected_destinations
            .iter()
            .any(|destination| !tmpfs.contains_key(*destination))
        || tmpfs.values().any(|size| *size == 0)
    {
        return Err(format!(
            "declared tmpfs set must contain positive sizes for /run, /tmp, and /var/tmp on security manifest line {line}"
        ));
    }
    Ok(Some(tmpfs))
}

pub(crate) fn parse_declared_live_resources(
    value: &str,
    line: usize,
) -> Result<Option<DeclaredLiveResources>, String> {
    if value == "-" {
        return Ok(None);
    }
    let parsed: serde_json::Value = serde_json::from_str(value).map_err(|_| {
        format!("invalid declared-live-resource JSON on security manifest line {line}")
    })?;
    let Some(fields) = parsed.as_object() else {
        return Err(format!(
            "declared live resources must be a JSON object on security manifest line {line}"
        ));
    };
    let expected_fields = [
        "memoryBytes",
        "memorySwapBytes",
        "nanoCpus",
        "pidsLimit",
        "nofile",
        "nproc",
    ];
    if fields.len() != expected_fields.len()
        || expected_fields
            .iter()
            .any(|field| !fields.contains_key(*field))
    {
        return Err(format!(
            "declared live resources have an invalid field set on security manifest line {line}"
        ));
    }
    let positive = |field: &str| {
        fields
            .get(field)
            .and_then(serde_json::Value::as_u64)
            .filter(|value| *value > 0)
            .ok_or_else(|| {
                format!(
                    "declared live resource `{field}` must be a positive integer on security manifest line {line}"
                )
            })
    };
    let resources = DeclaredLiveResources {
        memory_bytes: positive("memoryBytes")?,
        memory_swap_bytes: positive("memorySwapBytes")?,
        nano_cpus: positive("nanoCpus")?,
        pids_limit: positive("pidsLimit")?,
        nofile: positive("nofile")?,
        nproc: positive("nproc")?,
    };
    if resources.memory_bytes > MAX_CONTROLLER_MEMORY_BYTES
        || resources.memory_swap_bytes > MAX_CONTROLLER_MEMORY_BYTES
        || resources.memory_swap_bytes < resources.memory_bytes
        || resources.nano_cpus > MAX_CONTROLLER_NANO_CPUS
        || !resources.nano_cpus.is_multiple_of(10_000)
        || resources.nproc != resources.pids_limit
        || resources.pids_limit > i64::MAX as u64
        || resources.nofile > i64::MAX as u64
    {
        return Err(format!(
            "declared live resources violate controller bounds on security manifest line {line}"
        ));
    }
    Ok(Some(resources))
}

pub(crate) fn parse_declared_runtime(
    value: &str,
    line: usize,
) -> Result<Option<DeclaredRuntime>, String> {
    if value == "-" {
        return Ok(None);
    }
    let invalid = || format!("invalid declared runtime on security manifest line {line}");
    let parsed: serde_json::Value = serde_json::from_str(value).map_err(|_| invalid())?;
    let fields = parsed.as_object().ok_or_else(invalid)?;
    let name = fields.get("name").and_then(serde_json::Value::as_str);
    let path = fields.get("path").and_then(serde_json::Value::as_str);
    let (Some(name), Some(path)) = (name, path) else {
        return Err(invalid());
    };
    if fields.len() != 2
        || !matches!(name, "runsc" | "runsc-research" | "runsc-pi-durable")
        || !path.rsplit_once("/bin/").is_some_and(|(root, binary)| {
            binary == name
                && root.strip_prefix("/nix/store/").is_some_and(|item| {
                    !item.is_empty()
                        && item
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"+._-".contains(&byte))
                        && item != "."
                        && item != ".."
                })
        })
    {
        return Err(invalid());
    }
    Ok(Some(DeclaredRuntime {
        name: name.to_owned(),
    }))
}

pub(crate) fn security_findings(state: &SecurityState) -> Vec<Finding> {
    let mut findings = Vec::new();
    if state.profile == "dev" {
        findings.push(host_finding(
            "TFSEC-001",
            "high",
            "the dev profile is not a security boundary for untrusted 24/7 agents",
            "migrate to balanced and satisfy its fail-closed assertions",
        ));
    }
    if state.openssh_enabled {
        findings.push(host_finding(
            "TFSEC-015",
            "high",
            "OpenSSH is enabled; the secure management baseline requires its reviewed private SSH policy",
            "disable tentaflake.ssh or document and restrict the exceptional SSH path",
        ));
    }
    if !state.broker_configured && state.profile != "dev" {
        findings.push(host_finding(
            "TFSEC-013",
            "warning",
            "brokered egress is not configured; agents remain fail-closed with network=none",
            "configure the Phase B broker network before granting external connectivity",
        ));
    }
    match &state.management {
        None => findings.push(host_finding(
            "TFSEC-038",
            "warning",
            "the declared private management contract is unknown",
            "rebuild the host with the versioned management manifest; enrollment and effective remote policy require separate evidence",
        )),
        Some(management) if state.profile != "dev" => {
            if !management.enabled || !management.private_connectivity {
                findings.push(host_finding(
                    "TFSEC-019",
                    "critical",
                    "the declared private management transport is disabled or lacks private connectivity",
                    "enable the reviewed private management transport and verify its enrollment and access policy separately",
                ));
            }
            if management.ssh_policy == ManagementSshPolicy::Disabled {
                findings.push(host_finding(
                    "TFSEC-039",
                    "critical",
                    "the declared private management SSH policy is disabled",
                    "enable the reviewed private SSH policy and verify the operator's effective access separately",
                ));
            }
        }
        Some(_) => {}
    }
    if !state.apparmor_enabled && state.profile != "dev" {
        findings.push(host_finding(
            "TFSEC-017",
            "critical",
            "AppArmor is disabled on a secure-profile host",
            "enable tentaflake hardening and AppArmor before running agents",
        ));
    }
    if !state.docker_group_absent && state.profile != "dev" {
        findings.push(host_finding(
            "TFSEC-018",
            "critical",
            "the administrative user belongs to the root-equivalent Docker group",
            "remove Docker-group membership and use the narrow sudo-backed CLI path",
        ));
    }
    if !state.backup_enabled && state.profile != "dev" {
        findings.push(host_finding(
            "TFSEC-026",
            "warning",
            "encrypted state/audit backups are not configured",
            "configure tentaflake.backup with explicit state and broker paths plus runtime-only Restic credentials",
        ));
    }
    for agent in &state.agents {
        if agent.brokered_egress != (agent.llm_broker_enabled || agent.fetch_broker_enabled)
            || agent.llm_broker_enabled != agent.llm_broker_endpoint.is_some()
            || agent.fetch_broker_enabled != agent.fetch_broker_endpoint.is_some()
        {
            findings.push(agent_finding(
                "TFSEC-037",
                "critical",
                agent,
                "broker network label, enabled modes, and declared health endpoints are inconsistent",
                "rebuild the agent and broker from one exact tentaflake.broker.agents policy",
            ));
        }
        if agent.profile != state.profile {
            findings.push(agent_finding(
                "TFSEC-016",
                "critical",
                agent,
                "agent and host security profiles differ",
                "rebuild the agent from the selected host security profile",
            ));
        }
        check_agent(
            &mut findings,
            agent.network_isolated,
            "TFSEC-002",
            "critical",
            agent,
            "agent has direct or unreviewed network access",
            "use network=none or exactly one isolated internal broker network",
        );
        check_agent(
            &mut findings,
            agent.ports_private,
            "TFSEC-003",
            "critical",
            agent,
            "agent publishes a non-loopback port",
            "remove the publication or bind an authenticated operator service to loopback",
        );
        check_agent(
            &mut findings,
            agent.unprivileged,
            "TFSEC-004",
            "critical",
            agent,
            "agent container is privileged",
            "remove privileged mode",
        );
        check_agent(
            &mut findings,
            agent.non_root,
            "TFSEC-005",
            "critical",
            agent,
            "agent container user is root or unspecified",
            "set an explicit non-root UID and GID",
        );
        check_agent(
            &mut findings,
            agent.capabilities_empty,
            "TFSEC-006",
            "critical",
            agent,
            "agent has added Linux capabilities",
            "drop all capabilities and justify any future exception separately",
        );
        check_agent(
            &mut findings,
            agent.no_new_privileges,
            "TFSEC-007",
            "high",
            agent,
            "no-new-privileges is missing",
            "enable the OCI no-new-privileges security option",
        );
        check_agent(
            &mut findings,
            agent.read_only_root,
            "TFSEC-008",
            "high",
            agent,
            "container root filesystem is writable",
            "enable read-only root and use bounded tmpfs/state mounts",
        );
        check_agent(
            &mut findings,
            agent.mounts_safe,
            "TFSEC-009",
            "critical",
            agent,
            "agent has a sensitive host or runtime-socket mount",
            "remove the mount and expose only explicit state/workspace paths",
        );
        check_agent(
            &mut findings,
            agent.resources_limited,
            "TFSEC-010",
            "high",
            agent,
            "one or more CPU, memory, swap, PID, or ulimit controls are missing",
            "restore the balanced resource controls",
        );
        check_agent(
            &mut findings,
            agent.runsc,
            "TFSEC-011",
            "critical",
            agent,
            "the gVisor runsc runtime is missing",
            "install the declarative gVisor runtime; never fall back silently to runc",
        );
        check_agent(
            &mut findings,
            agent.image_pinned,
            "TFSEC-012",
            "high",
            agent,
            "container image is not pinned to a SHA-256 digest",
            "pin the reviewed image digest",
        );
        check_agent(
            &mut findings,
            agent.env_files_absent,
            "TFSEC-014",
            "critical",
            agent,
            "agent receives an environment file that may contain real credentials",
            "move provider and infrastructure credentials to the broker",
        );
        if state.profile != "dev" {
            check_agent(
                &mut findings,
                agent.disposable_worker,
                "TFSEC-020",
                "high",
                agent,
                "agent has no disposable tool-worker boundary for untrusted code",
                "enable tentaflake.worker.agents.<container> and route shell, build, and foreign-code jobs through its inbox",
            );
            check_agent(
                &mut findings,
                agent.workspace_quota,
                "TFSEC-021",
                "high",
                agent,
                "agent persistent workspace has no managed hard size ceiling",
                "enable tentaflake.workspaceQuota.agents.<container> after explicitly migrating any existing workspace",
            );
            check_agent(
                &mut findings,
                agent.seccomp_confined,
                "TFSEC-022",
                "critical",
                agent,
                "container seccomp policy is unconfined or missing",
                "restore the runtime default seccomp profile and remove every unconfined override",
            );
            check_agent(
                &mut findings,
                agent.apparmor_confined,
                "TFSEC-023",
                "critical",
                agent,
                "container has no enforced AppArmor profile",
                "enable host AppArmor and the runtime default container profile",
            );
            check_agent(
                &mut findings,
                agent.provenance_gate_configured,
                "TFSEC-024",
                "warning",
                agent,
                "the pinned image has no configured publisher-signature verification gate",
                "record the upstream Cosign identity or public key and configure tentaflake.imageProvenance.agents.<container>",
            );
        }
    }
    findings
}

pub(crate) fn security_live_findings(config: &Config, state: &SecurityState) -> Vec<Finding> {
    if state.profile == "dev" {
        return Vec::new();
    }
    let mut findings = Vec::new();

    match output("df", &["-P", "/"]) {
        Ok(result) if result.status.success() => {
            match parse_disk_percent(&String::from_utf8_lossy(&result.stdout)) {
                Some(percent) if percent >= 90 => findings.push(host_finding(
                    "TFSEC-031",
                    "critical",
                    "root filesystem usage is at or above 90 percent",
                    "stop affected agents if needed, preserve evidence, and free or extend reviewed storage before resuming",
                )),
                Some(_) => {}
                None => findings.push(host_finding(
                    "TFSEC-032",
                    "warning",
                    "root filesystem pressure could not be parsed",
                    "run df -P / from the operator path and verify capacity monitoring",
                )),
            }
        }
        _ => findings.push(host_finding(
            "TFSEC-032",
            "warning",
            "root filesystem pressure could not be inspected",
            "run df -P / from the operator path and verify capacity monitoring",
        )),
    }

    // Unknown legacy declarations cannot establish authority, but must not
    // suppress the existing live public-exposure check.
    if state.management.as_ref().is_none_or(|management| {
        management.enabled && management.transport == ManagementTransport::Tailscale
    }) {
        match output("tailscale", &["serve", "status", "--json"]) {
            Ok(result) if result.status.success() => {
                match serde_json::from_slice::<serde_json::Value>(&result.stdout) {
                    Ok(value) => {
                        if json_has_truthy_key(&value, "funnel") {
                            findings.push(host_finding(
                                "TFSEC-029",
                                "critical",
                                "Tailscale Funnel is active on the secure management host",
                                "disable Funnel and keep management services private to a restrictive tailnet policy",
                            ));
                        } else if json_is_nonempty(&value) {
                            findings.push(host_finding(
                                "TFSEC-030",
                                "warning",
                                "Tailscale Serve has an active local configuration",
                                "verify every served handler is intentional, authenticated, and covered by restrictive grants",
                            ));
                        }
                    }
                    Err(_) => findings.push(host_finding(
                        "TFSEC-028",
                        "warning",
                        "active Tailscale Serve/Funnel state returned invalid JSON",
                        "run tailscale serve status --json from the operator path and inspect the exact state",
                    )),
                }
            }
            _ => findings.push(host_finding(
                "TFSEC-028",
                "warning",
                "active Tailscale Serve/Funnel state could not be inspected",
                "run tailscale serve status --json from the operator path; blocked or unknown evidence is not green",
            )),
        }
    }

    if state.backup_enabled {
        let stamp = Path::new("/var/lib/tentaflake-backup/last-success");
        let fresh = fs::metadata(stamp)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age.as_secs() <= state.backup_max_age_hours.saturating_mul(3600));
        if !fresh {
            findings.push(host_finding(
                "TFSEC-027",
                "warning",
                "the last successful Restic backup is missing or stale",
                "inspect restic-backups-tentaflake.service, run the approved backup/check flow, and perform a restore drill",
            ));
        }
    }

    let broker_endpoints = state
        .agents
        .iter()
        .flat_map(|agent| [agent.llm_broker_endpoint, agent.fetch_broker_endpoint])
        .flatten()
        .collect::<Vec<_>>();
    let mut broker_health = probe_broker_health_bounded(&broker_endpoints).into_iter();

    for agent in &state.agents {
        for _endpoint in [agent.llm_broker_endpoint, agent.fetch_broker_endpoint]
            .into_iter()
            .flatten()
        {
            match broker_health.next().unwrap_or(BrokerHealth::Unavailable) {
                BrokerHealth::Ready => {}
                BrokerHealth::Unavailable => findings.push(agent_finding(
                    "TFSEC-035",
                    "warning",
                    agent,
                    "a configured broker health endpoint could not be reached",
                    "inspect the exact broker unit and /healthz from the host; unavailable runtime evidence is not green",
                )),
                BrokerHealth::Unhealthy => findings.push(agent_finding(
                    "TFSEC-036",
                    "high",
                    agent,
                    "a configured broker answered but did not report credential, policy, and audit readiness",
                    "stop the affected controller and repair its broker credentials, policy, state, or audit path before restart",
                )),
            }
        }

        let mut command = Command::new("sudo");
        command.args(inspect_arguments_for_agent(&config.backend, agent));
        match output_with_timeout(&mut command, LIVE_INSPECTION_TIMEOUT) {
            Ok(result) if result.status.success() => {
                let expected_network = if agent.brokered_egress {
                    agent.broker_network.as_deref()
                } else {
                    Some("none")
                };
                let container_value =
                    serde_json::from_slice::<serde_json::Value>(&result.stdout).ok();
                let mut live_state = live_container_security_from_manifest(
                    agent,
                    container_value.as_ref(),
                    &config.backend,
                    expected_network,
                );
                if live_state != LiveContainerState::Unsafe && agent.brokered_egress {
                    let network_state = match agent.broker_network.as_deref() {
                        Some(network) => {
                            let mut network_command = Command::new("sudo");
                            network_command.args(network_inspect_arguments(&config.backend, network));
                            match output_with_timeout(
                                &mut network_command,
                                LIVE_INSPECTION_TIMEOUT,
                            ) {
                                Ok(network_result) if network_result.status.success() => {
                                    serde_json::from_slice::<serde_json::Value>(
                                        &network_result.stdout,
                                    )
                                    .ok()
                                    .map_or(LiveContainerState::Unknown, |network_value| {
                                        live_broker_network_security(
                                            &network_value,
                                            &config.backend,
                                            network,
                                        )
                                    })
                                }
                                _ => LiveContainerState::Unknown,
                            }
                        }
                        None => LiveContainerState::Unknown,
                    };
                    live_state = merge_live_state(live_state, network_state);
                }
                match live_state {
                    LiveContainerState::Secure => {}
                    LiveContainerState::Unsafe => findings.push(agent_finding(
                        "TFSEC-034",
                        "critical",
                        agent,
                        "live OCI state differs from one or more secure capsule invariants",
                        "stop the exact agent, inspect the backend JSON, and rebuild the declared capsule before restart",
                    )),
                    LiveContainerState::Unknown => findings.push(agent_finding(
                        "TFSEC-033",
                        "warning",
                        agent,
                        "live OCI state was returned but its security fields were incomplete or unrecognized",
                        "inspect the exact backend JSON and keep the live posture unknown until every invariant is accounted for",
                    )),
                }
            }
            _ => findings.push(agent_finding(
                "TFSEC-033",
                "warning",
                agent,
                "live OCI state could not be inspected without prompting",
                "run the security doctor through an approved root/operator path; unavailable live evidence is not green",
            )),
        }
    }

    findings
}

pub(crate) fn inspect_arguments_for_agent<'a>(
    backend: &'a str,
    agent: &'a SecurityAgent,
) -> [&'a str; 4] {
    inspect_arguments(backend, &agent.name)
}

pub(crate) fn inspect_arguments<'a>(backend: &'a str, container: &'a str) -> [&'a str; 4] {
    ["-n", backend, "inspect", container]
}

pub(crate) fn network_inspect_arguments<'a>(backend: &'a str, network: &'a str) -> [&'a str; 5] {
    ["-n", backend, "network", "inspect", network]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BrokerHealth {
    Ready,
    Unavailable,
    Unhealthy,
}

pub(crate) fn probe_broker_health(endpoint: SocketAddr) -> BrokerHealth {
    let timeout = std::time::Duration::from_secs(2);
    let Ok(mut stream) = TcpStream::connect_timeout(&endpoint, timeout) else {
        return BrokerHealth::Unavailable;
    };
    if stream.set_read_timeout(Some(timeout)).is_err()
        || stream.set_write_timeout(Some(timeout)).is_err()
    {
        return BrokerHealth::Unavailable;
    }
    let request = format!(
        "GET /healthz HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        endpoint.ip()
    );
    if stream.write_all(request.as_bytes()).is_err() {
        return BrokerHealth::Unavailable;
    }
    let mut response = Vec::new();
    if stream.take(8193).read_to_end(&mut response).is_err() || response.len() > 8192 {
        return BrokerHealth::Unavailable;
    }
    let response = String::from_utf8_lossy(&response);
    let status_ready =
        response.starts_with("HTTP/1.1 200 ") || response.starts_with("HTTP/1.0 200 ");
    if status_ready && response.contains("\"status\":\"ready\"") {
        BrokerHealth::Ready
    } else {
        BrokerHealth::Unhealthy
    }
}

pub(crate) fn probe_broker_health_bounded(endpoints: &[SocketAddr]) -> Vec<BrokerHealth> {
    endpoints
        .chunks(MAX_PARALLEL_BROKER_HEALTH_PROBES)
        .flat_map(|batch| {
            std::thread::scope(|scope| {
                let handles = batch
                    .iter()
                    .map(|endpoint| scope.spawn(move || probe_broker_health(*endpoint)))
                    .collect::<Vec<_>>();
                handles
                    .into_iter()
                    .map(|handle| handle.join().unwrap_or(BrokerHealth::Unavailable))
                    .collect::<Vec<_>>()
            })
        })
        .collect()
}

pub(crate) fn parse_disk_percent(text: &str) -> Option<u8> {
    text.lines()
        .nth(1)
        .and_then(|line| line.split_whitespace().nth(4))
        .and_then(|value| value.trim_end_matches('%').parse().ok())
}

pub(crate) fn json_is_nonempty(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(value) => *value,
        serde_json::Value::Number(value) => value.as_u64().is_some_and(|value| value != 0),
        serde_json::Value::String(value) => !value.is_empty(),
        serde_json::Value::Array(value) => value.iter().any(json_is_nonempty),
        serde_json::Value::Object(value) => value.values().any(json_is_nonempty),
    }
}

pub(crate) fn json_has_truthy_key(value: &serde_json::Value, needle: &str) -> bool {
    match value {
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| json_has_truthy_key(value, needle)),
        serde_json::Value::Object(values) => values.iter().any(|(key, value)| {
            (key.to_ascii_lowercase().contains(needle) && json_is_nonempty(value))
                || json_has_truthy_key(value, needle)
        }),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LiveContainerState {
    Secure,
    Unsafe,
    Unknown,
}

pub(crate) fn live_container_security_from_manifest(
    agent: &SecurityAgent,
    value: Option<&serde_json::Value>,
    backend: &str,
    expected_network: Option<&str>,
) -> LiveContainerState {
    match (
        agent.declared_ports_absent,
        agent.declared_mounts.as_deref(),
        agent.declared_tmpfs.as_ref(),
        agent.declared_live_resources.as_ref(),
        agent.declared_runtime.as_ref(),
        value,
        expected_network,
    ) {
        (Some(false), _, _, _, _, _, _) => LiveContainerState::Unsafe,
        (
            Some(true),
            Some(mounts),
            Some(tmpfs),
            Some(resources),
            runtime,
            Some(value),
            Some(network),
        ) => live_container_security(value, backend, network, mounts, tmpfs, resources, runtime),
        _ => LiveContainerState::Unknown,
    }
}

pub(crate) fn live_container_security(
    value: &serde_json::Value,
    backend: &str,
    expected_network: &str,
    declared_mounts: &[DeclaredMount],
    declared_tmpfs: &BTreeMap<String, u64>,
    declared_live_resources: &DeclaredLiveResources,
    declared_runtime: Option<&DeclaredRuntime>,
) -> LiveContainerState {
    let Some(containers) = value.as_array() else {
        return LiveContainerState::Unknown;
    };
    if containers.len() != 1 {
        return LiveContainerState::Unknown;
    }
    let Some(container) = containers.first().and_then(serde_json::Value::as_object) else {
        return LiveContainerState::Unknown;
    };
    let Some(true) = container
        .get("State")
        .and_then(serde_json::Value::as_object)
        .and_then(|state| state.get("Running"))
        .and_then(serde_json::Value::as_bool)
    else {
        return LiveContainerState::Unknown;
    };
    live_observed_security_drift(
        container,
        backend,
        expected_network,
        declared_mounts,
        declared_tmpfs,
        declared_live_resources,
        declared_runtime,
    )
}

pub(crate) fn live_expected_bool_security(
    value: Option<&serde_json::Value>,
    expected: bool,
) -> LiveContainerState {
    match value.and_then(serde_json::Value::as_bool) {
        Some(value) if value == expected => LiveContainerState::Secure,
        Some(_) => LiveContainerState::Unsafe,
        None => LiveContainerState::Unknown,
    }
}

pub(crate) fn live_network_attachment_security(
    network_settings: Option<&serde_json::Map<String, serde_json::Value>>,
    backend: &str,
    expected_network: &str,
) -> LiveContainerState {
    let Some(network_settings) = network_settings else {
        return LiveContainerState::Unknown;
    };
    match network_settings.get("Networks") {
        Some(serde_json::Value::Object(networks)) if expected_network == "none" => {
            if networks.is_empty() || (networks.len() == 1 && networks.contains_key("none")) {
                LiveContainerState::Secure
            } else {
                LiveContainerState::Unsafe
            }
        }
        Some(serde_json::Value::Object(networks)) => {
            if networks.len() == 1 && networks.contains_key(expected_network) {
                LiveContainerState::Secure
            } else {
                LiveContainerState::Unsafe
            }
        }
        None | Some(serde_json::Value::Null)
            if backend == "podman" && expected_network == "none" =>
        {
            LiveContainerState::Secure
        }
        _ => LiveContainerState::Unknown,
    }
}

pub(crate) fn live_security_options_security(
    host: Option<&serde_json::Map<String, serde_json::Value>>,
) -> LiveContainerState {
    let Some(host) = host else {
        return LiveContainerState::Unknown;
    };
    let explicit_no_new_privileges = match host.get("NoNewPrivileges") {
        Some(serde_json::Value::Bool(value)) => Some(*value),
        _ => None,
    };
    let options = match host.get("SecurityOpt") {
        Some(serde_json::Value::Array(options)) => options.as_slice(),
        Some(serde_json::Value::Null) => &[],
        _ => {
            return match explicit_no_new_privileges {
                Some(false) => LiveContainerState::Unsafe,
                _ => LiveContainerState::Unknown,
            };
        }
    };

    let mut state = match host.get("NoNewPrivileges") {
        Some(serde_json::Value::Bool(false)) => LiveContainerState::Unsafe,
        Some(serde_json::Value::Bool(true)) | None => LiveContainerState::Secure,
        Some(_) => LiveContainerState::Unknown,
    };
    let mut no_new_privileges = explicit_no_new_privileges == Some(true);
    for option in options {
        let Some(option) = option.as_str() else {
            state = merge_live_state(state, LiveContainerState::Unknown);
            continue;
        };
        match option {
            "no-new-privileges" | "no-new-privileges=true" | "no-new-privileges:true" => {
                no_new_privileges = true
            }
            "no-new-privileges=false"
            | "no-new-privileges:false"
            | "seccomp=unconfined"
            | "seccomp:unconfined"
            | "apparmor=unconfined"
            | "apparmor:unconfined" => {
                state = merge_live_state(state, LiveContainerState::Unsafe);
            }
            _ => {}
        }
    }
    if !no_new_privileges {
        state = merge_live_state(state, LiveContainerState::Unsafe);
    }
    state
}

pub(crate) fn live_mounts_security(
    value: Option<&serde_json::Value>,
    declared_mounts: &[DeclaredMount],
) -> LiveContainerState {
    let Some(mounts) = value.and_then(serde_json::Value::as_array) else {
        return LiveContainerState::Unknown;
    };
    let mut state = LiveContainerState::Secure;
    let mut complete = true;
    let mut observed_mounts = Vec::new();
    for mount in mounts {
        let Some(mount) = mount.as_object() else {
            complete = false;
            state = merge_live_state(state, LiveContainerState::Unknown);
            continue;
        };
        if mount.get("Type").and_then(serde_json::Value::as_str) == Some("tmpfs") {
            continue;
        }
        let source = mount.get("Source").and_then(serde_json::Value::as_str);
        if source.is_some_and(live_mount_source_is_sensitive)
            && !live_research_mount_is_safe(
                source,
                mount.get("Destination").and_then(serde_json::Value::as_str),
                mount.get("RW").and_then(serde_json::Value::as_bool),
            )
        {
            state = merge_live_state(state, LiveContainerState::Unsafe);
        }
        let destination = mount.get("Destination").and_then(serde_json::Value::as_str);
        let writable = mount.get("RW").and_then(serde_json::Value::as_bool);
        match (source, destination, writable) {
            (Some(source), Some(destination), Some(writable)) => {
                observed_mounts.push(DeclaredMount {
                    source: source.to_owned(),
                    destination: destination.to_owned(),
                    writable,
                });
            }
            _ => {
                complete = false;
                state = merge_live_state(state, LiveContainerState::Unknown);
            }
        }
    }
    observed_mounts.sort();
    let mut expected_mounts = declared_mounts.to_vec();
    expected_mounts.sort();
    let set_state = if complete {
        if observed_mounts == expected_mounts {
            LiveContainerState::Secure
        } else {
            LiveContainerState::Unsafe
        }
    } else if observed_mounts
        .iter()
        .any(|mount| !expected_mounts.contains(mount))
    {
        LiveContainerState::Unsafe
    } else {
        LiveContainerState::Unknown
    };
    merge_live_state(state, set_state)
}

pub(crate) fn live_capabilities_security(
    container: &serde_json::Map<String, serde_json::Value>,
    host: Option<&serde_json::Map<String, serde_json::Value>>,
    backend: &str,
) -> LiveContainerState {
    if backend == "podman" {
        return ["EffectiveCaps", "BoundingCaps"]
            .into_iter()
            .map(
                |field| match container.get(field).and_then(serde_json::Value::as_array) {
                    Some(values) if values.is_empty() => LiveContainerState::Secure,
                    Some(_) => LiveContainerState::Unsafe,
                    None => LiveContainerState::Unknown,
                },
            )
            .fold(LiveContainerState::Secure, merge_live_state);
    }
    let Some(host) = host else {
        return LiveContainerState::Unknown;
    };
    let cap_add = match host.get("CapAdd") {
        Some(serde_json::Value::Null) => LiveContainerState::Secure,
        Some(serde_json::Value::Array(values)) if values.is_empty() => LiveContainerState::Secure,
        Some(serde_json::Value::Array(_)) => LiveContainerState::Unsafe,
        _ => LiveContainerState::Unknown,
    };
    let cap_drop = match host.get("CapDrop").and_then(serde_json::Value::as_array) {
        Some(values) => {
            let mut state = LiveContainerState::Secure;
            let mut has_all = false;
            for value in values {
                match value.as_str() {
                    Some(value) => has_all |= value.eq_ignore_ascii_case("all"),
                    None => state = merge_live_state(state, LiveContainerState::Unknown),
                }
            }
            if !has_all {
                state = merge_live_state(state, LiveContainerState::Unsafe);
            }
            state
        }
        None => LiveContainerState::Unknown,
    };
    merge_live_state(cap_add, cap_drop)
}

pub(crate) fn live_apparmor_security(
    container: &serde_json::Map<String, serde_json::Value>,
    backend: &str,
) -> LiveContainerState {
    match (
        backend,
        container
            .get("AppArmorProfile")
            .and_then(serde_json::Value::as_str),
    ) {
        ("docker", Some("docker-default")) => LiveContainerState::Secure,
        ("docker", Some(_)) => LiveContainerState::Unsafe,
        ("podman", Some(profile)) if !profile.is_empty() && profile != "unconfined" => {
            LiveContainerState::Secure
        }
        ("podman", Some(_)) => LiveContainerState::Unsafe,
        _ => LiveContainerState::Unknown,
    }
}

pub(crate) fn live_observed_security_drift(
    container: &serde_json::Map<String, serde_json::Value>,
    backend: &str,
    expected_network: &str,
    declared_mounts: &[DeclaredMount],
    declared_tmpfs: &BTreeMap<String, u64>,
    declared_live_resources: &DeclaredLiveResources,
    declared_runtime: Option<&DeclaredRuntime>,
) -> LiveContainerState {
    let network_settings = container
        .get("NetworkSettings")
        .and_then(serde_json::Value::as_object);
    let host = container
        .get("HostConfig")
        .and_then(serde_json::Value::as_object);
    let mut state = live_network_attachment_security(network_settings, backend, expected_network);
    state = merge_live_state(state, live_port_bindings_security(host, network_settings));

    if let Some(host) = host {
        let tmpfs = match host.get("Tmpfs") {
            Some(serde_json::Value::Object(tmpfs)) => {
                live_tmpfs_set_security(tmpfs, declared_tmpfs, backend)
            }
            None | Some(serde_json::Value::Null) => LiveContainerState::Unsafe,
            Some(_) => LiveContainerState::Unknown,
        };
        state = merge_live_state(state, tmpfs);
        state = merge_live_state(
            state,
            live_resource_limits_security(host, backend, declared_live_resources),
        );
    } else {
        state = merge_live_state(state, LiveContainerState::Unknown);
    }

    state = merge_live_state(
        state,
        live_expected_bool_security(host.and_then(|host| host.get("Privileged")), false),
    );
    state = merge_live_state(
        state,
        live_expected_bool_security(host.and_then(|host| host.get("ReadonlyRootfs")), true),
    );
    let network_mode = match host
        .and_then(|host| host.get("NetworkMode"))
        .and_then(serde_json::Value::as_str)
    {
        Some("none") if expected_network == "none" => LiveContainerState::Secure,
        Some("bridge") if expected_network != "none" && backend == "podman" => {
            LiveContainerState::Secure
        }
        Some(network) if expected_network != "none" && network == expected_network => {
            LiveContainerState::Secure
        }
        Some(_) => LiveContainerState::Unsafe,
        None => LiveContainerState::Unknown,
    };
    state = merge_live_state(state, network_mode);

    let user = match container
        .get("Config")
        .and_then(serde_json::Value::as_object)
        .and_then(|config| config.get("User"))
        .and_then(serde_json::Value::as_str)
    {
        Some(user) if live_user_is_non_root(user) => LiveContainerState::Secure,
        Some(_) => LiveContainerState::Unsafe,
        None => LiveContainerState::Unknown,
    };
    state = merge_live_state(state, user);

    let runtime = if backend == "podman" {
        container
            .get("OCIRuntime")
            .and_then(serde_json::Value::as_str)
    } else {
        host.and_then(|host| host.get("Runtime"))
            .and_then(serde_json::Value::as_str)
    };
    state = merge_live_state(
        state,
        declared_runtime.map_or(LiveContainerState::Unknown, |declared| {
            live_runtime_security(runtime, backend, declared)
        }),
    );
    state = merge_live_state(state, live_security_options_security(host));
    state = merge_live_state(
        state,
        live_mounts_security(container.get("Mounts"), declared_mounts),
    );
    state = merge_live_state(state, live_capabilities_security(container, host, backend));
    state = merge_live_state(state, live_apparmor_security(container, backend));
    state
}

pub(crate) fn live_runtime_security(
    observed: Option<&str>,
    backend: &str,
    declared: &DeclaredRuntime,
) -> LiveContainerState {
    match (backend, observed) {
        ("docker", Some(runtime)) if runtime == declared.name => LiveContainerState::Secure,
        // Podman exposes the runtime name, not its executable. A matching
        // name cannot prove the configured pinned path was actually used.
        ("podman", Some(runtime)) if runtime == declared.name || runtime.contains('/') => {
            LiveContainerState::Unknown
        }
        ("docker" | "podman", Some(_)) => LiveContainerState::Unsafe,
        _ => LiveContainerState::Unknown,
    }
}

pub(crate) fn merge_live_state(
    current: LiveContainerState,
    observed: LiveContainerState,
) -> LiveContainerState {
    match (current, observed) {
        (LiveContainerState::Unsafe, _) | (_, LiveContainerState::Unsafe) => {
            LiveContainerState::Unsafe
        }
        (LiveContainerState::Unknown, _) | (_, LiveContainerState::Unknown) => {
            LiveContainerState::Unknown
        }
        (LiveContainerState::Secure, LiveContainerState::Secure) => LiveContainerState::Secure,
    }
}

pub(crate) fn live_port_bindings_security(
    host: Option<&serde_json::Map<String, serde_json::Value>>,
    network_settings: Option<&serde_json::Map<String, serde_json::Value>>,
) -> LiveContainerState {
    let publish_all = match host
        .and_then(|host| host.get("PublishAllPorts"))
        .and_then(serde_json::Value::as_bool)
    {
        Some(false) => LiveContainerState::Secure,
        Some(true) => LiveContainerState::Unsafe,
        None => LiveContainerState::Unknown,
    };
    [
        publish_all,
        live_port_map_security(host.and_then(|host| host.get("PortBindings"))),
        live_port_map_security(
            network_settings.and_then(|network_settings| network_settings.get("Ports")),
        ),
    ]
    .into_iter()
    .fold(LiveContainerState::Secure, merge_live_state)
}

pub(crate) fn live_port_map_security(value: Option<&serde_json::Value>) -> LiveContainerState {
    let Some(value) = value else {
        return LiveContainerState::Unknown;
    };
    match value {
        serde_json::Value::Null => LiveContainerState::Secure,
        serde_json::Value::Object(bindings) => {
            bindings
                .values()
                .fold(LiveContainerState::Secure, |state, value| {
                    let observed = match value {
                        serde_json::Value::Null => LiveContainerState::Secure,
                        serde_json::Value::Array(values) if values.is_empty() => {
                            LiveContainerState::Secure
                        }
                        serde_json::Value::Array(_) => LiveContainerState::Unsafe,
                        _ => LiveContainerState::Unknown,
                    };
                    merge_live_state(state, observed)
                })
        }
        _ => LiveContainerState::Unknown,
    }
}

pub(crate) fn live_u64_field(
    object: &serde_json::Map<String, serde_json::Value>,
    field: &str,
) -> Result<u64, LiveContainerState> {
    let Some(value) = object.get(field) else {
        return Err(LiveContainerState::Unknown);
    };
    let Some(number) = value.as_number() else {
        return Err(LiveContainerState::Unknown);
    };
    if let Some(value) = number.as_u64() {
        Ok(value)
    } else if number.as_i64().is_some() {
        Err(LiveContainerState::Unsafe)
    } else {
        Err(LiveContainerState::Unknown)
    }
}

pub(crate) fn live_exact_u64_security(
    object: &serde_json::Map<String, serde_json::Value>,
    field: &str,
    expected: u64,
) -> LiveContainerState {
    if object.get(field).is_some_and(serde_json::Value::is_null) {
        return LiveContainerState::Unsafe;
    }
    match live_u64_field(object, field) {
        Ok(value) if value == expected => LiveContainerState::Secure,
        Ok(_) => LiveContainerState::Unsafe,
        Err(state) => state,
    }
}

pub(crate) fn live_resource_limits_security(
    host: &serde_json::Map<String, serde_json::Value>,
    backend: &str,
    declared: &DeclaredLiveResources,
) -> LiveContainerState {
    let mut state = [
        ("Memory", declared.memory_bytes),
        ("MemorySwap", declared.memory_swap_bytes),
        ("PidsLimit", declared.pids_limit),
        ("NanoCpus", declared.nano_cpus),
    ]
    .into_iter()
    .map(|(field, expected)| live_exact_u64_security(host, field, expected))
    .fold(LiveContainerState::Secure, merge_live_state);

    if backend == "podman" {
        for (field, expected) in [
            ("CpuPeriod", 100_000),
            ("CpuQuota", declared.nano_cpus / 10_000),
        ] {
            state = merge_live_state(state, live_exact_u64_security(host, field, expected));
        }
    }
    merge_live_state(
        state,
        live_ulimits_security(host.get("Ulimits"), backend, declared),
    )
}

pub(crate) fn live_ulimits_security(
    value: Option<&serde_json::Value>,
    backend: &str,
    declared: &DeclaredLiveResources,
) -> LiveContainerState {
    let ulimits = match value {
        None => return LiveContainerState::Unknown,
        Some(serde_json::Value::Null) => return LiveContainerState::Unsafe,
        Some(serde_json::Value::Array(ulimits)) => ulimits,
        Some(_) => return LiveContainerState::Unknown,
    };
    let (nofile_name, nproc_name) = if backend == "podman" {
        ("RLIMIT_NOFILE", "RLIMIT_NPROC")
    } else {
        ("nofile", "nproc")
    };
    let mut state = LiveContainerState::Secure;
    let mut names_complete = true;
    let mut nofile_count = 0;
    let mut nproc_count = 0;
    for ulimit in ulimits {
        let Some(ulimit) = ulimit.as_object() else {
            names_complete = false;
            state = merge_live_state(state, LiveContainerState::Unknown);
            continue;
        };
        let Some(name) = ulimit.get("Name").and_then(serde_json::Value::as_str) else {
            names_complete = false;
            state = merge_live_state(state, LiveContainerState::Unknown);
            continue;
        };
        let expected = if name == nofile_name {
            nofile_count += 1;
            Some(declared.nofile)
        } else if name == nproc_name {
            nproc_count += 1;
            Some(declared.nproc)
        } else {
            None
        };
        if let Some(expected) = expected {
            for field in ["Soft", "Hard"] {
                state = merge_live_state(state, live_exact_u64_security(ulimit, field, expected));
            }
        } else {
            for field in ["Soft", "Hard"] {
                let observed = match live_u64_field(ulimit, field) {
                    Ok(_) => LiveContainerState::Secure,
                    Err(state) => state,
                };
                state = merge_live_state(state, observed);
            }
        }
    }
    for count in [nofile_count, nproc_count] {
        let observed = match count {
            0 if names_complete => LiveContainerState::Unsafe,
            0 => LiveContainerState::Unknown,
            1 => LiveContainerState::Secure,
            _ => LiveContainerState::Unknown,
        };
        state = merge_live_state(state, observed);
    }
    state
}

pub(crate) fn live_tmpfs_set_security(
    observed: &serde_json::Map<String, serde_json::Value>,
    declared: &BTreeMap<String, u64>,
    backend: &str,
) -> LiveContainerState {
    if observed.len() != declared.len()
        || declared
            .keys()
            .any(|destination| !observed.contains_key(destination))
    {
        return LiveContainerState::Unsafe;
    }
    declared
        .iter()
        .map(|(destination, expected_size)| {
            observed
                .get(destination)
                .and_then(serde_json::Value::as_str)
                .map_or(LiveContainerState::Unknown, |options| {
                    live_tmpfs_options_security(options, *expected_size, backend)
                })
        })
        .fold(LiveContainerState::Secure, merge_live_state)
}

pub(crate) fn live_tmpfs_options_security(
    options: &str,
    expected_size: u64,
    backend: &str,
) -> LiveContainerState {
    let mut state = LiveContainerState::Secure;
    let mut read_write = false;
    let mut no_suid = false;
    let mut no_dev = false;
    let mut no_exec = false;
    let mut recursive_private = false;
    let mut copy_up = false;
    let mut size_seen = false;
    for option in options.split(',') {
        let already_seen = match option {
            "rw" => std::mem::replace(&mut read_write, true),
            "nosuid" => std::mem::replace(&mut no_suid, true),
            "nodev" => std::mem::replace(&mut no_dev, true),
            "noexec" => std::mem::replace(&mut no_exec, true),
            "rprivate" => std::mem::replace(&mut recursive_private, true),
            "tmpcopyup" => std::mem::replace(&mut copy_up, true),
            "ro" | "suid" | "dev" | "exec" | "private" | "shared" | "rshared" | "slave"
            | "rslave" | "unbindable" | "runbindable" | "notmpcopyup" => {
                state = merge_live_state(state, LiveContainerState::Unsafe);
                false
            }
            value if value.starts_with("size=") => {
                let duplicate = std::mem::replace(&mut size_seen, true);
                state = merge_live_state(
                    state,
                    match parse_live_size(&value[5..]) {
                        Some(size) if size == expected_size => LiveContainerState::Secure,
                        Some(_) => LiveContainerState::Unsafe,
                        None => LiveContainerState::Unknown,
                    },
                );
                duplicate
            }
            _ => {
                state = merge_live_state(state, LiveContainerState::Unknown);
                false
            }
        };
        if already_seen {
            state = merge_live_state(state, LiveContainerState::Unknown);
        }
    }
    let required_options = if read_write
        && no_suid
        && no_dev
        && no_exec
        && size_seen
        && if backend == "podman" {
            recursive_private && copy_up
        } else {
            !recursive_private && !copy_up
        } {
        LiveContainerState::Secure
    } else {
        LiveContainerState::Unsafe
    };
    merge_live_state(state, required_options)
}

pub(crate) fn parse_live_size(value: &str) -> Option<u64> {
    let normalized = value.to_ascii_lowercase();
    let normalized = normalized.strip_suffix('b').unwrap_or(&normalized);
    let (digits, factor) = match normalized.as_bytes().last().copied() {
        Some(b'k') => (&normalized[..normalized.len() - 1], 1024_u64),
        Some(b'm') => (&normalized[..normalized.len() - 1], 1024_u64.pow(2)),
        Some(b'g') => (&normalized[..normalized.len() - 1], 1024_u64.pow(3)),
        Some(b't') => (&normalized[..normalized.len() - 1], 1024_u64.pow(4)),
        _ => (normalized, 1),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(factor)
}

pub(crate) fn live_broker_network_security(
    network_value: &serde_json::Value,
    backend: &str,
    expected_network: &str,
) -> LiveContainerState {
    let Some(networks) = network_value.as_array() else {
        return LiveContainerState::Unknown;
    };
    if networks.len() > 1 {
        return LiveContainerState::Unsafe;
    }
    let Some(network) = networks.first().and_then(serde_json::Value::as_object) else {
        return LiveContainerState::Unknown;
    };
    let (name_key, internal_key, driver_key) = if backend == "podman" {
        ("name", "internal", "driver")
    } else {
        ("Name", "Internal", "Driver")
    };
    [
        match network.get(name_key).and_then(serde_json::Value::as_str) {
            Some(name) if name == expected_network => LiveContainerState::Secure,
            Some(_) => LiveContainerState::Unsafe,
            None => LiveContainerState::Unknown,
        },
        match network
            .get(internal_key)
            .and_then(serde_json::Value::as_bool)
        {
            Some(true) => LiveContainerState::Secure,
            Some(false) => LiveContainerState::Unsafe,
            None => LiveContainerState::Unknown,
        },
        match network.get(driver_key).and_then(serde_json::Value::as_str) {
            Some("bridge") => LiveContainerState::Secure,
            Some(_) => LiveContainerState::Unsafe,
            None => LiveContainerState::Unknown,
        },
    ]
    .into_iter()
    .fold(LiveContainerState::Secure, merge_live_state)
}

pub(crate) fn live_user_is_non_root(user: &str) -> bool {
    let mut fields = user.split(':');
    let uid = fields.next().unwrap_or_default();
    let gid = fields.next().unwrap_or_default();
    fields.next().is_none()
        && uid.parse::<u64>().is_ok_and(|value| value > 0)
        && gid.parse::<u64>().is_ok_and(|value| value > 0)
}

pub(crate) fn live_research_mount_is_safe(
    source: Option<&str>,
    destination: Option<&str>,
    writable: Option<bool>,
) -> bool {
    let name = source.and_then(|source| source.strip_prefix("/run/tentaflake-research/"));
    name.is_some_and(|name| {
        !name.is_empty()
            && name.len() <= 63
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    }) && destination == Some("/run/tentaflake-research")
        && writable == Some(false)
}

pub(crate) fn live_mount_source_is_sensitive(source: &str) -> bool {
    [
        "/",
        "/dev",
        "/etc",
        "/home",
        "/proc",
        "/root",
        "/run",
        "/sys",
        "/var/lib/containers",
        "/var/lib/docker",
        "/var/lib/tentaflake-worker-state-volumes",
        "/var/lib/tentaflake-workspace-volumes",
        "/var/run",
    ]
    .iter()
    .any(|root| source == *root || source.starts_with(&format!("{root}/")))
        || source.ends_with(".sock")
}

pub(crate) fn host_finding(
    id: &'static str,
    severity: &'static str,
    explanation: &'static str,
    remediation: &'static str,
) -> Finding {
    Finding {
        id,
        severity,
        agent: None,
        explanation,
        remediation,
    }
}

pub(crate) fn agent_finding(
    id: &'static str,
    severity: &'static str,
    agent: &SecurityAgent,
    explanation: &'static str,
    remediation: &'static str,
) -> Finding {
    Finding {
        id,
        severity,
        agent: Some(agent.name.clone()),
        explanation,
        remediation,
    }
}

pub(crate) fn check_agent(
    findings: &mut Vec<Finding>,
    condition: bool,
    id: &'static str,
    severity: &'static str,
    agent: &SecurityAgent,
    explanation: &'static str,
    remediation: &'static str,
) {
    if !condition {
        findings.push(agent_finding(id, severity, agent, explanation, remediation));
    }
}
