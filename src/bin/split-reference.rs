//! Offline split differential-test driver; no networking, channel authority,
//! task acknowledgments or finish path.
//! Text envelope documented in docs/java-split-reference.md. Not a public stable CLI.
use horizon_neoforge_compat::modded::{ConnectionProtocol, Flow};
use horizon_neoforge_compat::split::{Marker, OutboundPacket, OutboundSplitter, Part, Reassembler};
use std::io::{self, BufRead, Write};

const MAX_LINE_LEN: usize = 24_000_000;

fn unhex(text: &str) -> Result<Vec<u8>, String> {
    if text.len() % 2 != 0 || !text.is_ascii() {
        return Err("hex".into());
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err("hex".into()),
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 0x0f) as usize] as char);
    }
    out
}

fn marker_byte(marker: Marker) -> u8 {
    match marker {
        Marker::First => 1,
        Marker::Middle => 0,
        Marker::Last => 2,
    }
}

fn parse_flow(s: &str) -> Result<Flow, String> {
    match s {
        "serverbound" => Ok(Flow::Serverbound),
        "clientbound" => Ok(Flow::Clientbound),
        _ => Err("flow".into()),
    }
}

fn parse_protocol(s: &str) -> Result<ConnectionProtocol, String> {
    match s {
        "handshaking" => Ok(ConnectionProtocol::Handshaking),
        "play" => Ok(ConnectionProtocol::Play),
        "status" => Ok(ConnectionProtocol::Status),
        "login" => Ok(ConnectionProtocol::Login),
        "configuration" => Ok(ConnectionProtocol::Configuration),
        _ => Err("protocol".into()),
    }
}

fn request(line: &str) -> Result<String, String> {
    if line.len() > MAX_LINE_LEN {
        return Err("request size".into());
    }
    let fields: Vec<_> = line.split('\t').collect();
    match fields.as_slice() {
        ["part_decode", body_hex] => {
            let bytes = unhex(body_hex)?;
            let part = Part::decode(&bytes).map_err(|e| e.to_string())?;
            Ok(format!(
                "{}:{}",
                marker_byte(part.marker),
                hex(part.content)
            ))
        }
        ["split", flow, protocol, limit, original_hex] => {
            let flow = parse_flow(flow)?;
            let protocol = parse_protocol(protocol)?;
            let packet_limit: usize = limit.parse().map_err(|_| "limit".to_string())?;
            let original = unhex(original_hex)?;
            let splitter = OutboundSplitter::new(flow, protocol, packet_limit);
            let splitter = splitter.map_err(|e| e.to_string())?;
            match splitter.encode(&original).map_err(|e| e.to_string())? {
                OutboundPacket::Unsplit(bytes) => Ok(format!("U\t{}", hex(bytes))),
                OutboundPacket::Split(parts) => {
                    let encoded: Vec<String> = parts.iter().map(|p| hex(p)).collect();
                    Ok(format!("S\t{}", encoded.join(";")))
                }
            }
        }
        ["reassemble", parts_hex] => {
            if parts_hex.is_empty() {
                return Err("empty parts".into());
            }
            let mut reassembler = Reassembler::new();
            let mut completed = Vec::new();
            for (i, part_hex) in parts_hex.split(';').enumerate() {
                let bytes = unhex(part_hex)?;
                let full = reassembler.receive(&bytes, i as u64);
                if let Some(full) = full.map_err(|e| e.to_string())? {
                    completed.push(hex(&full));
                }
            }
            let pending = u8::from(reassembler.pending());
            Ok(format!("{pending}\t{}", completed.join(";")))
        }
        _ => Err("request".into()),
    }
}

fn main() {
    let stdout = io::stdout();
    let mut output = stdout.lock();
    for line in io::stdin().lock().lines() {
        let result = line.map_err(|e| e.to_string()).and_then(|s| request(&s));
        let response = match result {
            Ok(value) => format!("REF\tOK\t{value}"),
            Err(error) => format!("REF\tERR\t{error}"),
        };
        if writeln!(output, "{response}")
            .and_then(|()| output.flush())
            .is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_decode_and_split_round_trip() {
        let original = "01aabbcc";
        let req = format!("split\tserverbound\tconfiguration\t27\t{original}");
        assert_eq!(request(&req).unwrap(), format!("U\t{original}"));

        let original2 = "01aa02bb03cc04dd05ee06ff0711082209330a440b550c660d770e88";
        let req2 = format!("split\tserverbound\tplay\t27\t{original2}");
        let split = request(&req2).unwrap();
        let parts = split.strip_prefix("S\t").expect("split output");
        let reassembled = request(&format!("reassemble\t{parts}")).unwrap();
        assert_eq!(reassembled, format!("0\t{original2}"));

        let first = parts.split(';').next().unwrap();
        assert_eq!(request(&format!("part_decode\t{first}")).unwrap(), "1:01");
    }

    #[test]
    fn bad_envelopes_refuse() {
        for text in [
            "",
            "part_decode",
            "part_decode\t0",
            "part_decode\tzz",
            "part_decode\t00",
            "split\tinvalid\tconfiguration\t27\t01",
            "split\tserverbound\tlogin\t27\t01",
            "split\tserverbound\tconfiguration\t26\t01",
            "reassemble\t",
        ] {
            assert!(request(text).is_err(), "{text}");
        }
    }
}
