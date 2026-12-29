# JBL portable speaker BLE protocol

Facts for interoperability only. Sources: JBL ONE 2.9.4 (`com.jbl.oneapp`, built 2026-10-28) and JBL Portable 6.9.33 (`com.harman.ble.jbllink`), static analysis; plus hardware notes published by [JBLControl](https://github.com/ffrafat/JBLControl), [openjbl](https://github.com/NiceDayZc/openjbl), [jbl-charge5](https://github.com/hudsonbrendon/jbl-charge5) (all MIT).
`[hw]` = confirmed on hardware by someone; everything else is from the apps and needs a check on a real speaker.

## Generations

| Gen | JBL ONE class | Frames | Models (PID) |
|---|---|---|---|
| Legacy | `V2BTDevice` → `PortableGattSession` | `AA` frames | Flip 7 `2107` [hw], Charge 6 `20E3` [hw], Xtreme 4 `20DC`, Go 4 `20E4`/`210A`, Go 4 Duo `215C`/`2181`, Clip 5 `20F5`, Tuner 3 `214C`; JBL Portable only: Flip 4/5/6, Charge 3/4/5 [hw], Xtreme 2/3, Boombox 1–3, Pulse 3–5 |
| V5 (= JBL Portable "Protocol 4") | `PortableV5BTDevice` → `V5GattSession` | `DD` packets | Boombox 4 `214E`, Grip `2132`, Pulse 6 `218B`, Xtreme 5 `2169`, Go 5 `2168`, Clip 6 `21A2`, Flip Essential 3 SE `2185`, Charge Essential 3 SE `218A` |

- JBL ONE picks the generation from a cloud `model_config.json` (`adv_format_N`); not bundled. We decide from the PID table + advertisement shape instead.
- Flip 6 `204F`, Boombox 2 `1F53`, Boombox 3 `206D`, Pulse 5 `2050`: control GATT runs over **BR/EDR** (classic), not LE. Desktop LE APIs may not reach it.
- Flip 3 `0023`, Xtreme 1 `0024`: SPP only. Charge 5 Wi-Fi `208C`, Boombox 3 Wi-Fi `2075`: JBL ONE Wi-Fi. Out of scope.

## Advertising

- Company ID `0x0057` (Harman). PartyBox uses vendor `0x0ECB`.
- Service data UUIDs: `FDDF` (V5), `DFFD` (Harman Pro), `FC69` (Protocol 1).

Legacy, manufacturer data after the company ID:

| Byte | Field |
|---|---|
| 0–1 | PID, little-endian (`07 21` → `2107`) |
| 2 | colour ID |
| 3 | bit7 "connectable" (0 on a Flip 7 that accepted a connection: meaning unclear); bits6–5 channel (`10`=1, `11`=2, else 0); bits4–2 coarse battery (3 at 50%); bits1–0 role |
| 4–5 | device-name CRC (LE) |
| 6–7 | MAC CRC (= info token `4A`) [hw] |
| 8 | bit0 Auracast support, bit1 Auracast status, bit2 Spotify quick access, bit3 long-lasting stereo, bit4 Auracast disabled, bit5 stereo partner, bit6 streaming |
| 9 | group ID |

V5, service data `FDDF`: `pid:u16le | mask:u16le | fields…`. Fields appear in this order when their mask bit is set:

| Bit | Field | Bytes |
|---|---|---|
| 15 | colour ID | 1 |
| 14 / 13 | source name 1 / 2 CRC | 2 / 2 |
| 12 | BT MAC CRC | 2 |
| 11 | BT MAC | 6 |
| 10 | battery: bit7 charging, bits0–6 % | 1 |
| 9 | misc u16le: b15 connectable, b14 standby, b13 mute, b12 LED, b11/b10 mic1/2, b9–8 bass boost, b7 BR/EDR, b6 JBL app connected, b5 dongle, b4 soundbar, b3 USB audio, b2 AUX, b1 hotel | 2 |
| 8 | party method: b7, b6, b5 | 1 |
| 7 | party u16le: b15 on, b14–13 group (0 normal, 1 party, 2 stereo), b12–11 conn (0 normal, 1 connecting, 2 connected, 3 wired), b10–9 role (0 normal, 1 secondary, 2 primary, 3 sub), b8–7 channel (0 full, 1 L, 2 R, 3 sub), b6 | 2 |
| 6 | stereo group ID | 1 |
| 5 | firmware `a.b.c` | 3 |
| 4 | device ID | 3 |
| 3 | party-light info: b15 + b14–8 | 2 |
| 2 | firmware `a.b.c.d.e` | 5 |
| 1 | misc 2 (7 flags) | 2 |

So a V5 speaker's battery and charging state can be shown **without connecting**.

## GATT

- Service `65786365-6C70-6F69-6E74-2E636F6D0000` (ASCII `excelpoint.com`).
- `…0001` notify (speaker → app), `…0002` write (app → speaker), `…0003` "secure" rx/tx (unused here). CCCD `2902`.
- Writes with response. One command in flight; wait for its reply or timeout.
- Legacy: discover services 1000 ms after connect, request MTU 512 after 800 ms. Timeout 1500 ms (2000 ms in JBL Portable), 3 retries.
- V5: request MTU 500. Timeout 6000 ms.
- No pairing or handshake needed for reads or EQ writes on Flip 7 fw 0.7.2.0 [hw]. JBL ONE runs an optional setup "auth" (`F1`) only if the cloud config enables it: **check on current firmware**.

## Legacy frames

`AA | cmd:u8 | len:u8 | payload`. Long form `AA | cmd | len:u16be | payload` for `92 94 96 97 98 99`, or any notification > 127 bytes. No checksum.
Replies may be split over notifications or packed several per notification [hw]: reassemble.

- ACK: `AA 00 02 <cmd> <status>`, status `00` = ok.
- NAK: `AA EE <n> <cmd> …` = unsupported.
- `A6` quirk (Flip 7 fw 0.7.6.0): length byte `00`, payload follows in the same notification [hw].
- JBL ONE parses one frame per notification; long (u16be) only for `94`/`96`/`99` or >255 bytes.
- Flip 7 fw 0.7.6.0 needs no `F1` auth for `11 41 7A 65 67 98 97 B1 B2 A8 9D` [hw]; `6C` → `EE`.
- No correlation ID; match replies by command. `64` (EQ changed), `12`, `16`, `66`, `B3` etc. also arrive unsolicited.

| Req | Reply | What | Payload |
|---|---|---|---|
| `11` | `12`×n | device info | none; one `12` per token [hw] |
| `13` | `12` | one info token | `00 <token>` (`44` = battery) |
| `15` | ACK | set info | `00 C1 <n> <utf8>` rename (JBL ONE: ≤16 chars; speaker holds ≥19); `00 46 <ch>` channel |
| `17` | `16` | role check | → role 0 normal, 1 master, 2 slave, 3 standby |
| `31` | — | identify (beep/flash) [hw: Flip 7] | `00` |
| `41` | `42` | firmware | → bytes joined with `.` (`00 07 02 00` → 0.7.2.0) [hw] |
| `65` / `67` | `66` / ACK | feedback tones | set `01` on, `00` off |
| `6A` | ACK, then `6B` | link mode | `00` off, `01` PartyBoost, `02` Auracast; `6B` = role |
| `6C` / `6E` | `6D` / ACK | bass/mid/treble EQ (Charge 5, Flip 6 …) [hw] | see EQ |
| `7A` | `7B` | serial | → ASCII |
| `97` / `98` | `99` (Flip 7 0.7.6.0; JBL ONE also accepts ACK) | 7-band EQ [hw] | long frames; see EQ |
| `9D` | `9E` | usage | `02 0C 0B` → `{id 04 u32be}`: `0B` power-on min, `0C` playback min |
| `A0` | `A2` | create stereo/Auracast group | TLV: `01 01 <1 group, 2 ungroup>  02 01 <1 stereo>  03 01 <1 primary, 2 secondary>  04 01 <channel 1 L, 2 R>  05 04 <group id>  06 <n> <name ≤30>  07 <n> <partner MAC>  08 01 14`. JBL ONE: primary first, secondary ~1 s later with the other channel; each gets the other's MAC |
| `A1` | `A2` | Auracast group info | none → same TLV as `A0` (`04` channel, `05` group ID, `06` name, `07` partner MAC) |
| `A8` / `A7` | `A6` | player | req `01 02 03` → `01 01 <playing> 02 01 <x> 03 01 <vol>`; empty req → empty `A6` [hw]. Set `<id> 01 <v>`: id 1 play/pause, 2 skip (0 prev, 1 next), 3 volume 0–32. Flip 7: `A7` ignored, no reply [hw]; JBL ONE never sends it. Flip 7 `A8` reply is fixed (`01 01 01 02 01 01 03 01 0F`) whether playing or idle and whatever the phone's volume: no player state there [hw] |
| `AF` | `B0` | Auracast sound quality | `00`/`01` |
| `B1` / `B2` | `B3` | Playtime Boost | set `00`/`01` |
| `E7` | `E8` | Auracast assistant (speaker joins a nearby broadcast; JBL ONE, cloud-gated models) | `00` status, `01 [window]` scan, `02` stop. `E8` TLV: `01` address, `02` name, `03` status, `04` needs code, `06` code, `20`–`24` subgroup index/name/active/supported/quality. Status 0 none, 1 ok, 2 timeout; role 0 none, 1 joined, 2 broadcasting |
| `EC` | ACK `00 EC <r>` | Auracast assistant join/leave | join `01  01 06 <addr>  [20 01 <subgroup>]  [06 <n> <code>]`, leave `00` → r: 0 ok, 1 wrong code, 2 timeout, 3 error; ~10 s |
| `15` `00 46 <ch>` | ACK | stereo channel switch, primary only | 1 L, 2 R |
| `ED` | `E8` | Auracast assistant broadcast | `01` start, `00` stop; quality 0 standard, 1 high; layout unchecked |
| `F1` | `F2` | auth (plays a tone) | `<action 1 play, 2 cancel> <seconds>` → `00` ok |

Not over BLE on legacy: auto standby/power-off, factory reset (button combo).
Avoid: `01 02 82 00` (clears analytics the official app reads), `AB`/`AC` (vendor feature control), `43`–`4D` (firmware update).

### Info tokens (`12` payload `00 | token | value`)

| Token | Len | Meaning |
|---|---|---|
| `42` | 2 | PID, big-endian |
| `43` | 1 | colour ID |
| `44` | 1 | battery: bit7 charging, bits0–6 % [hw] |
| `45` | 1 | linked device count |
| `46` | 1 | channel 0 none, 1 L, 2 R |
| `47` | 1 | audio source 0 none, 1 A2DP, 2 AUX, 3 receiver, 4 FM, 5 DAB. Flip 7: `01` while streaming, not pushed on change; poll with `13 00 47` [hw] |
| `48` | 6 | MAC, in display order (`50 1B 6A FA 27 C7`) [hw] |
| `49` | 1 | stereo lock |
| `4A` | 2 | CRC16 of MAC |
| `4C` | 1 | Auracast support |
| `4D` | 4 | firmware (binary, or ASCII digits on Go 4) [hw] |
| `4F`, `51` | 1 | long-lasting stereo connected |
| `50` | 4 | DAB firmware |
| `53` | 1 | mic connected |

Flip 7 fw 0.7.6.0 sends `C1 42 43 44 46 47 48 49 4A 4B 4C C2 4D 4F 53` for `11`; `4B` meaning unknown [hw].
| `C1` | 1+n | name |
| `C2` | 1+n | serial |

High-bit tokens are length-prefixed strings. Older speakers (Charge 4) pack several tokens in one frame.

## V5 packets

`identifier:u16le | command:u16le | count:u8 | index:u8 | len:u16le | payload`. Identifier `DD00` direct, `DD01` forwarded to stereo partner, `DD02` subwoofer. Split payload at `MTU − 8`; reassemble by index.

| Cmd | Dir | Payload |
|---|---|---|
| `0001` GET | → | `feature:u16le`… |
| `0001` reply | ← | `status:u16le` then `{feature:u16le len:u16le value}`… |
| `0002` SET | → | `{feature len value}`… ; reply = status only |
| `0003` notify | ← | `status` then features (unsolicited) |
| `0004` to device | → | features; used to answer HeartBeat |

- Status u16le: bit15 = fail (0 = ok), bits14–8 category, bits7–0 error.
- **HeartBeat**: when a notify carries feature `0002`, answer with cmd `0004` + feature `0002`, length 0.

| Feature | Hex | Value |
|---|---|---|
| ProductID | `0004` | u16 |
| ColorID | `0005` | u16 |
| DeviceName | `0006` | UTF-8 |
| LeftSerialNumber | `0008` | ASCII |
| DeviceMacAddress | `000A` | 6 |
| FirmwareVersion | `000C` | bytes joined with `.` |
| Battery (left) | `000D` | bit7 charging, bits0–6 % |
| Battery (right) | `000E` | same |
| FactoryReset | `000F` | empty |
| ManualPowerOff | `0011` | u16le delay s (JBL ONE sends 0) |
| AutoPowerOff | `0012` | u16le: bit15 on, bits0–14 s (off → `7FFF`) |
| AutoStandby | `0013` | u16le: bit15 on, bits0–14 s |
| PowerStatus | `0045` | u8, non-zero = on |
| ManualPowerOn | `004F` | u16le `0`; JBL ONE sends it over its "secure GATT" link (not checked) |
| RemotePowerEnableStatus | `0056` | `01` on |
| TotalPlaybackTime | `1008` | u32 |
| AuracastMode | `2004` | u8 |
| AuracastStandardQuality | `2005` | u8 |
| PlaytimeBoost | `2006` | `00`/`01` |
| BassBoost | `2009` | bit7 on, low bits 1 Deep / 2 Punchy (off keeps the kind) |
| IdentifyDevice | `2011` | u8 type |
| FeedbackTone (portable) | `0C40` | bit7 on |
| EqInfoQuery | `0E01` | `FF` = all |
| EqInfo | `0E02` | parametric, see EQ |
| EqInfoPortable / EqSetPortable | `0E7E` / `0E7F` | quantized 7-band (Grip-style) |
| Party status/group/conn/role/channel | `2C00`–`2C04` | u8 each |
| PartyGroupName / ID / Action | `2C05` / `2C06` / `2C07` | 16 / 4 / 1. Stereo: `2C07` `01` on both speakers pairs, `00` unpairs; `2C04` switches channel |
| PartyGroupType | `2C01` | 0 normal, 1 party, 2 Auracast stereo, 3 TWS, 4 LL stereo, 5 AirTouch stereo, 7/8 surround. Stereo = 2–5 |
| Party partner MAC | `2C81` | 6 |
| SmartEQ | `0E80` | bit7 on |
| SleepTimer / left | `0CB1` / `0CB3` | u32le: bit31 on, s. JBL ONE uses it on home speakers only |
| PairingMode | `0BA5` | set `01 <timeout s>`; read `01` = pairing |
| Song / Artist | `2D43` / `2D44` | UTF-8. JBL ONE uses it on home speakers only |
| Auracast assistant info | `0B80` | status (0 idle, 1 scanning, 2/3 joined, 4/5 scanning + joined), subgroup, group (40/41 B), subgroups |
| … scan | `0B81` | `01`/`00`, timeout s (60) |
| … group found | `0B82` | MAC 6, address type, flags (bit7 locked, bit6 SQ, bit5 HQ), name NUL-terminated |
| … select | `0B83` | action (0 leave, 1 join, 2 join with code), address type, MAC 6, status `FF`, code ≤32 ASCII. Notify status: 1 ok, 2 timeout, 3 wrong code, 4 code needed |
| … play | `0B85` | op, subgroup, quality. Join/leave = `0B85` + `0B83` in one SET |
| LLS connection | `2C80` | u8 |
| AudioOperation | `2D40` | 0 stop, 1 pause, 2 play, 3 prev, 4 next |
| AudioMuteStatus | `2D41` | u8 |
| AudioVolume | `2D42` | u8 |
| AudioPlayingStatus | `2D49` | u8 |
| PairedBTDeviceList | `0BA3` | 39 B each: MAC 6 (display order), name 32 (UTF-8, NUL-padded), flags (bit7 connected, bit6 active, bit5 peripheral). JBL ONE reads it on models with its Auracast assistant; untested |
| OperatePairedBTDevice | `0BA4` | MAC 6, op: `00` disconnect, `01` connect, `02` forget |

Full ID list (234 features incl. lights, mics, Auracast assistant): `V5DevInfoFeatID` in the JBL ONE app.

## Lights (V5)

Not yet checked on hardware. Encoding from JBL ONE beans; per-model controls from JBL Portable (`product_list_config.json`, light UI).

| Feature | Hex | Value |
|---|---|---|
| LightingStatus | `0D00` | bit7 on, bits5–4 syncing, bit6 preview. JBL ONE writes `90`/`10`, JBL Portable `80`/`7F`. Read `1F` = none |
| LightShow | `0D40` | effect ID |
| LightBrightness | `0D41` | bit7 on, bits6–0 level 0–100 (`7F` = keep). Grip on/off lives here (JBL ONE) |
| LightingTemperature / LightingSpeed | `0D42` / `0D43` | as brightness |
| LightShowShuffle | `0D44` | (effect, on) pairs |
| BassBoostLight | `0D45` | `01` on |
| LightColorPresets | `0D46` | palette 1–4 |
| LightingCustomColor | `0D47` | RGB |
| LightingEffectInfoList | `0D4A` | 7 B each: effect, active, loop, colour ID, RGB |
| LightingSunsetMode | `0D61` | on, duration:u16le, countdown:u16le (s, `FFFF` = none) |
| ChargingLight | `0D62` | `01` on |
| RGBColorLooping | `0D80` | cycle, R, G, B. JBL Portable sends near-reds as `FF0000` |

Effects: `81` Neon, `88` Loop, `89` Bounce, `8A` Trim, `8B` Switch, `8C` Freeze, `91` Warning.

- Grip `2132`: effects, brightness, temperature, palettes. Effects Freeze Bounce Trim Switch Neon if fw `a.b.c` has `a>25 || b>23 || (b==23 && c>=11)`, else Freeze Trim Bounce Warning.
- Go 5 `2168`: effects Bounce Loop Switch Freeze. JBL Portable writes brightness as `80`/`7F` only.
- Xtreme 5 `2169`: effects Bounce Loop Trim Switch Freeze Neon; colour/cycle (JBL Portable dims it for Neon).
- Pulse 3/4/5: legacy LED commands, not implemented.

## EQ

Categories: `00` balance, `01`/`02` bass boost, `03` vocal, `04` metal, `05` classical, `06` JBL Signature, `07` relaxing, `08` energetic, `09` extreme, `0A` movie, `0B` chill (**sent as `22`**), `21`–`2B` reserved (`21` = Playtime Boost curve), `C1` custom (levels), `C2` custom (full parametric).

- 7-band legacy write `97`: `cat cat | count | sr:u32be | count × band` [hw]. Band = `type:u8 gain:f32be freq:f32be q:f32be`. Types: 0 low shelf, 1 peaking, 2 high shelf, 3 low pass, 4 high pass.
- `98 00 00` → `99`: `active | C2 | count | sr | bands`; bands are always the stored custom curve [hw].
- Picking a preset = write its category + its curve; leaves the custom curve alone [hw].
- Level-custom `C1`: `C1 C1 | scope | count | (band level)…`.
- Simple EQ `6E`: `cat | n | (type level)…`, type 1 bass, 2 mid, 3 treble; custom cat `C1`. `6D` = `scope | active | {cat n (type level)…}…` [hw].
- V5 `0E02` (JBL Portable, per openjbl; not yet checked in JBL ONE): `cat | 01 | 07 | 0:u32 | 48000:u32be | 0:u32 | 0:u32 | bands`; band order `type freq gain q`. V5 cat map: `01→50 03→02 06→80 07→81 08→82 09→83 22→85 C1/C2→C1`.
- V5 `0E7F` (Grip, Go 5, Essential SE; same source): `C1 | 7 band indices`; band 1 idx 0–12 = +6…0 (0.5 dB), 13–24 = −0.75…−9 (0.75 dB); bands 2–7 idx 0–24 = +6…−6.
- Flip 7 UI: 125/250/500/1k/2k/4k/8k Hz; Q 0.707 shelves, 2 peaks; band 1 −9…+6 dB, bands 2–7 ±6 dB [hw].
- "In-app EQ algorithm" models (cloud flag `InAppEQAlgorithm`; Xtreme 4 special-cased): a **preset** write `97` is `cat | biquad coefficients` computed by the app (RBJ cookbook, bilinear). Generic: 5 × i32le per band, Q29 (`× 2^29`, order b0 b1 b2 −a1 −a2, normalised by a0). Xtreme 4: per band 10 ints = (hi, lo) for b2 b1 −a2 −a1 b0 (all / a0), with `y = x·2^13`: `hi = (int(y) mod 2^16)·256`, `lo = frac(y)·2^23` (byte packing still to read). Custom writes stay `C1`/`C2`. Implement + verify on Xtreme 4.

Preset curves (7-band, 48 kHz) are in `crates/proto/src/eq.rs` (`PRESETS_7`), from JBL ONE's portable preset table.

## To verify on hardware

- `6A` Auracast/PartyBoost and `A0` stereo on Flip 7 + Xtreme 4; `A1` reply; `15 00 46` channel switch.
- `E7`/`EC` Auracast assistant: which legacy models answer; `E8` TLV order.
- V5 stereo: whether `2C04` right after `2C07` sets the channel; partner MAC needed.
- V5 extras (`2009`, `0E80`, `0CB1`, `0BA5`, `0011`/`004F`, `0D45`/`0D61`/`0D62`, `0B80`–`0B85`): which portables answer.
- V5 `0BA3`/`0BA4` paired devices: which models answer; whether the list is pushed on change.
- Legacy speakers report only a linked-device count (token `45`); no names.
- Flip 6 over BR/EDR GATT from macOS/Windows/Linux.
