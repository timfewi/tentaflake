# Default admission is refused. The real thin runner uses submission-wide
# quarantine around the pinned SDK, never its unsafe default close/resume path.
{ pkgs, lib, ... }:
let
  toolPolicy = import ../lib/piDurableTools.nix { inherit lib; };
  hostIdentity = import ../lib/agentIdentity.nix;
  runtimePolicy =
    config:
    {
      enable = false;
      package = null;
      bundle = null;
      image = null;
    }
    // (lib.attrByPath [ "tentaflake" "piDurableRuntime" ] { } config);
  # Artifact qualification is independent of the OCI engine's configuration.
  # Admission also reads that configuration, so it cannot select OCI topology:
  # Docker settings depend on docker.enable, which depends on OCI membership.
  artifactSelected =
    config:
    let
      policy = runtimePolicy config;
    in
    policy.enable
    && lib.isDerivation policy.package
    && lib.isDerivation policy.bundle
    && (policy.package.upstreamRevision or null) == "b4afdddf44e059c67ccf5097e5317d913521b470"
    && (policy.bundle.runtimePackage or null) == policy.package
    && (policy.bundle.imageVerificationVersion or null) == 1
    && policy.image != null
    && (policy.bundle.imageSelector or null) == policy.image;
  admitted =
    config: args:
    let
      container = hostIdentity.container args.name;
      root = args.stateDir or (hostIdentity.stateDir args.name);
      broker = lib.attrByPath [ "tentaflake" "broker" "agents" container ] null config;
      worker = lib.attrByPath [ "tentaflake" "worker" "agents" container ] null config;
      quota = lib.attrByPath [ "tentaflake" "workspaceQuota" "agents" container ] null config;
    in
    artifactSelected config
    && (import ../lib/piDurableTransport.nix { inherit lib pkgs; }).configurationSupported config
    && lib.attrByPath [ "tentaflake" "security" "profile" ] null config == "balanced"
    && broker != null
    && broker.enable
    && broker.llm.enable
    && !broker.fetch.enable
    && broker.llm.streaming.enable
    && !broker.llm.strictCostEnvelope
    && (lib.length broker.llm.allowedModels == 1 || (broker.llm.providerGrants or [ ]) != [ ])
    && worker != null
    && worker.enable
    && worker.workspace == "${root}/workspace"
    && worker.containerUid == 10100
    && worker.containerGid == 10100
    && quota != null
    && quota.enable
    && quota.workspace == "${root}/workspace"
    && quota.state != null
    && quota.state.path == "${root}/state"
    && lib.hasAttrByPath [ "tentaflake" "research" "agents" container ] config;
  scaffold = import ../lib/stoppedScaffold.nix { inherit lib; } {
    preset = {
      schemaVersion = 1;
      identity = {
        id = "pi-durable";
        version = "1.5.2";
        status = "scaffold";
      };
      artifact = {
        kind = "unselected";
        reference = null;
        reviewed = false;
      };
      command = [ ];
      configuration = {
        format = "none";
        readOnly = true;
      };
      ownership = {
        uid = 10100;
        gid = 10100;
      };
      layout = {
        state = "/var/lib/tentaflake/agents/<name>";
        workspace = "workspace";
        writable = [ ];
        directories = [ ];
      };
      lifecycle = "stopped-scaffold";
      model = {
        protocols = [ ];
        streaming = "unknown";
      };
      research = {
        supported = true;
      };
      execution = {
        interface = "unverified";
        automatic = false;
      };
      capabilities = [ ];
      evidence = {
        fixture = "refusal-regression";
        vendorAcceptance = "pending";
      };
    };
    id = "pi-durable";
    displayName = "Pi Durable";
    reason = "Pi Durable is blocked without an explicitly admitted pinned runner image bundle and exact broker/Research/worker/quota policy. Upstream close/resume can redispatch an uncertain model request; submission-wide quarantine and lifecycle acceptance evidence are required. See docs/agent-adapters.md.";
    settingsReason = "Pi Durable settings are unavailable until runtime acceptance.";
  };
in
scaffold
// {
  inherit admitted;
  metadata =
    args: backend:
    (scaffold.metadata args backend)
    // {
      stateStorage = "${args.stateDir or (hostIdentity.stateDir args.name)}/state";
      tools = toolPolicy.select (args.tools or toolPolicy.supported);
    };
  research = scaffold.preset.research // {
    configure =
      {
        server ? null,
        ...
      }:
      {
        settings = { };
        valid =
          server != null
          && server ? args
          && server ? command
          &&
            server.args == [
              "--socket"
              "/run/tentaflake-research/socket"
            ]
          && lib.hasPrefix "/nix/store/" server.command
          && lib.hasSuffix "/bin/research-client" server.command;
      };
  };
  build =
    {
      name,
      autoStart ? false,
      stateDir ? hostIdentity.stateDir name,
      tools ? toolPolicy.supported,
      settings ? { },
    }@args:
    assert builtins.deepSeq (toolPolicy.select tools) true;
    { config, ... }:
    if settings != { } then
      throw "tentaflake: Pi Durable has only fixed generated runtime configuration."
    else if
      !builtins.isString stateDir
      || builtins.match "/var/lib/[a-zA-Z0-9_-]+(/[a-zA-Z0-9_-]+)*" stateDir == null
    then
      throw "tentaflake: Pi Durable requires a normalized state directory below /var/lib."
    else
      let
        accepted = admitted config args;
        runtimeEnabled = lib.attrByPath [ "tentaflake" "piDurableRuntime" "enable" ] false config;
        container = hostIdentity.container name;
        configured =
          lib.attrByPath [ "tentaflake" "broker" "agents" container "enable" ] false config
          || lib.attrByPath [ "tentaflake" "worker" "agents" container "enable" ] false config
          || lib.attrByPath [ "tentaflake" "workspaceQuota" "agents" container "enable" ] false config
          || lib.hasAttrByPath [ "tentaflake" "research" "agents" container ] config;
        # Exact maps may be generated from declaration metadata, but neither
        # their presence nor artifact selection requires engine configuration.
        # No maps means a stopped scaffold, including rejected capacity plans.
        runtimeSelected = artifactSelected config && configured;
      in
      {
        # Module structure must not depend on config: it is collected before
        # config exists. Only option definitions may be conditionally enabled.
        config = lib.mkMerge [
          {
            assertions = [
              {
                assertion = !runtimeEnabled || !(autoStart || configured) || accepted;
                message = "tentaflake: Pi Durable runtime admission requires package, bundle, image and exact broker/Research/worker/quota policy.";
              }
              {
                assertion = accepted || !autoStart;
                message = "tentaflake: unadmitted Pi Durable must keep autoStart = false.";
              }
            ];
          }
          (lib.mkIf runtimeSelected (
            (import ./pi-durable/runtime.nix { inherit pkgs lib; } {
              inherit name stateDir autoStart;
              tools = toolPolicy.select tools;
            })
              { inherit config; }
          ))
          (lib.mkIf (!runtimeSelected) (
            (scaffold.build ((builtins.removeAttrs args [ "tools" ]) // { autoStart = false; })) {
              inherit config;
            }
          ))
        ];
      };
}
