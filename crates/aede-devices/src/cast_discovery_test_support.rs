//! Test-only DNS-SD packet construction, including compressed names.

pub(super) fn dns_name(output: &mut Vec<u8>, name: &str) {
    for label in name.split('.') {
        output.push(label.len() as u8);
        output.extend_from_slice(label.as_bytes());
    }
    output.push(0);
}

pub(super) fn packet(ip: [u8; 4]) -> Vec<u8> {
    service_packet(ip, "_googlecast._tcp.local", "test._googlecast._tcp.local")
}
pub(super) fn service_packet(ip: [u8; 4], service: &str, instance: &str) -> Vec<u8> {
    let mut output = vec![0, 0, 0x84, 0, 0, 0, 0, 4, 0, 0, 0, 0];
    for (name, kind, data) in [
        (service, 12u16, {
            let mut data = Vec::new();
            dns_name(&mut data, instance);
            data
        }),
        (instance, 33, {
            let mut data = vec![0, 0, 0, 0, 0x1f, 0x49];
            dns_name(&mut data, "test-host.local");
            data
        }),
        (instance, 16, b"\x0afn=Speaker".to_vec()),
        ("test-host.local", 1, ip.to_vec()),
    ] {
        dns_name(&mut output, name);
        output.extend_from_slice(&kind.to_be_bytes());
        output.extend_from_slice(&[0x80, 1, 0, 0, 0, 120]);
        output.extend_from_slice(&(data.len() as u16).to_be_bytes());
        output.extend_from_slice(&data);
    }
    output
}

/// One complete Cast association beside an unrelated DNS-SD service.
/// Reverse ordering also puts the Cast SRV/TXT before its PTR.
pub(super) fn mixed_service_packet(
    cast_ip: [u8; 4],
    foreign_priority: u16,
    foreign_txt: &[u8],
    reverse: bool,
) -> Vec<u8> {
    fn ptr(target: &str) -> Vec<u8> {
        let mut data = Vec::new();
        dns_name(&mut data, target);
        data
    }
    fn srv(priority: u16, port: u16, target: &str) -> Vec<u8> {
        let mut data = priority.to_be_bytes().to_vec();
        data.extend_from_slice(&0u16.to_be_bytes());
        data.extend_from_slice(&port.to_be_bytes());
        dns_name(&mut data, target);
        data
    }
    let mut records = vec![
        (
            "_googlecast._tcp.local",
            12u16,
            ptr("test._googlecast._tcp.local"),
        ),
        (
            "test._googlecast._tcp.local",
            33,
            srv(0, 8009, "test-host.local"),
        ),
        (
            "test._googlecast._tcp.local",
            16,
            b"\x0afn=Speaker".to_vec(),
        ),
        ("test-host.local", 1, cast_ip.to_vec()),
        (
            "_printer._tcp.local",
            12,
            ptr("Printer._printer._tcp.local"),
        ),
        (
            "Printer._printer._tcp.local",
            33,
            srv(foreign_priority, 9100, "printer.local"),
        ),
        ("Printer._printer._tcp.local", 16, foreign_txt.to_vec()),
        ("printer.local", 1, vec![192, 168, 1, 20]),
    ];
    if reverse {
        records.reverse();
    }
    let mut output = vec![0, 0, 0x84, 0, 0, 0, 0, 8, 0, 0, 0, 0];
    for (owner, kind, data) in records {
        dns_name(&mut output, owner);
        output.extend_from_slice(&kind.to_be_bytes());
        output.extend_from_slice(&[0x80, 1, 0, 0, 0, 120]);
        output.extend_from_slice(&(data.len() as u16).to_be_bytes());
        output.extend_from_slice(&data);
    }
    output
}
