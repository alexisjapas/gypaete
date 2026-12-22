# ADR-0007: iroh for remote transport and QR pairing

- Status: Accepted
- Date: 2026-12-22

## Context

A phone, usually on a mobile network, must reach a daemon on a workstation
behind a home router, or on a VPS. The owner wants this to be zero-configuration:
no VPN to set up, no port to forward, no account to create. Since a connected
client can type into terminals, the link must be authenticated and encrypted.

Facts about iroh as of December 2026:

- iroh 1.0 was released on 2026-06-15. It is a Rust library that connects
  devices addressed by public key rather than by IP address.
- It tries to establish a direct connection through NAT traversal and falls
  back to relay servers that forward encrypted traffic. It is built on QUIC,
  with multipath support.
- Official Kotlin bindings exist as of 1.0, which covers Android.

## Decision

Remote clients reach the daemon over iroh. The client protocol
([ADR-0002](0002-daemon-per-machine-with-thin-clients.md)) runs unchanged on
top of it.

Identity is a key pair, for the daemon and for each device. There are no
accounts and no Gypaete-operated service.

Pairing is done by QR code. The daemon displays a code containing its public
identity and a single-use secret with a short lifetime. The device connects,
presents the secret and its own public key, and the daemon records that key.
Later connections are authorized by key. Paired devices can be listed and
revoked.

Remote access is disabled by default. Local clients use a local socket and do
not go through iroh.

## Consequences

- Works across NAT without user configuration. Multipath is meant to keep a
  connection alive when the phone moves between Wi-Fi and mobile data; how well
  that holds on real mobile networks is to be verified in milestone 4.
- Traffic is encrypted end to end; relays cannot read it.
- When a direct path cannot be established, traffic goes through a relay, which
  adds latency. Relays are also involved in establishing connections, so some
  relay must be reachable. Public relays can be used, or one can be
  self-hosted; which is the default is to be decided in milestone 4.
- A paired device is equivalent to shell access on the machine. The pairing
  code is a secret until it expires, and revocation must be immediate.
- iroh is a substantial dependency in the daemon and in the client core.
- iroh does not provide push notifications. Waking a phone when an agent
  finishes needs the platform's push service, which is a separate design,
  deferred to milestone 7.

## Alternatives considered

- **A VPN the user manages (Tailscale, WireGuard).** Simple for us and secure.
  Rejected as the default because it is not zero-configuration.
- **A hosted relay with accounts.** Easy for users, and it would solve push at
  the same time. Rejected: it makes the project operate a service and requires
  signing in. Orca's relay mode works this way, according to its documentation.
- **TLS on an exposed port.** Requires port forwarding and certificates.
- **SSH tunnelling.** Requires an SSH setup and a reachable host.

## References

- [iroh 1.0: Dial keys, not IPs](https://iroh.computer/blog/v1)
- [Orca documentation](https://orca.dev/)
- OxiMux pairs a phone with its desktop host over iroh, according to its
  [README](https://github.com/nhtera/OxiMux).
