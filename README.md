# Tentaflake

> [!WARNING]
> **Archived (December 2026).** Tentaflake is no longer maintained. Runtime
> pins, nixpkgs and dependencies are outdated, and known defects remain
> unfixed. These include the broker's provider-operation ledger, which never
> rotates, and an incomplete worker crash-recovery path. Do not use Tentaflake
> in production. The code stays available for reference under the MIT license.

[![Typing a preconfigured tentaflake.toml in a Neovim-style editor with Cascadia Mono](public/tentaflake-overview.svg)](https://tentaflake.dev/#overview-animation)

A runtime-agnostic NixOS flake template for isolated AI agents on one host.
Declare agents in `tentaflake.toml`, choose an adapter, and manage them through
systemd and the Rust `tentaflake` CLI. No mandatory web UI or control service.

> **Pre-1.0:** interfaces and security policy can break between releases. Pin a
> revision and read the [changelog](CHANGELOG.md) and
> [migration guide](docs/agent-adapters.md#breaking-migration) before updating.

The current release is [v0.5.0](https://github.com/timfewi/tentaflake/releases/tag/v0.5.0);
`tentaflake version` and the login banner show the installed one. Every change
branch names the release it targets ([versioned branches](CONTRIBUTING.md#versioned-branches)).

## Start here

1. [Install](docs/00-install.md) or use the [consumer example](examples/).
2. Follow the [secure quickstart](docs/01-quickstart.md).
3. [Import a stopped agent](docs/08-agent-cli.md), then review and explicitly
   build/activate the host. Import never starts services.

The public `tentaflake.toml` stays an empty, commented template:

```toml
schemaVersion = 1
agents = []
```

Maintain real desired state in your own [consumer flake or deployment
fork](docs/08-agent-cli.md#installation-owned-configuration), not in the upstream
template. Track that installation's TOML in its owning Git source; untracked,
ignored or missing configuration must fail rather than load the upstream empty
inventory. Even private TOML enters the Nix store: keep secrets in runtime files.
Fresh installations initialize their own empty inventory; no sample starts
automatically. Add reviewed, stopped entries only to that installation's file.
Existing `agents.toml` and `agents.json` inventories require a deliberate
[migration](docs/agent-adapters.md#breaking-migration); they are never silently
ignored in favor of an empty TOML inventory.

All managed container IDs are `agent-<name>`; names are globally unique across
adapters. Default host state is `/var/lib/tentaflake/agents/<name>`.
[Configuration](docs/08-agent-cli.md) uses this file as the only instance source;
host broker, worker, quota and Research policy stays in Nix.

## The operator shell

![Tentaflake logo beside an operator terminal running tentaflake doctor and tentaflake doctor --security](public/tentaflake-operator-shell.svg)

The login shell presents host and agent status. `tentaflake doctor` checks
units, disk and agent states; `tentaflake doctor --security` acts as the
advisor: every stable `TFSEC-*` finding carries a remediation, critical/high
findings exit non-zero, and missing live evidence is never reported as green.
The terminal reproduces current CLI output formats on a synthetic host; it is
not live evidence or vendor acceptance. See the
[operator shell guide](docs/06-shell.md) for current commands.

## Scope and support

Hermes and ZeroClaw have native adapters; real vendor acceptance remains
pending. OpenClaw is a **stopped refusal scaffold**, not a runnable
integration. Pi Durable is the same refusal scaffold by default; only explicit host
admission of the reviewed runtime (`tentaflake.piDurableRuntime`) runs it, and real
provider acceptance is pending. Generic workloads support reviewed digest-pinned OCI images and
in-capsule argv, offline only with no accepted provider/model or Research
integration. Discover fixed presets with `tentaflake runtimes --json`; the
[adapter catalog](docs/agent-adapters.md#support-and-upstream-evidence) records
support and evidence separately. Synthetic tests are not vendor acceptance.

Balanced containment uses gVisor, a read-only root, non-root ownership, bounded
resources and no general egress. Automatic startup requires the exact agent's
[LLM broker](docs/12-brokered-egress.md), [offline worker](docs/13-disposable-worker.md),
[workspace quota](docs/14-workspace-quota.md) and [Research relay](docs/16-research.md).
A worker declaration does not automatically intercept native tools. Provider
keys stay on the host; private data never belongs in Nix inputs or Git.
Read the [security profiles](docs/10-security-profiles.md) and
[threat model](docs/15-threat-model.md) before deployment.

Optional modules provide encrypted backup, image provenance, observability,
runtime detection, a private Unix [operator API](docs/19-web-ui.md),
[approval-bound system control](docs/20-system-control.md) and
[read-only enterprise connectors](docs/21-enterprise-connectors.md).
They do not establish application readiness, native chat support or live
provider acceptance. Their guides describe current source, not necessarily the
website's pinned release.

## Guides

- [CLI](docs/06-shell.md), [agent management](docs/02-agent-tips.md),
  [operations and restore](docs/07-operations.md)
- [Secrets](docs/04-agenix-secrets.md), [private management](docs/11-tailscale-management.md),
  [observability](docs/09-observability.md)
- [Fork checklist](docs/05-fork-checklist.md), [skills](docs/03-skill-index.md),
  [roadmap](docs/roadmap.md)
- [Contributing](CONTRIBUTING.md), [build/check boundaries](docs/17-builds.md),
  [documentation ownership](docs/18-documentation.md)

Contributors start with `just fast`; evaluation, builds and live acceptance are
separate gates. Enter `nix develop` for direct Cargo/lint commands. No check
implicitly authorizes deployment. Report vulnerabilities through GitHub Security
Advisories. Code is [MIT licensed](LICENSE); [DCO](DCO.txt) and
[trademark terms](TRADEMARK.md) apply separately.
