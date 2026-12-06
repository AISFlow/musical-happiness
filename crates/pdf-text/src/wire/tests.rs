use std::num::{NonZeroU32, NonZeroU64};

use super::*;

fn limits() -> Limits {
    Limits {
        pages: NonZeroU32::new(3).expect("3 is not zero"),
        page_text_bytes: NonZeroU32::new(8).expect("8 is not zero"),
        total_text_bytes: NonZeroU64::new(12).expect("12 is not zero"),
        ..Limits::default()
    }
}

fn page(number: u32) -> PageNumber {
    PageNumber::new(number).expect("a page from 1")
}

/// An answer written by the child's functions.
fn written(write: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_start(&mut bytes).expect("a vector takes every byte");
    write(&mut bytes).expect("a vector takes every byte");
    bytes
}

#[test]
fn a_request_reads_back_as_written() {
    let request = Request::new(&limits(), 12_345);
    assert_eq!(Request::decode(&request.encode()), Some(request));
    assert_eq!(
        request.parent,
        std::process::id(),
        "the parent says who it is"
    );
    let mut zero_pages = request.encode();
    zero_pages[16..20].copy_from_slice(&0_u32.to_le_bytes());
    assert_eq!(
        Request::decode(&zero_pages),
        None,
        "a limit of zero is no request"
    );
    let mut other = request.encode();
    other[0] = b'X';
    assert_eq!(Request::decode(&other), None, "another magic is no request");
}

#[test]
fn pages_read_back_with_their_numbers_and_their_end() {
    let bytes = written(|out| {
        write_page(out, page(1), "한글")?;
        write_unreadable(out, page(2))?;
        write_page(out, page(3), "text")?;
        write_end(out, Some(LimitReached::Pages))
    });
    let Ok(Answer::Read {
        pages,
        unreadable,
        truncated,
    }) = decode_reply(&bytes, &limits())
    else {
        panic!("an answer of pages: {:?}", decode_reply(&bytes, &limits()));
    };
    let texts: Vec<(u32, &str)> = pages.iter().map(|p| (p.number().get(), p.text())).collect();
    assert_eq!(texts, [(1, "한글"), (2, ""), (3, "text")]);
    assert_eq!(unreadable, [page(2)]);
    assert_eq!(truncated, Some(Truncation::Pages));
}

#[test]
fn the_front_of_an_answer_cut_short_gives_its_whole_pages() {
    let two = written(|out| {
        write_page(out, page(1), "one")?;
        write_unreadable(out, page(2))
    });
    let pages = |bytes: &[u8]| {
        decode_front(bytes, &limits()).map(|(pages, unreadable)| {
            let numbers: Vec<u32> = pages.iter().map(|p| p.number().get()).collect();
            (numbers, unreadable.len())
        })
    };
    assert_eq!(pages(&two), Some((vec![1, 2], 1)));
    // A frame the bytes end in is left.
    let mut cut = written(|out| write_page(out, page(1), "one"));
    cut.extend_from_slice(b"P\x02\x00");
    assert_eq!(pages(&cut), Some((vec![1], 0)));
    let ended = written(|out| {
        write_page(out, page(1), "one")?;
        write_end(out, None)
    });
    assert_eq!(pages(&ended), Some((vec![1], 0)));
    assert_eq!(pages(&written(|_| Ok(()))), Some((vec![], 0)));
    // Garbled bytes, a refusal or no beginning give nothing to keep.
    let garbled = written(|out| write_page(out, page(2), "two"));
    assert_eq!(pages(&garbled), None);
    let refused = written(|out| write_refusal(out, &Refusal::Encrypted));
    assert_eq!(pages(&refused), None);
    assert_eq!(pages(b"FVPD"), None);
    // A refusal cut short is a refusal still: the pages before it count for nothing.
    let mut refusing = written(|out| write_page(out, page(1), "one"));
    refusing.extend_from_slice(b"R\x01");
    assert_eq!(pages(&refusing), None);
    // Nothing follows an end.
    let mut followed = ended;
    followed.extend_from_slice(b"GARBAGE");
    assert_eq!(pages(&followed), None);
}

#[test]
fn a_refusal_reads_back_with_its_detail_cut_to_a_character() {
    let long = "가".repeat(200);
    let bytes = written(|out| write_refusal(out, &Refusal::Malformed(long.clone())));
    let Ok(Answer::Refused(Refusal::Malformed(detail))) = decode_reply(&bytes, &limits()) else {
        panic!("a refusal");
    };
    assert!(
        detail.len() <= usize::from(DETAIL_BYTES),
        "{}",
        detail.len()
    );
    assert!(long.starts_with(&detail));
    let bytes = written(|out| write_refusal(out, &Refusal::Encrypted));
    assert_eq!(
        decode_reply(&bytes, &limits()),
        Ok(Answer::Refused(Refusal::Encrypted))
    );
}

/// An answer of the frames `write` writes, ended as an answer of pages is: each case
/// below breaks one rule and no other, so that its end is not what fails it.
fn ended(write: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> Vec<u8> {
    written(|out| {
        write(out)?;
        write_end(out, None)
    })
}

#[test]
fn what_is_not_an_answer_is_garbled() {
    let cases: [(&str, Vec<u8>); 8] = [
        ("it does not begin as an answer", b"garbage".to_vec()),
        (
            "it ends without an end",
            written(|out| write_page(out, page(1), "a")),
        ),
        (
            "a page is out of order",
            ended(|out| write_page(out, page(2), "a")),
        ),
        (
            "it has more pages than the limit",
            ended(|out| (1..=4).try_for_each(|n| write_page(out, page(n), ""))),
        ),
        (
            "a page's text is over the limit of a page",
            ended(|out| write_page(out, page(1), "123456789")),
        ),
        (
            "its text is over the limit of the document",
            ended(|out| {
                write_page(out, page(1), "12345678")?;
                write_page(out, page(2), "12345")
            }),
        ),
        (
            "a page is not in NFC",
            ended(|out| write_page(out, page(1), "e\u{0301}")),
        ),
        (
            "something follows its end",
            written(|out| {
                write_end(out, None)?;
                out.write_all(b"P")
            }),
        ),
    ];
    for (reason, bytes) in cases {
        assert_eq!(
            decode_reply(&bytes, &limits()),
            Err(ProtocolError::Garbled(reason)),
            "{reason}"
        );
    }
}

#[test]
fn the_longest_answer_within_the_limits_fits_the_bound() {
    let limits = limits();
    let bytes = written(|out| {
        write_page(out, page(1), "12345678")?;
        write_page(out, page(2), "1234")?;
        write_unreadable(out, page(3))?;
        write_refusal(out, &Refusal::Malformed("x".repeat(999)))
    });
    assert!(decode_reply(&bytes, &limits).is_ok());
    assert!(u64::try_from(bytes.len()).expect("small") <= reply_bound(&limits));
    let unbounded = Limits {
        total_text_bytes: NonZeroU64::MAX,
        ..limits
    };
    assert_eq!(reply_bound(&unbounded), u64::MAX);
}
