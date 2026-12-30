use super::*;

fn text(doc: u32, text: &str) -> Queued {
    Queued::text(doc, text.to_owned())
}

fn sync(doc: u32) -> Queued {
    Queued::sync(doc, 1, &Bytes::from_static(&[2, 0]))
}

fn queue_of(messages: usize) -> Queue {
    Queue::new(Capacity {
        messages,
        bytes: 1024,
    })
}

/// What waits, in order, without ending the queue.
async fn drained(queue: &Queue) -> Vec<Outgoing> {
    let waits = queue.waiting().messages.len();
    let mut sent = Vec::new();
    for _ in 0..waits {
        sent.extend(queue.next().await);
    }
    sent
}

#[tokio::test]
async fn what_does_not_fit_is_not_queued_and_a_notice_takes_the_place_of_a_room() {
    let queue = queue_of(3);
    queue.push([text(1, "a"), sync(1)]).expect("room for two");
    queue.push([sync(2)]).expect("room for a third");
    assert_eq!(
        queue.push([sync(1)]),
        Err(NotQueued::Full),
        "no room for a fourth"
    );
    assert_eq!(
        queue.push_anew(2, 1, [text(2, "anew"), sync(2)]),
        Err(NotQueued::Full),
        "two in place of one do not fit"
    );
    queue.notice(Some(1), "left".to_owned());
    assert!(!queue.overrun().is_cancelled());
    let sent = drained(&queue).await;
    assert_eq!(
        sent,
        [
            Outgoing::Text("a".to_owned()),
            Outgoing::Text("left".to_owned())
        ],
        "the answer waits on, before the notice"
    );
    queue.push([text(1, "a"), sync(1), sync(2)]).expect("room");
    queue.forget_frames(1);
    assert_eq!(
        drained(&queue).await.len(),
        2,
        "the answer, and the other room's"
    );
    queue.push([text(1, "a"), sync(1), sync(2)]).expect("room");
    queue.forget(1);
    assert_eq!(drained(&queue).await.len(), 1, "the other room's");
}

#[tokio::test]
async fn an_answer_is_queued_whatever_waits_and_says_when_it_was_one_too_many() {
    let queue = queue_of(2);
    queue.answer(text(1, "ack 1")).expect("room");
    queue.answer(text(1, "ack 2")).expect("room");
    assert_eq!(queue.answer(text(1, "ack 3")), Err(NotQueued::Full));
    queue.notice(Some(1), "left".to_owned());
    let sent = drained(&queue).await;
    let texts: Vec<Outgoing> = ["ack 1", "ack 2", "ack 3", "left"]
        .map(|text| Outgoing::Text(text.to_owned()))
        .into();
    assert_eq!(sent, texts, "every answer, and then the notice");
    queue.close();
    assert_eq!(queue.answer(text(1, "ack")), Err(NotQueued::Closed));
}

#[tokio::test]
async fn the_bytes_that_wait_are_held_to_their_limit_too() {
    let queue = Queue::new(Capacity {
        messages: 100,
        bytes: 10,
    });
    let large = Bytes::from_static(&[0; 8]);
    // Into an empty queue whatever its size: the whole of a document.
    queue
        .push([Queued::sync(1, 1, &Bytes::from_static(&[0; 64]))])
        .expect("alone");
    assert_eq!(queue.push([sync(1)]), Err(NotQueued::Full));
    assert_eq!(drained(&queue).await.len(), 1);
    queue.push([Queued::sync(1, 1, &large)]).expect("8 of 10");
    queue.push([sync(1)]).expect("10 of 10");
    assert_eq!(queue.push([text(1, "x")]), Err(NotQueued::Full));
    // What is sent, dropped or replaced no longer counts.
    assert!(queue.next().await.is_some());
    queue.push([Queued::sync(2, 1, &large)]).expect("10 of 10");
    assert_eq!(queue.push([sync(2)]), Err(NotQueued::Full));
    queue.forget(2);
    queue.push([Queued::sync(1, 1, &large)]).expect("10 of 10");
    queue
        .push_anew(1, 2, [Queued::sync(1, 2, &large), sync(1)])
        .expect("in place of both");
    assert_eq!(drained(&queue).await.len(), 2);
}

#[tokio::test]
async fn the_document_anew_takes_the_place_of_what_waited_of_it() {
    let queue = queue_of(4);
    queue
        .push([text(1, "ack"), sync(1), sync(2), sync(1)])
        .expect("room");
    queue
        .push_anew(1, 1, [text(1, "reset"), sync(1)])
        .expect("in place of two");
    let sent = drained(&queue).await;
    let texts: Vec<&str> = sent
        .iter()
        .filter_map(|outgoing| match outgoing {
            Outgoing::Text(text) => Some(text.as_str()),
            Outgoing::Binary(_) => None,
        })
        .collect();
    assert_eq!(texts, ["ack", "reset"], "the messages in words stay");
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert_eq!(
        sent[1],
        Outgoing::Binary(frame::framed(2, 1, &Bytes::from_static(&[2, 0]))),
        "the other room's waits on"
    );
}

/// Tells the caret `number` of the room `doc`; a byte tells two tellings apart.
fn tell(queue: &Queue, doc: u32, epoch: i64, number: u64, telling: u8) {
    queue.push_caret(doc, epoch, number, &Bytes::copy_from_slice(&[telling]));
}

fn caret_frame(doc: u32, epoch: i64, telling: u8) -> Outgoing {
    Outgoing::Binary(frame::carets(
        doc,
        epoch,
        &Bytes::copy_from_slice(&[telling]),
    ))
}

#[tokio::test]
async fn of_a_caret_only_the_last_telling_waits_and_carets_take_half_the_room_at_most() {
    let queue = queue_of(8);
    queue.push([sync(1)]).expect("room");
    tell(&queue, 1, 1, 7, 1);
    tell(&queue, 1, 1, 8, 1);
    tell(&queue, 2, 1, 7, 1);
    // The caret 7 of the room 1 moved twice more, also with half the room taken:
    // the last telling waits where the first did. Carets take no fifth place of
    // the eight, with what else waits.
    tell(&queue, 1, 1, 7, 2);
    tell(&queue, 1, 1, 7, 3);
    tell(&queue, 1, 1, 9, 1);
    assert!(!queue.overrun().is_cancelled());
    let sent = drained(&queue).await;
    assert_eq!(
        sent[1..],
        [
            caret_frame(1, 1, 3),
            caret_frame(1, 1, 1),
            caret_frame(2, 1, 1)
        ],
        "the last of the caret 7, the caret 8 and the other room's 7; not the caret 9"
    );
    // What the room sends of its document has room after as many carets as may wait.
    for number in 0..8 {
        tell(&queue, 1, 1, number, 1);
    }
    queue
        .push([sync(1), sync(1), sync(1), sync(1)])
        .expect("half the room is the document's");
    assert_eq!(drained(&queue).await.len(), 8);
    queue.close();
    tell(&queue, 1, 2, 8, 3);
    assert_eq!(queue.next().await, None);
}

#[tokio::test]
async fn the_document_anew_comes_before_the_carets_that_are_places_in_it() {
    let queue = queue_of(8);
    tell(&queue, 1, 1, 7, 4);
    tell(&queue, 1, 2, 8, 1);
    tell(&queue, 2, 1, 9, 1);
    queue
        .push_anew(1, 2, [text(1, "reset"), Queued::sync(1, 2, &Bytes::new())])
        .expect("room");
    let sent = drained(&queue).await;
    assert_eq!(
        sent,
        [
            caret_frame(2, 1, 1),
            Outgoing::Text("reset".to_owned()),
            Outgoing::Binary(frame::framed(1, 2, &Bytes::new())),
            caret_frame(1, 2, 1),
        ],
        "the other room's caret, the document, then the caret of this making; \
         not the caret of the one before"
    );
    // A room that is left takes its carets with it.
    tell(&queue, 1, 2, 8, 2);
    tell(&queue, 2, 2, 8, 2);
    queue.notice(Some(1), "left".to_owned());
    assert_eq!(
        drained(&queue).await,
        [caret_frame(2, 2, 2), Outgoing::Text("left".to_owned())]
    );
}

#[tokio::test]
async fn notices_alone_past_what_may_wait_end_the_connection() {
    let queue = queue_of(2);
    for _ in 0..4 {
        queue.notice(None, "refused".to_owned());
    }
    assert!(!queue.overrun().is_cancelled(), "twice what may wait");
    queue.notice(None, "refused".to_owned());
    assert!(queue.overrun().is_cancelled());
    queue.close();
    assert_eq!(queue.next().await, None, "a closed queue sends nothing");
    assert_eq!(
        queue.push([sync(1)]),
        Err(NotQueued::Closed),
        "and takes nothing"
    );
    queue.notice(None, "refused".to_owned());
    assert_eq!(queue.next().await, None);
}

#[tokio::test]
async fn a_wait_is_woken_by_a_push() {
    let queue = std::sync::Arc::new(queue_of(2));
    let waiting = tokio::spawn({
        let queue = std::sync::Arc::clone(&queue);
        async move { queue.next().await }
    });
    tokio::task::yield_now().await;
    queue.push([text(1, "woken")]).expect("room");
    assert_eq!(
        waiting.await.expect("the wait ends"),
        Some(Outgoing::Text("woken".to_owned()))
    );
}
