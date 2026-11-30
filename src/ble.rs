//! Remote ID over this computer's own Bluetooth adapter, through BlueZ (Linux). BlueZ is asked
//! to scan for Bluetooth Low Energy with duplicates reported, and every advertisement that
//! carries Open Drone ID service data (UUID 0xFFFA) is decoded. Most drones advertise on
//! Bluetooth 4 legacy advertising, which every adapter hears; Bluetooth 5 long-range needs an
//! adapter (and a BlueZ) that does extended scanning.

use crate::drones::{Heard, SharedSwarm};
use crate::link::State;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF" -> "aa:bb:cc:dd:ee:ff".
pub fn mac_of_path(path: &str) -> Option<String> {
    let dev = path.rsplit('/').next()?.strip_prefix("dev_")?;
    (dev.len() == 17).then(|| dev.replace('_', ":").to_ascii_lowercase())
}

pub const ODID_UUID: &str = "0000fffa-0000-1000-8000-00805f9b34fb";

/// What one device's service data says, if it's Remote ID.
pub fn heard(mac: &str, uuid: &str, data: &[u8], rssi: Option<i32>) -> Option<Heard> {
    if !uuid.eq_ignore_ascii_case(ODID_UUID) {
        return None;
    }
    let msgs = crate::odid::decode_service_data(data);
    (!msgs.is_empty()).then(|| Heard { key: mac.to_string(), msgs, mac: Some(mac.to_string()), rssi, via: "BLE" })
}

#[cfg(target_os = "linux")]
pub fn spawn(swarm: SharedSwarm, stop: Arc<AtomicBool>) -> anyhow::Result<State> {
    use anyhow::Context;
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;
    use zbus::blocking::{Connection, MessageIterator, Proxy, fdo::ObjectManagerProxy};
    use zbus::zvariant::{OwnedValue, Value};

    let conn = Connection::system().context("no system D-Bus (is this Linux with BlueZ?)")?;
    let om = ObjectManagerProxy::builder(&conn).destination("org.bluez")?.path("/")?.build()?;
    let objs = om.get_managed_objects().context("BlueZ isn't running (start bluetooth.service)")?;
    let adapter = objs
        .iter()
        .filter(|(_, ifs)| ifs.keys().any(|k| k.as_str() == "org.bluez.Adapter1"))
        .map(|(p, _)| p.to_string())
        .min()
        .context("no Bluetooth adapter found")?;
    let ad = Proxy::new(&conn, "org.bluez", adapter.clone(), "org.bluez.Adapter1")?;
    let powered: bool = ad.get_property("Powered").unwrap_or(false);
    if !powered {
        let _ = ad.set_property("Powered", true);
    }
    let mut filter: HashMap<&str, Value> = HashMap::new();
    filter.insert("Transport", Value::from("le"));
    filter.insert("DuplicateData", Value::from(true));
    filter.insert("UUIDs", Value::from(vec![ODID_UUID]));
    // Some BlueZ versions only report matching devices with the UUID filter; others want it off.
    if ad.call_method("SetDiscoveryFilter", &(filter,)).is_err() {
        let mut f2: HashMap<&str, Value> = HashMap::new();
        f2.insert("Transport", Value::from("le"));
        f2.insert("DuplicateData", Value::from(true));
        ad.call_method("SetDiscoveryFilter", &(f2,)).context("BlueZ refused the scan filter")?;
    }
    ad.call_method("StartDiscovery", &()).context("BlueZ wouldn't start scanning (is the adapter blocked? try rfkill unblock bluetooth)")?;

    let state: State = Arc::new(Mutex::new(crate::link::LinkState { label: format!("bluetooth {}", adapter.rsplit('/').next().unwrap_or("")), up: true, ..Default::default() }));
    let st = state.clone();
    let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).sender("org.bluez")?.build();
    let it = MessageIterator::for_match_rule(rule, &conn, Some(1024))?;
    let service_data = |v: &OwnedValue| -> Vec<(String, Vec<u8>)> {
        let Ok(m) = HashMap::<String, OwnedValue>::try_from(v.try_clone().unwrap_or_else(|_| OwnedValue::from(0u8))) else { return vec![] };
        m.into_iter().filter_map(|(k, x)| Vec::<u8>::try_from(x).ok().map(|b| (k, b))).collect()
    };
    std::thread::Builder::new()
        .name("ble".into())
        .spawn(move || {
            // Keeps BlueZ's scan alive: it ends when this connection closes.
            let _keep = (conn, ad);
            let mut rssi: HashMap<String, i32> = HashMap::new();
            for msg in it {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(msg) = msg else { continue };
                let header = msg.header();
                let member = header.member().map(|m| m.to_string()).unwrap_or_default();
                let path = header.path().map(|p| p.to_string()).unwrap_or_default();
                // Either a device's properties changed, or a new device appeared with them.
                let props: Vec<(String, HashMap<String, OwnedValue>)> = match member.as_str() {
                    "PropertiesChanged" => match msg.body().deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() {
                        Ok((iface, ch, _)) if iface == "org.bluez.Device1" => vec![(path.clone(), ch)],
                        _ => continue,
                    },
                    "InterfacesAdded" => match msg.body().deserialize::<(zbus::zvariant::OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>)>() {
                        Ok((p, mut ifs)) => match ifs.remove("org.bluez.Device1") {
                            Some(d) => vec![(p.to_string(), d)],
                            None => continue,
                        },
                        _ => continue,
                    },
                    _ => continue,
                };
                for (path, p) in props {
                    let Some(mac) = mac_of_path(&path) else { continue };
                    if let Some(r) = p.get("RSSI").and_then(|v| i16::try_from(v).ok()) {
                        rssi.insert(mac.clone(), r as i32);
                    }
                    let Some(sd) = p.get("ServiceData") else { continue };
                    for (uuid, data) in service_data(sd) {
                        if let Some(h) = heard(&mac, &uuid, &data, rssi.get(&mac).copied()) {
                            if let Ok(mut s) = st.lock() {
                                s.records += 1;
                                s.last = Some(crate::now());
                            }
                            if let Ok(mut sw) = swarm.lock() {
                                sw.apply(h, crate::now());
                            }
                        }
                    }
                }
                if rssi.len() > 4096 {
                    rssi.clear();
                }
            }
            if let Ok(mut s) = st.lock() {
                s.up = false;
                s.error = Some("BlueZ connection closed".into());
            }
        })?;
    Ok(state)
}

#[cfg(not(target_os = "linux"))]
pub fn spawn(_swarm: SharedSwarm, _stop: Arc<AtomicBool>) -> anyhow::Result<State> {
    anyhow::bail!("Bluetooth scanning is Linux-only for now; use an ESP32 receiver on serial:// instead")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_paths_and_service_data() {
        assert_eq!(mac_of_path("/org/bluez/hci0/dev_60_60_1F_AA_BB_CC").as_deref(), Some("60:60:1f:aa:bb:cc"));
        assert_eq!(mac_of_path("/org/bluez/hci0"), None);
        let mut sd = vec![crate::odid::APP_CODE, 3];
        sd.extend_from_slice(&crate::odid::tests::basic_id(1, 2, "SN"));
        let h = heard("60:60:1f:aa:bb:cc", "0000FFFA-0000-1000-8000-00805F9B34FB", &sd, Some(-80)).unwrap();
        assert_eq!(h.via, "BLE");
        assert_eq!(h.rssi, Some(-80));
        assert!(heard("x", "0000180f-0000-1000-8000-00805f9b34fb", &sd, None).is_none(), "battery service isn't Remote ID");
    }
}
