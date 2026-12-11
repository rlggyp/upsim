# upsim

A mock SNMP agent for a UPS. It serves the mandatory objects of the **RFC 1628 UPS-MIB** (`upsFullCompliance`) over SNMPv2c, so SNMP exporters and collectors can be tested without a real UPS.

Status: **MVP-1**. Objects are read-only and their values are static.

## Requirements

- Rust 1.88 or newer (edition 2024)

## Running

```sh
cargo run                          # 127.0.0.1:1161, community "public"
cargo run -- --alarm               # one dummy alarm (upsAlarmTempBad)
cargo run -- --bind 0.0.0.0:1161   # accept connections from the network
cargo run -- --output-phases 3     # 3-phase output, 3-phase bypass
```

Every option can also be set with an environment variable. Priority: CLI flag, then environment variable, then default. An invalid value is an error at startup, even when a CLI flag overrides it.

| Variable | Flag | Values | Default |
| :--- | :--- | :--- | :--- |
| `UPSIM_BIND` | `--bind` | `addr:port` | `127.0.0.1:1161` |
| `UPSIM_ALARM` | `--alarm` | `true`/`1`/`false`/`0`, case-insensitive | `false` |
| `UPSIM_INPUT_PHASES` | `--input-phases` | `1` or `3` | `3` |
| `UPSIM_OUTPUT_PHASES` | `--output-phases` | `1` or `3` | `1` |
| `UPSIM_COMMUNITY` | `--community` | non-empty string | `public` |

```sh
UPSIM_OUTPUT_PHASES=3 UPSIM_ALARM=true cargo run
UPSIM_OUTPUT_PHASES=3 cargo run -- --output-phases 1   # CLI wins: 3-1-1
```

Supported phase combinations (input-output-bypass). Bypass always equals output, because it feeds the same load bus:

| Combination | OIDs | OIDs with `--alarm` | How |
| :--- | :--- | :--- | :--- |
| 1-1-1 | 44 | 46 | `--input-phases 1` |
| 3-1-1 (default) | 48 | 50 | default |
| 3-3-3 | 58 | 60 | `--output-phases 3` |

Other combinations are rejected, for example `unsupported phases 1-3-3 (input-output-bypass): use 1-1-1, 3-1-1 or 3-3-3`.

Query with Net-SNMP:

```sh
snmpget      -v2c -c public 127.0.0.1:1161 1.3.6.1.2.1.33.1.2.4.0
snmpwalk     -v2c -c public 127.0.0.1:1161 1.3.6.1.2.1.33
snmpbulkwalk -v2c -c public 127.0.0.1:1161 1.3.6.1.2.1.33
```

## What is served

With the default phases (3-1-1), 48 OIDs under `1.3.6.1.2.1.33`, plus 3 MIB-2 `system` OIDs. Scalars end in `.0`; table rows end in their line index (`.1` to `.N`). `--alarm` adds 2 OIDs.

Voltages are 230 V phase-to-neutral on every line (3P+N convention). Frequency is 50.0 Hz on all lines. Per-phase values are fixed, so `snmpwalk` output is stable across runs.

**MIB-2 system (3)**

| OID | Name | Value |
| :--- | :--- | :--- |
| `1.3.6.1.2.1.1.1.0` | sysDescr | "upsim RFC 1628 mock UPS" |
| `1.3.6.1.2.1.1.2.0` | sysObjectID | `0.0` |
| `1.3.6.1.2.1.1.3.0` | sysUpTime | 0 (TimeTicks) |

**Ident (6)**

| OID | Name | Value |
| :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.1.1.0` | upsIdentManufacturer | "UPSIM" |
| `1.3.6.1.2.1.33.1.1.2.0` | upsIdentModel | "Mock UPS 3000" |
| `1.3.6.1.2.1.33.1.1.3.0` | upsIdentUPSSoftwareVersion | "1.0.0" |
| `1.3.6.1.2.1.33.1.1.4.0` | upsIdentAgentSoftwareVersion | "0.1.0" |
| `1.3.6.1.2.1.33.1.1.5.0` | upsIdentName | "mock-ups" |
| `1.3.6.1.2.1.33.1.1.6.0` | upsIdentAttachedDevices | "none" |

**Battery (4)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.2.1.0` | upsBatteryStatus | 2 (batteryNormal) | enum |
| `1.3.6.1.2.1.33.1.2.2.0` | upsSecondsOnBattery | 0 | seconds |
| `1.3.6.1.2.1.33.1.2.3.0` | upsEstimatedMinutesRemaining | 60 | minutes |
| `1.3.6.1.2.1.33.1.2.4.0` | upsEstimatedChargeRemaining | 100 | percent |

**Input (4)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.3.1.0` | upsInputLineBads | 0 | counter |
| `1.3.6.1.2.1.33.1.3.2.0` | upsInputNumLines | 3 (`--input-phases`) | count |
| `1.3.6.1.2.1.33.1.3.3.1.2.N` | upsInputFrequency | 500 | 0.1 Hz (50.0 Hz) |
| `1.3.6.1.2.1.33.1.3.3.1.3.N` | upsInputVoltage | 230 | RMS volts |

**Output (3 scalars, plus 4 columns per line)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.4.1.0` | upsOutputSource | 3 (normal) | enum |
| `1.3.6.1.2.1.33.1.4.2.0` | upsOutputFrequency | 500 | 0.1 Hz (50.0 Hz) |
| `1.3.6.1.2.1.33.1.4.3.0` | upsOutputNumLines | 1 (`--output-phases`) | count |
| `1.3.6.1.2.1.33.1.4.4.1.2.N` | upsOutputVoltage | 230 | RMS volts |
| `1.3.6.1.2.1.33.1.4.4.1.3.N` | upsOutputCurrent | 50 (1 phase); 16, 15, 17 (3 phase) | 0.1 A |
| `1.3.6.1.2.1.33.1.4.4.1.4.N` | upsOutputPower | 1035 (1 phase); 331, 310, 352 (3 phase) | watts |
| `1.3.6.1.2.1.33.1.4.4.1.5.N` | upsOutputPercentLoad | 38 (1 phase); 37, 34, 39 (3 phase) | percent |

**Bypass (3)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.5.1.0` | upsBypassFrequency | 500 | 0.1 Hz (50.0 Hz) |
| `1.3.6.1.2.1.33.1.5.2.0` | upsBypassNumLines | equal to output phases | count |
| `1.3.6.1.2.1.33.1.5.3.1.2.N` | upsBypassVoltage | 230 | RMS volts |

Per-phase load is `power / (2700 W ÷ output phases)`, rounded to the nearest integer. Three-phase output power sums to 993 W, which is slightly below the 1035 W of the 1-phase case.

**Alarm (1, plus 2 with `--alarm`)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.6.1.0` | upsAlarmsPresent | 0 (1 with `--alarm`) | count |
| `1.3.6.1.2.1.33.1.6.2.1.2.1` | upsAlarmDescr.1 | upsAlarmTempBad OID (`--alarm` only) | OID |
| `1.3.6.1.2.1.33.1.6.2.1.3.1` | upsAlarmTime.1 | 0 (`--alarm` only) | TimeTicks |

**Test (6)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.7.1.0` | upsTestId | upsTestNoTestsInitiated | OID |
| `1.3.6.1.2.1.33.1.7.2.0` | upsTestSpinLock | 1 | counter |
| `1.3.6.1.2.1.33.1.7.3.0` | upsTestResultsSummary | 6 (noTestsInitiated) | enum |
| `1.3.6.1.2.1.33.1.7.4.0` | upsTestResultsDetail | "" | string |
| `1.3.6.1.2.1.33.1.7.5.0` | upsTestStartTime | 0 | TimeTicks |
| `1.3.6.1.2.1.33.1.7.6.0` | upsTestElapsedTime | 0 | TimeTicks |

**Control (5)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.8.1.0` | upsShutdownType | 1 (output) | enum |
| `1.3.6.1.2.1.33.1.8.2.0` | upsShutdownAfterDelay | -1 | seconds |
| `1.3.6.1.2.1.33.1.8.3.0` | upsStartupAfterDelay | -1 | seconds |
| `1.3.6.1.2.1.33.1.8.4.0` | upsRebootWithDuration | -1 | seconds |
| `1.3.6.1.2.1.33.1.8.5.0` | upsAutoRestart | 1 (on) | enum |

**Config (8)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.9.1.0` | upsConfigInputVoltage | 230 | RMS volts |
| `1.3.6.1.2.1.33.1.9.2.0` | upsConfigInputFreq | 500 | 0.1 Hz (50.0 Hz) |
| `1.3.6.1.2.1.33.1.9.3.0` | upsConfigOutputVoltage | 230 | RMS volts |
| `1.3.6.1.2.1.33.1.9.4.0` | upsConfigOutputFreq | 500 | 0.1 Hz (50.0 Hz) |
| `1.3.6.1.2.1.33.1.9.5.0` | upsConfigOutputVA | 3000 | volt-amps |
| `1.3.6.1.2.1.33.1.9.6.0` | upsConfigOutputPower | 2700 | watts |
| `1.3.6.1.2.1.33.1.9.7.0` | upsConfigLowBattTime | 5 | minutes |
| `1.3.6.1.2.1.33.1.9.8.0` | upsConfigAudibleStatus | 2 (enabled) | enum |

Types and ranges follow `RFC1628_UPS_MIB.MIB` in this repository. Dummy values are chosen to be realistic, for example 230 V and 50.0 Hz.

**Scaling:** frequencies and currents are sent as raw integers. For example, `500` means 50.0 Hz (scale `0.1`). Exporters must divide by the scale.

## Limitations

- **Read-only.** `SET` returns `notWritable`.
- No traps, no SNMPv3. SNMPv2c sends the community in plain text, so it is not authentication.
- Values are static. `sysUpTime` is always 0.
- The default bind is loopback. Use `--bind 0.0.0.0:...` only on a trusted network.

## Tests

```sh
cargo test
```

The integration tests in `tests/walk.rs` check GETNEXT ordering, that GETBULK matches GETNEXT, the `--alarm` mode, and GET on OIDs that are not served.
