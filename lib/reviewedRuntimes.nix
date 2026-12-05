# Registry of reviewed OCI runtimes that may replace stock `runsc` for a
# secure capsule. Shared containment consults only this table; it never names
# a specific adapter. Every entry pins the exact local image selector shape the
# runtime may carry. Adding an entry is a security review, not configuration.
{
  pi-durable = {
    runtimeName = "runsc-pi-durable";
    imagePattern = "^tentaflake-pi-durable:[0-9a-f]{64}$";
  };
}
