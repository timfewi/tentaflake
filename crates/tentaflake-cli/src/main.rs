use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

const RUNTIME_CATALOG: &str = include_str!("../../../adapters/catalog.json");
mod desired_system;
mod onboarding;
mod security;
use security::*;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_CONFIG: &str = "/etc/tentaflake/cli.conf";
const DEFAULT_AGENTS: &str = "/etc/tentaflake/agents.tsv";

const MAX_CONTROLLER_MEMORY_BYTES: u64 = 1024 * 1024 * 1024 * 1024;
const MAX_CONTROLLER_NANO_CPUS: u64 = 1024 * 1_000_000_000;
const LIVE_INSPECTION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_LIVE_INSPECTION_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_PARALLEL_BROKER_HEALTH_PROBES: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Config {
    backend: String,
    flake_dir: PathBuf,
    host_name: String,
    configuration_name: String,
    agents_file: PathBuf,
    security_profile: String,
    security_file: PathBuf,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Agent {
    runtime: String,
    name: String,
    container: String,
    unit: String,
    state_dir: PathBuf,
    // Instance metadata; stopped scaffolds have no accepted container.
    runnable: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct OutputMode {
    hide: bool,
    json: bool,
}

impl OutputMode {
    fn host(self, name: &str) -> &str {
        if self.hide { "redacted" } else { name }
    }

    fn agent(self, index: usize, name: &str) -> String {
        if self.hide {
            format!("agent-{}", index + 1)
        } else {
            name.to_owned()
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct DeclaredMount {
    source: String,
    destination: String,
    writable: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DeclaredLiveResources {
    memory_bytes: u64,
    memory_swap_bytes: u64,
    nano_cpus: u64,
    pids_limit: u64,
    nofile: u64,
    nproc: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DeclaredRuntime {
    name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SecurityAgent {
    name: String,
    profile: String,
    network_isolated: bool,
    ports_private: bool,
    unprivileged: bool,
    non_root: bool,
    capabilities_empty: bool,
    no_new_privileges: bool,
    read_only_root: bool,
    mounts_safe: bool,
    runsc: bool,
    resources_limited: bool,
    image_pinned: bool,
    env_files_absent: bool,
    disposable_worker: bool,
    workspace_quota: bool,
    seccomp_confined: bool,
    apparmor_confined: bool,
    provenance_gate_configured: bool,
    brokered_egress: bool,
    llm_broker_enabled: bool,
    llm_broker_endpoint: Option<SocketAddr>,
    fetch_broker_enabled: bool,
    fetch_broker_endpoint: Option<SocketAddr>,
    broker_network: Option<String>,
    declared_mounts: Option<Vec<DeclaredMount>>,
    declared_tmpfs: Option<BTreeMap<String, u64>>,
    declared_ports_absent: Option<bool>,
    declared_live_resources: Option<DeclaredLiveResources>,
    declared_runtime: Option<DeclaredRuntime>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ManagementTransport {
    Tailscale,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ManagementSshPolicy {
    TailnetPolicy,
    Disabled,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ManagementState {
    transport: ManagementTransport,
    enabled: bool,
    private_connectivity: bool,
    ssh_policy: ManagementSshPolicy,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SecurityState {
    profile: String,
    openssh_enabled: bool,
    broker_configured: bool,
    management: Option<ManagementState>,
    apparmor_enabled: bool,
    docker_group_absent: bool,
    backup_enabled: bool,
    backup_max_age_hours: u64,
    agents: Vec<SecurityAgent>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Finding {
    id: &'static str,
    severity: &'static str,
    agent: Option<String>,
    explanation: &'static str,
    remediation: &'static str,
}

fn main() -> ExitCode {
    let argv: Vec<OsString> = env::args_os().collect();
    let invoked_as = argv
        .first()
        .and_then(|value| Path::new(value).file_name())
        .and_then(|value| value.to_str())
        .unwrap_or("tentaflake")
        .to_owned();

    let mut args: Vec<String> = argv
        .into_iter()
        .skip(1)
        .map(|value| value.to_string_lossy().into_owned())
        .collect();

    if invoked_as == "tentaflake-status" {
        args.insert(0, "status".into());
    }

    match run(args) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("tentaflake: {message}");
            ExitCode::from(2)
        }
    }
}

fn run(mut args: Vec<String>) -> Result<u8, String> {
    let mode = take_output_flags(&mut args);
    let command = args.first().map(String::as_str).unwrap_or("status");
    match command {
        "config" => return desired_system::run(&args[1..], mode),
        "remote-check" => return remote_check(&args[1..]),
        "runtimes" => return runtimes(&args[1..], mode),
        "agent" if args.get(1).map(String::as_str) == Some("template") => {
            return onboarding::template(&args[2..], mode);
        }
        "help" | "--help" | "-h" => {
            print_help();
            return Ok(0);
        }
        "version" | "--version" | "-V" => return version(&args[1..], mode),
        _ => {}
    }
    let config = load_config()?;
    let agents = load_agents(&config.agents_file)?;

    match command {
        "status" => status(&config, &agents, mode),
        "doctor" if args[1..].iter().any(|arg| arg == "--security") => {
            security_doctor(&config, mode)
        }
        "health" | "doctor" => diagnostics(&config, &agents, mode, command),
        "stats" => stats(&config, &agents),
        "logs" => logs(&agents, &args[1..]),
        "restart" | "start" | "stop" => lifecycle(command, &agents, &args[1..]),
        "shell" => container_shell(&config, &agents, &args[1..]),
        "exec" => container_exec(&config, &agents, &args[1..]),
        "ps" => backend_passthrough(&config, &["ps"]),
        "backup" => backup(&agents, &args[1..]),
        "rebuild" => rebuild(&config),
        "update" => update(&config),
        "agent" => onboarding::run(&config, &agents, &args[1..], mode),
        other => Err(format!("unknown command `{other}`; run `tentaflake help`")),
    }
}

fn version(args: &[String], mode: OutputMode) -> Result<u8, String> {
    if !args.is_empty() {
        return Err("version accepts only --json".into());
    }
    if mode.json {
        println!(
            "{}",
            serde_json::json!({ "name": "tentaflake", "version": VERSION })
        );
    } else {
        println!("tentaflake {VERSION}");
    }
    Ok(0)
}

fn runtimes(args: &[String], mode: OutputMode) -> Result<u8, String> {
    if !args.is_empty() {
        return Err("runtimes accepts only --json and --hide".into());
    }
    let catalog: serde_json::Value =
        serde_json::from_str(RUNTIME_CATALOG).map_err(|error| error.to_string())?;
    if mode.json {
        println!("{catalog}");
    } else {
        let presets = catalog["presets"]
            .as_object()
            .ok_or("invalid runtime catalog")?;
        println!("RUNTIME\tSTATUS\tVERSION\tVENDOR ACCEPTANCE");
        for (name, preset) in presets {
            println!(
                "{}\t{}\t{}\t{}",
                name,
                preset["identity"]["status"]
                    .as_str()
                    .ok_or("missing runtime status")?,
                preset["identity"]["version"]
                    .as_str()
                    .ok_or("missing runtime version")?,
                preset["evidence"]["vendorAcceptance"]
                    .as_str()
                    .ok_or("missing acceptance evidence")?,
            );
        }
    }
    Ok(0)
}

fn remote_check(args: &[String]) -> Result<u8, String> {
    let remote = args
        .first()
        .ok_or("remote-check requires an actual URL and at least one allowed URL")?;
    if args.len() < 2 {
        return Err("remote-check requires at least one allowed URL".into());
    }
    let actual = canonical_github_remote(remote)?;
    for allowed in &args[1..] {
        if canonical_github_remote(allowed)? == actual {
            return Ok(0);
        }
    }
    eprintln!("remote denied: {remote}");
    Ok(1)
}

fn canonical_github_remote(value: &str) -> Result<String, String> {
    let rest = value
        .strip_prefix("https://")
        .ok_or_else(|| format!("remote must use canonical HTTPS: {value}"))?;
    if rest.contains(['@', '?', '#', '%', '\\']) || rest.ends_with('/') {
        return Err(format!("remote contains forbidden URL syntax: {value}"));
    }
    let mut fields = rest.split('/');
    let host = fields.next().unwrap_or_default();
    let owner = fields.next().unwrap_or_default();
    let repository = fields.next().unwrap_or_default();
    if fields.next().is_some() || !host.eq_ignore_ascii_case("github.com") {
        return Err(format!("remote must target github.com/OWNER/REPO: {value}"));
    }
    let repository = repository.strip_suffix(".git").unwrap_or(repository);
    if owner.is_empty()
        || repository.is_empty()
        || repository.ends_with(".git")
        || !remote_component_is_safe(owner)
        || !remote_component_is_safe(repository)
    {
        return Err(format!("remote owner or repository is invalid: {value}"));
    }
    Ok(format!(
        "https://github.com/{}/{}",
        owner.to_ascii_lowercase(),
        repository.to_ascii_lowercase()
    ))
}

fn remote_component_is_safe(value: &str) -> bool {
    value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn take_output_flags(args: &mut Vec<String>) -> OutputMode {
    let mut mode = OutputMode::default();
    let mut command_arguments = false;
    args.retain(|arg| {
        if arg == "--" {
            command_arguments = true;
        }
        if command_arguments {
            return true;
        }
        match arg.as_str() {
            "--hide" | "-H" => {
                mode.hide = true;
                false
            }
            "--json" => {
                mode.json = true;
                false
            }
            _ => true,
        }
    });
    mode
}

fn load_config() -> Result<Config, String> {
    let path = env::var_os("TENTAFLAKE_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG));
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse_config(&text)
}

fn parse_config(text: &str) -> Result<Config, String> {
    let mut backend = None;
    let mut flake_dir = None;
    let mut host_name = None;
    let mut configuration_name = None;
    let mut agents_file = None;
    let mut security_profile = None;
    let mut security_file = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("invalid config line: {line}"))?;
        match key.trim() {
            "backend" => backend = Some(value.trim().to_owned()),
            "flake_dir" => flake_dir = Some(PathBuf::from(value.trim())),
            "host_name" => host_name = Some(value.trim().to_owned()),
            "configuration_name" => configuration_name = Some(value.trim().to_owned()),
            "agents_file" => agents_file = Some(PathBuf::from(value.trim())),
            "security_profile" => security_profile = Some(value.trim().to_owned()),
            "security_file" => security_file = Some(PathBuf::from(value.trim())),
            unknown => return Err(format!("unknown config key `{unknown}`")),
        }
    }

    let backend = backend.ok_or("missing config key `backend`")?;
    if backend != "docker" && backend != "podman" {
        return Err(format!("unsupported container backend `{backend}`"));
    }

    let security_profile = security_profile.unwrap_or_else(|| "dev".into());
    if !matches!(security_profile.as_str(), "dev" | "balanced" | "strict") {
        return Err(format!("unsupported security profile `{security_profile}`"));
    }

    Ok(Config {
        backend,
        flake_dir: flake_dir.ok_or("missing config key `flake_dir`")?,
        host_name: host_name.ok_or("missing config key `host_name`")?,
        configuration_name: configuration_name.ok_or("missing config key `configuration_name`")?,
        agents_file: agents_file.unwrap_or_else(|| PathBuf::from(DEFAULT_AGENTS)),
        security_profile,
        security_file: security_file
            .unwrap_or_else(|| PathBuf::from("/etc/tentaflake/security.tsv")),
    })
}

fn load_agents(path: &Path) -> Result<Vec<Agent>, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse_agents(&text)
}

fn parse_agents(text: &str) -> Result<Vec<Agent>, String> {
    text.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .enumerate()
        .map(|(index, line)| {
            let fields: Vec<&str> = line.split('\t').collect();
            let runnable = match fields.get(5) {
                Some(&"true") => Some(true),
                Some(&"false") => Some(false),
                _ => None,
            };
            let (6, Some(runnable)) = (fields.len(), runnable) else {
                return Err(format!(
                    "invalid agent record on line {}: expected six tab-separated fields ending in runnable true/false",
                    index + 1
                ));
            };
            if fields.iter().any(|field| field.is_empty()) {
                return Err(format!(
                    "invalid agent record on line {}: fields must be non-empty",
                    index + 1
                ));
            }
            Ok(Agent {
                runtime: fields[0].into(),
                name: fields[1].into(),
                container: fields[2].into(),
                unit: fields[3].into(),
                state_dir: PathBuf::from(fields[4]),
                runnable,
            })
        })
        .collect()
}

fn find_agent<'a>(agents: &'a [Agent], query: Option<&String>) -> Result<&'a Agent, String> {
    let query = query.ok_or_else(|| {
        let names = agents
            .iter()
            .map(|agent| agent.name.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        format!("missing agent name; available: {names}")
    })?;
    // A display name must never shadow another instance's canonical identity.
    if let Some(agent) = agents.iter().find(|agent| &agent.container == query) {
        return Ok(agent);
    }
    let mut matches = agents.iter().filter(|agent| &agent.name == query);
    let agent = matches
        .next()
        .ok_or_else(|| format!("unknown agent `{query}`"))?;
    if matches.next().is_some() {
        return Err(format!(
            "ambiguous agent name `{query}`; use an exact container ID from `tentaflake status --json`"
        ));
    }
    Ok(agent)
}

fn status(config: &Config, agents: &[Agent], mode: OutputMode) -> Result<u8, String> {
    let rows: Vec<(&Agent, String)> = agents
        .iter()
        .map(|agent| (agent, unit_state(&agent.unit)))
        .collect();

    if mode.json {
        print!(
            "{{\"version\":\"{VERSION}\",\"host\":\"{}\",\"backend\":\"{}\",\"security_profile\":\"{}\",\"agents\":[",
            json_escape(mode.host(&config.host_name)),
            json_escape(&config.backend),
            json_escape(&config.security_profile)
        );
        for (index, (agent, state)) in rows.iter().enumerate() {
            if index != 0 {
                print!(",");
            }
            let name = mode.agent(index, &agent.name);
            let id = mode.agent(index, &agent.container);
            print!(
                "{{\"id\":\"{}\",\"name\":\"{}\",\"runtime\":\"{}\",\"state\":\"{}\",\"runnable\":{}}}",
                json_escape(&id),
                json_escape(&name),
                json_escape(&agent.runtime),
                json_escape(state),
                agent.runnable
            );
        }
        println!("]}}");
        return Ok(0);
    }

    let color = io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none();
    let host = mode.host(&config.host_name);
    println!(
        "tentaflake v{VERSION} · {host} · {} · security {}",
        config.backend, config.security_profile
    );
    if config.security_profile == "dev" {
        println!("  WARNING: dev is not a security boundary for untrusted 24/7 agents");
    }
    if rows.is_empty() {
        println!("  no agents defined");
    }
    for (index, (agent, state)) in rows.iter().enumerate() {
        let marker = match state.as_str() {
            "active" if color => "\u{1b}[32m●\u{1b}[0m",
            "failed" if color => "\u{1b}[31m●\u{1b}[0m",
            "active" => "●",
            _ => "○",
        };
        let name = mode.agent(index, &agent.name);
        println!("  {marker} {name:<20} {:<10} {state}", agent.runtime);
    }
    Ok(0)
}

fn diagnostics(
    config: &Config,
    agents: &[Agent],
    mode: OutputMode,
    command: &str,
) -> Result<u8, String> {
    let failed_units = checked_output("systemctl", &["--failed", "--no-legend", "--plain"])?;
    let failed_units_absent = failed_units.stdout.iter().all(u8::is_ascii_whitespace);
    let disk = checked_output("df", &["-P", "/"])?;
    let disk_pct = parse_disk_percent(&String::from_utf8_lossy(&disk.stdout))
        .ok_or("cannot determine root disk usage from df output")?;
    let rows: Vec<(&Agent, String)> = agents
        .iter()
        .map(|agent| (agent, unit_state(&agent.unit)))
        .collect();
    let names = |state: &str| {
        rows.iter()
            .enumerate()
            .filter(|(_, (_, observed))| observed == state)
            .map(|(index, (agent, _))| mode.agent(index, &agent.name))
            .collect::<Vec<_>>()
    };
    let failed_agents = names("failed");
    let unknown_agents = names("unknown");
    let problems = usize::from(!failed_units_absent)
        + usize::from(disk_pct >= 90)
        + failed_agents.len()
        + unknown_agents.len();

    if mode.json {
        println!(
            "{}",
            serde_json::json!({
                "host": mode.host(&config.host_name),
                "problems": problems,
                "failed_systemd_units": !failed_units_absent,
                "disk_percent": disk_pct,
                "failed_agents": failed_agents,
                "unknown_agents": unknown_agents,
            })
        );
    } else {
        println!("tentaflake {command} — {}", mode.host(&config.host_name));
        if command == "health"
            && let Ok(load) = fs::read_to_string("/proc/loadavg")
        {
            println!(
                "  load: {}",
                load.split_whitespace()
                    .take(3)
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        finding(failed_units_absent, "no failed systemd units");
        finding(disk_pct < 90, &format!("root disk usage: {disk_pct}%"));
        for (index, (agent, state)) in rows.iter().enumerate() {
            finding(
                state != "failed" && state != "unknown",
                &format!("agent {} is {state}", mode.agent(index, &agent.name)),
            );
        }
        println!("{problems} problem(s) found");
    }
    Ok(if problems == 0 { 0 } else { 1 })
}

fn finding(ok: bool, message: &str) {
    println!("  {} {message}", if ok { "✓" } else { "✗" });
}

fn require_container(agent: &Agent) -> Result<(), String> {
    if agent.runnable {
        Ok(())
    } else {
        Err("stopped scaffold has no accepted container".into())
    }
}

fn stats(config: &Config, agents: &[Agent]) -> Result<u8, String> {
    if agents.is_empty() {
        println!("no agents defined");
        return Ok(0);
    }
    let runnable: Vec<_> = agents.iter().filter(|agent| agent.runnable).collect();
    if runnable.is_empty() {
        println!("no runnable agents defined");
        return Ok(0);
    }
    let mut command = backend_command(config);
    command.arg("stats").arg("--no-stream");
    for agent in runnable {
        command.arg(&agent.container);
    }
    exec(command)
}

fn logs(agents: &[Agent], args: &[String]) -> Result<u8, String> {
    let agent = find_agent(agents, args.first())?;
    let mut command = Command::new("journalctl");
    command.arg("-u").arg(&agent.unit).arg("-f");
    command.args(&args[1..]);
    exec(command)
}

fn lifecycle(action: &str, agents: &[Agent], args: &[String]) -> Result<u8, String> {
    let agent = find_agent(agents, args.first())?;
    let mut command = Command::new("sudo");
    command.arg("systemctl").arg(action).arg(&agent.unit);
    if action == "stop" {
        for mode in ["llm", "fetch"] {
            let unit = format!("tentaflake-broker-{mode}-{}.service", agent.container);
            if systemd_unit_exists(&unit) {
                command.arg(unit);
            }
        }
    }
    exec(command)
}

fn systemd_unit_exists(unit: &str) -> bool {
    Command::new("systemctl")
        .args(["show", "--property=LoadState", "--value", unit])
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout != b"not-found\n")
}

fn container_shell(config: &Config, agents: &[Agent], args: &[String]) -> Result<u8, String> {
    let agent = find_agent(agents, args.first())?;
    require_container(agent)?;
    let mut command = backend_command(config);
    command.args(["exec", "-it", &agent.container, "sh"]);
    exec(command)
}

fn container_exec(config: &Config, agents: &[Agent], args: &[String]) -> Result<u8, String> {
    let agent = find_agent(agents, args.first())?;
    require_container(agent)?;
    let command_args = args[1..].strip_prefix(&["--".into()]).unwrap_or(&args[1..]);
    if command_args.is_empty() {
        return Err("missing command after agent name".into());
    }
    let mut command = backend_command(config);
    command.arg("exec").arg(&agent.container).args(command_args);
    exec(command)
}

fn backup(agents: &[Agent], args: &[String]) -> Result<u8, String> {
    let agent = find_agent(agents, args.first())?;
    if !agent.state_dir.is_dir() {
        return Err(format!(
            "state directory does not exist: {}",
            agent.state_dir.display()
        ));
    }
    let parent = agent
        .state_dir
        .parent()
        .ok_or("state directory has no parent")?;
    let base = agent
        .state_dir
        .file_name()
        .ok_or("state directory has no basename")?;
    let stamp = output("date", &["-u", "+%Y%m%dT%H%M%SZ"])?;
    let stamp = String::from_utf8_lossy(&stamp.stdout).trim().to_owned();
    let archive = format!("tentaflake-{}-{stamp}.tar.gz", agent.name);
    // Create as the caller before sudo starts. Never let a privileged command
    // reopen the caller-controlled archive pathname.
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&archive)
        .map_err(|error| format!("cannot create private backup {archive}: {error}"))?;
    let status = Command::new("sudo")
        .arg("tar")
        .arg("czf")
        .arg("-")
        .arg("-C")
        .arg(parent)
        .arg(base)
        .stdout(Stdio::from(file))
        .status()
        .map_err(|error| {
            format!("cannot execute backup: {error}; private output retained: {archive}")
        })?;
    if !status.success() {
        // The name may have been replaced while tar was running. Do not unlink
        // it: leave the private partial archive for the operator to inspect.
        eprintln!("backup failed; private partial output retained: {archive}");
        return Ok(status.code().unwrap_or(1) as u8);
    }
    println!("backup written: {archive}");
    Ok(0)
}

fn rebuild(config: &Config) -> Result<u8, String> {
    let target = format!(
        "{}#{}",
        config.flake_dir.display(),
        config.configuration_name
    );
    let mut command = Command::new("sudo");
    command.args(["nixos-rebuild", "switch", "--flake", &target]);
    exec(command)
}

fn update(config: &Config) -> Result<u8, String> {
    let mut command = Command::new("sudo");
    command.args(["nix", "flake", "update", "--flake"]);
    command.arg(&config.flake_dir);
    let status = command
        .status()
        .map_err(|error| format!("cannot execute nix flake update: {error}"))?;
    if !status.success() {
        return Ok(status.code().unwrap_or(1) as u8);
    }
    print!("Rebuild now to apply the update? [y/N] ");
    io::stdout().flush().map_err(|error| error.to_string())?;
    let mut answer = String::new();
    io::stdin()
        .read_line(&mut answer)
        .map_err(|error| error.to_string())?;
    if matches!(answer.trim(), "y" | "Y" | "yes" | "YES") {
        rebuild(config)
    } else {
        println!("not rebuilding; apply later with `tentaflake rebuild`");
        Ok(0)
    }
}

fn backend_passthrough(config: &Config, args: &[&str]) -> Result<u8, String> {
    let mut command = backend_command(config);
    command.args(args);
    exec(command)
}

fn backend_command(config: &Config) -> Command {
    if config.security_profile == "dev" {
        Command::new(&config.backend)
    } else {
        let mut command = Command::new("sudo");
        command.arg(&config.backend);
        command
    }
}

fn exec(mut command: Command) -> Result<u8, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let error = command.exec();
    Err(format!("cannot execute {program}: {error}"))
}

fn output(program: &str, args: &[&str]) -> Result<Output, String> {
    Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("cannot execute {program}: {error}"))
}

// Socket pairs provide captured byte streams like pipes, but the standard
// library can make their read ends nonblocking. No reader threads or extra
// dependency are needed, and inherited writers cannot delay our deadline.
fn inspection_stream() -> io::Result<(UnixStream, Stdio)> {
    let (reader, writer) = UnixStream::pair()?;
    reader.set_nonblocking(true)?;
    Ok((reader, Stdio::from(OwnedFd::from(writer))))
}

fn read_inspection_stream(
    stream: &mut UnixStream,
    output: &mut Vec<u8>,
    remaining_bytes: &mut usize,
) -> io::Result<bool> {
    let mut buffer = [0_u8; 8192];
    // Bound each turn so continuous stdout cannot starve stderr or the timer.
    for _ in 0..8 {
        match stream.read(&mut buffer) {
            Ok(0) => return Ok(true),
            Ok(count) => {
                if count > *remaining_bytes {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "inspection output limit exceeded",
                    ));
                }
                *remaining_bytes -= count;
                output.extend_from_slice(&buffer[..count]);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

fn output_with_timeout(command: &mut Command, timeout: Duration) -> Result<Output, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let deadline = Instant::now() + timeout;
    let (mut stdout, stdout_writer) =
        inspection_stream().map_err(|error| format!("cannot capture {program} stdout: {error}"))?;
    let (mut stderr, stderr_writer) =
        inspection_stream().map_err(|error| format!("cannot capture {program} stderr: {error}"))?;
    let spawned = command
        .stdin(Stdio::null())
        .stdout(stdout_writer)
        .stderr(stderr_writer)
        .spawn();
    // Command retains its Stdio handles after spawn; release our write ends so
    // EOF reflects the child (and any descendants), even if spawn failed.
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = spawned.map_err(|error| format!("cannot execute {program}: {error}"))?;
    let result = (|| {
        let mut captured_stdout = Vec::new();
        let mut captured_stderr = Vec::new();
        let mut stdout_eof = false;
        let mut stderr_eof = false;
        let mut remaining_bytes = MAX_LIVE_INSPECTION_OUTPUT_BYTES;
        loop {
            if Instant::now() >= deadline {
                return Err(format!(
                    "{program} exceeded the {timeout:?} inspection timeout"
                ));
            }
            if !stdout_eof {
                stdout_eof =
                    read_inspection_stream(&mut stdout, &mut captured_stdout, &mut remaining_bytes)
                        .map_err(|error| format!("cannot collect {program} stdout: {error}"))?;
            }
            if !stderr_eof {
                stderr_eof =
                    read_inspection_stream(&mut stderr, &mut captured_stderr, &mut remaining_bytes)
                        .map_err(|error| format!("cannot collect {program} stderr: {error}"))?;
            }
            if let Some(status) = child
                .try_wait()
                .map_err(|error| format!("cannot wait for {program}: {error}"))?
                && stdout_eof
                && stderr_eof
            {
                return Ok(Output {
                    status,
                    stdout: captured_stdout,
                    stderr: captured_stderr,
                });
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn checked_output(program: &str, args: &[&str]) -> Result<Output, String> {
    let result = output(program, args)?;
    if result.status.success() {
        Ok(result)
    } else {
        Err(format!("{program} exited with {}", result.status))
    }
}

fn unit_state(unit: &str) -> String {
    Command::new("systemctl")
        .args(["is-active", unit])
        .output()
        .ok()
        .filter(|output| matches!(output.status.code(), Some(0) | Some(3)))
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|state| state.trim().to_owned())
        .filter(|state| {
            matches!(
                state.as_str(),
                "active"
                    | "inactive"
                    | "failed"
                    | "activating"
                    | "deactivating"
                    | "reloading"
                    | "maintenance"
                    | "refreshing"
            )
        })
        .unwrap_or_else(|| "unknown".into())
}

fn json_escape(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            value if value.is_control() => {
                use std::fmt::Write as _;
                let _ = write!(escaped, "\\u{:04x}", value as u32);
            }
            value => escaped.push(value),
        }
    }
    escaped
}

fn print_help() {
    println!(
        "Tentaflake v{VERSION} — manage declarative agent containers with Docker or Podman\n\n\
         USAGE\n\
           tentaflake help|--help|-h\n\
           tentaflake version|--version|-V [--json]\n\
           tentaflake runtimes [--json]\n\
           tentaflake agent template <preset> <name> [--image <digest-reference> -- <command>...]\n\
           tentaflake agent validate|plan|import <file> [--json] [--hide]\n\
           tentaflake [status] [--hide] [--json]\n\
           tentaflake logs <name> [journalctl args]\n\
           tentaflake restart|start|stop <name>\n\
           tentaflake shell <name>\n\
           tentaflake exec <name> -- <command>\n\
           tentaflake ps|stats|health|doctor\n\
           tentaflake doctor --security [--json]\n\
           tentaflake backup <name>\n\
           tentaflake rebuild|update\n\n\
         Desired system: edit tentaflake.toml, then rebuild.\n\
         Offline: tentaflake config validate|normalize <file> [--json]\n\
         Migration: tentaflake config migrate <agents.toml|agents.json> <tentaflake.toml>"
    );
}

#[cfg(test)]
mod tests;
