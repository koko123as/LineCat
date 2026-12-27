# kited-ebpf – device test (Meizu 20 Pro, concord-kite core)

This validates the eBPF steering on its own, with the **concord-kite** module's core as the proxy
(it already listens on 7893 with IP_TRANSPARENT and marks its sockets 0x2020000). SeasonCat root
mode will later start the core itself; kited behaves the same either way.

Type every command below directly in a **root MT terminal** (no `su -c '...'` wrapping).

## 0. Prerequisites

- concord-kite installed and running (`sh /data/adb/concord/scripts/concord.sh status`, or the
  panel at http://127.0.0.1:9090/ui shows the core up).
- Extract `kited-ebpf` from the zip (MT Manager) to `/sdcard/Download/`.

```sh
cp /sdcard/Download/kited-ebpf /data/local/tmp/kited-ebpf
chmod 755 /data/local/tmp/kited-ebpf
cd /data/local/tmp
./kited-ebpf version
./kited-ebpf probe
```

`probe` must end with `probe: OK` (root, bpf_load, clsact_lo). It also prints the uplink it would
use (`uplinks auto -> ["wlan0"]`) and warns if concord-kite's iptables rules are still active.

## 1. Remove concord-kite's iptables rules, keep its core running

```sh
sh /data/adb/concord/scripts/tproxy.sh down
ip rule | grep 2024          # must print nothing
```

This also removes concord-kite's IPv6 fail-fast chain, so IPv6 goes direct during the test (kited
handles IPv4 only for now). Optional, to keep apps on IPv4 while testing on Wi-Fi:

```sh
echo 1 > /proc/sys/net/ipv6/conf/wlan0/disable_ipv6
```

Note: concord-kite's watchdog re-adds its rules only when the core restarts (or when you press the
module's action button / restart it). Don't restart concord-kite while kited is up.

## 2. Start kited

Foreground (Ctrl-C = clean stop):

```sh
./kited-ebpf up
```

or in the background (log: `/data/adb/kited/kited.log`):

```sh
./kited-ebpf up --daemon
```

Expected log: programs loaded and verified, `ip rule add pref 7990 fwmark 0x1000000/0x1000000 iif lo
lookup 2026`, `ip route add local 0.0.0.0/0 dev lo table 2026`, lo accept_local set, filters
attached to `lo` ingress and `wlan0` egress. `up` refuses to start (exit 7) if nothing listens on
TCP 7893.

## 3. Verify

Open a second MT terminal tab:

```sh
cd /data/local/tmp
./kited-ebpf status
/data/adb/ksu/bin/busybox wget -qO- http://ip-api.com/line
./kited-ebpf status
```

- `wget` should print the **proxy's** exit IP/country (it runs as root but is not the core, so it
  is steered; only sockets carrying the core's mark 0x2000000 are exempt).
- Counters: `seen` and `redirected` grow, and `assigned_listener` (new flows) /
  `assigned_established` (later packets of those flows) grow with them. `no_listener` and
  `assign_err` should stay 0.
- Browse in Chrome / open apps; the concord panel's connections list shows them with inbound
  tproxy.
- HTTPS: `/data/adb/ksu/bin/busybox wget -qO- --no-check-certificate https://www.google.com | head -c 200`
- Network switch: turn Wi-Fi off; within ~1 s `status` shows the mobile interface
  (`rmnet_dataN`, kind rawip) instead of wlan0, and browsing keeps working. Turn Wi-Fi back on.
- Machine view: `./kited-ebpf status --json`

Useful inspection:

```sh
tc filter show dev wlan0 egress      # kited_egress_eth, handle 0x4b49
tc filter show dev lo ingress        # kited_lo_ingress
ip rule | grep 2026
ip route show table 2026
cat /proc/sys/net/ipv4/conf/lo/accept_local /proc/sys/net/ipv4/conf/all/rp_filter
```

## 4. Stop kited and restore concord-kite

```sh
./kited-ebpf down
ip rule | grep 2026                  # nothing
tc filter show dev wlan0 egress      # no kited_* filter (Android's own filters stay)
sh /data/adb/concord/scripts/tproxy.sh up
echo 0 > /proc/sys/net/ipv6/conf/wlan0/disable_ipv6    # only if you changed it in step 1
```

`down` is idempotent: it stops the running instance (SIGTERM, SIGKILL after 5 s), removes every
kited filter on any interface (matched by program name), the ip rule and route, restores the
sysctls it changed, deletes the clsact it added on lo and the pinned maps.

If the network is broken and `down` cannot run for some reason: nothing kited does survives a
reboot (no boot scripts, no files outside `/data/adb/kited` and `/sys/fs/bpf/kited`).

## What to send back if it fails

```sh
./kited-ebpf probe
./kited-ebpf status --json
cat /data/adb/kited/kited.log        # daemon mode
tc filter show dev wlan0 egress; tc filter show dev lo ingress
ip rule; ip route show table 2026
cat /data/adb/concord/run/concord.log | tail -50
```
