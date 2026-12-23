//! The SNMP scenarios the PHP node does not run on its schedule, written from their public MIB:
//! replayed on the recorded walk `host.snmprec`, each yields the records and measurements the MIB
//! describes for the objects of the walk (ARC-scenarios-neutral-in-domain). The expectations below
//! are read from the walk and the MIB; where the PHP node runs a scenario on request, the golden
//! file `host.on-request` of `golden.rs` holds it to the PHP node as well. The scenarios of Icom,
//! whose MIB is not public, are derived from the PHP node's scenario classes instead and replayed
//! on the synthetic walk `icom/icom-wmac.snmprec`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

use std::time::SystemTime;

use imedge_domain::recorded_walk::RecordedWalk;
use imedge_domain::{EventState, InventoryRecord, Request, Scenario};

const WALK: &str = include_str!("golden/walks/host.snmprec");
const ICOM_WALK: &str = include_str!("icom/icom-wmac.snmprec");

fn line(record: &InventoryRecord) -> String {
    let parts: Vec<String> = record
        .key
        .iter()
        .chain(&record.fields)
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    format!("{} {}", record.kind, parts.join(" "))
}

/// The records and measurements of the scenario on the walk, one line each.
fn replay(walk: &str, name: &str) -> Vec<String> {
    let walk = RecordedWalk::parse(walk).unwrap();
    let scenario = Scenario::defined(name).unwrap();
    let Request::Snmp(request) = &scenario.source.request else {
        panic!("{name} is no SNMP scenario");
    };
    let raw = walk.answer(request);
    let mut lines: Vec<String> = scenario.records(&raw).iter().map(line).collect();
    let target = "192.0.2.1:161".parse().unwrap();
    let (measurements, _) =
        scenario.record(target, &raw, SystemTime::now(), &mut EventState::default());
    lines.extend(measurements.iter().map(|m| {
        format!(
            "{}[{}] {} {:?} {}",
            m.metric,
            m.instance.as_deref().unwrap_or(""),
            m.field,
            m.kind,
            m.value
        )
    }));
    lines
}

/// Each scenario written from its MIB alone, and what it yields on the walk.
const EXPECTED: &[(&str, &[&str])] = &[
    (
        "bgp-peers",
        &[
            "bgp_peer routing_instance=default remote_address=198.51.100.1 identifier=198.51.100.1 state=established admin_status=running negotiated_version=4 local_address=198.51.100.2 local_port=179 remote_port=51234 remote_as=64512 as_trans=false source=BGP4-MIB",
            "bgp_peer[default/198.51.100.1] inUpdates Counter 120",
            "bgp_peer[default/198.51.100.1] outUpdates Counter 80",
            "bgp_peer[default/198.51.100.1] establishedTransitions Counter 3",
            "bgp_peer[default/198.51.100.1] establishedTime Gauge 86400",
        ],
    ),
    (
        "cdp-config",
        &[
            "cdp_config running=true message_interval=60 hold_time=180 device_id=host-01 last_change=12345",
        ],
    ),
    (
        "cdp-neighbours",
        &[
            "cdp_neighbour if_index=2 device_index=1 address_type=1 address=c0000201 version=Cisco IOS 15.2 device_id=sw-core-01 device_port=GigabitEthernet1/0/1 platform=cisco WS-C3850 capabilities=00000028 native_vlan=10 duplex=fullduplex",
        ],
    ),
    (
        "cisco-cpu",
        &[
            "cisco_cpu[] busy5s Gauge 12",
            "cisco_cpu[] busy1min Gauge 9",
            "cisco_cpu[] busy5min Gauge 7",
        ],
    ),
    (
        "cisco-entity-sensors",
        &[
            "cisco_entity_sensor entity_index=1001 type=celsius scale=units precision=0 value=38 status=ok measured_entity=1",
            "cisco_entity_sensor[1001] sensorValue Gauge 38",
        ],
    ),
    (
        "filesystems",
        &[
            "filesystem filesystem_index=1 mount_point=/ remote_mount_point= type=1.3.6.1.2.1.25.3.9.23 access=readWrite bootable=true storage_index=31",
        ],
    ),
    (
        "installed-software",
        &[
            "installed_software software_index=1 name=openssh-server-9.2 type=application installed=07e80b150a1e0000",
        ],
    ),
    (
        "interface-stack",
        &[
            "interface_stack higher_layer=0 lower_layer=5 status=active",
            "interface_stack higher_layer=2 lower_layer=0 status=active",
            "interface_stack higher_layer=3 lower_layer=0 status=active",
            "interface_stack higher_layer=5 lower_layer=2 status=active",
            "interface_stack higher_layer=5 lower_layer=3 status=active",
        ],
    ),
    (
        "ip-addresses",
        &[
            "ip_address address=192.0.2.10 if_index=2 type=unicast prefix=1.3.6.1.2.1.4.32.1.5.2.1.4.192.0.2.0.24 origin=manual status=preferred",
            "ip_address address=2001:db8::10 if_index=2 type=unicast prefix=1.3.6.1.2.1.4.32.1.5.2.2.16.32.1.13.184.0.0.0.0.0.0.0.0.0.0.0.0.64 origin=manual status=preferred",
        ],
    ),
    (
        "ipv4-addresses",
        &[
            "ipv4_address address=127.0.0.1 if_index=1 netmask=255.0.0.0 broadcast=1",
            "ipv4_address address=192.0.2.10 if_index=2 netmask=255.255.255.0 broadcast=1",
        ],
    ),
    (
        "lm-fans",
        &[
            "fan_sensor sensor_index=1 device=fan1 value=2400",
            "lm_fan[1] speed Gauge 2400",
        ],
    ),
    (
        "lm-temperatures",
        &[
            "temperature_sensor sensor_index=1 device=temp1 value=48500",
            "temperature_sensor sensor_index=2 device=Core 0 value=51000",
            "lm_temperature[1] temperature Gauge 48500",
            "lm_temperature[2] temperature Gauge 51000",
        ],
    ),
    (
        "lm-voltages",
        &[
            "voltage_sensor sensor_index=1 device=in0 value=1200",
            "lm_voltage[1] voltage Gauge 1200",
        ],
    ),
    (
        "logical-entities",
        &[
            "logical_entity logical_index=1 description=bridge instance 1 type=1.3.6.1.2.1.17 context_engine_id=800000090300aabbccddeeff context_name=vlan-1",
        ],
    ),
    (
        "processes",
        &[
            "process process_index=1 name=systemd path=/sbin/init parameters= type=application status=runnable cpu_centiseconds=1234 memory_kbytes=10240",
            "process process_index=812 name=sshd path=/usr/sbin/sshd parameters=-D type=application status=running cpu_centiseconds=56 memory_kbytes=5120",
        ],
    ),
    (
        "storage",
        &[
            "storage storage_index=1 type=1.3.6.1.2.1.25.2.1.2 description=Physical memory allocation_units=1024",
            "storage storage_index=31 type=1.3.6.1.2.1.25.2.1.4 description=/ allocation_units=4096",
            "storage[1] size Gauge 8000000",
            "storage[1] used Gauge 3000000",
            "storage[1] allocationFailures Counter 0",
            "storage[31] size Gauge 2500000",
            "storage[31] used Gauge 1000000",
            "storage[31] allocationFailures Counter 0",
        ],
    ),
];

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn each_scenario_from_a_mib_yields_what_the_mib_describes() {
    for (name, expected) in EXPECTED {
        assert_eq!(replay(WALK, name), *expected, "{name}");
    }
}

/// Each scenario of Icom, derived from the PHP node's scenario class of the same objects, and
/// what it yields on the walk of a base station with two terminal stations, one disconnected.
const ICOM: &[(&str, &[&str])] = &[
    (
        "icom-bs-ts-config",
        &[
            "icom_bs_ts_config bs_id=1 bs_ts_id=1 admin_status=up mac_address=02000000a001 ip_address=192.0.2.21",
            "icom_bs_ts_config bs_id=1 bs_ts_id=2 admin_status=down mac_address=02000000a002 ip_address=192.0.2.22",
        ],
    ),
    (
        "icom-bs-ts-status",
        &[
            "icom_bs_ts_status bs_id=1 bs_ts_id=1 connectivity=connected downlink_modulation=256-QAM uplink_modulation=64-QAM downlink_rssi=-52 downlink_snr=31 downlink_fec_stress=0 uplink_rssi=-55 uplink_snr=29 uplink_fec_stress=1",
            "icom_bs_ts_status bs_id=1 bs_ts_id=2 connectivity=disconnected",
        ],
    ),
    (
        "icom-sensors",
        &[
            "icom_sensor entity_index=1 type=celsius scale=units precision=0 value=41 status=ok",
            "icom_sensor entity_index=2 type=voltsDC scale=milli precision=0 value=48000 status=ok",
        ],
    ),
];

// Verifies: ARC-scenarios-neutral-in-domain
#[test]
fn each_scenario_of_icom_yields_what_the_php_node_reads() {
    for (name, expected) in ICOM {
        assert_eq!(replay(ICOM_WALK, name), *expected, "{name}");
    }
}
