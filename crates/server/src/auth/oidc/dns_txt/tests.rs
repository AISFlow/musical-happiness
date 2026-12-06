//! Unit tests for the DNS TXT verification client: `/etc/resolv.conf` parsing, EDNS0
//! OPT encoding, pointer-loop guards, CNAME chain resolution and cycle rejection, stray
//! UDP TXID filtering, multi-chunk UDP TXT decoding, and `TC=1` UDP truncation fallback
//! to RFC 1035 TCP.

use tokio::net::TcpListener;

use super::wire::{
    CLASS_IN, EDNS0_UDP_PAYLOAD, QueryEdns, TYPE_CNAME, TYPE_OPT, TYPE_TXT, decode_txt_response,
    encode_txt_query, read_name, read_u16,
};
use super::*;

fn encode_name(out: &mut Vec<u8>, name: &str) {
    for label in name.trim_end_matches('.').split('.') {
        out.push(u8::try_from(label.len()).expect("label fits u8"));
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
}

fn append_txt_answer(resp: &mut Vec<u8>, chunks: &[&[u8]]) {
    resp.extend_from_slice(&[0xC0, 0x0C]); // compression pointer to QNAME at offset 12
    resp.extend_from_slice(&TYPE_TXT.to_be_bytes());
    resp.extend_from_slice(&CLASS_IN.to_be_bytes());
    resp.extend_from_slice(&60_u32.to_be_bytes());
    let rdlen: usize = chunks.iter().map(|c| 1 + c.len()).sum();
    resp.extend_from_slice(&u16::try_from(rdlen).expect("rdlen fits u16").to_be_bytes());
    for chunk in chunks {
        resp.push(u8::try_from(chunk.len()).expect("chunk fits u8"));
        resp.extend_from_slice(chunk);
    }
}

fn append_named_txt_answer(resp: &mut Vec<u8>, owner: &str, chunks: &[&[u8]]) {
    encode_name(resp, owner);
    resp.extend_from_slice(&TYPE_TXT.to_be_bytes());
    resp.extend_from_slice(&CLASS_IN.to_be_bytes());
    resp.extend_from_slice(&60_u32.to_be_bytes());
    let rdlen: usize = chunks.iter().map(|c| 1 + c.len()).sum();
    resp.extend_from_slice(&u16::try_from(rdlen).expect("rdlen fits u16").to_be_bytes());
    for chunk in chunks {
        resp.push(u8::try_from(chunk.len()).expect("chunk fits u8"));
        resp.extend_from_slice(chunk);
    }
}

fn append_cname_answer(resp: &mut Vec<u8>, owner: &str, target: &str) {
    encode_name(resp, owner);
    resp.extend_from_slice(&TYPE_CNAME.to_be_bytes());
    resp.extend_from_slice(&CLASS_IN.to_be_bytes());
    resp.extend_from_slice(&60_u32.to_be_bytes());
    let mut rdata = Vec::new();
    encode_name(&mut rdata, target);
    resp.extend_from_slice(
        &u16::try_from(rdata.len())
            .expect("cname rdlen fits u16")
            .to_be_bytes(),
    );
    resp.extend_from_slice(&rdata);
}

fn question_end(packet: &[u8]) -> usize {
    let (_, next) = read_name(packet, 12).expect("qname");
    next + 4
}

fn base_response(txid: u16, qname: &str, ancount: u16) -> Vec<u8> {
    let query = encode_txt_query(txid, qname, QueryEdns::Disabled).expect("query");
    let qend = question_end(&query);
    let mut resp = query[..qend].to_vec();
    resp[2] = 0x81; // QR=1, RD=1
    resp[3] = 0x80; // RA=1, NOERROR
    resp[6..8].copy_from_slice(&ancount.to_be_bytes());
    resp[10..12].copy_from_slice(&0_u16.to_be_bytes());
    resp
}

#[test]
fn parse_resolv_conf_extracts_v4_and_v6_nameservers() {
    let sample = "# comment\nsearch example.com\nnameserver 1.1.1.1\nnameserver 2001:4860:4860::8888 ; inline\n";
    let servers = parse_resolv_conf(sample);
    assert_eq!(
        servers,
        vec![
            "1.1.1.1:53".parse::<SocketAddr>().expect("v4"),
            "[2001:4860:4860::8888]:53"
                .parse::<SocketAddr>()
                .expect("v6"),
        ]
    );
}

#[test]
fn edns0_sets_opt_record_and_rejects_non_ascii_names() {
    let pkt = encode_txt_query(
        0x4242,
        "_fvoci-sso.xn--bcher-kva.example",
        QueryEdns::Enabled,
    )
    .expect("query");
    assert_eq!(
        read_u16(&pkt, 10).expect("arcount"),
        1,
        "EDNS0 sets ARCOUNT=1"
    );
    let opt = &pkt[pkt.len() - 11..];
    assert_eq!(opt[0], 0);
    assert_eq!(u16::from_be_bytes([opt[1], opt[2]]), TYPE_OPT);
    assert_eq!(u16::from_be_bytes([opt[3], opt[4]]), EDNS0_UDP_PAYLOAD);
    assert!(matches!(
        encode_txt_query(0x4242, "bücher.example", QueryEdns::Enabled),
        Err(TxtLookupError::InvalidName)
    ));
}

#[test]
fn pointer_loop_is_rejected() {
    let mut pkt = vec![0_u8; 16];
    pkt[0..2].copy_from_slice(&0x1234_u16.to_be_bytes());
    pkt[2..4].copy_from_slice(&0x8180_u16.to_be_bytes());
    pkt[6..8].copy_from_slice(&1_u16.to_be_bytes());
    pkt[12] = 0xC0;
    pkt[13] = 0x0C;
    assert!(matches!(
        decode_txt_response(&pkt, 0x1234, "acme.example"),
        Err(TxtLookupError::Malformed)
    ));
}

#[test]
fn cname_chain_in_answer_section_resolves_delegated_txt_and_rejects_loops() {
    let mut resp = base_response(0x7777, "_fvoci-sso.acme.example", 4);
    // Include TXT before CNAME hops and an unrelated owner to verify order independence.
    append_named_txt_answer(
        &mut resp,
        "leaf.verify.provider.example",
        &[b"fvoci-sso-verify=delegated-ok"],
    );
    append_named_txt_answer(
        &mut resp,
        "unrelated.example",
        &[b"fvoci-sso-verify=wrong-owner"],
    );
    append_cname_answer(
        &mut resp,
        "_fvoci-sso.acme.example",
        "mid.verify.provider.example",
    );
    append_cname_answer(
        &mut resp,
        "mid.verify.provider.example",
        "leaf.verify.provider.example",
    );
    let decoded =
        decode_txt_response(&resp, 0x7777, "_fvoci-sso.acme.example").expect("cname chain");
    assert_eq!(
        decoded,
        DecodedTxt::Complete(vec!["fvoci-sso-verify=delegated-ok".to_owned()])
    );

    let mut looped = base_response(0x8888, "_fvoci-sso.acme.example", 2);
    append_cname_answer(&mut looped, "_fvoci-sso.acme.example", "b.example");
    append_cname_answer(&mut looped, "b.example", "_fvoci-sso.acme.example");
    assert!(matches!(
        decode_txt_response(&looped, 0x8888, "_fvoci-sso.acme.example"),
        Err(TxtLookupError::Malformed)
    ));
}

#[tokio::test]
async fn udp_query_ignores_stray_txid_datagrams_and_decodes_multi_chunk_txt() {
    let server = UdpSocket::bind("127.0.0.1:0").await.expect("bind udp");
    let addr = server.local_addr().expect("addr");
    let responder = tokio::spawn(async move {
        let mut req = [0_u8; 512];
        let (len, peer) = server.recv_from(&mut req).await.expect("recv");
        assert_eq!(read_u16(&req[..len], 10).expect("arcount"), 1);
        let qend = question_end(&req[..len]);
        let mut resp = req[..qend].to_vec();
        resp[2] = 0x81;
        resp[3] = 0x80;
        resp[7] = 1; // ancount = 1
        resp[11] = 0; // arcount = 0
        append_txt_answer(&mut resp, &[b"fvoci-sso-verify=", b"secret-token-123"]);

        // First deliver a stray packet with a mismatched transaction ID.
        let mut stray = resp.clone();
        stray[0] ^= 0xFF;
        server.send_to(&stray, peer).await.expect("send stray");
        // Then deliver the matching response.
        server.send_to(&resp, peer).await.expect("send valid");
    });

    let records = query_server(addr, "_fvoci-sso.acme.example", Duration::from_secs(2))
        .await
        .expect("txt");
    responder.await.expect("responder");
    assert_eq!(records, vec!["fvoci-sso-verify=secret-token-123"]);
}

#[tokio::test]
async fn udp_truncated_tc_flag_falls_back_to_tcp_for_large_txt_responses() {
    let tcp_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind tcp");
    let addr = tcp_listener.local_addr().expect("addr");
    let udp_socket = UdpSocket::bind(addr).await.expect("bind udp on same port");

    let udp_task = tokio::spawn(async move {
        let mut req = [0_u8; 512];
        let (len, peer) = udp_socket.recv_from(&mut req).await.expect("udp recv");
        let qend = question_end(&req[..len]);
        let mut resp = req[..qend].to_vec();
        resp[2] = 0x83; // QR=1, TC=1, RD=1
        resp[3] = 0x80;
        resp[7] = 0;
        resp[11] = 0;
        udp_socket.send_to(&resp, peer).await.expect("udp send tc");
    });

    let tcp_task = tokio::spawn(async move {
        let (mut stream, _) = tcp_listener.accept().await.expect("tcp accept");
        let mut len_buf = [0_u8; 2];
        stream.read_exact(&mut len_buf).await.expect("tcp len");
        let qlen = usize::from(u16::from_be_bytes(len_buf));
        let mut req = vec![0_u8; qlen];
        stream.read_exact(&mut req).await.expect("tcp req");
        let qend = question_end(&req);
        let mut resp = req[..qend].to_vec();
        resp[2] = 0x81; // QR=1, TC=0, RD=1
        resp[3] = 0x80;
        resp[7] = 4; // 4 TXT records (> 600 bytes total)
        resp[11] = 0;
        let big_spf = [b'a'; 200];
        append_txt_answer(&mut resp, &[b"v=spf1 ", &big_spf]);
        append_txt_answer(&mut resp, &[b"v=DMARC1; p=reject; ", &big_spf]);
        append_txt_answer(&mut resp, &[b"google-site-verification=", &big_spf]);
        append_txt_answer(&mut resp, &[b"fvoci-sso-verify=large-domain-ok"]);
        assert!(resp.len() > 600, "TCP payload exceeds 512-byte UDP limit");
        let rlen = u16::try_from(resp.len()).expect("rlen fits u16");
        stream
            .write_all(&rlen.to_be_bytes())
            .await
            .expect("tcp write len");
        stream.write_all(&resp).await.expect("tcp write body");
    });

    let records = query_server(addr, "acme.example", Duration::from_secs(2))
        .await
        .expect("tcp fallback succeeds");
    udp_task.await.expect("udp task");
    tcp_task.await.expect("tcp task");
    assert_eq!(records.len(), 4);
    assert!(
        records
            .iter()
            .any(|r| r == "fvoci-sso-verify=large-domain-ok")
    );
}

#[tokio::test]
async fn mock_resolver_checks_prefixed_and_apex_domains() {
    let resolver = TxtResolver::new();
    resolver.enable_mock();
    let domain = EmailDomain::parse("bücher.example").expect("idna domain");
    assert!(
        !resolver
            .has_token(&domain, "fvoci-sso-verify=abc")
            .await
            .expect("empty")
    );
    resolver.set_mock_records(
        "_fvoci-sso.xn--bcher-kva.example",
        vec!["fvoci-sso-verify=abc".into()],
    );
    assert!(
        resolver
            .has_token(&domain, "fvoci-sso-verify=abc")
            .await
            .expect("match")
    );
    assert!(
        !resolver
            .has_token(&domain, "fvoci-sso-verify=xyz")
            .await
            .expect("mismatch")
    );
}
