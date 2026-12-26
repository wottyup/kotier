use serde_json::Value;
use std::{net::Ipv4Addr, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_INVALID_NAME, ERROR_NOT_FOUND, INVALID_HANDLE_VALUE},
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{AF_INET, IN_ADDR, IN_ADDR_0, IpDadStatePreferred, SOCKADDR_IN, SOCKADDR_INET},
};

// EasyTier can keep advertising routes long after the Windows TUN disappeared.
// Look up the exact adapter and assigned address, never a route via another VPN.
pub fn annotate_adapter(info: &mut Value) {
    if info["running"].as_bool() != Some(true) { return; }
    let Some(name) = info["dev_name"].as_str().filter(|name| !name.is_empty()) else { return; };
    let Some(ip) = info.pointer("/my_node_info/virtual_ipv4/address/addr")
        .and_then(Value::as_u64).and_then(|ip| u32::try_from(ip).ok()).filter(|ip| *ip != 0) else { return; };
    let alias: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    let mut nic = MIB_IF_ROW2::default();
    let status = unsafe { ConvertInterfaceAliasToLuid(alias.as_ptr(), &mut nic.InterfaceLuid) };
    if status != 0 {
        if matches!(status, ERROR_NOT_FOUND | ERROR_FILE_NOT_FOUND | ERROR_INVALID_NAME) { info["tun_ready"] = false.into(); }
        return;
    }
    if unsafe { GetIfEntry2(&mut nic) } != 0 { return; }
    let mut row = MIB_UNICASTIPADDRESS_ROW {
        InterfaceLuid: nic.InterfaceLuid,
        Address: SOCKADDR_INET { Ipv4: SOCKADDR_IN {
            sin_family: AF_INET,
            sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: ip.to_be() } },
            ..Default::default()
        } },
        ..Default::default()
    };
    let status = unsafe { GetUnicastIpAddressEntry(&mut row) };
    if !matches!(status, 0 | ERROR_NOT_FOUND | ERROR_FILE_NOT_FOUND) { return; }
    info["tun_ready"] = (status == 0 && nic.OperStatus == IfOperStatusUp && row.DadState == IpDadStatePreferred).into();
    info["tun_rx_bytes"] = nic.InOctets.into();
}

fn echo(source: Ipv4Addr, target: Ipv4Addr) -> Option<bool> {
    let handle = unsafe { IcmpCreateFile() };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() { return None; }
    let payload = *b"Kotier";
    // IP Helper needs a suitably aligned reply plus payload and eight bytes
    // for a possible ICMP error. Only a real reply from the target counts.
    let mut replies = [ICMP_ECHO_REPLY::default(); 2];
    let destination = u32::from_ne_bytes(target.octets());
    let count = unsafe { IcmpSendEcho2Ex(
        handle, ptr::null_mut(), None, ptr::null(), u32::from_ne_bytes(source.octets()), destination,
        payload.as_ptr().cast(), payload.len() as u16, ptr::null(), replies.as_mut_ptr().cast(),
        std::mem::size_of_val(&replies) as u32, 1800,
    ) };
    let error = std::io::Error::last_os_error().raw_os_error().unwrap_or_default() as u32;
    unsafe { IcmpCloseHandle(handle); }
    if count > 0 { return Some(replies[0].Status == IP_SUCCESS && replies[0].Address == destination); }
    matches!(error, IP_REQ_TIMED_OUT | IP_DEST_HOST_UNREACHABLE | IP_DEST_NET_UNREACHABLE).then_some(false)
}

pub fn probe(source: Ipv4Addr, targets: &[Ipv4Addr]) -> Option<bool> {
    if source.is_unspecified() { return None; }
    std::thread::scope(|scope| {
        let workers: Vec<_> = targets.iter().copied().filter(|target| !target.is_unspecified() && *target != source)
            .take(3).map(|target| scope.spawn(move || echo(source, target))).collect();
        let mut result = None;
        for worker in workers {
            if let Ok(Some(ok)) = worker.join() { result = Some(result.unwrap_or(false) || ok); }
        }
        result
    })
}
