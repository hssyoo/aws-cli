use super::*;

/// What a test sink was given, and what it answers.
struct Kept {
    take: Result<bool, Stopped>,
    begun: Vec<u16>,
    body: Vec<u8>,
}

impl BodySink for Kept {
    fn begin(&mut self, status: u16, _: &Headers) -> Result<bool, Stopped> {
        self.begun.push(status);
        self.take
    }
    fn write(&mut self, part: &[u8]) -> Result<(), Stopped> {
        self.body.extend_from_slice(part);
        Ok(())
    }
}

/// A body read whole goes to a sink that takes it, the response keeping
/// none; a sink that declines or stops leaves it in the response, and an
/// empty body is no write.
#[test]
fn a_whole_body_is_given_over_to_a_sink_that_takes_it() {
    let response = |body: &[u8]| HttpResponse {
        status: 200,
        headers: Headers::from_pairs([("Content-Length", "3")]),
        body: body.to_vec(),
    };
    for (take, given, kept) in [
        (Ok(true), &b"abc"[..], &b""[..]),
        (Ok(false), b"abc", b"abc"),
        (Err(Stopped), b"abc", b"abc"),
        (Ok(true), b"", b""),
    ] {
        let mut sink = Kept {
            take,
            begun: Vec::new(),
            body: Vec::new(),
        };
        let out = give_over(response(given), &mut sink);
        assert_eq!((out.status, sink.begun.as_slice()), (200, &[200][..]));
        assert_eq!(out.body, kept, "{take:?}");
        let written: &[u8] = if take == Ok(true) { given } else { b"" };
        assert_eq!(sink.body, written, "{take:?}");
    }
}
