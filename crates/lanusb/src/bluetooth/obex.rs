//! OBEX Object Push (OPP): il protocollo con cui telefoni e PC si mandano
//! file via Bluetooth. Funziona su qualsiasi flusso affidabile (RFCOMM nel
//! servizio, TCP nelle prove): client che invia e server che riceve.

use std::io::{self, Read, Write};

pub const OP_CONNECT: u8 = 0x80;
pub const OP_DISCONNECT: u8 = 0x81;
pub const OP_PUT: u8 = 0x02;
pub const OP_PUT_FINAL: u8 = 0x82;
pub const OP_ABORT: u8 = 0xFF;

pub const RSP_CONTINUE: u8 = 0x90;
pub const RSP_SUCCESS: u8 = 0xA0;
pub const RSP_BAD_REQUEST: u8 = 0xC0;
pub const RSP_FORBIDDEN: u8 = 0xC3;
pub const RSP_TOO_LARGE: u8 = 0xCD;
pub const RSP_INTERNAL: u8 = 0xD0;
pub const RSP_NOT_IMPLEMENTED: u8 = 0xD1;

const HI_NAME: u8 = 0x01;
const HI_TYPE: u8 = 0x42;
const HI_LENGTH: u8 = 0xC3;
const HI_BODY: u8 = 0x48;
const HI_END_BODY: u8 = 0x49;
const HI_CONNECTION_ID: u8 = 0xCB;

/// Pacchetto più grande che accettiamo (e annunciamo).
const OUR_MAX: u16 = 0xFFFF;

pub struct Packet {
    pub code: u8,
    /// Contenuto dopo i 3 byte di intestazione (codice e lunghezza).
    pub data: Vec<u8>,
}

pub fn read_packet(r: &mut impl Read) -> io::Result<Packet> {
    let mut head = [0u8; 3];
    r.read_exact(&mut head)?;
    let len = u16::from_be_bytes([head[1], head[2]]) as usize;
    if len < 3 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "pacchetto OBEX troppo corto"));
    }
    let mut data = vec![0u8; len - 3];
    r.read_exact(&mut data)?;
    Ok(Packet { code: head[0], data })
}

pub fn write_packet(w: &mut impl Write, code: u8, data: &[u8]) -> io::Result<()> {
    let len = 3 + data.len();
    if len > u16::MAX as usize {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "pacchetto OBEX troppo lungo"));
    }
    let mut p = Vec::with_capacity(len);
    p.push(code);
    p.extend_from_slice(&(len as u16).to_be_bytes());
    p.extend_from_slice(data);
    w.write_all(&p)?;
    w.flush()
}

fn header_unicode(out: &mut Vec<u8>, id: u8, text: &str) {
    let mut v: Vec<u8> = text.encode_utf16().flat_map(|c| c.to_be_bytes()).collect();
    v.extend_from_slice(&[0, 0]);
    out.push(id);
    out.extend_from_slice(&((v.len() + 3) as u16).to_be_bytes());
    out.extend_from_slice(&v);
}

fn header_bytes(out: &mut Vec<u8>, id: u8, b: &[u8]) {
    out.push(id);
    out.extend_from_slice(&((b.len() + 3) as u16).to_be_bytes());
    out.extend_from_slice(b);
}

fn header_u32(out: &mut Vec<u8>, id: u8, v: u32) {
    out.push(id);
    out.extend_from_slice(&v.to_be_bytes());
}

/// Intestazioni di un pacchetto: (identificativo, valore grezzo).
pub fn parse_headers(mut d: &[u8]) -> io::Result<Vec<(u8, Vec<u8>)>> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, lanusb_core::tr!("intestazione OBEX non valida", "invalid OBEX header"));
    let mut out = Vec::new();
    while let Some(&id) = d.first() {
        match id >> 6 {
            0 | 1 => {
                if d.len() < 3 {
                    return Err(bad());
                }
                let len = u16::from_be_bytes([d[1], d[2]]) as usize;
                if len < 3 || len > d.len() {
                    return Err(bad());
                }
                out.push((id, d[3..len].to_vec()));
                d = &d[len..];
            }
            2 => {
                if d.len() < 2 {
                    return Err(bad());
                }
                out.push((id, vec![d[1]]));
                d = &d[2..];
            }
            _ => {
                if d.len() < 5 {
                    return Err(bad());
                }
                out.push((id, d[1..5].to_vec()));
                d = &d[5..];
            }
        }
    }
    Ok(out)
}

fn decode_unicode(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&units)
}

/// Che cosa vuol dire una risposta di errore, per chi invia.
pub fn describe_response(code: u8) -> String {
    match code & 0x7F {
        0x41 | 0x43 => lanusb_core::tr!("il destinatario ha rifiutato il file", "the recipient refused the file").into(),
        0x46 => lanusb_core::tr!("il destinatario non accetta questo tipo di file", "the recipient does not accept this file type").into(),
        0x4D => lanusb_core::tr!("file troppo grande per il destinatario", "file too large for the recipient").into(),
        0x4F => lanusb_core::tr!("il destinatario non ha spazio", "the recipient has no space").into(),
        0x53 => lanusb_core::tr!("il destinatario non è disponibile", "the recipient is unavailable").into(),
        c => lanusb_core::tr!(format!("il destinatario ha risposto con l'errore OBEX 0x{c:02X}"), format!("the recipient answered with OBEX error 0x{c:02X}")),
    }
}

/// Invia un file (Object Push). `progress` riceve i byte già inviati.
pub fn push(s: &mut (impl Read + Write), name: &str, mime: Option<&str>, data: &[u8], mut progress: impl FnMut(u64)) -> Result<(), String> {
    let io = |e: io::Error| lanusb_core::tr!(format!("collegamento Bluetooth interrotto: {e}"), format!("Bluetooth link interrupted: {e}"));
    write_packet(s, OP_CONNECT, &[0x10, 0x00, (OUR_MAX >> 8) as u8, OUR_MAX as u8]).map_err(io)?;
    let r = read_packet(s).map_err(io)?;
    if r.code != RSP_SUCCESS || r.data.len() < 4 {
        return Err(describe_response(r.code));
    }
    let peer_max = u16::from_be_bytes([r.data[2], r.data[3]]).max(255) as usize;
    let conn_id = parse_headers(&r.data[4..]).ok().and_then(|h| h.into_iter().find(|(id, _)| *id == HI_CONNECTION_ID)).map(|(_, v)| v);
    let mtu = peer_max.min(OUR_MAX as usize);

    let mut first = Vec::new();
    if let Some(id) = &conn_id {
        first.push(HI_CONNECTION_ID);
        first.extend_from_slice(id);
    }
    header_unicode(&mut first, HI_NAME, name);
    if let Some(m) = mime {
        let mut t = m.as_bytes().to_vec();
        t.push(0);
        header_bytes(&mut first, HI_TYPE, &t);
    }
    header_u32(&mut first, HI_LENGTH, data.len().min(u32::MAX as usize) as u32);
    if first.len() + 6 > mtu {
        return Err(lanusb_core::tr!("nome del file troppo lungo", "file name too long").into());
    }

    let mut sent = 0usize;
    let mut headers = first;
    loop {
        let room = mtu - 3 - headers.len() - 3;
        let chunk = &data[sent..(sent + room).min(data.len())];
        let last = sent + chunk.len() == data.len();
        let mut p = std::mem::take(&mut headers);
        header_bytes(&mut p, if last { HI_END_BODY } else { HI_BODY }, chunk);
        write_packet(s, if last { OP_PUT_FINAL } else { OP_PUT }, &p).map_err(io)?;
        let r = read_packet(s).map_err(io)?;
        sent += chunk.len();
        progress(sent as u64);
        match (last, r.code) {
            (false, RSP_CONTINUE) => {
                if let Some(id) = &conn_id {
                    headers.push(HI_CONNECTION_ID);
                    headers.extend_from_slice(id);
                }
            }
            (true, RSP_SUCCESS) => break,
            (_, code) => {
                let _ = write_packet(s, OP_DISCONNECT, &[]);
                return Err(describe_response(code));
            }
        }
    }
    let _ = write_packet(s, OP_DISCONNECT, &[]).and_then(|_| read_packet(s));
    Ok(())
}

/// Riceve file finché l'altro non chiude. Per ogni file completo chiama
/// `on_file(nome, contenuto)`; i file oltre `max_bytes` si rifiutano.
pub fn serve(s: &mut (impl Read + Write), max_bytes: usize, mut on_file: impl FnMut(String, Vec<u8>) -> io::Result<()>) -> io::Result<()> {
    let mut name: Option<String> = None;
    let mut body: Vec<u8> = Vec::new();
    let mut got_body = false;
    let mut too_big = false;
    loop {
        let p = match read_packet(s) {
            Ok(p) => p,
            Err(e) if matches!(e.kind(), io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted) => return Ok(()),
            Err(e) => return Err(e),
        };
        match p.code {
            OP_CONNECT => write_packet(s, RSP_SUCCESS, &[0x10, 0x00, (OUR_MAX >> 8) as u8, OUR_MAX as u8])?,
            OP_DISCONNECT => {
                write_packet(s, RSP_SUCCESS, &[])?;
                return Ok(());
            }
            OP_ABORT => {
                (name, body, got_body, too_big) = (None, Vec::new(), false, false);
                write_packet(s, RSP_SUCCESS, &[])?;
            }
            OP_PUT | OP_PUT_FINAL => {
                let headers = match parse_headers(&p.data) {
                    Ok(h) => h,
                    Err(_) => {
                        write_packet(s, RSP_BAD_REQUEST, &[])?;
                        continue;
                    }
                };
                for (id, v) in headers {
                    match id {
                        HI_NAME => name = Some(decode_unicode(&v)),
                        HI_LENGTH if v.len() == 4 => too_big |= u32::from_be_bytes([v[0], v[1], v[2], v[3]]) as usize > max_bytes,
                        HI_BODY | HI_END_BODY => {
                            got_body = true;
                            if body.len() + v.len() > max_bytes {
                                too_big = true;
                            } else if !too_big {
                                body.extend_from_slice(&v);
                            }
                        }
                        _ => {}
                    }
                }
                if too_big {
                    write_packet(s, RSP_TOO_LARGE, &[])?;
                    (name, body, got_body, too_big) = (None, Vec::new(), false, false);
                } else if p.code == OP_PUT {
                    write_packet(s, RSP_CONTINUE, &[])?;
                } else if !got_body {
                    // PUT senza contenuto = «cancella»: non si cancella niente.
                    write_packet(s, RSP_FORBIDDEN, &[])?;
                    (name, body) = (None, Vec::new());
                } else {
                    let n = name.take().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "file".into());
                    let code = if on_file(n, std::mem::take(&mut body)).is_ok() { RSP_SUCCESS } else { RSP_INTERNAL };
                    got_body = false;
                    write_packet(s, code, &[])?;
                }
            }
            _ => write_packet(s, RSP_NOT_IMPLEMENTED, &[])?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn push_and_receive_roundtrip() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut files = Vec::new();
            serve(&mut s, 10 << 20, |n, d| {
                files.push((n, d));
                Ok(())
            })
            .unwrap();
            files
        });
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let mut c = TcpStream::connect(addr).unwrap();
        let mut last = 0;
        push(&mut c, "foto è.jpg", Some("image/jpeg"), &data, |n| last = n).unwrap();
        assert_eq!(last, data.len() as u64);
        drop(c);
        let files = server.join().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].0, "foto è.jpg");
        assert_eq!(files[0].1, data);
    }

    #[test]
    fn empty_file_and_too_large() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut files = Vec::new();
            for _ in 0..2 {
                let (mut s, _) = l.accept().unwrap();
                serve(&mut s, 1000, |n, d| {
                    files.push((n, d.len()));
                    Ok(())
                })
                .unwrap();
            }
            files
        });
        let mut c = TcpStream::connect(addr).unwrap();
        push(&mut c, "vuoto.txt", None, &[], |_| {}).unwrap();
        drop(c);
        let mut c = TcpStream::connect(addr).unwrap();
        let err = push(&mut c, "grande.bin", None, &[0u8; 5000], |_| {}).unwrap_err();
        assert!(err.contains("grande") || err.contains("large"), "{err}");
        drop(c);
        assert_eq!(server.join().unwrap(), vec![("vuoto.txt".to_string(), 0)]);
    }

    #[test]
    fn small_peer_packets() {
        // Il destinatario annuncia pacchetti piccoli: si spezza di più.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let p = read_packet(&mut s).unwrap();
            assert_eq!(p.code, OP_CONNECT);
            write_packet(&mut s, RSP_SUCCESS, &[0x10, 0, 0x01, 0x00]).unwrap();
            let mut n = 0;
            loop {
                let p = read_packet(&mut s).unwrap();
                assert!(p.data.len() + 3 <= 256);
                n += 1;
                if p.code == OP_PUT_FINAL {
                    write_packet(&mut s, RSP_SUCCESS, &[]).unwrap();
                    break;
                }
                write_packet(&mut s, RSP_CONTINUE, &[]).unwrap();
            }
            n
        });
        let mut c = TcpStream::connect(addr).unwrap();
        push(&mut c, "a.txt", None, &[7u8; 2000], |_| {}).unwrap();
        assert!(server.join().unwrap() >= 8);
    }
}
