#!/usr/bin/env python3
"""Research tool: talk Jieli RCSP over BLE (service 0xA002) to a QCY earbud.

Usage:
  rcsp.py BLE_MAC raw <opcode-hex> [param-hex]   send one RCSP command, print reply
  rcsp.py BLE_MAC adv [mask-hex]                 GET_ADV_INFO and decode
  rcsp.py BLE_MAC eq                             GET_SYS_INFO(public, EQ)

Only read commands are exposed by name. Known-destructive opcodes are refused.
"""
import sys, time
import dbus, dbus.mainloop.glib
from gi.repository import GLib

SERVICE = "0000a002-0000-1000-8000-00805f9b34fb"
WRITE = "00000001-0000-1000-8000-00805f9b34fb"
NOTIFY = "00000002-0000-1000-8000-00805f9b34fb"

# Opcodes that can reset/reboot/erase/OTA the device. Never send these from research tooling.
BLOCKED = {0xC5, 0xE7} | set(range(0xD0, 0xD4)) | set(range(0xE0, 0xE7))

ADV_NAMES = {0: "battery", 1: "name", 2: "keys", 3: "led", 4: "mic", 5: "work_mode",
             6: "vid_uid_pid", 8: "in_ear", 9: "language", 10: "sleep", 11: "noise_mode",
             12: "volume_balance"}


def frame(opcode: int, sn: int, param: bytes, want_resp=True) -> bytes:
    flags = 0x80 | (0x40 if want_resp else 0)
    body = bytes([sn]) + param
    return b"\xfe\xdc\xba" + bytes([flags, opcode]) + len(body).to_bytes(2, "big") + body + b"\xef"


def parse(buf: bytearray):
    """Pull complete packets out of buf. Yields dicts."""
    while True:
        i = buf.find(b"\xfe\xdc\xba")
        if i < 0:
            buf.clear(); return
        del buf[:i]
        if len(buf) < 8:
            return
        ln = int.from_bytes(buf[5:7], "big")
        if len(buf) < 8 + ln:
            return
        pkt = bytes(buf[:8 + ln]); del buf[:8 + ln]
        if pkt[-1] != 0xEF:
            continue
        flags, op, body = pkt[3], pkt[4], pkt[7:-1]
        is_cmd = bool(flags & 0x80)
        d = {"cmd": is_cmd, "resp_wanted": bool(flags & 0x40), "op": op, "raw": pkt}
        if is_cmd:
            d["sn"], d["data"] = body[0], body[1:]
        else:
            d["status"], d["sn"], d["data"] = body[0], body[1], body[2:]
        yield d


def decode_adv(data: bytes):
    i, out = 0, {}
    while i + 2 <= len(data):
        ln, typ = data[i], data[i + 1]
        v = data[i + 2:i + 1 + ln]
        i += ln + 1
        name = ADV_NAMES.get(typ, f"type{typ}")
        if typ == 0:
            out[name] = [f"{b & 0x7f}%{'⚡' if b & 0x80 else ''}" for b in v]
        elif typ in (1, 9):
            out[name] = v.decode(errors="replace")
        elif typ == 2:
            out[name] = [tuple(v[k:k + 3]) for k in range(0, len(v) - 2, 3)]
        elif typ == 11 and len(v) >= 2:
            nm = {"mode": v[0], "len": v[1], "raw": v.hex()}
            if len(v) >= 8:
                nm.update(min=int.from_bytes(v[2:4], "big"), max=int.from_bytes(v[4:6], "big"),
                          cur=int.from_bytes(v[6:8], "big"))
            out[name] = nm
        else:
            out[name] = v.hex(" ")
    return out


class Link:
    def __init__(self, mac):
        dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
        self.bus = dbus.SystemBus()
        self.loop = GLib.MainLoop()
        self.buf = bytearray()
        self.packets = []
        dev_path = "/org/bluez/hci0/dev_" + mac.upper().replace(":", "_")
        dev = self.bus.get_object("org.bluez", dev_path)
        props = dbus.Interface(dev, "org.freedesktop.DBus.Properties")
        if not props.Get("org.bluez.Device1", "Connected"):
            print("connecting BLE…", flush=True)
            dbus.Interface(dev, "org.bluez.Device1").Connect(timeout=30)
        for _ in range(50):
            if props.Get("org.bluez.Device1", "ServicesResolved"):
                break
            time.sleep(0.2)
        om = dbus.Interface(self.bus.get_object("org.bluez", "/"), "org.freedesktop.DBus.ObjectManager")
        self.w = self.n = None
        for path, ifs in om.GetManagedObjects().items():
            c = ifs.get("org.bluez.GattCharacteristic1")
            if not c or not path.startswith(dev_path):
                continue
            if str(c["UUID"]) == WRITE:
                self.w = dbus.Interface(self.bus.get_object("org.bluez", path), "org.bluez.GattCharacteristic1")
            elif str(c["UUID"]) == NOTIFY:
                self.n_path = path
                self.n = dbus.Interface(self.bus.get_object("org.bluez", path), "org.bluez.GattCharacteristic1")
        assert self.w and self.n, "RCSP characteristics not found"
        self.bus.add_signal_receiver(self._on, "PropertiesChanged", "org.freedesktop.DBus.Properties",
                                     path=self.n_path)
        self.n.StartNotify()
        self.sn = 0

    quiet = False

    def _on(self, iface, changed, inv):
        if "Value" not in changed:
            return
        chunk = bytes(changed["Value"])
        if not self.quiet:
            print("  RX", chunk.hex(" "), flush=True)
        self.buf += chunk
        for p in parse(self.buf):
            self.packets.append(p)
            if p["cmd"] and p["resp_wanted"]:
                # Device asks us something: ack with status 0, same sn, no payload.
                ack = b"\xfe\xdc\xba" + bytes([0x00, p["op"]]) + (2).to_bytes(2, "big") + bytes([0, p["sn"]]) + b"\xef"
                if not self.quiet:
                    print("  TX(ack)", ack.hex(" "), flush=True)
                self._write(ack)

    def _write(self, data):
        self.w.WriteValue(dbus.Array([dbus.Byte(b) for b in data]), {"type": "command"})

    def pump(self, secs):
        GLib.timeout_add(int(secs * 1000), self.loop.quit)
        self.loop.run()

    def request(self, opcode, param=b"", wait=2.0):
        if opcode in BLOCKED:
            raise SystemExit(f"opcode 0x{opcode:02x} is blocked (destructive)")
        self.sn = (self.sn + 1) & 0xFF
        pkt = frame(opcode, self.sn, param)
        if not self.quiet:
            print("TX", pkt.hex(" "), flush=True)
        self._write(pkt)
        self.pump(wait)
        for p in self.packets:
            if not p["cmd"] and p["op"] == opcode and p["sn"] == self.sn:
                return p
        return None


def read_eq(link, r=None):
    """Return (status, mode, [10 signed gains]) from a GET_SYS_INFO public/EQ reply."""
    if r is None:
        r = link.request(0x07, bytes([0xFF]) + (16).to_bytes(4, "big"))
    if not r:
        return None
    d = r["data"]  # function, then attrs [len, type, data]
    i = 1
    while i + 2 <= len(d):
        ln, typ, v = d[i], d[i + 1], d[i + 2:i + 1 + d[i]]
        i += ln + 1
        if typ == 4 and v:
            return {"status": r["status"], "mode": f"0x{v[0]:02x}",
                    "gains": [b - 256 if b > 127 else b for b in v[1:11]]}
    return {"status": r["status"], "raw": d.hex(" ")}


def set_eq(link, mode, gains=None):
    """SET_SYS_INFO public, attr type 4: mode + 10 gain bytes. Presets send 0x7F per band, like the app."""
    if gains is None:
        body = bytes([0x7F] * 10)
    else:
        if len(gains) != 10 or any(not -12 <= g <= 12 for g in gains):
            raise SystemExit("need 10 gains in -12..12 dB")
        body = bytes(g & 0xFF for g in gains)
    attr = bytes([12, 4, mode]) + body
    r = link.request(0x08, bytes([0xFF]) + attr)
    st = None if r is None else r["status"]
    link.pump(1)
    return {"set_status": st, "readback": read_eq(link)}


def main():
    mac, what = sys.argv[1], sys.argv[2]
    link = Link(mac)
    if what == "raw":
        r = link.request(int(sys.argv[3], 16), bytes.fromhex(sys.argv[4]) if len(sys.argv) > 4 else b"")
    elif what == "adv":
        mask = int(sys.argv[3], 16) if len(sys.argv) > 3 else 0xFFFFFFFF
        r = link.request(0xC1, mask.to_bytes(4, "big"))
        if r and r["status"] == 0:
            for k, v in decode_adv(r["data"]).items():
                print(f"  {k:15} {v}")
    elif what == "eq":
        r = link.request(0x07, bytes([0xFF]) + (16).to_bytes(4, "big"))
        print("  eq:", read_eq(link, r))
    elif what == "eqset":
        # eqset <mode-hex> [g1 .. g10]   gains in dB (signed ints), only meaningful for mode ff (custom)
        # eqset scan a b c ...           apply each preset in turn and print the curve it reports
        if sys.argv[3] == "scan":
            for arg in sys.argv[4:]:
                print(f"preset 0x{int(arg, 16):02x} ->", set_eq(link, int(arg, 16), None))
        else:
            mode = int(sys.argv[3], 16)
            gains = [int(g) for g in sys.argv[4:]] or None
            print(f"mode 0x{mode:02x} ->", set_eq(link, mode, gains))
        return
    elif what == "noise":
        # noise <mode-hex> [<mode-hex> ...]: set each mode in turn (5s apart), reading back after each.
        # Only modes the device itself reported via its own gesture cycle are allowed.
        allowed = {0x01: "anc", 0x02: "off", 0x03: "transparency"}
        for k, arg in enumerate(sys.argv[3:]):
            mode = int(arg, 16)
            if mode not in allowed:
                raise SystemExit(f"mode 0x{mode:02x} not in observed set {allowed}")
            if k:
                link.pump(5)
            # Same layout the official app sends: mode, len, min, max, cur (u16 BE each).
            nm = bytes([mode, 0, 0, 0, 0, 0, 0, 0])  # app "mode only" path: gains zeroed
            ltv = bytes([len(nm) + 1, 11]) + nm
            print(f"--- set noise -> {allowed[mode]}")
            r = link.request(0xC0, ltv)
            print("    set reply:", None if r is None else f"status={r['status']} data={r['data'].hex(' ')}")
            link.pump(2)
            rb = link.request(0xC1, (0x0800).to_bytes(4, "big"))
            print("    readback:", decode_adv(rb["data"]) if rb else None)
        return
    elif what == "advset":
        # advset <type> <value> [<value> ...]: single-byte ADV settings, 3s apart, read back after each.
        allowed = {5: ("game_mode", {1, 2}), 8: ("in_ear", {0, 1, 2}), 10: ("sleep", {1, 2})}
        typ = int(sys.argv[3])
        if typ not in allowed:
            raise SystemExit(f"type {typ} not allowed: {allowed}")
        name, vals = allowed[typ]
        for k, arg in enumerate(sys.argv[4:]):
            val = int(arg)
            if val not in vals:
                raise SystemExit(f"value {val} not allowed for {name}")
            if k:
                link.pump(3)
            r = link.request(0xC0, bytes([2, typ, val]))
            link.pump(1)
            rb = link.request(0xC1, (1 << typ).to_bytes(4, "big"))
            print(f"{name} <- {val}: set status={None if r is None else (r['status'], r['data'].hex())}"
                  f" readback={decode_adv(rb['data']) if rb else None}")
        return
    elif what == "gesture":
        # gesture <key> <action> <func> [...triplets]: key 1=L 2=R; action 1=single 2=double 3=triple 5=long
        # func: QCY ids (0 none, 1 play/pause, 2 prev, 3 next, 4 assistant, 5 vol+, 6 vol-, 7 game, 10 anc)
        funcs = {0, 1, 2, 3, 4, 5, 6, 7, 10}
        args = [int(a) for a in sys.argv[3:]]
        if not args or len(args) % 3:
            raise SystemExit("need triplets: key action func")
        for key, action, func in zip(args[0::3], args[1::3], args[2::3]):
            if key not in (1, 2) or action not in (1, 2, 3, 5) or func not in funcs:
                raise SystemExit(f"refusing ({key},{action},{func})")
            jl = 127 if func == 0 else func  # same mapping as the app (changeQCY2JL)
            r = link.request(0xC0, bytes([4, 2, key, action, jl]))
            print(f"set ({key},{action}) -> {func}: status={None if r is None else (r['status'], r['data'].hex())}")
        link.pump(1)
        rb = link.request(0xC1, (1 << 2).to_bytes(4, "big"))
        keys = decode_adv(rb["data"]).get("keys") if rb else None
        print("readback:", [k for k in (keys or []) if k[1] < 0x80])
        return
    elif what == "listen":
        # listen [secs]: no polling at all. Print every device-initiated packet, decoded.
        secs = float(sys.argv[3]) if len(sys.argv) > 3 else 90
        link.quiet = True

        def snapshot():
            rb = link.request(0xC1, (0xFFFFFFFF).to_bytes(4, "big"), wait=1.0)
            s = decode_adv(rb["data"]) if rb and rb["status"] == 0 else {}
            s.pop("language", None)
            s["eq"] = read_eq(link)
            return s

        state = snapshot()
        print("baseline:", {k: state.get(k) for k in ("battery", "work_mode", "noise_mode", "sleep", "eq")}, flush=True)
        print(f"listening {secs:.0f}s — mexa no fone agora (Ctrl+C para parar)", flush=True)
        seen, end = 0, time.time() + secs
        try:
            while time.time() < end:
                link.pump(0.5)
                new = link.packets[seen:]
                seen = len(link.packets)
                for p in new:
                    if not p["cmd"]:
                        continue  # replies to our own re-reads
                    ts = time.strftime("%H:%M:%S")
                    op, d = p["op"], p["data"]
                    if op == 0xC4:
                        # QCY's app re-reads everything on any 0xC4, whatever the op byte says.
                        print(f"[{ts}] 0xC4 request-op {d.hex(' ')}", flush=True)
                        cur = snapshot()
                        diff = {k: (state.get(k), cur.get(k)) for k in set(state) | set(cur) if state.get(k) != cur.get(k)}
                        for k, (a, b) in diff.items():
                            print(f"         {k}: {a}  ->  {b}", flush=True)
                        if not diff:
                            print("         (nothing changed)", flush=True)
                        state = cur
                    elif op == 0xC2:
                        print(f"[{ts}] 0xC2 adv-notify {d.hex(' ')}", flush=True)
                    elif op == 0x09:
                        print(f"[{ts}] 0x09 sysinfo-update {d.hex(' ')}", flush=True)
                    else:
                        print(f"[{ts}] op=0x{op:02x} {d.hex(' ')}", flush=True)
        except KeyboardInterrupt:
            print("\nstopped")
        return
    elif what == "watch":
        # Poll noise mode + work mode every 1.5s, print on change. Also shows device-initiated packets.
        secs = float(sys.argv[3]) if len(sys.argv) > 3 else 40
        link.quiet = True
        last, end = None, time.time() + secs
        while time.time() < end:
            seen = len(link.packets)
            r = link.request(0xC1, (0x0800 | 0x0020 | 0x0001).to_bytes(4, "big"), wait=1.5)
            for p in link.packets[seen:]:
                if p["cmd"]:
                    print(f">>> device-initiated op=0x{p['op']:02x} data={p['data'].hex(' ')}")
            if r and r["status"] == 0:
                cur = decode_adv(r["data"])
                if cur != last:
                    print(f"[{time.strftime('%H:%M:%S')}] CHANGE:", cur, flush=True)
                    last = cur
        return
    else:
        raise SystemExit(__doc__)
    print("reply:", None if r is None else {k: (v.hex(" ") if isinstance(v, bytes) else v) for k, v in r.items() if k != "raw"})
    for p in link.packets:
        if p["cmd"]:
            print("device-initiated:", f"op=0x{p['op']:02x}", p["data"].hex(" "))


if __name__ == "__main__":
    main()
