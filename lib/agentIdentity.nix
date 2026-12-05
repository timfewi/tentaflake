# Host identities are independent of the selected runtime. This file is the
# single owner of managed container names and default state paths.
rec {
  stateRoot = "/var/lib/tentaflake/agents";
  container = name: "agent-${name}";
  stateDir = name: "${stateRoot}/${name}";
}
