//! RFC 1035 / RFC 6891 DNS TXT query encoder and answer-section decoder with CNAME
//! chain resolution and compression-pointer loop guards.

use super::TxtLookupError;

/// DNS wire constants (RFC 1035 / RFC 6891) and safety bounds.
pub(super) const CLASS_IN: u16 = 1;
pub(super) const TYPE_CNAME: u16 = 5;
pub(super) const TYPE_TXT: u16 = 16;
pub(super) const TYPE_OPT: u16 = 41;
const FLAG_QR: u16 = 0x8000;
const FLAG_TC: u16 = 0x0200;
const RCODE_MASK: u16 = 0x000F;
const MAX_POINTER_JUMPS: usize = 16;
const MAX_CNAME_HOPS: usize = 8;
const MAX_NAME_LEN: usize = 255;
pub(super) const EDNS0_UDP_PAYLOAD: u16 = 4096;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum DecodedTxt {
    Complete(Vec<String>),
    Truncated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QueryEdns {
    Enabled,
    Disabled,
}

/// Encodes an RFC 1035 `IN TXT` query (optionally with an RFC 6891 EDNS0 OPT pseudo-RR)
/// for an already-normalized ASCII domain name (allowing `_`-prefixed verification labels).
pub(super) fn encode_txt_query(
    txid: u16,
    ascii_name: &str,
    edns: QueryEdns,
) -> Result<Vec<u8>, TxtLookupError> {
    let trimmed = ascii_name.trim().trim_end_matches('.');
    if trimmed.is_empty() || trimmed.len() > 253 {
        return Err(TxtLookupError::InvalidName);
    }
    let with_opt = edns == QueryEdns::Enabled;
    let arcount: u16 = u16::from(with_opt);
    let mut packet = Vec::with_capacity(12 + trimmed.len() + 6 + if with_opt { 11 } else { 0 });
    packet.extend_from_slice(&txid.to_be_bytes());
    packet.extend_from_slice(&0x0100_u16.to_be_bytes());
    packet.extend_from_slice(&1_u16.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&arcount.to_be_bytes());
    for label in trimmed.split('.') {
        let len = u8::try_from(label.len()).map_err(|_| TxtLookupError::InvalidName)?;
        if len == 0
            || len > 63
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(TxtLookupError::InvalidName);
        }
        packet.push(len);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&TYPE_TXT.to_be_bytes());
    packet.extend_from_slice(&CLASS_IN.to_be_bytes());
    if with_opt {
        packet.push(0); // Root owner name for OPT pseudo-RR (RFC 6891).
        packet.extend_from_slice(&TYPE_OPT.to_be_bytes());
        packet.extend_from_slice(&EDNS0_UDP_PAYLOAD.to_be_bytes());
        packet.extend_from_slice(&0_u32.to_be_bytes());
        packet.extend_from_slice(&0_u16.to_be_bytes());
    }
    Ok(packet)
}

/// Decodes a DNS response packet, following CNAME chains within the answer section and
/// returning every UTF-8 TXT record owned by the resolved canonical name.
pub(super) fn decode_txt_response(
    packet: &[u8],
    expected_txid: u16,
    expected_name: &str,
) -> Result<DecodedTxt, TxtLookupError> {
    if packet.len() < 12 {
        return Err(TxtLookupError::Malformed);
    }
    let txid = read_u16(packet, 0)?;
    let flags = read_u16(packet, 2)?;
    if txid != expected_txid || (flags & FLAG_QR) == 0 {
        return Err(TxtLookupError::Malformed);
    }
    if (flags & FLAG_TC) != 0 {
        return Ok(DecodedTxt::Truncated);
    }
    let rcode = u8::try_from(flags & RCODE_MASK).unwrap_or(0);
    if rcode == 3 {
        return Ok(DecodedTxt::Complete(Vec::new()));
    }
    if rcode != 0 {
        return Err(TxtLookupError::DnsStatus(rcode));
    }
    let qdcount = usize::from(read_u16(packet, 4)?);
    let ancount = usize::from(read_u16(packet, 6)?);
    let mut offset = 12;
    for _ in 0..qdcount {
        let (_, next) = read_name(packet, offset)?;
        offset = next.checked_add(4).ok_or(TxtLookupError::Malformed)?;
        if offset > packet.len() {
            return Err(TxtLookupError::Malformed);
        }
    }
    let mut cnames = Vec::new();
    let mut txts = Vec::new();
    for _ in 0..ancount {
        let (owner, next) = read_name(packet, offset)?;
        let rtype = read_u16(packet, next)?;
        let rclass = read_u16(packet, next + 2)?;
        let rdlength = usize::from(read_u16(packet, next + 8)?);
        let rdata_start = next.checked_add(10).ok_or(TxtLookupError::Malformed)?;
        let rdata_end = rdata_start
            .checked_add(rdlength)
            .ok_or(TxtLookupError::Malformed)?;
        if rdata_end > packet.len() {
            return Err(TxtLookupError::Malformed);
        }
        if rclass == CLASS_IN {
            let owner_lower = owner.to_ascii_lowercase();
            if rtype == TYPE_CNAME {
                let (cname_target, cname_end) = read_name(packet, rdata_start)?;
                if cname_end != rdata_end {
                    return Err(TxtLookupError::Malformed);
                }
                cnames.push((owner_lower, cname_target.to_ascii_lowercase()));
            } else if rtype == TYPE_TXT
                && let Some(txt) = parse_txt_rdata(&packet[rdata_start..rdata_end])?
            {
                txts.push((owner_lower, txt));
            }
        }
        offset = rdata_end;
    }
    let canonical = resolve_cname_target(&cnames, expected_name)?;
    let records = txts
        .into_iter()
        .filter_map(|(owner, value)| (owner == canonical).then_some(value))
        .collect();
    Ok(DecodedTxt::Complete(records))
}

fn resolve_cname_target(
    cnames: &[(String, String)],
    expected_name: &str,
) -> Result<String, TxtLookupError> {
    let mut current = expected_name
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let mut hops = 0_usize;
    while let Some((_, target)) = cnames.iter().find(|(owner, _)| *owner == current) {
        hops += 1;
        if hops > MAX_CNAME_HOPS || *target == current {
            return Err(TxtLookupError::Malformed);
        }
        current.clone_from(target);
    }
    Ok(current)
}

pub(super) fn read_u16(packet: &[u8], offset: usize) -> Result<u16, TxtLookupError> {
    let slice = packet
        .get(offset..offset + 2)
        .ok_or(TxtLookupError::Malformed)?;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

pub(super) fn read_name(packet: &[u8], start: usize) -> Result<(String, usize), TxtLookupError> {
    let mut labels = Vec::new();
    let mut total_len = 0_usize;
    let mut pos = start;
    let mut next_after = None;
    let mut jumps = 0_usize;
    loop {
        let len_byte = *packet.get(pos).ok_or(TxtLookupError::Malformed)?;
        if len_byte == 0 {
            let end = next_after.unwrap_or(pos + 1);
            return Ok((labels.join("."), end));
        }
        match len_byte & 0xC0 {
            0xC0 => {
                let second = *packet.get(pos + 1).ok_or(TxtLookupError::Malformed)?;
                let target = usize::from(u16::from_be_bytes([len_byte & 0x3F, second]));
                if target >= packet.len() || jumps >= MAX_POINTER_JUMPS {
                    return Err(TxtLookupError::Malformed);
                }
                if next_after.is_none() {
                    next_after = Some(pos + 2);
                }
                pos = target;
                jumps += 1;
            }
            0x00 => {
                let len = usize::from(len_byte);
                let label_start = pos + 1;
                let label_end = label_start + len;
                let bytes = packet
                    .get(label_start..label_end)
                    .ok_or(TxtLookupError::Malformed)?;
                total_len += len + 1;
                if total_len > MAX_NAME_LEN {
                    return Err(TxtLookupError::Malformed);
                }
                let label = std::str::from_utf8(bytes).map_err(|_| TxtLookupError::Malformed)?;
                labels.push(label.to_owned());
                pos = label_end;
            }
            _ => return Err(TxtLookupError::Malformed),
        }
    }
}

fn parse_txt_rdata(rdata: &[u8]) -> Result<Option<String>, TxtLookupError> {
    let mut combined = Vec::with_capacity(rdata.len());
    let mut pos = 0;
    while pos < rdata.len() {
        let len = usize::from(rdata[pos]);
        let start = pos + 1;
        let end = start + len;
        let chunk = rdata.get(start..end).ok_or(TxtLookupError::Malformed)?;
        combined.extend_from_slice(chunk);
        pos = end;
    }
    Ok(String::from_utf8(combined).ok())
}
