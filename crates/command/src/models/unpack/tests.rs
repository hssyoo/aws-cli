#![expect(
    clippy::panic,
    reason = "unexpected fixture outcomes must fail the test"
)]
use super::*;
use model::shapes::Model;

/// Members of each kind the unpacker decides on.
const MODEL: &str = r#"{
  "metadata": {"protocol": "json", "apiVersion": "2020-01-01", "jsonVersion": "1.1",
               "endpointPrefix": "zsvc", "serviceId": "Zsvc", "targetPrefix": "Z"},
  "operations": {
    "Put": {"name": "Put", "http": {"method": "POST", "requestUri": "/"},
            "input": {"shape": "PutRequest"}}
  },
  "shapes": {
    "String": {"type": "string"}, "Integer": {"type": "integer"},
    "Boolean": {"type": "boolean"}, "Double": {"type": "double"},
    "Bytes": {"type": "blob"},
    "Doc": {"type": "structure", "members": {}, "document": true},
    "Strings": {"type": "list", "member": {"shape": "String"}},
    "Integers": {"type": "list", "member": {"shape": "Integer"}},
    "Tags": {"type": "map", "key": {"shape": "String"}, "value": {"shape": "String"}},
    "Filter": {"type": "structure", "members": {
      "Name": {"shape": "String"}, "Values": {"shape": "Strings"},
      "Count": {"shape": "Integer"}, "On": {"shape": "Boolean"},
      "Ratio": {"shape": "Double"}, "Meta": {"shape": "Doc"}, "Raw": {"shape": "Bytes"}}},
    "Filters": {"type": "list", "member": {"shape": "Filter"}},
    "Wrapped": {"type": "structure", "members": {"Value": {"shape": "String"}}},
    "Key": {"type": "structure", "members": {"Key": {"shape": "String"}}},
    "Keys": {"type": "list", "member": {"shape": "Key"}},
    "PutRequest": {"type": "structure", "members": {
      "Filter": {"shape": "Filter"}, "Filters": {"shape": "Filters"},
      "Ids": {"shape": "Strings"}, "Numbers": {"shape": "Integers"},
      "Tags": {"shape": "Tags"}, "Wrapped": {"shape": "Wrapped"},
      "Keys": {"shape": "Keys"}, "Doc": {"shape": "Doc"}, "Ratio": {"shape": "Double"}}}
  }
}"#;

fn with_member<T>(member: &str, check: impl FnOnce(Schema<'_>) -> T) -> T {
    let model = Model::from_json(MODEL.as_bytes()).unwrap_or_else(|error| panic!("{error}"));
    let operation = model
        .schema()
        .service()
        .operation("Put")
        .unwrap_or_else(|| panic!("no Put"));
    let input = operation.input().unwrap_or_else(|| panic!("no input"));
    let schema = input
        .members()
        .find(|schema| schema.member_name() == Some(member))
        .unwrap_or_else(|| panic!("no {member}"));
    check(schema)
}

fn text(value: &str) -> Parsed {
    Parsed::String(value.to_owned())
}

fn list(values: &[&str]) -> Parsed {
    Parsed::Array(values.iter().map(|value| text(value)).collect())
}

fn run(member: &str, raw: &Parsed, old_list: Option<&str>) -> Result<Unpacked, Failed> {
    with_member(member, |schema| unpack(schema, raw, old_list))
}

fn value(member: &str, raw: &Parsed) -> Value {
    run(member, raw, None)
        .unwrap_or_else(|failed| panic!("{member} {raw:?}: {failed:?}"))
        .value
}

fn json(text: &str) -> Value {
    Value::from_json(text.as_bytes()).unwrap_or_else(|error| panic!("{error}"))
}

fn param(member: &str, raw: &Parsed) -> String {
    match run(member, raw, None) {
        Err(Failed::Param(message)) => message,
        other => panic!("{member} {raw:?}: {other:?}"),
    }
}

/// JSON is `json.loads`' (an `OrderedDict` noted), shorthand
/// `ShorthandParser`'s with `BackCompatVisitor`'s conversions: a scalar
/// for a list promoted, an integer, a float, `true`/`false` and nothing
/// else made a boolean.
#[test]
fn a_structure_reads_json_or_shorthand_by_its_first_character() {
    let unpacked = run("Filter", &text(r#" {"Name": "a", "Count": 1.5}"#), None);
    assert_eq!(
        unpacked,
        Ok(Unpacked {
            value: json(r#"{"Name": "a", "Count": 1.5}"#),
            ordered: true
        })
    );
    let found = value("Filter", &text("Name=a,Values=b,Count=7,On=TRUE,Ratio=2"));
    assert_eq!(
        found,
        json(r#"{"Name": "a", "Values": ["b"], "Count": 7, "On": true, "Ratio": 2.0}"#)
    );
    assert_eq!(
        value("Filter", &text("Name=a,Values=b,c,On=yes")),
        json(r#"{"Name": "a", "Values": ["b", "c"], "On": "yes"}"#)
    );
    assert_eq!(param("Filter", &text("[1]")), "Invalid JSON:\n[1]");
    assert_eq!(
        param("Filter", &text("{\"Name\": }")),
        "Invalid JSON: Expecting value: line 1 column 10 (char 9)\nJSON received: {\"Name\": }"
    );
    assert_eq!(
        param("Filter", &text("Name")),
        "Expected: '=', received: 'EOF' for input:\n Name\n    ^"
    );
}

/// `int()` and `float()` of a shorthand value raise their ValueError
/// unwrapped; a list where a scalar goes, a nested document, a `key@=`
/// file and a blob value are each what native does not reproduce or
/// Python names.
#[test]
fn visitor_failures_are_python_s_exceptions() {
    assert_eq!(
        run("Filter", &text("Count=x"), None),
        Err(Failed::General(
            "invalid literal for int() with base 10: 'x'".into()
        ))
    );
    assert_eq!(
        run("Filter", &text("Ratio=x"), None),
        Err(Failed::General(
            "could not convert string to float: 'x'".into()
        ))
    );
    assert_eq!(run("Filter", &text("Count=[1]"), None), Err(Failed::Python));
    assert_eq!(
        param("Filter", &text("Meta={a=b}")),
        "Shorthand syntax does not support document types. Use JSON input for top-level \
         argument to specify nested parameter: Meta"
    );
    assert_eq!(
        run("Filter", &text("Name@=file://x"), None),
        Err(Failed::Python)
    );
    assert_eq!(run("Filter", &text("Raw=AAAA"), None), Err(Failed::Python));
    assert_eq!(
        run("Filter", &text(r#"{"Raw": null}"#), None).map(|u| u.ordered),
        Ok(true)
    );
}

/// A list of scalars converts each value, a failure naming the first; a
/// list of structures parses each value as shorthand, or the whole as JSON
/// when its first value starts with `[`.
#[test]
fn lists_unpack_each_value() {
    assert_eq!(value("Ids", &list(&["a", "b"])), json(r#"["a", "b"]"#));
    assert_eq!(value("Ids", &list(&[])), json("[]"));
    assert_eq!(value("Ids", &list(&[" [\"x\"]"])), json(r#"["x"]"#));
    assert_eq!(value("Ids", &text("ab")), json(r#"["a", "b"]"#));
    assert_eq!(run("Ids", &text(" "), None), Err(Failed::Python));
    assert_eq!(value("Numbers", &list(&["1", " 2 "])), json("[1, 2]"));
    assert_eq!(param("Numbers", &list(&["1", "x"])), "1");
}

/// A list of structures parses each value as shorthand, or each as JSON
/// when the first starts with `{`.
#[test]
fn lists_of_structures_unpack_each_value() {
    assert_eq!(
        value("Filters", &list(&["Name=a", "Name=b,Values=c"])),
        json(r#"[{"Name": "a"}, {"Name": "b", "Values": ["c"]}]"#)
    );
    assert_eq!(
        value("Filters", &list(&[r#"{"Name": "a"}"#, r#"{"Name": "b"}"#])),
        json(r#"[{"Name": "a"}, {"Name": "b"}]"#)
    );
    assert_eq!(
        param("Filters", &list(&[r#"{"Name": "a"}"#, "Name=b"])),
        "Invalid JSON:\nName=b"
    );
    assert_eq!(value("Filters", &text("Name=a")), json(r#"{"Name": "a"}"#));
}

/// A map reads shorthand pairs; `{"Value": text}` stands for a structure
/// of one string `Value` given text without `=`; a document is JSON only.
#[test]
fn maps_values_and_documents() {
    assert_eq!(
        value("Tags", &text("a=1,b=2")),
        json(r#"{"a": "1", "b": "2"}"#)
    );
    assert_eq!(param("Tags", &text("[]")), "Invalid JSON:\n[]");
    assert_eq!(value("Wrapped", &text("on")), json(r#"{"Value": "on"}"#));
    assert_eq!(
        value("Wrapped", &text("Value=on")),
        json(r#"{"Value": "on"}"#)
    );
    assert_eq!(
        value("Doc", &text(r#"[1, {"a": null}]"#)),
        json(r#"[1, {"a": null}]"#)
    );
    let message = param("Doc", &text("a=b"));
    assert!(
        message.starts_with("Invalid JSON: Expecting value"),
        "{message}"
    );
    assert_eq!(
        value("Ratio", &Parsed::Number("1.5".into())),
        Value::Float(1.5)
    );
}

/// `_OLD_LIST_CASES`: a one-member structure takes every value bare.
#[test]
fn old_list_cases_take_bare_values() {
    let unpacked = run("Keys", &list(&["a=b", "c"]), Some("Key")).map(|u| u.value);
    assert_eq!(unpacked, Ok(json(r#"[{"Key": "a=b"}, {"Key": "c"}]"#)));
    assert_eq!(old_list_case("elb", "remove-tags", "tags"), Some("Key"));
    assert_eq!(old_list_case("elb", "remove-tags", "keys"), None);
}
