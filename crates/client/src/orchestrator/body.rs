//! A streamed output's body as the CLI's `save_file` reads botocore's
//! `StreamingBody` (`after-call`, after `needs-retry`): each attempt's
//! successful body goes to the caller's sink as it arrives, an error
//! response's is read whole, and a body that ends early ends the call
//! without a retry, with the text `StreamingBody.read` raises. The body
//! reaches the sink in `save_file`'s reads of [`READ_SIZE`]: a read cut
//! short by a timeout is lost, as urllib3 raises without its bytes.
use crate::error::CallError;
use crate::http::{Headers, HttpResponse};
use crate::transport::{BodySink, Stopped, TransportError};

/// `StreamingOutputArgument.BUFFER_SIZE`: how much each of `save_file`'s
/// reads asks for.
pub(crate) const READ_SIZE: usize = 32 * 1024;

/// The caller's sink, as one attempt offers it its response's body.
pub(crate) struct Streamed<'s> {
    sink: &'s mut dyn BodySink,
    /// A response checksum is validated over the whole body
    /// (`handle_checksum_body`), so none is given to the sink.
    whole: bool,
    /// The sink took this attempt's body.
    taken: bool,
    /// How much of it arrived.
    read: u64,
    /// Its `Content-Length`.
    length: Option<u64>,
    /// The read being filled, short of [`READ_SIZE`].
    pending: Vec<u8>,
}

impl<'s> Streamed<'s> {
    pub(crate) fn new(sink: &'s mut dyn BodySink, whole: bool) -> Self {
        Self {
            sink,
            whole,
            taken: false,
            read: 0,
            length: None,
            pending: Vec::new(),
        }
    }
    /// Readies the sink for another attempt's response.
    pub(crate) fn attempt(&mut self) {
        self.taken = false;
        self.read = 0;
        self.length = None;
        self.pending.clear();
    }
    /// Ends the attempt's body: its last read is written, unless the body
    /// broke off within a read urllib3 raises from, which loses the read's
    /// bytes: a timeout, or a body with no `Content-Length` (a chunked
    /// one, whose `http.client` read raises `IncompleteRead`). Then what
    /// the call raises when the body the sink took ended early: the read's
    /// `ReadTimeoutError`, urllib3 giving no URL; `IncompleteReadError`
    /// once `_verify_content_length` finds a body short; urllib3's
    /// `ProtocolError` for a chunked one. An interruption ends the call as
    /// any other does.
    pub(crate) fn end(
        &mut self,
        result: &Result<HttpResponse, TransportError>,
    ) -> Option<CallError> {
        if !self.taken {
            return None;
        }
        let pending = std::mem::take(&mut self.pending);
        // Every outcome is named, so a new one must say how the body ends.
        let broke = match result {
            Ok(_) | Err(TransportError::Interrupted) => None,
            Err(TransportError::ReadTimeout) => Some(BrokeOff::Timeout),
            Err(
                TransportError::Connect
                | TransportError::ConnectTimeout
                | TransportError::ConnectionClosed
                | TransportError::Tls { .. }
                | TransportError::Proxy { .. }
                | TransportError::Client { .. }
                | TransportError::InvalidUrl
                | TransportError::NoRoute,
            ) => Some(BrokeOff::Early),
        };
        let lost = match broke {
            None => false,
            Some(BrokeOff::Timeout) => true,
            Some(BrokeOff::Early) => self.length.is_none(),
        };
        if !pending.is_empty() && !lost {
            // A sink that stops keeps its own reason.
            let _ = self.sink.write(&pending);
        }
        let text = match (broke?, self.length) {
            (BrokeOff::Timeout, _) => botocore_runtime::exceptions::read_timeout("None"),
            (BrokeOff::Early, Some(length)) => {
                format!("{} read, but total bytes expected is {length}.", self.read)
            }
            (BrokeOff::Early, None) => {
                let read = format!("IncompleteRead({} bytes read)", pending.len());
                format!("('Connection broken: {read}', {read})")
            }
        };
        Some(CallError::BodyRead(text))
    }
}

/// How a streamed body that the sink took ended short.
#[derive(Clone, Copy)]
enum BrokeOff {
    /// A read timed out.
    Timeout,
    /// The connection or the client failed during the body.
    Early,
}

impl BodySink for Streamed<'_> {
    fn begin(&mut self, status: u16, headers: &Headers) -> Result<bool, Stopped> {
        if status >= 300 || self.whole {
            return Ok(false);
        }
        self.length = headers
            .get("Content-Length")
            .and_then(|length| length.trim().parse().ok());
        self.taken = self.sink.begin(status, headers)?;
        Ok(self.taken)
    }
    fn write(&mut self, mut part: &[u8]) -> Result<(), Stopped> {
        self.read += part.len() as u64;
        while !part.is_empty() {
            let wanted = READ_SIZE - self.pending.len();
            let (filling, rest) = part.split_at(wanted.min(part.len()));
            self.pending.extend_from_slice(filling);
            part = rest;
            if self.pending.len() == READ_SIZE {
                self.sink.write(&self.pending)?;
                self.pending.clear();
            }
        }
        Ok(())
    }
}
