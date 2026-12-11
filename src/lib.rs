//! Mock RFC 1628 UPS MIB data and GET/GETNEXT handler (MVP-1).
//! Source of truth for OIDs and UNITS: RFC1628_UPS_MIB.MIB.

use async_snmp::handler::{
    BoxFuture, GetNextResult, GetResult, HandlerResult, MibHandler, OidTable, RequestContext,
};
use async_snmp::{Oid, Value, VarBind};

/// One served object. `scale` and `unit` are metadata for exporters; MVP-1 serves `value` as-is.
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

/// Phase count per group. Only the physically valid UPS combinations exist, and bypass
/// feeds the same load bus as output, so bypass always equals output.
#[derive(Debug, PartialEq)]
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

/// Builds the table. `alarm = true` adds one dummy alarm row (upsAlarmTempBad).
pub fn seed(alarm: bool, phases: Phases) -> OidTable<OidEntry> {
    const UPS: &str = "1.3.6.1.2.1.33.1";
    let u = |rest: &str| format!("{UPS}.{rest}");
    let mut rows = vec![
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
            Value::TimeTicks(0),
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
        e(&u("2.1.0"), "upsBatteryStatus", "", 1.0, Value::Integer(2)),
        e(
            &u("2.2.0"),
            "upsSecondsOnBattery",
            "seconds",
            1.0,
            Value::Integer(0),
        ),
        e(
            &u("2.3.0"),
            "upsEstimatedMinutesRemaining",
            "minutes",
            1.0,
            Value::Integer(60),
        ),
        e(
            &u("2.4.0"),
            "upsEstimatedChargeRemaining",
            "percent",
            1.0,
            Value::Integer(100),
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
            Value::Integer(phases.input as i32),
        ),
        // Output
        e(&u("4.1.0"), "upsOutputSource", "", 1.0, Value::Integer(3)),
        e(
            &u("4.2.0"),
            "upsOutputFrequency",
            "0.1 Hertz",
            0.1,
            Value::Integer(500),
        ),
        e(
            &u("4.3.0"),
            "upsOutputNumLines",
            "",
            1.0,
            Value::Integer(phases.output as i32),
        ),
        // Bypass
        e(
            &u("5.1.0"),
            "upsBypassFrequency",
            "0.1 Hertz",
            0.1,
            Value::Integer(500),
        ),
        e(
            &u("5.2.0"),
            "upsBypassNumLines",
            "",
            1.0,
            Value::Integer(phases.bypass as i32),
        ),
        // Alarm: table stays empty unless `alarm`
        e(
            &u("6.1.0"),
            "upsAlarmsPresent",
            "",
            1.0,
            Value::Gauge32(alarm as u32),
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
        // Config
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
            Value::Integer(2700),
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
    for i in 1..=phases.input {
        rows.push(e(
            &u(&format!("3.3.1.2.{i}")),
            "upsInputFrequency",
            "0.1 Hertz",
            0.1,
            Value::Integer(500),
        ));
        rows.push(e(
            &u(&format!("3.3.1.3.{i}")),
            "upsInputVoltage",
            "RMS Volts",
            1.0,
            Value::Integer(230),
        ));
    }
    // (current, power, percent load) per output line; 3-phase values sum to 993 W, 3-phase total is 993 W, see README
    let out: &[(i32, i32, i32)] = if phases.output == 1 {
        &[(50, 1035, 38)]
    } else {
        &[(16, 331, 37), (15, 310, 34), (17, 352, 39)]
    };
    for (i, &(cur, pow, pct)) in out.iter().enumerate() {
        let i = i + 1;
        rows.push(e(
            &u(&format!("4.4.1.2.{i}")),
            "upsOutputVoltage",
            "RMS Volts",
            1.0,
            Value::Integer(230),
        ));
        rows.push(e(
            &u(&format!("4.4.1.3.{i}")),
            "upsOutputCurrent",
            "0.1 RMS Amp",
            0.1,
            Value::Integer(cur),
        ));
        rows.push(e(
            &u(&format!("4.4.1.4.{i}")),
            "upsOutputPower",
            "Watts",
            1.0,
            Value::Integer(pow),
        ));
        rows.push(e(
            &u(&format!("4.4.1.5.{i}")),
            "upsOutputPercentLoad",
            "percent",
            1.0,
            Value::Integer(pct),
        ));
    }
    for i in 1..=phases.bypass {
        rows.push(e(
            &u(&format!("5.3.1.2.{i}")),
            "upsBypassVoltage",
            "RMS Volts",
            1.0,
            Value::Integer(230),
        ));
    }
    if alarm {
        rows.push(e(
            &u("6.2.1.2.1"),
            "upsAlarmDescr",
            "",
            1.0,
            Value::ObjectIdentifier(Oid::parse("1.3.6.1.2.1.33.1.6.3.5").unwrap()),
        )); // upsAlarmTempBad
        rows.push(e(
            &u("6.2.1.3.1"),
            "upsAlarmTime",
            "0.01 s",
            1.0,
            Value::TimeTicks(0),
        ));
    }
    rows.into_iter().collect()
}

/// Serves `OidTable` entries: exact match for GET, next entry for GETNEXT/GETBULK.
pub struct UpsHandler {
    pub table: OidTable<OidEntry>,
}

impl MibHandler for UpsHandler {
    fn get<'a>(
        &'a self,
        _ctx: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            Ok(match self.table.get(oid) {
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
            Ok(match self.table.get_next(oid) {
                Some((next, entry)) => {
                    GetNextResult::Value(VarBind::new(next.clone(), entry.value.clone()))
                }
                None => GetNextResult::EndOfMibView,
            })
        })
    }
}
