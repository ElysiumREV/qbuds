# QCY earbud protocol notes

Clean-room notes gathered by observing a real QCY T13 ANC over BLE.
Everything marked **verified** was tested against the hardware.

## Device discovery

QCY earbuds expose two addresses:

| Link | Example | Purpose |
|------|---------|---------|
| BR/EDR (classic) | `84:AC:60:xx:xx:01` | A2DP / HFP audio |
| BLE | `84:AC:60:xx:xx:02` | Control channel (this document) |

On the T13 ANC the BLE control address only advertises while **both** buds are out of the case
(tested 2026-11-25: right only, left only → nothing; both out → advertising within seconds, audio
works with one bud either way). It also stops advertising while a phone holds the control link,
and it can take more than 5 s to start advertising after the buds leave the case. It may also stop
advertising after several idle minutes with nothing connected (seen 2026-11-27); a case cycle
brings it back.

A control link opened with both buds out **survives** putting one bud back in the case. EQ, game
mode and the other settings still work then; noise mode does not: the earbuds accept the write,
report the new mode, then switch back to the previous one within ~250 ms. Drivers re-read the
noise mode ~0.8 s after writing it to catch this.

The BLE advertisement carries manufacturer data (24 bytes) that identifies the model:

| Offset | Meaning |
|--------|---------|
| 0..1 | **vendorId**, big-endian (T13 ANC = `0x4772`) |
| 3 | bits 1..3: colour index |
| 5 | left battery: bit7 = charging, bits0..6 = % |
| 6 | right battery (same layout) |
| 7 | case battery (same layout) |
| 8..13 | classic MAC of this bud, byte-shuffled: `[12],[11],[13],[16],[15],[14]` → `AA:BB:CC:DD:EE:FF` |
| 17..22 | classic MAC of the other bud, same shuffle (`00…` = same as above) |

### Chip family from vendorId

| Rule | Family |
|------|--------|
| `(vid & 0x00F0) == 0x0070` or `vid == 0x0200` | Jieli (JL) |
| …and `(vid & 0x80F0) == 0x8070` | Jieli, "new" dialect (QCY custom TLV commands) |
| otherwise Jieli → "classic" dialect (standard RCSP ADV commands) |

T13 ANC (`0x4772`) → **Jieli, classic dialect**. Other families seen in the official
app (Airoha, Realtek, BES, QCC, ZR…) use different transports and are not covered yet.

## Transport (Jieli, verified)

* GATT service `0000a002-0000-1000-8000-00805f9b34fb`
  * `00000001-…` write-without-response → host to device
  * `00000002-…` notify → device to host
* No authentication or pairing is required on the BLE link.
* The device is silent until it receives a command.

The classic RFCOMM channels (SPP ch 1, vendor UUID `fe010000-1234-5678-abcd-00805f9b34fb`
ch 10) are not used for control. Channel 10 is a plain loopback.

## RCSP framing (verified)

```
FE DC BA | flags | opcode | len (u16 BE) | body … | EF
```

* `flags` bit7 = 1 for a command, 0 for a response; bit6 = response wanted.
* Command body: `sn` (sequence, u8) + params. `len` counts the body.
* Response body: `status` (0 = OK) + `sn` + data.
* Opcode `0x01` (data) carries an extra sub-opcode byte after `sn`/`status+sn`.
* When the device sends a command with bit6 set, reply with
  `FE DC BA 00 <op> 00 02 00 <sn> EF`.

## Opcodes

| Op | Name | Notes |
|----|------|-------|
| `0x03` | GET_TARGET_INFO | device info (version, addresses…) |
| `0x07` | GET_SYS_INFO | `function` u8 + `mask` u32 BE; `function=0xFF` is "public" (EQ = mask `0x10`) |
| `0x08` | SET_SYS_INFO | `function` u8 + attributes `[len, type, data…]` |
| `0xC0` | SET_ADV_INFO | one LTV: `[len = 1 + n, type, data(n)]` → reply data `00` = OK |
| `0xC1` | GET_ADV_INFO | `mask` u32 BE (bit *n* = ADV type *n*; `0xFFFFFFFF` = all) |
| `0xC2` | ADV notify (device → host) | |
| `0xC4` | device requests an operation (device → host) | the app re-reads settings |
| `0xFF` | custom | QCY TLV, "new" dialect only |

**Destructive — never send:** `0xC5` with `1`/`2`/`3` (restore settings, clear pairings,
factory reset), `0xE7` (reboot), and the OTA range `0xD0–0xE6`.

## ADV types (GET `0xC1` / SET `0xC0`)

Responses to `0xC1` are a list of `[len, type, data(len-1)]` entries.

| Type | Mask bit | Field | Format | Status |
|------|----------|-------|--------|--------|
| 0 | `0x0001` | battery | 3 bytes L/R/case, bit7 = charging; `0` = no reading (case with both buds out, bud in the case) | read ✔ |
| 1 | `0x0002` | device name | UTF-8, ≤ 32 bytes | **read + write ✔** (applies at once; BlueZ shows it after reconnecting) |
| 2 | `0x0004` | gestures | triplets `(key, action, function)` | read ✔ |
| 3 | `0x0008` | LED settings | pairs `(scene, effect)` | – |
| 4 | `0x0010` | mic channel | u8 | – |
| 5 | `0x0020` | work mode | `1` = normal, `2` = game / low latency | **read + write ✔** |
| 6 | `0x0040` | vid/uid/pid | 3 × u16 BE | – |
| 8 | `0x0100` | in-ear detection | `1` = on, `2` = off, `0` = factory "unset" on T13 | **read + write ✔** (stored; real effect unconfirmed) |
| 9 | `0x0200` | language | ASCII (`JL00`) | read ✔ |
| 10 | `0x0400` | sleep mode | `1` = on, `2` = off | **read + write ✔** |
| 11 | `0x0800` | noise mode | see below | **read + write ✔** |
| 12 | `0x1000` | volume balance | 0..100: 0 = left only, 50 = centre, 100 = right only | **read + write ✔** |

### Noise mode (type 11)

Read format: `mode u8, len u8, [min u16 BE, max u16 BE, cur u16 BE]`.

| Read value | Write value | Mode |
|-----------|-------------|------|
| `0x41` | `0x01` | ANC on (bit `0x40` is reported but must not be written) |
| `0x02` | `0x02` | Off / normal |
| `0x03` | `0x03` | Transparency |

The on-device gesture cycles ANC → Off → Transparency.

**Write:** `SET_ADV_INFO` with `09 0B <mode> 00 00 00 00 00 00 00`, i.e. mode followed by
zeroed `len`/gain fields. If gain fields are filled in, the device replies OK but
**does not switch** (verified).

### Gestures (type 2)

Write a single triplet: `SET_ADV_INFO` type 2, data `(key, action, function)`.

* key: `1` = left, `2` = right
* action: `1` = single tap, `2` = double, `3` = triple, `4` = ?, `5` = long press
  (`0x81…0x85` also appear on the T13, with function `0x80`)
* function id (verified on T13 ANC; the order matches the official app's list):

| Id | Function |
|----|----------|
| `0` / `127` | none (factory value `0`; the app writes `127`; both mean "no action") |
| `1` | play / pause |
| `2` | previous track |
| `3` | next track |
| `4` | voice assistant |
| `5` | volume + |
| `6` | volume − |
| `7` | toggle game mode |
| `10` | cycle noise mode (ANC → off → transparency) |

Slots exposed by the official app for the T13: single, double and triple tap on each bud.
Long press (`5`) is fixed (L = game mode, R = ANC) and cannot be changed from the app.
Action `4` and the `0x81–0x85` entries (function `0x80`) are present but hidden. Leave them alone.

T13 factory mapping: single = none, double = play/pause, triple L = assistant, triple R = next,
long L = game mode, long R = ANC.

Writes are verified: single, double and triple slots were changed and restored from the PC.

## Reliability notes

* Sometimes the reply to a command never arrives, most often the first command after
  subscribing to notifications, but **the command is still applied** (verified with a read-back).
  Clients should time out after about 2 s, then confirm by reading the state back (or retry).
  Every setting write is idempotent, so a retry is safe.
* The buds accept only one control (BLE) central at a time. Release the BLE link
  (`Device1.Disconnect` on the BLE address) to let the phone app connect. Audio over the
  classic link is unaffected.

## Equalizer (verified)

10 bands: 31, 62, 125, 250, 500, 1k, 2k, 4k, 8k, 16k Hz. Gains are signed bytes in dB.

**Read:** `GET_SYS_INFO` (`0x07`) param `FF 00 00 00 10` (public function, mask bit 4).
Reply data: `FF` + attribute `0C 04 <mode> <g1..g10>`.

**Write:** `SET_SYS_INFO` (`0x08`) param `FF 0C 04 <mode> <g1..g10>`.
* Preset: send `0x7F` for every gain (the device applies its built-in curve).
* Custom: mode `0xFF` + the 10 gains. The device stores them and reports them back exactly.
  Tested range −2..+5 dB. The official app clamps to ±12 dB.

T13 ANC presets as reported by the device:

| Mode | Name in the official app | Curve (dB, 31 Hz → 16 kHz) |
|------|------|----------------------------|
| `0x01` | Default (factory) | −8 −7 −2 +2 −3 0 +2 0 0 0 |
| `0x02` | Pop | −6 +5 −3 −2 +5 +4 −4 −3 +6 +4 |
| `0x03` | Bass | +8 +7 +6 +4 0 0 0 0 0 0 |
| `0x04` | Rock | +7 +6 +2 +1 −3 −4 +2 +1 +4 +5 |
| `0x05` | Soft | +5 −5 −4 −4 +3 +2 +4 +4 0 0 |
| `0x06` | Classical | +6 +7 +1 +2 −1 +1 −4 −6 −7 −8 |
| `0x07` | switches to custom (`0xFF`) and reports the stored custom curve |
| `0x00`, `0x08`, `0x09` | invalid: the device falls back to `0x01` |

The device stores only ids. The names come from the official app's list, in the same order.

### Single-byte settings (types 5, 8, 10)

Write `SET_ADV_INFO` with `02 <type> <value>`. The reply data `00` means accepted, and the new
value reads back right away (verified for all three on the T13 ANC).

The T13 ANC reports in-ear detection as `0`, a value the official app never writes. The firmware
stores `1`/`2` when sent, but it is not confirmed that the T13 has a wear sensor. The UI should
only show this toggle for models known to have one.

## Device-initiated events (verified on T13 ANC)

The only push the T13 sends is `0xC4` (request operation), with flags `C0` (response wanted).
Acknowledge it with `FE DC BA 00 C4 00 02 00 <sn> EF`. The op byte was always `02`. The Jieli SDK
calls that "time sync", but QCY's app ignores the op and **re-reads all settings** on any `0xC4`.

| Trigger | Push? |
|---------|-------|
| Bud put in / taken out of the case | `0xC4` op `02` (left battery reads 0 % while the bud is in the case) |
| ANC mode changed by touch gesture | **none**: poll noise mode (mask `0x0800`) |
| Other touch gestures (play/pause…) | none |
| Battery level drop | none observed: poll battery (mask `0x0001`) |

`0xC2` (ADV notify) and `0x09` (sys-info auto update) never arrived. The official app never sends
`0xC3` ("ctrl adv broadcast") either, so that was left untested.

Suggested client strategy: refresh fully on `0xC4`, poll noise mode about every 2 s while the UI
is visible, and poll battery about every 60 s.

## Still to verify

* Other QCY models and chip families.
