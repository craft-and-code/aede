use super::*;

#[test]
fn retry_only_on_transient_refusals_and_stop_after_the_last_delay() {
    for (status, attempts) in [(503, 4), (429, 1), (404, 1)] {
        let mut count = 0;
        let result = with_backoff(
            || {
                count += 1;
                Err::<(), _>(status)
            },
            &[Duration::ZERO; 3],
            |e| *e == 503,
        );
        assert_eq!(result, Err(status));
        assert_eq!(count, attempts);
    }
}

#[test]
fn a_completed_attempt_ends_the_retry_loop() {
    let mut replies = [Err(503), Ok(42)].into_iter();
    assert_eq!(
        with_backoff(
            || replies.next().unwrap(),
            &[Duration::ZERO; 3],
            |e| *e == 503
        ),
        Ok(42)
    );
}

#[cfg(feature = "http")]
#[test]
fn size_checks_apply_to_the_decoded_stream_too() {
    let bytes = b"bounded";
    assert_eq!(http::read_limited(bytes.as_slice(), 7).unwrap(), bytes);
    assert_eq!(
        http::read_limited(bytes.as_slice(), 6),
        Err(http::Error::BodyTooLarge(6))
    );
    assert_eq!(
        http::from_ureq(ureq::Error::StatusCode(503)),
        http::Error::RateLimited
    );
    assert_eq!(
        http::from_ureq(ureq::Error::StatusCode(429)),
        http::Error::Status(429)
    );
}

#[test]
fn complete_listings_distinguish_empty_missing_and_repeated_pages() {
    use super::{PageError, complete_pages};
    let read = |pages: &[(&[u8], usize)], limit| {
        let mut pages = pages.iter();
        let mut start = 0;
        complete_pages(
            limit,
            |offset| {
                assert_eq!(offset, start);
                let (rows, total) = pages.next().ok_or("lost")?;
                start += rows.len();
                Ok((rows.to_vec(), *total))
            },
            |id| *id,
        )
    };
    assert_eq!(read(&[(&[], 0)], 1), Ok(vec![]));
    assert_eq!(read(&[(&[2], 3), (&[3, 4], 3)], 2), Ok(vec![2, 3, 4]));
    assert_eq!(read(&[(&[1], 2), (&[1], 2)], 2), Err(PageError::Duplicate));
    assert_eq!(read(&[(&[1], 2), (&[], 2)], 2), Err(PageError::Incomplete));
    assert_eq!(
        read(&[(&[1], 2), (&[2], 3)], 2),
        Err(PageError::ChangedTotal)
    );
    assert_eq!(read(&[(&[1], 2)], 2), Err(PageError::Request("lost")));
    assert_eq!(read(&[(&[1], 2)], 1), Err(PageError::Limit));
    assert_eq!(read(&[(&[1], 0)], 1), Err(PageError::Incomplete));
}
