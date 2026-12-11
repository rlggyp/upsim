//! Mock RFC 1628 UPS MIB: settings, simulated values, and the GET/GETNEXT handler.
//! Source of truth for OIDs and UNITS: RFC1628_UPS_MIB.MIB.

pub mod web;

use async_snmp::handler::{
    BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, OidTable, RequestContext,
};
use async_snmp::{Oid, Value, VarBind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, RwLock};
use std::time::Instant;

const UPS: &str = "1.3.6.1.2.1.33.1";
/// Full output load of a 2700 W UPS. Power per line is derived from load percent.
const CAPACITY_W: i32 = 2700;
/// Battery output source as defined in upsOutputSource.
const SOURCE_BATTERY: i32 = 5;

/// The 24 well-known alarms from the MIB (upsWellKnownAlarms suffix).
pub const ALARMS: [(&str, u32); 24] = [
    ("upsAlarmBatteryBad", 1),
    ("upsAlarmOnBattery", 2),
    ("upsAlarmLowBattery", 3),
    ("upsAlarmDepletedBattery", 4),
    ("upsAlarmTempBad", 5),
    ("upsAlarmInputBad", 6),
    ("upsAlarmOutputBad", 7),
    ("upsAlarmOutputOverload", 8),
    ("upsAlarmOnBypass", 9),
    ("upsAlarmBypassBad", 10),
    ("upsAlarmOutputOffAsRequested", 11),
    ("upsAlarmUpsOffAsRequested", 12),
    ("upsAlarmChargerFailed", 13),
    ("upsAlarmUpsOutputOff", 14),
    ("upsAlarmUpsSystemOff", 15),
    ("upsAlarmFanFailure", 16),
    ("upsAlarmFuseFailure", 17),
    ("upsAlarmGeneralFault", 18),
    ("upsAlarmDiagnosticTestFailed", 19),
    ("upsAlarmCommunicationsLost", 20),
    ("upsAlarmAwaitingPower", 21),
    ("upsAlarmShutdownPending", 22),
    ("upsAlarmShutdownImminent", 23),
    ("upsAlarmTestInProgress", 24),
];

/// Phase count per group. Only the physically valid UPS combinations exist, and bypass
/// feeds the same load bus as output, so bypass always equals output.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phases {
    input: u32,
    output: u32,
    bypass: u32,
}

impl Phases {
    pub fn new(input: u32, output: u32, bypass: u32) -> Result<Self, String> {
        match (input, output, bypass) {
            (1, 1, 1) | (3, 1, 1) | (3, 3, 3) => Ok(Self {
                input,
                output,
                bypass,
            }),
            _ => Err(format!(
                "unsupported phases {input}-{output}-{bypass} (input-output-bypass): use 1-1-1, 3-1-1 or 3-3-3"
            )),
        }
    }
}

/// Simulation range. `min == max` means a fixed value.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub min: i32,
    pub max: i32,
}

const fn fixed(v: i32) -> Range {
    Range { min: v, max: v }
}

/// Values set from the web UI. Frequencies are raw tenths of Hz, as in the MIB.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub phases: Phases,
    pub input_voltage: Range,
    pub input_frequency: Range,
    pub output_voltage: Range,
    pub output_frequency: Range,
    pub output_load: Range,
    pub output_source: i32,
    pub bypass_voltage: Range,
    pub bypass_frequency: Range,
    pub battery_status: i32,
    pub battery_charge: Range,
    pub battery_runtime: Range,
    pub alarms: Vec<String>,
    pub community: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            phases: Phases::new(3, 1, 1).unwrap(),
            input_voltage: fixed(230),
            input_frequency: fixed(500),
            output_voltage: fixed(230),
            output_frequency: fixed(500),
            output_load: fixed(38),
            output_source: 3,
            bypass_voltage: fixed(230),
            bypass_frequency: fixed(500),
            battery_status: 2,
            battery_charge: fixed(100),
            battery_runtime: fixed(60),
            alarms: Vec::new(),
            community: "public".to_string(),
        }
    }
}

impl Settings {
    /// Rejects anything the UI could send that the MIB or the phase rules do not allow.
    pub fn validate(&self) -> Result<(), String> {
        Phases::new(self.phases.input, self.phases.output, self.phases.bypass)?;
        let ranges = [
            ("input_voltage", self.input_voltage, 0, 1000),
            ("input_frequency", self.input_frequency, 0, 1000),
            ("output_voltage", self.output_voltage, 0, 1000),
            ("output_frequency", self.output_frequency, 0, 1000),
            ("output_load", self.output_load, 0, 200),
            ("bypass_voltage", self.bypass_voltage, 0, 1000),
            ("bypass_frequency", self.bypass_frequency, 0, 1000),
            ("battery_charge", self.battery_charge, 0, 100),
            ("battery_runtime", self.battery_runtime, 1, 1440),
        ];
        for (name, r, lo, hi) in ranges {
            if r.min > r.max || r.min < lo || r.max > hi {
                return Err(format!("{name}: need {lo} <= min <= max <= {hi}"));
            }
        }
        if !(1..=7).contains(&self.output_source) {
            return Err("output_source: 1..7".into());
        }
        if !(1..=4).contains(&self.battery_status) {
            return Err("battery_status: 1..4".into());
        }
        if let Some(bad) = self
            .alarms
            .iter()
            .find(|a| !ALARMS.iter().any(|(n, _)| n == a))
        {
            return Err(format!("unknown alarm: {bad}"));
        }
        if self.community.is_empty() {
            return Err("community: must not be empty".into());
        }
        Ok(())
    }
}

/// State that is not a setting: when the battery started, and the id and time of each active alarm.
#[derive(Default)]
pub struct Runtime {
    battery_since_cs: Option<u32>,
    /// alarm name -> (upsAlarmId, upsAlarmTime in TimeTicks)
    alarm_rows: BTreeMap<String, (u32, u32)>,
    last_alarm_id: u32,
}

/// Shared between the SNMP handler and the web UI.
#[derive(Default)]
pub struct Shared {
    pub settings: Settings,
    pub runtime: Runtime,
}

impl Shared {
    /// Validates and applies `new`. Rejected settings change nothing.
    pub fn update(&mut self, new: Settings, now_cs: u32) -> Result<(), String> {
        new.validate()?;
        let was_battery = self.settings.output_source == SOURCE_BATTERY;
        let is_battery = new.output_source == SOURCE_BATTERY;
        if is_battery && !was_battery {
            self.runtime.battery_since_cs = Some(now_cs);
        } else if !is_battery {
            self.runtime.battery_since_cs = None;
        }
        self.runtime
            .alarm_rows
            .retain(|name, _| new.alarms.contains(name));
        for name in &new.alarms {
            if !self.runtime.alarm_rows.contains_key(name) {
                self.runtime.last_alarm_id += 1;
                let id = self.runtime.last_alarm_id;
                self.runtime.alarm_rows.insert(name.clone(), (id, now_cs));
            }
        }
        self.settings = new;
        Ok(())
    }

    pub fn with(settings: Settings) -> Result<Self, String> {
        let mut shared = Self::default();
        shared.update(settings, 0)?;
        Ok(shared)
    }
}

/// Time since `started` in hundredths of a second (TimeTicks).
pub fn uptime_cs(started: Instant) -> u32 {
    (started.elapsed().as_millis() / 10) as u32
}

/// One served object. `scale` and `unit` are metadata for exporters; the served value is raw.
pub struct OidEntry {
    pub name: &'static str,
    pub unit: &'static str,
    pub scale: f64,
    pub value: Value,
}

fn e(
    oid: &str,
    name: &'static str,
    unit: &'static str,
    scale: f64,
    value: Value,
) -> (Oid, OidEntry) {
    let oid = Oid::parse(oid).expect("valid OID literal");
    (
        oid,
        OidEntry {
            name,
            unit,
            scale,
            value,
        },
    )
}

fn s(text: &'static str) -> Value {
    Value::OctetString(text.into())
}

/// Deterministic value in `r` for `key`, stable within one 5-second `tick`.
fn sim(r: Range, key: &str, tick: u64) -> i32 {
    if r.min == r.max {
        return r.min;
    }
    let mut h = DefaultHasher::new();
    (key, tick).hash(&mut h);
    r.min + (h.finish() % (r.max - r.min + 1) as u64) as i32
}

/// All served OIDs for the current settings. `tick` changes every 5 seconds.
pub fn rows(shared: &Shared, uptime: u32, tick: u64) -> Vec<(Oid, OidEntry)> {
    let st = &shared.settings;
    let rt = &shared.runtime;
    let p = &st.phases;
    let u = |rest: &str| format!("{UPS}.{rest}");
    let pick = |r: Range, key: &str| sim(r, key, tick);
    let mut out = vec![
        // system (MIB-2), so walks of 1.3.6.1.2.1 are meaningful
        e(
            "1.3.6.1.2.1.1.1.0",
            "sysDescr",
            "",
            1.0,
            s("upsim RFC 1628 mock UPS"),
        ),
        e(
            "1.3.6.1.2.1.1.2.0",
            "sysObjectID",
            "",
            1.0,
            Value::ObjectIdentifier(Oid::parse("0.0").unwrap()),
        ),
        e(
            "1.3.6.1.2.1.1.3.0",
            "sysUpTime",
            "",
            1.0,
            Value::TimeTicks(uptime),
        ),
        // Ident
        e(&u("1.1.0"), "upsIdentManufacturer", "", 1.0, s("UPSIM")),
        e(&u("1.2.0"), "upsIdentModel", "", 1.0, s("Mock UPS 3000")),
        e(
            &u("1.3.0"),
            "upsIdentUPSSoftwareVersion",
            "",
            1.0,
            s("1.0.0"),
        ),
        e(
            &u("1.4.0"),
            "upsIdentAgentSoftwareVersion",
            "",
            1.0,
            s("0.1.0"),
        ),
        e(&u("1.5.0"), "upsIdentName", "", 1.0, s("mock-ups")),
        e(&u("1.6.0"), "upsIdentAttachedDevices", "", 1.0, s("none")),
        // Battery
        e(
            &u("2.1.0"),
            "upsBatteryStatus",
            "",
            1.0,
            Value::Integer(st.battery_status),
        ),
        e(
            &u("2.2.0"),
            "upsSecondsOnBattery",
            "seconds",
            1.0,
            Value::Integer(match rt.battery_since_cs {
                Some(t) => (uptime.saturating_sub(t) / 100) as i32,
                None => 0,
            }),
        ),
        e(
            &u("2.3.0"),
            "upsEstimatedMinutesRemaining",
            "minutes",
            1.0,
            Value::Integer(pick(st.battery_runtime, "bat-min")),
        ),
        e(
            &u("2.4.0"),
            "upsEstimatedChargeRemaining",
            "percent",
            1.0,
            Value::Integer(pick(st.battery_charge, "bat-charge")),
        ),
        // Input
        e(
            &u("3.1.0"),
            "upsInputLineBads",
            "",
            1.0,
            Value::Counter32(0),
        ),
        e(
            &u("3.2.0"),
            "upsInputNumLines",
            "",
            1.0,
            Value::Integer(p.input as i32),
        ),
        // Output
        e(
            &u("4.1.0"),
            "upsOutputSource",
            "",
            1.0,
            Value::Integer(st.output_source),
        ),
        e(
            &u("4.2.0"),
            "upsOutputFrequency",
            "0.1 Hertz",
            0.1,
            Value::Integer(pick(st.output_frequency, "out-freq")),
        ),
        e(
            &u("4.3.0"),
            "upsOutputNumLines",
            "",
            1.0,
            Value::Integer(p.output as i32),
        ),
        // Bypass
        e(
            &u("5.1.0"),
            "upsBypassFrequency",
            "0.1 Hertz",
            0.1,
            Value::Integer(pick(st.bypass_frequency, "byp-freq")),
        ),
        e(
            &u("5.2.0"),
            "upsBypassNumLines",
            "",
            1.0,
            Value::Integer(p.bypass as i32),
        ),
        // Alarm
        e(
            &u("6.1.0"),
            "upsAlarmsPresent",
            "",
            1.0,
            Value::Gauge32(rt.alarm_rows.len() as u32),
        ),
        // Test
        e(
            &u("7.1.0"),
            "upsTestId",
            "",
            1.0,
            Value::ObjectIdentifier(Oid::parse("1.3.6.1.2.1.33.1.7.7.1").unwrap()),
        ),
        e(&u("7.2.0"), "upsTestSpinLock", "", 1.0, Value::Integer(1)),
        e(
            &u("7.3.0"),
            "upsTestResultsSummary",
            "",
            1.0,
            Value::Integer(6),
        ),
        e(&u("7.4.0"), "upsTestResultsDetail", "", 1.0, s("")),
        e(
            &u("7.5.0"),
            "upsTestStartTime",
            "0.01 s",
            1.0,
            Value::TimeTicks(0),
        ),
        e(
            &u("7.6.0"),
            "upsTestElapsedTime",
            "0.01 s",
            1.0,
            Value::Integer(0),
        ),
        // Control
        e(&u("8.1.0"), "upsShutdownType", "", 1.0, Value::Integer(1)),
        e(
            &u("8.2.0"),
            "upsShutdownAfterDelay",
            "seconds",
            1.0,
            Value::Integer(-1),
        ),
        e(
            &u("8.3.0"),
            "upsStartupAfterDelay",
            "seconds",
            1.0,
            Value::Integer(-1),
        ),
        e(
            &u("8.4.0"),
            "upsRebootWithDuration",
            "seconds",
            1.0,
            Value::Integer(-1),
        ),
        e(&u("8.5.0"), "upsAutoRestart", "", 1.0, Value::Integer(1)),
        // Config (static, per MIB scalars)
        e(
            &u("9.1.0"),
            "upsConfigInputVoltage",
            "RMS Volts",
            1.0,
            Value::Integer(230),
        ),
        e(
            &u("9.2.0"),
            "upsConfigInputFreq",
            "0.1 Hertz",
            0.1,
            Value::Integer(500),
        ),
        e(
            &u("9.3.0"),
            "upsConfigOutputVoltage",
            "RMS Volts",
            1.0,
            Value::Integer(230),
        ),
        e(
            &u("9.4.0"),
            "upsConfigOutputFreq",
            "0.1 Hertz",
            0.1,
            Value::Integer(500),
        ),
        e(
            &u("9.5.0"),
            "upsConfigOutputVA",
            "Volt-Amps",
            1.0,
            Value::Integer(3000),
        ),
        e(
            &u("9.6.0"),
            "upsConfigOutputPower",
            "Watts",
            1.0,
            Value::Integer(CAPACITY_W),
        ),
        e(
            &u("9.7.0"),
            "upsConfigLowBattTime",
            "minutes",
            1.0,
            Value::Integer(5),
        ),
        e(
            &u("9.8.0"),
            "upsConfigAudibleStatus",
            "",
            1.0,
            Value::Integer(2),
        ),
    ];
    for i in 1..=p.input {
        out.push(e(
            &u(&format!("3.3.1.2.{i}")),
            "upsInputFrequency",
            "0.1 Hertz",
            0.1,
            Value::Integer(pick(st.input_frequency, &format!("in-freq-{i}"))),
        ));
        out.push(e(
            &u(&format!("3.3.1.3.{i}")),
            "upsInputVoltage",
            "RMS Volts",
            1.0,
            Value::Integer(pick(st.input_voltage, &format!("in-volt-{i}"))),
        ));
    }
    // Load is the input; power and current follow from it, so they cannot disagree.
    for i in 1..=p.output {
        let load = pick(st.output_load, &format!("load-{i}"));
        let volt = pick(st.output_voltage, &format!("out-volt-{i}"));
        let power = CAPACITY_W * load / 100 / p.output as i32;
        let current = if volt == 0 {
            0
        } else {
            (power as f64 / (volt as f64 * 0.9) * 10.0).round() as i32
        };
        out.push(e(
            &u(&format!("4.4.1.2.{i}")),
            "upsOutputVoltage",
            "RMS Volts",
            1.0,
            Value::Integer(volt),
        ));
        out.push(e(
            &u(&format!("4.4.1.3.{i}")),
            "upsOutputCurrent",
            "0.1 RMS Amp",
            0.1,
            Value::Integer(current),
        ));
        out.push(e(
            &u(&format!("4.4.1.4.{i}")),
            "upsOutputPower",
            "Watts",
            1.0,
            Value::Integer(power),
        ));
        out.push(e(
            &u(&format!("4.4.1.5.{i}")),
            "upsOutputPercentLoad",
            "percent",
            1.0,
            Value::Integer(load),
        ));
    }
    for i in 1..=p.bypass {
        out.push(e(
            &u(&format!("5.3.1.2.{i}")),
            "upsBypassVoltage",
            "RMS Volts",
            1.0,
            Value::Integer(pick(st.bypass_voltage, &format!("byp-volt-{i}"))),
        ));
    }
    for (name, (id, time)) in &rt.alarm_rows {
        let suffix = ALARMS
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, s)| *s)
            .unwrap_or(0);
        out.push(e(
            &u(&format!("6.2.1.2.{id}")),
            "upsAlarmDescr",
            "",
            1.0,
            Value::ObjectIdentifier(Oid::parse(&format!("{UPS}.6.3.{suffix}")).unwrap()),
        ));
        out.push(e(
            &u(&format!("6.2.1.3.{id}")),
            "upsAlarmTime",
            "0.01 s",
            1.0,
            Value::TimeTicks(*time),
        ));
    }
    out
}

/// Builds the lookup table for a handler from the current state.
pub fn seed(shared: &Shared, uptime: u32, tick: u64) -> OidTable<OidEntry> {
    rows(shared, uptime, tick).into_iter().collect()
}

/// Serves `OidTable` entries from shared state: exact match for GET, next entry for GETNEXT/GETBULK.
pub struct UpsHandler {
    pub shared: Arc<RwLock<Shared>>,
    pub started: Instant,
}

impl UpsHandler {
    fn table(&self) -> OidTable<OidEntry> {
        let tick = self.started.elapsed().as_secs() / 5;
        seed(&self.shared.read().unwrap(), uptime_cs(self.started), tick)
    }
}

impl MibHandler for UpsHandler {
    fn get<'a>(
        &'a self,
        _ctx: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            Ok(match self.table().get(oid) {
                Some(entry) => GetResult::Value(entry.value.clone()),
                None => GetResult::NoSuchObject,
            })
        })
    }

    fn get_next<'a>(
        &'a self,
        _ctx: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async move {
            let table = self.table();
            Ok(match table.get_next(oid) {
                Some((next, entry)) => {
                    GetNextResult::Value(VarBind::new(next.clone(), entry.value.clone()))
                }
                None => GetNextResult::EndOfMibView,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(shared: &Shared, name: &str) -> Vec<i32> {
        rows(shared, 0, 0)
            .into_iter()
            .filter(|(_, e)| e.name == name)
            .map(|(_, e)| match e.value {
                Value::Integer(v) => v,
                Value::Gauge32(v) => v as i32,
                _ => panic!("{name} is not a number"),
            })
            .collect()
    }

    #[test]
    fn simulated_values_stay_in_range_and_fixed_range_is_constant() {
        let mut st = Settings::default();
        st.output_load = Range { min: 30, max: 60 };
        st.input_voltage = Range { min: 220, max: 240 };
        let shared = Shared::with(st).unwrap();
        for tick in 0..50 {
            for (_, e) in rows(&shared, 0, tick) {
                if e.name == "upsOutputPercentLoad" {
                    let Value::Integer(v) = e.value else { panic!() };
                    assert!((30..=60).contains(&v), "load {v}");
                }
            }
        }
        assert!(
            values(&shared, "upsOutputVoltage")
                .iter()
                .all(|v| *v == 230)
        );
    }

    #[test]
    fn power_and_current_follow_load() {
        let shared = Shared::default();
        // 38% of 2700 W on one line = 1026 W; 1026 / (230 × 0.9) = 4.96 A = 50 in 0.1 A
        assert_eq!(values(&shared, "upsOutputPower"), vec![1026]);
        assert_eq!(values(&shared, "upsOutputCurrent"), vec![50]);
        let mut st = Settings::default();
        st.output_voltage = fixed(0);
        assert_eq!(
            values(&Shared::with(st).unwrap(), "upsOutputCurrent"),
            vec![0]
        );
    }

    #[test]
    fn rejects_bad_settings_and_keeps_old_ones() {
        let mut shared = Shared::default();
        let mut bad = Settings::default();
        bad.output_load = Range { min: 60, max: 30 };
        assert!(shared.update(bad, 0).is_err());
        let mut bad = Settings::default();
        bad.alarms = vec!["upsAlarmNope".into()];
        assert!(shared.update(bad, 0).unwrap_err().contains("unknown alarm"));
        assert_eq!(shared.settings, Settings::default());
    }

    #[test]
    fn alarm_ids_increase_and_are_reused_while_active() {
        let mut shared = Shared::default();
        let mut st = Settings::default();
        st.alarms = vec!["upsAlarmOnBattery".into()];
        shared.update(st.clone(), 10).unwrap();
        st.alarms.push("upsAlarmTempBad".into());
        shared.update(st.clone(), 20).unwrap();
        st.alarms = vec!["upsAlarmTempBad".into()];
        shared.update(st, 30).unwrap();
        assert_eq!(
            shared.runtime.alarm_rows.get("upsAlarmTempBad"),
            Some(&(2, 20))
        );
        assert_eq!(values(&shared, "upsAlarmsPresent"), vec![1]);
    }
}
