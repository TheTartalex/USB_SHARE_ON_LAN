//! SDP (Service Discovery Protocol) quanto basta: chiedere a un dispositivo
//! su quale canale RFCOMM riceve i file e descrivere il nostro servizio di
//! ricezione.

/// UUID a 16 bit del servizio OBEX Object Push.
pub const OPP: u16 = 0x1105;

/// Richiesta «ServiceSearchAttribute» per il servizio `uuid16`: solo
/// l'attributo 0x0004 (elenco dei protocolli, con il canale RFCOMM).
pub fn search_request(transaction: u16, uuid16: u16) -> Vec<u8> {
    let mut params = vec![0x35, 0x03, 0x19];
    params.extend_from_slice(&uuid16.to_be_bytes());
    params.extend_from_slice(&0xFFFFu16.to_be_bytes()); // byte massimi
    params.extend_from_slice(&[0x35, 0x03, 0x09, 0x00, 0x04]); // attributo 0x0004
    params.push(0x00); // nessuna continuazione
    let mut p = vec![0x06];
    p.extend_from_slice(&transaction.to_be_bytes());
    p.extend_from_slice(&(params.len() as u16).to_be_bytes());
    p.extend_from_slice(&params);
    p
}

/// Canale RFCOMM in una risposta SDP: UUID RFCOMM (0x0003) seguito dal
/// numero di canale (uint8).
pub fn rfcomm_channel(response: &[u8]) -> Option<u8> {
    if response.first() != Some(&0x07) {
        return None;
    }
    response.windows(5).find(|w| w[..4] == [0x19, 0x00, 0x03, 0x08]).map(|w| w[4]).filter(|c| (1..=30).contains(c))
}

/// Record SDP del nostro servizio di ricezione file sul canale `channel`
/// (formato di BTH_SET_SERVICE su Windows).
pub fn opp_record(channel: u8, name: &str) -> Vec<u8> {
    let mut attrs: Vec<u8> = Vec::new();
    let mut attr = |id: u16, value: &[u8]| {
        attrs.push(0x09);
        attrs.extend_from_slice(&id.to_be_bytes());
        attrs.extend_from_slice(value);
    };
    // Classe del servizio: OBEX Object Push.
    attr(0x0001, &[0x35, 0x03, 0x19, 0x11, 0x05]);
    // Protocolli: L2CAP, RFCOMM (canale), OBEX.
    attr(0x0004, &[0x35, 0x11, 0x35, 0x03, 0x19, 0x01, 0x00, 0x35, 0x05, 0x19, 0x00, 0x03, 0x08, channel, 0x35, 0x03, 0x19, 0x00, 0x08]);
    // Visibile nella ricerca pubblica.
    attr(0x0005, &[0x35, 0x03, 0x19, 0x10, 0x02]);
    // Profilo OPP 1.2.
    attr(0x0009, &[0x35, 0x08, 0x35, 0x06, 0x19, 0x11, 0x05, 0x09, 0x01, 0x02]);
    // Nome del servizio.
    let n = name.as_bytes();
    let mut v = vec![0x25, n.len().min(255) as u8];
    v.extend_from_slice(&n[..n.len().min(255)]);
    attr(0x0100, &v);
    // Formati accettati: tutti.
    attr(0x0303, &[0x35, 0x02, 0x08, 0xFF]);
    let mut rec = vec![0x36];
    rec.extend_from_slice(&(attrs.len() as u16).to_be_bytes());
    rec.extend_from_slice(&attrs);
    rec
}

/// "AA:BB:CC:DD:EE:FF" → 48 bit.
pub fn parse_address(s: &str) -> Option<u64> {
    let parts: Vec<&str> = s.trim().split([':', '-']).collect();
    if parts.len() != 6 {
        return None;
    }
    parts.iter().try_fold(0u64, |acc, p| u8::from_str_radix(p, 16).ok().map(|b| (acc << 8) | b as u64))
}

pub fn format_address(a: u64) -> String {
    (0..6).rev().map(|i| format!("{:02X}", (a >> (i * 8)) as u8)).collect::<Vec<_>>().join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_shape() {
        let r = search_request(1, OPP);
        assert_eq!(r[0], 0x06);
        assert_eq!(u16::from_be_bytes([r[3], r[4]]) as usize, r.len() - 5);
        assert_eq!(&r[5..10], &[0x35, 0x03, 0x19, 0x11, 0x05]);
    }

    #[test]
    fn channel_from_response_and_record() {
        let rec = opp_record(12, "LanUSB");
        let mut resp = vec![0x07, 0, 1, 0, 0, 0, 0];
        resp.extend_from_slice(&rec);
        assert_eq!(rfcomm_channel(&resp), Some(12));
        assert_eq!(rfcomm_channel(&[0x01, 0x19, 0x00, 0x03, 0x08, 5]), None);
        // Lunghezze coerenti nel record.
        assert_eq!(u16::from_be_bytes([rec[1], rec[2]]) as usize, rec.len() - 3);
    }

    #[test]
    fn addresses() {
        let a = parse_address("00:1a:7D:da:71:13").unwrap();
        assert_eq!(a, 0x001A7DDA7113);
        assert_eq!(format_address(a), "00:1A:7D:DA:71:13");
        assert_eq!(parse_address("nope"), None);
    }
}
