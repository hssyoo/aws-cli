use super::*;

/// The tree as `xml.etree.ElementTree` gives it: tag, attributes in order,
/// text, children.
fn dump(element: &Element) -> serde_json::Value {
    let attributes: Vec<serde_json::Value> = element
        .attributes
        .iter()
        .map(|(name, value)| serde_json::json!([name, value]))
        .collect();
    serde_json::json!({
        "tag": element.tag,
        "attrib": attributes,
        "text": element.text,
        "children": element.children.iter().map(dump).collect::<Vec<_>>(),
    })
}

fn outcome(document: &[u8]) -> serde_json::Value {
    match parse(document) {
        Ok(root) => serde_json::json!({ "ok": dump(&root) }),
        Err(error) => serde_json::json!({ "error": error.message }),
    }
}

/// ElementTree over each document on stdin, then, given a repository root,
/// over the XML bodies its fixtures hold (the blackbox suites, the diff
/// corpus and the parity cases) and seeded mutations of each.
const ORACLE: &str = r#"
import ast, base64, json, pathlib, random, sys
import xml.etree.ElementTree as ET
def dump(e):
    return {'tag': e.tag, 'attrib': [[k, v] for k, v in e.attrib.items()],
            'text': e.text, 'children': [dump(c) for c in e]}
def fixtures(root):
    found = set()
    def take(v):
        if isinstance(v, str):
            v = v.encode('utf-8', 'surrogatepass')
        if isinstance(v, bytes) and v.lstrip().startswith(b'<') and b'>' in v:
            found.add(v)
    def walk(o):
        if isinstance(o, dict):
            for v in o.values(): walk(v)
        elif isinstance(o, list):
            for v in o: walk(v)
        else:
            take(o)
    for path in sorted(root.glob('tests/blackbox/tests/**/*.py')) + [root / 'tests/awswire.py']:
        for node in ast.walk(ast.parse(path.read_text())):
            if isinstance(node, ast.Constant): take(node.value)
    for path in sorted(root.glob('tests/diff/corpus/*.jsonl')):
        for line in path.read_text().splitlines():
            if line.strip(): walk(json.loads(line))
    for path in sorted(root.glob('tests/parity/cases/*.json')):
        walk(json.loads(path.read_text()))
    found = sorted(found)
    pieces = [b'&', b'<', b']]>', b'&amp;', b'&e;', b'<!DOCTYPE a>', b' a="1"', b'\xff',
              b' xmlns:p="u"', b'<p:x/>', b'<![CDATA[', b'-->', b'<?pi?>', b'\r\n', b'&#0;']
    rng = random.Random(7)
    mutated = []
    for doc in found:
        for _ in range(4):
            at = rng.randrange(len(doc) + 1)
            kind = rng.randrange(3)
            if kind == 0: mutated.append(doc[:at])
            elif kind == 1: mutated.append(doc[:at] + doc[at + 1:])
            else: mutated.append(doc[:at] + rng.choice(pieces) + doc[at:])
    return found + mutated
docs = [base64.b64decode(d) for d in json.loads(sys.stdin.read())]
if len(sys.argv) > 1:
    docs += fixtures(pathlib.Path(sys.argv[1]))
out = []
for doc in docs:
    parser = ET.XMLParser(target=ET.TreeBuilder(), encoding='utf-8')
    try:
        parser.feed(doc)
        result = {'ok': dump(parser.close())}
    except ET.ParseError as e:
        result = {'error': str(e)}
    out.append([base64.b64encode(doc).decode(), result])
sys.stdout.write(json.dumps(out))
"#;

fn corpus() -> Vec<Vec<u8>> {
    let mut documents: Vec<Vec<u8>> = [
        &b""[..],
        b"  ",
        b"<?xml version=\"1.0\"?>",
        b"<a>",
        b"<a",
        b"<a></b>",
        b"<a/><b/>",
        b"x<a/>",
        b"<a>&foo;</a>",
        b"<a>&#0;</a>",
        b"<a b=\"1\" b=\"2\"/>",
        b"<p:a/>",
        b"<a/> <?xml version=\"1.0\"?>",
        b"<a>\xff</a>",
        b"<a>\xc3\xa9\xff</a>",
        b"\n\n<a></b>",
        b"<a>\xc3\xa9</b>",
        b"<a b=1/>",
        b"<a><!-- c -- d --></a>",
        b"<a>]]></a>",
        b"<1a/>",
        b"<a>&#x110000;</a>",
        b"<a>\x01</a>",
        b"<a>text</a>trailing",
        b"<a></a >",
        b"<a ></a>",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<R xmlns=\"https://x/\"><A>1</A></R>\n",
        b"<a x='1' y=\"&lt;&amp;&#65;&#x42;\" z=\"t\tn\nr\r\n.\">t<!-- c -->u<![CDATA[<v>&]]>w\
          <b/>tail</a>",
        b"<a xmlns:p=\"u:p\" p:k=\"1\" xml:lang=\"en\"><p:b>x</p:b><c xmlns=\"u:d\"/></a>",
        b"<a>\r\nline\rtwo</a>",
        b"<a><b><c>deep</c></b><b/></a>",
        b"<a><?pi data?>x</a>",
        // A processing instruction's `?>` must follow its `<?` (found by
        // the client_xml fuzz target).
        b"<?><a/>",
        b"<a><?></a>",
        b"<??><a/>",
        b"<?x?><a/>",
        b"<a>\xe4\xb8\xad\xf0\x9f\x98\x80</a>",
        b"<a>&quot;&apos;&gt;</a>",
        b"<a></a>\n<!-- end -->\n",
        b"<a b=\"<\"/>",
        b"<a>&#xD800;</a>",
        b"<a><![CDATA[x]]</a>",
        b"<a/",
        b"</a>",
    ]
    .iter()
    .map(|document| document.to_vec())
    .collect();
    documents.push([b"<a>".repeat(20), b"x".to_vec(), b"</a>".repeat(20)].concat());
    documents.extend(PROLOG.iter().map(|document| document.to_vec()));
    documents.extend(undecodable());
    documents
}

/// A byte that is no UTF-8 where it stands, of each kind expat's UTF-8
/// table gives (a trail byte, a lead of two, three or four, a byte that
/// is never XML), followed by fewer bytes than its lead needs or enough,
/// valid or not, in text, an attribute value, a name and a comment; each
/// document whose byte is the first that does not decode.
fn undecodable() -> Vec<Vec<u8>> {
    const BYTES: [u8; 18] = [
        0x80, 0xbf, 0xc0, 0xc1, 0xc3, 0xdf, 0xe0, 0xe9, 0xed, 0xef, 0xf0, 0xf4, 0xf5, 0xf7, 0xf8,
        0xfc, 0xfe, 0xff,
    ];
    const AFTER: [&[u8]; 8] = [
        b"",
        b"<",
        b"<a",
        b"</a>",
        b"\x80",
        b"\x80\x80",
        b"\x80<",
        b"\x80\x80\x80",
    ];
    const BEFORE: [&[u8]; 4] = [b"<a>caf", b"<a b=\"", b"<a", b"<a><!-- "];
    let mut documents = Vec::new();
    for before in BEFORE {
        for byte in BYTES {
            for after in AFTER {
                let document = [before, &[byte][..], after].concat();
                // The byte must be the first that does not decode: a lead
                // and trail bytes that make a character are text, which
                // expat's name tables judge, not its decoder.
                let undecodable = std::str::from_utf8(&document)
                    .err()
                    .is_some_and(|error| error.valid_up_to() == before.len());
                if undecodable {
                    documents.push(document);
                }
            }
        }
    }
    documents
}

/// Document type declarations, XML declarations, and the tokens expat
/// reads around and inside markup.
const PROLOG: &[&[u8]] = &[
    // The bodies crt's error-body reader read differently from expat.
    b"<!DOCTYPE Error [<!ENTITY c \"AccessDenied\">]><Error><Code>&c;</Code></Error>",
    b"<Error xmlns:x=\"u\"><x:Code>AccessDenied</x:Code></Error>",
    b"<Error><x:Code>AccessDenied</x:Code></Error>",
    b"<Error xmlns=\"u\"><Code>AccessDenied</Code></Error>",
    b"<Error a=\"1\" a=\"2\"><Code>AccessDenied</Code></Error>",
    b"<Error><Code\xc3\x97/></Error>",
    b"<?xml version=\"2.0\"?><Error/>",
    b"<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\" />",
    // Document type declarations: the internal subset and its entities.
    b"<!DOCTYPE a [<!ENTITY e \"x\">]><a x=\"&e;\">&e;&e;</a>",
    b"<!DOCTYPE a [<!-- c ]> --><!ENTITY e \"]>\"><?pi x?>]><a>&e;</a>",
    b"<!DOCTYPE a [<!ENTITY e \"x\"><!ENTITY e \"y\">]><a>&e;</a>",
    b"<!DOCTYPE a [<!ENTITY e \"a\tb\r\nc\">]><a x=\"&e;\">&e;</a>",
    b"<!DOCTYPE a [<!ENTITY lt \"x\"><!ENTITY e \"\">]><a>&lt;&e;</a>",
    b"<!DOCTYPE a [<!ELEMENT a (#PCDATA)><!NOTATION n SYSTEM \">\">]><a/>",
    b"<!DOCTYPE a PUBLIC \"p\" 's' [<!ENTITY e 'v'>]  ><a>&e;</a>",
    b"<!DOCTYPE  a  SYSTEM  \"x>y\"  ><a x=\"&q;\">&q;</a>",
    b"<!DOCTYPE a [ ]>\n<a>&e;</a>",
    b"<!DOCTYPE a [<!ENTITY e \"\xc3\xa9\">]><a>&e;</a>",
    b"<!DOCTYPEa><a/>",
    b"<!DOCTYPE><a/>",
    b"<!DOCTYPE a><!DOCTYPE a><a/>",
    b"<!DOCTYPE a",
    b"<!DOCTYPE a [",
    b"<!DOCTYPE a []x><a/>",
    b"<!DOCTYPE a SYSTEM><a/>",
    b"<!DOCTYPE a PUBLIC \"p\"><a/>",
    b"<!DOCTYPE a FOO><a/>",
    b"<!DOCTYPE a [ junk ]><a/>",
    b"<!DOCTYPE a [<!ENTITY e>]><a/>",
    b"<!DOCTYPE a [<!ENTITY e \"x\" junk>]><a/>",
    b"<!DOCTYPE a [<!ENTITY e \"x\"]><a/>",
    b"<!DOCTYPE a [<!ENTITY 1e \"x\">]><a/>",
    b"<!DOCTYPE a [<!ENTITYe \"x\">]><a/>",
    b"<!DOCTYPE a [<!ENTITY e\"x\">]><a/>",
    b"<!DOCTYPE a [<!ENTITY a:b \"x\">]><a/>",
    b"<!DOCTYPE a [<!ENTITY e \"\x01\">]><a/>",
    b"<!DOCTYPE a [<!-- x ]><a/>",
    b"<!DOCTYPE a [<!ENTITY e \"x",
    b"<!DOCTYPE a SYSTEM \"x",
    b"<!DOCTYPE a [<!ELEMENT a",
    b"<!DOCTYPE a [<!ENTITY e \"x\">",
    b"<!DOCTYPE a [<!ENTITY e \"x\"><",
    b"<!DOCTYPE a [<!ENTITY e \"x\">]><a/><!DOCTYPE b>",
    b"<a><!DOCTYPE a></a>",
    // XML declarations and markup outside the root, as expat tokenizes them.
    b"<?xml version='1.0' encoding=\"UTF-8\" standalone='yes' ?><a/>",
    b"<?xml version=\"1.0\" encoding=\"UTF-8?>\n<a/>",
    b"<?xml vrsion=\"1.0\"?><a/>",
    b"<?xml encoding=\"UTF-8\"?><a/>",
    b"<?xml version=\"1.0\"encoding=\"UTF-8\"?><a/>",
    b"<?xml version=\"1.0\" standalone=\"maybe\"?><a/>",
    b"<?xml version=\"1.0\" standalone=\"no\" encoding=\"UTF-8\"?><a/>",
    b"<?xml version = \"1.0\" ?><a/>",
    b"<?xml version=1.0?><a/>",
    b"<?xml version=\"<!DOCTYPE a>1.0\"?><a/>",
    b"<?xml version=\"1.0\" ?>",
    b"<![CDATA[x]]><a/>",
    b"<!",
    b"<! a><a/>",
    b"<!FOO><a/>",
    b"<a/></a>",
    b"<a/><",
    b"<a/><![CDATA[x]]>",
    b"<a>&ied</a>",
    b"<a>&49;</a>",
    b"<a>&#XD800;</a>",
    b"<a>&#;</a>",
    b"<a>&#x;</a>",
    b"<a>&#12a;</a>",
    b"<a>&amp</a>",
    b"<a x=\"&q;\"/>",
    b"<a x=\"&#0;\"/>",
    b"<a></a&>",
    b"<a></b",
    b"<a></b x>",
    b"<?pi<a/>?><a/>",
    b"<?XML x?><a/>",
    b"<a><?XmL?></a>",
    b"<a><?xml-stylesheet x?></a>",
    b"<a><!-x</a>",
    b"<a><!-",
    b"<a><![CD",
    b"<a><![CDAT</a>",
    b"<a><!x</a>",
    b"<!-",
    b"<a/><<a",
    b"<:a/>",
    b"<a :b=\"1\"/>",
    b"<a:/>",
    b"<a::b/>",
    b"<a xmlns:a=\"u\"><a:b:c/></a>",
    b"<CreateDate2026-01-02T03:04:05Z/>",
    b"<a></s:",
    b"<?xml",
    b"<a><![CDATA[a & b]",
    b"<a><![CDATA[a & b]]",
    b"<?xml version=\"1.0\"<![CDATA[ ?><a/>",
    b"<a>caf\xc3",
    b"<?xml version=\"1:\"?><a/>",
    b"<?xml version=\"10\"?><a/>",
    b"<?xml version=\"1.\"?><a/>",
    b"<?xml version=\"1.1\"?><a/>",
    b"<?xml version=\"1.0a\"?><a/>",
    b"<?xml version\"1.0\"?><a/>",
    b"<?xml version]]>=\"1.0\"?><a/>",
    b"<?xml version=\"1.0\" encoding=\"\"?><a/>",
    b"<?xml version=\"1.0\" encoding=\"1x\"?><a/>",
    b"<?xml version=\"1.0\" encoding\"UTF-8\"?><a/>",
    b"<?xml version=\"1.0\" enco<!DOCTYPE a>ding=\"UTF-8\"?><a/>",
];

/// Each document the oracle read, and ElementTree's outcome for it.
type Outcomes = Vec<(Vec<u8>, serde_json::Value)>;

/// ElementTree's outcome for `documents`, then for the fixtures under
/// `root`.
fn elementtree(
    documents: &[Vec<u8>],
    root: Option<&std::path::Path>,
) -> Result<Outcomes, Box<dyn std::error::Error>> {
    let encoded: Vec<String> = documents
        .iter()
        .map(|d| pytext::base64::encode(d))
        .collect();
    let prefix = std::env::var_os("AWS_NATIVE_CPYTHON_PREFIX")
        .ok_or("AWS_NATIVE_CPYTHON_PREFIX must name the toolchain CPython")?;
    let mut command =
        std::process::Command::new(std::path::PathBuf::from(prefix).join("bin/python3"));
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["-I", "-c", ORACLE])
        .args(root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    let input = serde_json::to_vec(&encoded)?;
    std::io::Write::write_all(&mut child.stdin.take().ok_or("stdin")?, &input)?;
    let output = child.wait_with_output()?;
    assert!(output.status.success(), "the oracle failed");
    let pairs: Vec<(String, serde_json::Value)> = serde_json::from_slice(&output.stdout)?;
    pairs
        .into_iter()
        .map(|(document, result)| Ok((pytext::base64::decode(&document)?, result)))
        .collect()
}

/// The documents whose outcome differs from ElementTree's.
fn differences(pairs: &Outcomes) -> Vec<String> {
    pairs
        .iter()
        .filter_map(|(document, wanted)| {
            let actual = outcome(document);
            (&actual != wanted).then(|| {
                format!(
                    "{}\n  rust   {actual}\n  python {wanted}",
                    document.escape_ascii()
                )
            })
        })
        .collect()
}

/// Trees and malformed-document messages agree with the toolchain
/// CPython's ElementTree over expat, as botocore parses responses.
#[test]
fn parses_as_elementtree_does() -> Result<(), Box<dyn std::error::Error>> {
    let documents = corpus();
    let pairs = elementtree(&documents, None)?;
    assert_eq!(pairs.len(), documents.len());
    let differences = differences(&pairs);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    Ok(())
}

/// The same over every XML body the repository's fixtures send (S3 error
/// and listing pages, query and REST-XML responses) and seeded mutations
/// of each: truncations, deletions and inserted markup.
#[test]
fn the_fixture_bodies_and_their_mutations_parse_as_elementtree_does()
-> Result<(), Box<dyn std::error::Error>> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pairs = elementtree(&[], Some(&root))?;
    assert!(pairs.len() > 1000, "only {} fixture documents", pairs.len());
    let differences = differences(&pairs);
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    Ok(())
}

#[test]
fn local_names_drop_the_namespace_as_botocore_does() -> Result<(), XmlError> {
    let root = parse(b"<R xmlns=\"https://x/\"><A>1</A></R>")?;
    assert_eq!(root.tag, "{https://x/}R");
    assert_eq!(root.local_name(), "R");
    assert_eq!(root.children[0].local_name(), "A");
    Ok(())
}

/// Adversarial input fails without panicking or recursing without bound.
#[test]
fn deep_huge_and_truncated_documents_fail_cleanly() {
    let deep = [b"<a>".repeat(100_000), b"</a>".repeat(100_000)].concat();
    let error = parse(&deep).err().map(|error| error.message);
    assert_eq!(error.as_deref(), Some(DEPTH_MESSAGE));
    let long = [b"<a>".to_vec(), b"9".repeat(1_000_000), b"</a>".to_vec()].concat();
    assert!(parse(&long).is_ok());
    let document = b"<a x=\"1\"><b>t</b><![CDATA[z]]></a>";
    for end in 0..document.len() {
        assert!(parse(&document[..end]).is_err(), "{end}");
    }
    for byte in 0..=255_u8 {
        let _ = parse(&[b'<', b'a', b'>', byte, b'<', b'/', b'a', b'>']);
    }
}

/// What expat reads and this reader refuses, by name: the subset
/// declarations it does not model, refused by name rather than misread.
#[test]
fn subset_declarations_it_does_not_model_are_refused_by_name() {
    for (document, column) in [
        (&b"<!DOCTYPE a [<!ATTLIST a x CDATA \"d\">]><a/>"[..], 13),
        (b"<!DOCTYPE a [<!ENTITY % p \"x\">]><a/>", 13),
        (b"<!DOCTYPE a [ %p; ]><a/>", 14),
        (b"<!DOCTYPE a [<!ENTITY e SYSTEM \"x\">]><a/>", 13),
        (b"<!DOCTYPE a [<!ENTITY e \"x<b/>y\">]><a/>", 13),
        (b"<!DOCTYPE a [<!ENTITY e \"&amp;\">]><a/>", 13),
    ] {
        assert_eq!(
            parse(document).err().map(|error| error.message),
            Some(format!(
                "unsupported document type declaration: line 1, column {column}"
            )),
            "{}",
            document.escape_ascii()
        );
    }
}

/// A literal entity expands where it is referenced, until the expansion
/// passes expat's limit: 100 times what was read, once past 8 MiB.
#[test]
fn entity_expansion_stops_at_expats_amplification_limit() -> Result<(), XmlError> {
    let document = |references: usize| {
        [
            b"<!DOCTYPE a [<!ENTITY e \"".to_vec(),
            b"x".repeat(1000),
            b"\">]><a>".to_vec(),
            b"&e;".repeat(references),
            b"</a>".to_vec(),
        ]
        .concat()
    };
    let root = parse(&document(8000))?;
    assert_eq!(root.text.map(|text| text.len()), Some(8_000_000));
    let error = parse(&document(9000)).err().map(|error| error.message);
    assert!(error.is_some_and(|message| message.starts_with(
        "limit on input amplification factor (from DTD and entities) breached: line 1, column "
    )));
    Ok(())
}

/// The fuzz target's curated inputs and every prefix of each, then a
/// seeded sweep.
#[test]
fn the_fuzz_target_replays() -> std::io::Result<()> {
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/corpus/expat_xml");
    let mut paths: Vec<_> = std::fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    assert!(!paths.is_empty());
    for path in paths {
        let input = std::fs::read(path)?;
        for end in 0..=input.len() {
            fuzz_parse(&input[..end]);
        }
    }
    let mut state = 0_u64;
    for _ in 0..256 {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let length = usize::try_from(state >> 58).unwrap_or(0);
        let bytes: Vec<u8> = (0..length)
            .map(|index| b"<a/>&;#x:=\"' ![]-?D>"[(state.rotate_left(index as u32) % 20) as usize])
            .collect();
        fuzz_parse(&bytes);
    }
    Ok(())
}

/// The comparison flags every way an outcome can differ: acceptance, the
/// tree, the message, its position; and agreeing outcomes pass.
#[test]
fn the_comparison_flags_every_kind_of_difference() {
    let document = b"<a x=\"1\">t</a>".to_vec();
    let accepted = outcome(&document);
    let mut tree = accepted.clone();
    tree["ok"]["text"] = serde_json::json!("u");
    let mut attribute = accepted.clone();
    tree["ok"]["attrib"] = serde_json::json!([]);
    attribute["ok"]["tag"] = serde_json::json!("b");
    let malformed = b"<a>".to_vec();
    let rejected = outcome(&malformed);
    let moved = serde_json::json!({"error": "no element found: line 1, column 2"});
    let renamed = serde_json::json!({"error": "unclosed token: line 1, column 3"});
    for (input, wanted) in [
        (
            &document,
            serde_json::json!({"error": "no element found: line 1, column 0"}),
        ),
        (&document, tree),
        (&document, attribute),
        (&malformed, accepted.clone()),
        (&malformed, moved),
        (&malformed, renamed),
    ] {
        assert_eq!(differences(&vec![(input.clone(), wanted)]).len(), 1);
    }
    assert!(differences(&vec![(document, accepted), (malformed, rejected)]).is_empty());
}
