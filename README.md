# upsim

A mock SNMP agent for a UPS. It serves the mandatory objects of the **RFC 1628 UPS-MIB** (`upsFullCompliance`) over SNMPv2c, so SNMP exporters and collectors can be tested without a real UPS.

Values are set from a web page while the agent runs. The SNMP side is read-only.

## Requirements

- Rust 1.88 or newer (edition 2024)

## Running

```sh
cargo run                                   # SNMP 127.0.0.1:1161, web UI http://127.0.0.1:12000
cargo run -- --bind 0.0.0.0:1161            # accept SNMP from the network
cargo run -- --web-bind 127.0.0.1:13000     # different web port
```

Startup options can also be set with environment variables. Priority: CLI flag, then environment variable, then default. An invalid value is an error at startup, even when a CLI flag overrides it.

| Variable | Flag | Values | Default |
| :--- | :--- | :--- | :--- |
| `UPSIM_BIND` | `--bind` | `addr:port` | `127.0.0.1:1161` |
| `UPSIM_WEB_BIND` | `--web-bind` | `addr:port` | `127.0.0.1:12000` |

Everything else is set in the web UI: phases, output source, battery status, simulation ranges, alarms, and the SNMP community (default `public`). Settings live in memory, so a restart returns them to the defaults.

Changing the community restarts the SNMP agent on the same bind address. Requests in flight during the restart can time out.

### Web UI

Open `http://127.0.0.1:12000`. Every change in the form is applied as soon as it is made. The page receives live values from the agent over Server-Sent Events, once per second, so it never needs a refresh. A change is applied as a whole or not at all.

### Phases

Only three UPS phase combinations are valid (input-output-bypass). Bypass always equals output, because it feeds the same load bus.

| Combination | OIDs | OIDs with one alarm |
| :--- | :--- | :--- |
| 1-1-1 | 44 | 46 |
| 3-1-1 (default) | 48 | 50 |
| 3-3-3 | 58 | 60 |

Other combinations are rejected, for example `unsupported phases 1-3-3 (input-output-bypass): use 1-1-1, 3-1-1 or 3-3-3`.

### Query with Net-SNMP

```sh
snmpget      -v2c -c public 127.0.0.1:1161 1.3.6.1.2.1.33.1.2.4.0
snmpwalk     -v2c -c public 127.0.0.1:1161 1.3.6.1.2.1.33
snmpbulkwalk -v2c -c public 127.0.0.1:1161 1.3.6.1.2.1.33
```

## What is served

With the default phases (3-1-1), 48 OIDs under `1.3.6.1.2.1.33`, plus 3 MIB-2 `system` OIDs. Scalars end in `.0`; table rows end in their line index (`.1` to `.N`). Each active alarm adds 2 OIDs.

Voltages are phase-to-neutral on every line (3P+N convention). The default is 230 V and 50.0 Hz.

The values below are the defaults. Those marked as simulated change with the ranges set in the web UI.

**MIB-2 system (3)**

| OID | Name | Value |
| :--- | :--- | :--- |
| `1.3.6.1.2.1.1.1.0` | sysDescr | "upsim RFC 1628 mock UPS" |
| `1.3.6.1.2.1.1.2.0` | sysObjectID | `0.0` |
| `1.3.6.1.2.1.1.3.0` | sysUpTime | time since start (TimeTicks) |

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
| `1.3.6.1.2.1.33.1.2.1.0` | upsBatteryStatus | 2 (batteryNormal), set in UI | enum |
| `1.3.6.1.2.1.33.1.2.2.0` | upsSecondsOnBattery | seconds since output source became battery; 0 otherwise | seconds |
| `1.3.6.1.2.1.33.1.2.3.0` | upsEstimatedMinutesRemaining | 60, simulated (battery runtime range) | minutes |
| `1.3.6.1.2.1.33.1.2.4.0` | upsEstimatedChargeRemaining | 100, simulated (battery charge range) | percent |

**Input (2 scalars plus 2 columns per line)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.3.1.0` | upsInputLineBads | 0 | counter |
| `1.3.6.1.2.1.33.1.3.2.0` | upsInputNumLines | number of input phases | count |
| `1.3.6.1.2.1.33.1.3.3.1.2.N` | upsInputFrequency | 500, simulated | 0.1 Hz |
| `1.3.6.1.2.1.33.1.3.3.1.3.N` | upsInputVoltage | 230, simulated | RMS volts |

**Output (3 scalars plus 4 columns per line)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.4.1.0` | upsOutputSource | 3 (normal), set in UI | enum |
| `1.3.6.1.2.1.33.1.4.2.0` | upsOutputFrequency | 500, simulated | 0.1 Hz |
| `1.3.6.1.2.1.33.1.4.3.0` | upsOutputNumLines | number of output phases | count |
| `1.3.6.1.2.1.33.1.4.4.1.2.N` | upsOutputVoltage | 230, simulated | RMS volts |
| `1.3.6.1.2.1.33.1.4.4.1.3.N` | upsOutputCurrent | from power and voltage | 0.1 A |
| `1.3.6.1.2.1.33.1.4.4.1.4.N` | upsOutputPower | from load: 2700 W * load / output phases | watts |
| `1.3.6.1.2.1.33.1.4.4.1.5.N` | upsOutputPercentLoad | 38, simulated | percent |

Power and current follow from load, so they always agree. Current is `power / (voltage * 0.9)`, in 0.1 A. At the default of 38% on one line, that is 1026 W and 50 (5.0 A).

**Bypass (3)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.5.1.0` | upsBypassFrequency | 500, simulated | 0.1 Hz |
| `1.3.6.1.2.1.33.1.5.2.0` | upsBypassNumLines | equal to output phases | count |
| `1.3.6.1.2.1.33.1.5.3.1.2.N` | upsBypassVoltage | 230, simulated | RMS volts |

**Alarm (1 plus 2 per active alarm)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.6.1.0` | upsAlarmsPresent | number of active alarms | count |
| `1.3.6.1.2.1.33.1.6.2.1.2.ID` | upsAlarmDescr.ID | OID of the alarm, e.g. `1.3.6.1.2.1.33.1.6.3.5` for upsAlarmTempBad | OID |
| `1.3.6.1.2.1.33.1.6.2.1.3.ID` | upsAlarmTime.ID | sysUpTime when the alarm was turned on | TimeTicks |

Alarms are chosen in the UI from the 24 well-known alarms in the MIB. `ID` counts up in the order alarms are turned on, and an alarm keeps its ID until it is turned off.

**Test (6)**

| OID | Name | Value | Unit |
| :--- | :--- | :--- | :--- |
| `1.3.6.1.2.1.33.1.7.1.0` | upsTestId | upsTestNoTestsInitiated | OID |
| `1.3.6.1.2.1.33.1.7.2.0` | upsTestSpinLock | 1 | counter |
| `1.3.6.1.2.1.33.1.7.3.0` | upsTestResultsSummary | 6 (noTestsInitiated) | enum |
| `1.3.6.1.2.1.33.1.7.4.0` | upsTestResultsDetail | "" | string |
| `1.3.6.1.2.1.33.1.7.5.0` | upsTestStartTime | 0 | TimeTicks |
| `1.3.6.1.2.1.33.1.7.6.0` | upsTestElapsedTime | 0 | INTEGER (TimeInterval) |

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
| `1.3.6.1.2.1.33.1.9.2.0` | upsConfigInputFreq | 500 | 0.1 Hz |
| `1.3.6.1.2.1.33.1.9.3.0` | upsConfigOutputVoltage | 230 | RMS volts |
| `1.3.6.1.2.1.33.1.9.4.0` | upsConfigOutputFreq | 500 | 0.1 Hz |
| `1.3.6.1.2.1.33.1.9.5.0` | upsConfigOutputVA | 3000 | volt-amps |
| `1.3.6.1.2.1.33.1.9.6.0` | upsConfigOutputPower | 2700 | watts |
| `1.3.6.1.2.1.33.1.9.7.0` | upsConfigLowBattTime | 5 | minutes |
| `1.3.6.1.2.1.33.1.9.8.0` | upsConfigAudibleStatus | 2 (enabled) | enum |

Config values are fixed and do not follow the UI.

### Simulation ranges

Each measured value has a minimum and a maximum in the UI. The agent picks a value in that range for each line. It changes every 5 seconds, and it is the same for every OID in that 5-second window. When min equals max, the value is fixed.

| Range | Unit in UI | Allowed |
| :--- | :--- | :--- |
| Input and output voltage, bypass voltage | V | 0 to 1000 |
| Input, output, and bypass frequency | Hz (one decimal) | 0 to 100 |
| Output load | % | 0 to 200 (MIB limit) |
| Battery charge | % | 0 to 100 |
| Battery runtime | minutes | 1 to 1440 |

Frequencies are sent as raw integers. For example, `500` means 50.0 Hz (scale `0.1`). Exporters must multiply by the scale. The API uses the raw values, while the UI shows Hz.

### Enums

- **Output source:** other, none, normal, bypass, battery, booster, reducer (1 to 7, default normal).
- **Battery status:** unknown, batteryNormal, batteryLow, batteryDepleted (1 to 4, default batteryNormal).

Selecting `battery` as the output source starts `upsSecondsOnBattery`. It does not turn on `upsAlarmOnBattery`, so you can test unusual combinations too.

## Limitations

- **Read-only over SNMP.** `SET` returns `notWritable`.
- No traps and no SNMPv3. SNMPv2c sends the community in plain text, so it is not authentication.
- The web UI has no login. It is bound to loopback by default. A non-loopback `--web-bind` prints a warning at startup.
- Settings are not saved. A restart returns to the defaults.

## Tests

```sh
cargo test
```

- `tests/walk.rs`: GETNEXT ordering, GETBULK matching GETNEXT, phase combinations and row invariants, per-line power and current, alarms, GET on unserved OIDs, and wrong community.
- `tests/web.rs`: PUT changes the SNMP answer, invalid PUT changes nothing, a community change reaches the supervisor, and the stream sends a snapshot.
- Unit tests in `src/`: range and enum validation, simulation bounds, power and current, and the startup config parser.

End to end, with a running agent:

```sh
./scripts/e2e.sh
```
