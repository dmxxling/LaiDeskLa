//! Network throughput from `GetIfTable2`, with the v0.2 interface filter.
//!
//! v0.1 added up every interface the table returned, so a WLAN card plus its six
//! NDIS lightweight-filter interfaces (WFP, QoS, capture, virtualisation bridges)
//! each reported the same traffic and the bar showed 7× the real rate. Three layers
//! fix that:
//!
//! 1. API layer: `MIB_IF_ROW2.InterfaceAndOperStatusFlags` must have
//!    `HardwareInterface` set and `FilterInterface` clear — that removes LWF
//!    interfaces without a name blacklist.
//! 2. Name layer: `Alias`/`Description` matching a virtual adapter hint
//!    (VirtualBox / VMware / Hyper-V / Tailscale / WireGuard / Wintun / VPN …).
//! 3. Total: per-interface deltas are summed, not subtracted from a summed total, so
//!    plugging a NIC in cannot turn its lifetime counter into one huge burst.
//!
//! Fallback: if the strict rule leaves nothing (a machine whose bitfield decodes
//! differently), the old "only drop down/loopback/tunnel" rule keeps the line alive
//! and reports `fallback: true`.

use std::collections::BTreeMap;

use crate::monitor::model::{Net, NetInterface};

/// Pure view of `MIB_IF_ROW2`: no Win32 types, so the filter is testable everywhere.
#[derive(Clone, Debug, Default)]
pub struct IfaceRow {
    /// `NET_LUID` value — stable identity of the adapter (`Alias` is user-editable).
    pub key: u64,
    pub alias: String,
    pub description: String,
    /// IANA ifType (6 = Ethernet, 71 = IEEE 802.11, 24 = software loopback).
    pub if_type: u32,
    /// Raw `InterfaceAndOperStatusFlags` byte.
    pub flags: u8,
    pub oper_up: bool,
    pub media_connected: bool,
    /// `TunnelType != TUNNEL_TYPE_NONE` (ISATAP / Teredo …).
    pub tunnel: bool,
    pub in_octets: u64,
    pub out_octets: u64,
}

// `InterfaceAndOperStatusFlags` is an 8×1-bit bitfield; windows-sys 0.61 only exports
// it as `MIB_IF_ROW2_0 { _bitfield: u8 }` without accessors. Bits in MSDN declaration
// order, low bit first: 0 HardwareInterface, 1 FilterInterface, 2 ConnectorPresent,
// 3 NotAuthenticated, 4 NotMediaConnected, 5 Paused, 6 LowPower, 7 EndPointInterface.
pub const FLAG_HARDWARE_INTERFACE: u8 = 1 << 0;
pub const FLAG_FILTER_INTERFACE: u8 = 1 << 1;

/// `IF_TYPE_SOFTWARE_LOOPBACK`.
pub const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

/// Virtual/tunnel adapter name hints, compared lowercase. `wi-fi` itself must stay
/// out — it is a real radio.
const VIRTUAL_HINTS: &[&str] = &[
    "virtualbox",
    "vmware",
    "hyper-v",
    "vethernet",
    "virtual ethernet",
    "tailscale",
    "wireguard",
    "wintun",
    "tap-windows",
    "tap adapter",
    "openvpn",
    "zerotier",
    "hamachi",
    "npcap",
    "km-test",
    "loopback",
    "wi-fi direct",
    "wifi direct",
    "pseudo-interface",
    "teredo",
    "isatap",
    "6to4",
    "docker",
    "wsl",
    "veth",
    "vpn",
];

/// Why an interface was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Down,
    Disconnected,
    Loopback,
    Tunnel,
    FilterDriver,
    VirtualAdapter,
    NotHardware,
}

impl Skip {
    pub fn code(self) -> &'static str {
        match self {
            Skip::Down => "down",
            Skip::Disconnected => "media_disconnected",
            Skip::Loopback => "loopback",
            Skip::Tunnel => "tunnel",
            Skip::FilterDriver => "filter_driver",
            Skip::VirtualAdapter => "virtual_adapter",
            Skip::NotHardware => "not_hardware",
        }
    }
}

/// Usable at all: up, connected, not loopback, not a tunnel.
fn basic_eligible(row: &IfaceRow) -> Result<(), Skip> {
    if !row.oper_up {
        return Err(Skip::Down);
    }
    if !row.media_connected {
        return Err(Skip::Disconnected);
    }
    if row.if_type == IF_TYPE_SOFTWARE_LOOPBACK {
        return Err(Skip::Loopback);
    }
    if row.tunnel {
        return Err(Skip::Tunnel);
    }
    Ok(())
}

fn looks_virtual(row: &IfaceRow) -> bool {
    let alias = row.alias.to_lowercase();
    let description = row.description.to_lowercase();
    VIRTUAL_HINTS
        .iter()
        .any(|hint| alias.contains(hint) || description.contains(hint))
}

/// Strict v0.2 rule.
pub fn classify(row: &IfaceRow) -> Result<(), Skip> {
    basic_eligible(row)?;
    if row.flags & FLAG_FILTER_INTERFACE != 0 {
        return Err(Skip::FilterDriver);
    }
    if row.flags & FLAG_HARDWARE_INTERFACE == 0 {
        return Err(Skip::NotHardware);
    }
    if looks_virtual(row) {
        return Err(Skip::VirtualAdapter);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Strict,
    Fallback,
}

pub fn mode_for(rows: &[IfaceRow]) -> Mode {
    if rows.iter().any(|row| classify(row).is_ok()) {
        Mode::Strict
    } else {
        Mode::Fallback
    }
}

fn verdict(row: &IfaceRow, mode: Mode) -> Result<(), Skip> {
    match mode {
        Mode::Strict => classify(row),
        Mode::Fallback => basic_eligible(row),
    }
}

/// One enumeration of the table: cumulative octets per interface, not rates.
#[derive(Clone, Debug, Default)]
pub struct Counters {
    pub rows: Vec<IfaceRow>,
}

impl Counters {
    /// Rates against the previous enumeration, interface by interface.
    ///
    /// Each counted physical interface is also listed in `net.interfaces` with
    /// its live rate and this frame's byte delta (`rx_bytes`/`tx_bytes`); the
    /// collector folds those deltas into session totals via [`SessionTraffic`].
    pub fn rates(&self, prev: &Counters, elapsed_secs: f64) -> Net {
        let elapsed = if elapsed_secs > 0.0 {
            elapsed_secs
        } else {
            1.0
        };
        let mode = mode_for(&self.rows);
        let mut net = Net {
            fallback: mode == Mode::Fallback,
            ..Default::default()
        };
        for row in &self.rows {
            let included = verdict(row, mode).is_ok();
            // A NIC seen for the first time reports 0 this frame; never its lifetime total.
            let (delta_rx, delta_tx) = match prev.rows.iter().find(|p| p.key == row.key) {
                Some(p) => (
                    row.in_octets.saturating_sub(p.in_octets),
                    row.out_octets.saturating_sub(p.out_octets),
                ),
                None => (0, 0),
            };
            let rx = delta_rx as f64 / elapsed;
            let tx = delta_tx as f64 / elapsed;
            if included {
                net.counted += 1;
                net.rx_bps += rx;
                net.tx_bps += tx;
                net.interfaces.push(NetInterface {
                    key: row.key,
                    name: interface_name(row),
                    rx_bps: rx,
                    tx_bps: tx,
                    rx_bytes: delta_rx,
                    tx_bytes: delta_tx,
                });
            } else {
                net.filtered += 1;
            }
        }
        net
    }
}

/// Display name for a counted interface: the friendly alias, else the description.
fn interface_name(row: &IfaceRow) -> String {
    let alias = row.alias.trim();
    if !alias.is_empty() {
        return alias.to_owned();
    }
    let description = row.description.trim();
    if !description.is_empty() {
        return description.to_owned();
    }
    "网卡".to_owned()
}

/// Session upload/download totals for the detailed-traffic popup (v2.9.4).
///
/// [`Counters::rates`] stores this frame's byte delta in each interface's
/// `rx_bytes`/`tx_bytes`. [`SessionTraffic::accumulate`] folds those deltas into
/// per-interface and overall running totals and writes the running per-interface
/// totals back into the frame for display.
#[derive(Clone, Debug, Default)]
pub struct SessionTraffic {
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    per_interface: BTreeMap<u64, (u64, u64)>,
}

impl SessionTraffic {
    pub fn accumulate(&mut self, net: &mut Net) {
        for interface in &mut net.interfaces {
            let delta_rx = interface.rx_bytes;
            let delta_tx = interface.tx_bytes;
            self.rx_bytes = self.rx_bytes.saturating_add(delta_rx);
            self.tx_bytes = self.tx_bytes.saturating_add(delta_tx);
            let totals = self.per_interface.entry(interface.key).or_insert((0, 0));
            totals.0 = totals.0.saturating_add(delta_rx);
            totals.1 = totals.1.saturating_add(delta_tx);
            interface.rx_bytes = totals.0;
            interface.tx_bytes = totals.1;
        }
        net.session_rx_bytes = self.rx_bytes;
        net.session_tx_bytes = self.tx_bytes;
    }
}

#[cfg(windows)]
mod win {
    use super::{Counters, IfaceRow};
    use crate::monitor::sysinfo::wide_to_string;

    use std::ffi::c_void;

    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIfTable2, MIB_IF_TABLE2,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::{
        IfOperStatusUp, MediaConnectStateConnected, TUNNEL_TYPE_NONE,
    };

    /// Enumerate cumulative counters. `Err` becomes a note; the rest keeps sampling.
    pub fn read_counters() -> Result<Counters, String> {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        let ret = unsafe { GetIfTable2(&mut table) };
        if ret != ERROR_SUCCESS {
            return Err(format!("GetIfTable2 failed, Win32 error {ret}"));
        }
        if table.is_null() {
            return Err("GetIfTable2 returned an empty table".to_owned());
        }
        let mut out = Counters::default();
        unsafe {
            let count = (*table).NumEntries as usize;
            // `MIB_IF_TABLE2.Table` is a one-element flexible array; walk by pointer.
            let rows = (*table).Table.as_ptr();
            for index in 0..count {
                let row = &*rows.add(index);
                out.rows.push(IfaceRow {
                    key: row.InterfaceLuid.Value,
                    alias: wide_to_string(row.Alias.as_ptr()),
                    description: wide_to_string(row.Description.as_ptr()),
                    if_type: row.Type,
                    flags: row.InterfaceAndOperStatusFlags._bitfield,
                    oper_up: row.OperStatus == IfOperStatusUp,
                    media_connected: row.MediaConnectState == MediaConnectStateConnected,
                    tunnel: row.TunnelType != TUNNEL_TYPE_NONE,
                    in_octets: row.InOctets,
                    out_octets: row.OutOctets,
                });
            }
            FreeMibTable(table as *const c_void);
        }
        Ok(out)
    }
}

#[cfg(windows)]
pub use win::read_counters;

#[cfg(test)]
mod tests {
    use super::*;

    fn row(alias: &str, description: &str, flags: u8) -> IfaceRow {
        IfaceRow {
            key: alias.len() as u64 + 1,
            alias: alias.to_owned(),
            description: description.to_owned(),
            if_type: 71,
            flags,
            oper_up: true,
            media_connected: true,
            tunnel: false,
            in_octets: 0,
            out_octets: 0,
        }
    }

    fn physical(alias: &str) -> IfaceRow {
        row(
            alias,
            "Intel(R) Wi-Fi 6E AX211 160MHz",
            FLAG_HARDWARE_INTERFACE | 0b0000_0100,
        )
    }

    fn lwf(alias: &str, description: &str) -> IfaceRow {
        row(alias, description, FLAG_FILTER_INTERFACE | 0b0000_0100)
    }

    fn counted(rows: &[IfaceRow], bytes: u64, elapsed: f64) -> Net {
        let prev = Counters {
            rows: rows
                .iter()
                .map(|r| IfaceRow {
                    in_octets: 0,
                    out_octets: 0,
                    ..r.clone()
                })
                .collect(),
        };
        let current = Counters {
            rows: rows
                .iter()
                .map(|r| IfaceRow {
                    in_octets: bytes,
                    out_octets: bytes / 2,
                    ..r.clone()
                })
                .collect(),
        };
        current.rates(&prev, elapsed)
    }

    #[test]
    fn physical_adapter_is_counted() {
        assert_eq!(classify(&physical("WLAN")), Ok(()));
    }

    #[test]
    fn filter_interfaces_are_skipped_even_with_the_hardware_bit_set() {
        let row = row(
            "本地连接* 1",
            "WFP 802.3 MAC Layer LightWeight Filter",
            FLAG_HARDWARE_INTERFACE | FLAG_FILTER_INTERFACE,
        );
        assert_eq!(classify(&row), Err(Skip::FilterDriver));
        assert_eq!(Skip::FilterDriver.code(), "filter_driver");
    }

    #[test]
    fn software_interfaces_without_the_hardware_bit_are_skipped() {
        let mut row = row("以太网 2", "Some Software Adapter", 0);
        row.if_type = 6;
        assert_eq!(classify(&row), Err(Skip::NotHardware));
    }

    #[test]
    fn virtual_adapter_names_are_skipped() {
        for (alias, description) in [
            ("Tailscale", "Tailscale Tunnel"),
            ("以太网 3", "VirtualBox Host-Only Ethernet Adapter"),
            ("vEthernet (WSL)", "Hyper-V Virtual Ethernet Adapter"),
            ("wg0", "WireGuard Tunnel"),
            ("Wintun", "Wintun Userspace Tunnel"),
        ] {
            let row = row(alias, description, FLAG_HARDWARE_INTERFACE);
            assert_eq!(
                classify(&row),
                Err(Skip::VirtualAdapter),
                "{alias} / {description}"
            );
        }
    }

    #[test]
    fn a_real_wireless_name_is_not_mistaken_for_virtual() {
        let row = row(
            "WLAN",
            "Realtek RTL8852BE WiFi 6 802.11ax PCIe Adapter",
            FLAG_HARDWARE_INTERFACE,
        );
        assert_eq!(classify(&row), Ok(()));
    }

    #[test]
    fn down_loopback_and_tunnel_keep_their_own_reasons() {
        let mut down = physical("以太网");
        down.oper_up = false;
        assert_eq!(classify(&down), Err(Skip::Down));

        let mut unplugged = physical("以太网");
        unplugged.media_connected = false;
        assert_eq!(classify(&unplugged), Err(Skip::Disconnected));

        let mut loopback = row("Loopback Pseudo-Interface 1", "", 0b1000_0000);
        loopback.if_type = IF_TYPE_SOFTWARE_LOOPBACK;
        assert_eq!(classify(&loopback), Err(Skip::Loopback));

        let mut tunnel = physical("isatap");
        tunnel.tunnel = true;
        assert_eq!(classify(&tunnel), Err(Skip::Tunnel));
    }

    #[test]
    fn the_seven_fold_sum_collapses_to_the_physical_nic() {
        let mut rows = vec![physical("WLAN")];
        for index in 0..6 {
            rows.push(lwf(&format!("本地连接* {index}"), "QoS Packet Scheduler"));
        }
        let net = counted(&rows, 1_000_000, 1.0);
        assert_eq!(net.counted, 1);
        assert_eq!(net.filtered, 6);
        assert!(!net.fallback);
        assert!(
            (net.rx_bps - 1_000_000.0).abs() < 1.0,
            "rx = {}",
            net.rx_bps
        );
        assert!((net.tx_bps - 500_000.0).abs() < 1.0, "tx = {}", net.tx_bps);
    }

    #[test]
    fn fallback_kicks_in_when_no_interface_looks_like_hardware() {
        let rows = vec![
            row("WLAN", "Intel(R) Wi-Fi 6E AX211", 0),
            lwf("本地连接* 1", "QoS Packet Scheduler"),
        ];
        let net = counted(&rows, 1_000, 1.0);
        assert!(net.fallback);
        assert_eq!(net.counted, 2);
    }

    #[test]
    fn a_new_interface_does_not_report_its_lifetime_total_as_a_burst() {
        let mut prev_rows = vec![physical("WLAN")];
        prev_rows[0].in_octets = 10_000;
        let mut current_rows = vec![physical("WLAN")];
        current_rows[0].in_octets = 11_000;
        let mut fresh = physical("以太网");
        fresh.key = 999;
        fresh.in_octets = 9_000_000;
        current_rows.push(fresh);

        let net = Counters { rows: current_rows }.rates(&Counters { rows: prev_rows }, 2.0);
        assert_eq!(net.counted, 2);
        assert!((net.rx_bps - 500.0).abs() < 1.0, "rx = {}", net.rx_bps);
    }

    #[test]
    fn rates_list_each_counted_interface_with_live_rate_and_delta_bytes() {
        let rows = vec![
            physical("WLAN"),
            physical("以太网"),
            lwf("本地连接* 1", "QoS Packet Scheduler"),
        ];
        let net = counted(&rows, 1_000_000, 2.0);
        assert_eq!(net.counted, 2);
        assert_eq!(net.filtered, 1);
        assert_eq!(net.interfaces.len(), 2);
        let names: Vec<&str> = net
            .interfaces
            .iter()
            .map(|interface| interface.name.as_str())
            .collect();
        assert_eq!(names, vec!["WLAN", "以太网"]);
        for interface in &net.interfaces {
            assert!((interface.rx_bps - 500_000.0).abs() < 1.0);
            assert!((interface.tx_bps - 250_000.0).abs() < 1.0);
            assert_eq!(interface.rx_bytes, 1_000_000);
            assert_eq!(interface.tx_bytes, 500_000);
        }
        assert_eq!(net.session_rx_bytes, 0);
    }

    #[test]
    fn session_traffic_accumulates_overall_and_per_interface_totals() {
        let mut session = SessionTraffic::default();
        let mut first = counted(&[physical("WLAN")], 1_000, 1.0);
        session.accumulate(&mut first);
        assert_eq!(first.session_rx_bytes, 1_000);
        assert_eq!(first.session_tx_bytes, 500);
        assert_eq!(first.interfaces[0].rx_bytes, 1_000);
        // Second frame: WLAN moves 2 000 more bytes, a new NIC joins with 300.
        let mut wlan_current = physical("WLAN");
        wlan_current.in_octets = 3_000;
        wlan_current.out_octets = 1_500;
        let mut eth_current = physical("以太网");
        eth_current.key = 777;
        eth_current.in_octets = 300;
        eth_current.out_octets = 100;
        let prev = Counters {
            rows: vec![{
                let mut row = physical("WLAN");
                row.in_octets = 1_000;
                row.out_octets = 500;
                row
            }, {
                let mut row = physical("以太网");
                row.key = 777;
                row
            }],
        };
        let current = Counters {
            rows: vec![wlan_current, eth_current],
        };
        let mut second = current.rates(&prev, 1.0);
        session.accumulate(&mut second);
        assert_eq!(second.session_rx_bytes, 3_300);
        assert_eq!(second.session_tx_bytes, 1_600);
        let wlan = second
            .interfaces
            .iter()
            .find(|interface| interface.name == "WLAN")
            .unwrap();
        assert_eq!(wlan.rx_bytes, 3_000);
        assert_eq!(wlan.tx_bytes, 1_500);
        let eth = second
            .interfaces
            .iter()
            .find(|interface| interface.name == "以太网")
            .unwrap();
        assert_eq!(eth.rx_bytes, 300);
        assert_eq!(eth.tx_bytes, 100);
    }

    #[test]
    fn flag_bits_follow_the_msdn_declaration_order() {
        assert_eq!(FLAG_HARDWARE_INTERFACE, 0b0000_0001);
        assert_eq!(FLAG_FILTER_INTERFACE, 0b0000_0010);
        let wireless = physical("WLAN");
        assert_ne!(wireless.flags & FLAG_HARDWARE_INTERFACE, 0);
        assert_eq!(wireless.flags & FLAG_FILTER_INTERFACE, 0);
    }
}
