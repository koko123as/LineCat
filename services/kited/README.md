# kited-ebpf

First piece of SeasonCat's Android **root mode**: steers the phone's own IPv4 TCP/UDP into the
concord core's tproxy listener (`127.0.0.1:7893`) with tc eBPF only – no iptables, no TProxy
rules, no VpnService. SeasonCat starts it through `su` after the core (see
[INTEGRATION.md](INTEGRATION.md)); for now it is validated against the concord-kite module's core
([README-test.md](README-test.md)).

## How it works

```
app socket ──► routing ──► wlan0 / rmnet_data* egress (tc)
                              kited_egress_{eth,rawip}: eligible? (IPv4 TCP/UDP, no core mark,
                              not bypass/local/port 53) → zero dst MAC (or push an Ethernet
                              header on raw-IP), mark |= 0x1000000, bpf_redirect(lo, INGRESS)
                                         │
lo ingress (tc) ◄────────────────────────┘
   kited_lo_ingress: existing socket for the original tuple, else listener 127.0.0.1:7893
   → bpf_sk_assign()
   │
ip rule fwmark 0x1000000 iif lo → table 2026: local 0.0.0.0/0 dev lo   (RTN_LOCAL delivery)
lo accept_local=1 (the source is our own address)                      → concord tproxy socket
```

`bpf_sk_assign` only works at tc **ingress**, and local traffic leaves at **egress**, so the
egress program hands the packet to lo's ingress. The full reasoning, with the Linux 5.15 functions
each step relies on, is the header comment of [ebpf/src/main.rs](ebpf/src/main.rs). Replies from
the core are addressed to the phone itself and are routed through lo normally.

The core's own upstream traffic carries SO_MARK `0x2020000` (routing-mark 33685504); any packet
with bit `0x2000000` is left alone. Uplinks are picked from Android's default-network rule
(`from all fwmark 0x0/0xffff iif lo lookup <table>`) and followed on netlink link/address/route/rule
events, so Wi-Fi ↔ mobile switches re-attach within ~1 s. IMS, tun, clat `v4-*` and tethering
interfaces are never used in `auto` mode. Android's own clsact qdiscs and filters are never removed
(kited filters are matched by program name; uplink qdiscs are left in place).

## Interface contract (for SeasonCat)

```
kited-ebpf up [--port 7893] [--proxy-ip 127.0.0.1] [--mark 0x2000000] [--steer-mark 0x1000000]
              [--table 2026] [--rule-pref 7990] [--ifaces auto|wlan0,rmnet_data0]
              [--bypass-cidr LIST]... [--no-default-bypass] [--steer-dns] [--no-tcp] [--no-udp]
              [--tc-prio 1] [--allow-no-listener] [--daemon] [--log FILE] [--json]
kited-ebpf down    [--json]
kited-ebpf status  [--json]
kited-ebpf probe   [--json]
kited-ebpf version [--json]
common: --run-dir DIR (default /data/adb/kited)  --pin-dir DIR (default /sys/fs/bpf/kited)
```

- `up` stays in the foreground; SIGTERM/SIGINT tear everything down, SIGHUP forces a resync. With
  `--daemon` the parent returns only once the child is ready (exit 0) or failed (its exit code).
  With `--json`, stdout carries one JSON object per line: `{"event":"ready",...}`,
  `{"event":"ifaces","ifaces":[...]}`, `{"event":"error","code":N,"message":"..."}`,
  `{"event":"down"}`. Logs always go to stderr (or `--log` in daemon mode).
- `down` is idempotent and also cleans up after a crashed/killed instance.
- `status --json`: `running`, `pid`, `ifaces` (`ifname`, `ifindex`, `kind` eth|rawip, `prio`),
  `listener` (`tcp`/`udp` on the port), `rule_present`, `counters` (`seen`, `bypass_mark`,
  `bypass_dst`, `bypass_frag`, `redirected`, `assigned_established`, `assigned_listener`,
  `no_listener`, `assign_err`, `err`), `config`, `stale_state`.
- `probe --json`: `ok` plus `checks[]` (`name`, `ok`, `critical`, `detail`).

| exit | meaning |
|-----:|---------|
| 0 | ok (status: running) |
| 1 | error |
| 2 | usage |
| 3 | not running (status) |
| 4 | unsupported kernel/device (probe, or a load/attach EINVAL) |
| 5 | already running |
| 6 | permission denied (not root / EPERM) |
| 7 | nothing listens on the proxy port (`up` without `--allow-no-listener`) |

State for `down` lives in `<run-dir>/state.json`; counters in maps pinned under `--pin-dir`.

## Scope of this MVP

IPv4 only (IPv6 passes untouched), phone-local traffic only (hotspot clients are a follow-up:
a tc ingress program on the tethering interfaces doing the same lookup + assign), no per-app
selection (uids are not visible at tc egress; see INTEGRATION.md), IPv4 fragments pass direct.

## Build

CI: `.github/workflows/kited.yml` (artifact `kited-ebpf-arm64`). Locally: rustup stable + nightly
with `rust-src`, `rustup target add aarch64-unknown-linux-musl`, `bpf-linker`, then `./build.sh`.
`cargo test` (with `KITED_BPF_OBJ` pointing at the built object) runs the unit tests.

Layout: `ebpf/` kernel programs (aya-ebpf, own workspace, `bpfel-unknown-none`), `common/` shared
map types, `src/` loader/CLI (aya): `main.rs` CLI + lifecycle, `steer.rs` load/attach,
`netlink.rs` rtnetlink, `sys.rs` state/sysctl/uplink choice, `cidr.rs`.
