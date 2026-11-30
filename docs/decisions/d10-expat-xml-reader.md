# D10. One expat-compatible XML reader, in a leaf crate

**Context.** botocore reads every XML body with `xml.etree.ElementTree`
over expat, as UTF-8 whatever the declaration says, and when expat
rejects a document it reports the HTTP status instead of the body. The
port had three readers: the client's expat-faithful one, a hand-written
one for S3 error bodies in `crt`, and the CRT's own parser for listing
pages and a redirect's region. The CRT's parser rejects legal syntax and
accepts documents expat rejects, so one error body could be read two ways,
and an empty listing sent as a self-closing root failed. `crt` may not
depend on the client, so the client's reader could not serve it.

**Decision.** A leaf crate, `expat-xml`, holds the one reader: bytes to
ElementTree's tree (tags spelled `{uri}local`, attributes, `text`,
children) or expat's positioned message. It has no dependencies. The
client re-exports it as `client::xml`; `crt` reads error bodies, their
region and listing pages with it. The concept-owner lint names the crate
as the owner of XML reading.

Its oracle is the toolchain CPython's ElementTree, the same interpreter
the Python fallback runs: a curated corpus, and every XML body in the
blackbox suites, the diff corpus and the parity cases with seeded
mutations of each, must give the same tree or the same message.

What it does not model, each refused with a message of its own rather
than read differently: elements nested deeper than 512, an attribute-list
declaration, a parameter or external entity, and an entity value that
holds a reference or markup. Its amplification limit is expat's (100
times what was read, past 8 MiB), though the position it reports a breach
at is its own.

**Consequences.**
- One reading of XML for both client stacks; a fix to it reaches every
  protocol, error body and listing at once.
- The crate is an internal layer, not a plugin API (D7).
- The CRT's XML bindings in `crt-sys` have no Rust caller left.
