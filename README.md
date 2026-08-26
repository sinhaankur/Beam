# Beam

**Send a file straight to another machine, peer to peer. No cloud, no account.**

Beam is a tiny cross-platform desktop app that transfers a file *directly* from one
computer to another over the network. The bytes flow machine-to-machine over a plain
TCP socket — they never touch a server, never get uploaded anywhere, and there's no
account to make. Open it, pick a file, share the address it shows you; on the other
machine, type that address and receive.

It grew out of a 2012 university project on data-driven peer-to-peer streaming — the
same idea (no central bottleneck; peers move data between themselves), now a real
tool you can download and use.

> © 2026 Ankur Sinha · MIT licensed · www.sinhaankur.com

---

## How it works

- **Sender** picks a file. Beam binds a socket, hashes the file (SHA-256), and shows
  you the `ip:port` the other machine should connect to.
- **Receiver** enters that address. Beam connects, streams the file in 64 KiB chunks
  with a live progress bar, verifies the hash, and saves it (into Downloads by
  default). If the hash doesn't match, the file is rejected — you only ever keep a
  byte-exact copy.
- Nothing in between. No relay, no cloud, no telemetry.

The wire protocol is deliberately tiny and readable — see
[`src-tauri/src/transfer.rs`](./src-tauri/src/transfer.rs).

## LAN vs. the internet

- **Same network (LAN / same Wi-Fi):** works out of the box — the address Beam shows
  is your machine's local IP.
- **Across the internet:** the receiver needs to be able to reach the sender's
  `ip:port`. Today that means a port-forward (or a VPN like Tailscale between the two
  machines). Built-in NAT traversal / hole-punching is the next milestone — the
  transfer protocol won't change, only how the two peers find each other.

## Run it (development)

```bash
pnpm install
pnpm tauri dev
```

## Build an installable app

```bash
pnpm tauri build
```

This produces a native installer for your platform (`.dmg` on macOS, `.msi`/`.exe`
on Windows, `.AppImage`/`.deb` on Linux) under `src-tauri/target/release/bundle/`.
Releases are published on GitHub for download.

## Stack

- **Tauri 2** — a tiny, secure native shell (Rust core + web UI).
- **Rust** for the transfer core (std networking + `sha2` + `rand`; no cloud SDKs).
- **TypeScript + Vite** for the UI (no framework — one small screen).

## Tests

```bash
cd src-tauri && cargo test
```

`round_trip_transfers_bytes_exactly` spins up a real sender and receiver on
localhost and asserts the received bytes equal the sent bytes.

---

Beam is intentionally small and honest: a file, a socket, a hash. Your data goes
where you send it and nowhere else.
