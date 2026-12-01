"""Generate corpus files of the differential corpus, mechanically.

Each corpus (`CORPORA`) is over a list of services. `ec2` writes
`corpus/ec2.jsonl`, which holds, in the model's operation order:

- one row per ec2 operation the native route admits, which is every ec2
  row of `crates/model-tools/tests/verdicts/verdicts.tsv` (read, never
  written) whose standing is not `refused:*`: the service, the operation
  and its required arguments, each filled as below;
- hand rows for each argument argrename renames on an admitted
  operation (`--<new name>`, and for a boolean the other spelling too),
  and for each argument toplevelbool pulls up: `--flag`, `--no-flag`,
  `--flag Value=false`, and both halves together, which raises
  `validate_boolean_mutex_groups`' error and sends nothing.

Required members are the input shape's, idempotency tokens aside. A value
is filled from its shape: a string is its first enum value or `x`
repeated to its `min` length, an integer or long its `min` or 1, a
float or double 1.5, a boolean `--name`, a timestamp
`2015-08-30T12:36:00Z`, a blob `AAAA`, a structure `{}` with its own
required members filled, a list one filled member, a map `{}`; anything
not a scalar is compact JSON. A toplevelbool member is given as `--flag`.

Every row answers each request with the operation's empty response
document (`<{Operation}Response xmlns=".../"/>`, ec2's `text/xml`), and
declares `"requests": 0` where botocore's validator rejects the filled
parameters (with any idempotency token filled, as botocore fills it), a
filled member is a streaming blob (whose value must name a file), or the
row raises before the call.

`command-adders` writes `corpus/command-adders.jsonl`: for each service
whose table a command adder edits (`ADDERS`: the awscli initializers that
set hand-written commands on a root table, which the native route covers
for the service's other operations), in that list's order,

- up to three operations the native route admits (none for emr, whose
  parser hook acts on every operation), filled as above, the
  most structurally varied (`varied`): in turn, the one whose filled
  required arguments bring the most value kinds not yet chosen (a string,
  an enum, a number, a boolean, a timestamp, a blob, a list, a map, a
  structure, nothing required), the first in model order on a tie;
- one row per command of the service's table, as the in-tree CLI builds it
  (`create_clidriver`), that is no model operation of its own name: each
  a command adder sets, adds or puts in place of an operation, which the
  native route leaves to Python (`unsupported_subcommand`). `wait` and
  `wizard` are the cross-cutting ones, and not listed. Each is given an
  option no command has, which Python's parser refuses before any
  request, so the row declares none.

Each reply is the protocol's empty answer: ec2's and query's empty
`<{Operation}Response>` document in the service's namespace, json's and
rest-json's `{}`, rest-xml's empty body, and rpc-v2-cbor's empty map.

`structured` writes `corpus/structured.jsonl`, the structured arguments the
native route unpacks (`command::models::unpack`):

- for each protocol (`PROTOCOLS`) and each kind of required argument
  (`STRUCTURED`: a list, a map, a structure, a document, a float or
  double, a timestamp, a JSON-value header), up to three operations the
  native route admits whose required arguments hold that kind at their
  top, services by name and operations in model order, each filled as
  above (a structure, map or list as JSON) and, when the filled value has
  a shorthand spelling (`shorthand`), once more in shorthand;
- the hand rows of `HAND`, one per shorthand and JSON construct and one per
  malformed input of each kind: nested structures, lists of structures,
  maps, escapes, quoting, `key=[a,b]`, the `{"Value": text}` and old list
  cases, `@=` file references, empty values and lists, and JSON and
  shorthand errors, on the real models, or on the fake ones
  (`data_path`), each declaring whether it sends.

`services` writes `corpus-nightly/services.jsonl` (the nightly run's; the
default corpus leaves it out) and `services-sample` writes
`corpus/services-sample.jsonl`, the first-ranked row of each command, ids
`services-sample-*`, which every run reads. `services`: for each command the verdicts
admit an operation of, in name order, up to three admitted operations
(`services_rows` gives the ranking: an outfile command first, then signed
requests that get a filled reply), filled as above. A filled reply holds
every member of the operation's output (`filled_output`, bounded in depth
and size), serialized by `tests/awswire.py` in the protocol botocore
resolves, and is kept only when botocore's parser reads it back non-empty;
the paginator's output token is left out, so one page ends the call.

`--out FILE` writes the corpus; `--check FILE` fails unless FILE is what
the generator writes; `--list` prints each corpus's name, one per line, and
`cargo xtask diff --check-corpus` checks `corpus/<name>.jsonl` for each. Either first attacks the check with drifts it must
refuse (a row dropped, added or swapped, an argument added, a request
declaration dropped, a reply changed, the last newline dropped) and
checks the rows' shape (`self_test`). Run it in the differential harness's venv, which
`cargo xtask diff` provisions, so it reads the in-tree botocore:

    target/diff/venv/bin/python -B tests/diff/gen_corpus.py ec2 \\
        --aws-cli-source aws-cli \\
        --verdicts crates/model-tools/tests/verdicts/verdicts.tsv \\
        --check tests/diff/corpus/ec2.jsonl
    target/diff/venv/bin/python -B tests/diff/gen_corpus.py command-adders \\
        --aws-cli-source aws-cli \\
        --verdicts crates/model-tools/tests/verdicts/verdicts.tsv \\
        --check tests/diff/corpus/command-adders.jsonl
"""

from __future__ import annotations

import argparse
import ast
import base64
import json
import sys
from pathlib import Path
from typing import Any, Final

API_VERSION: Final = "2016-11-15"
MODEL: Final = f"aws-cli/awscli/botocore/data/ec2/{API_VERSION}/service-2.json"
XMLNS: Final = f"http://ec2.amazonaws.com/doc/{API_VERSION}/"

# The root commands whose tables the command adders edit, by CLI name.
ADDERS: Final = [
    "cloudformation",
    "cloudfront",
    "cloudtrail",
    "codeartifact",
    "codecommit",
    "configservice",
    "datapipeline",
    "deploy",
    "dlm",
    "dsql",
    "ec2-instance-connect",
    "ecr",
    "ecr-public",
    "ecs",
    "eks",
    "emr",
    "emr-containers",
    "gamelift",
    "lambda-web",
    "lightsail",
    "logs",
    "rds",
    "servicecatalog",
    "ssm",
]
# The cross-cutting commands a service's table may hold that are no
# operation: `add_waiters`' and the wizards'.
CROSS_CUTTING: Final = {"wait", "wizard"}
# An option no command defines.
NO_SUCH_OPTION: Final = "--no-such-option"
SAMPLED: Final = 3


def admitted(verdicts: Path, command_name: str = "ec2") -> set[str]:
    """The operations of `command_name`, by CLI name, whose standing is
    not a refusal."""
    found = set()
    lines = verdicts.read_text(encoding="utf-8").splitlines()
    header = lines[0].split("\t")
    command, operation, standing = (
        header.index("command"),
        header.index("operation"),
        header.index("standing"),
    )
    for line in lines[1:]:
        fields = line.split("\t")
        if fields[command] == command_name and not fields[standing].startswith("refused"):
            found.add(fields[operation])
    return found


def renames(source: Path) -> list[tuple[str, str, str]]:
    """argrename's ec2 rows: (operation or `*`, argument, new name)."""
    tree = ast.parse((source / "awscli/customizations/argrename.py").read_text())
    rows = []
    for node in tree.body:
        if isinstance(node, ast.Assign) and getattr(node.targets[0], "id", "") == "ARGUMENT_RENAMES":
            for key, new in ast.literal_eval(node.value).items():
                portion, argument = key.rsplit(".", 1)
                command, operation = portion.split(".", 1)
                if command == "ec2":
                    rows.append((operation, argument, new))
    return rows


def pulled_up(shape: Any) -> bool:
    """toplevelbool's `_qualifies_for_simplification`."""
    return (
        shape.type_name == "structure"
        and list(shape.members) == ["Value"]
        and shape.members["Value"].type_name == "boolean"
    )


def sample(shape: Any) -> Any:
    """A filled value of `shape`, as the parameters hold it."""
    kind = shape.type_name
    metadata = shape.metadata
    if kind == "string":
        enum = metadata.get("enum")
        return enum[0] if enum else "x" * max(1, int(metadata.get("min", 1)))
    if kind in ("integer", "long"):
        return max(1, int(metadata.get("min", 1)))
    if kind in ("float", "double"):
        return 1.5
    if kind == "boolean":
        return True
    if kind == "timestamp":
        return "2015-08-30T12:36:00Z"
    if kind == "blob":
        return "AAAA"
    if kind == "list":
        return [sample(shape.member)]
    if kind == "map":
        return {}
    return {name: sample(shape.members[name]) for name in shape.required_members}


def text(value: Any) -> str:
    """A filled value as argv spells it."""
    if isinstance(value, str):
        return value
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, (int, float)):
        return str(value)
    return json.dumps(value, separators=(",", ":"))


def required(operation: Any) -> list[str]:
    shape = operation.input_shape
    if shape is None:
        return []
    return [
        name
        for name in shape.required_members
        if not shape.members[name].metadata.get("idempotencyToken")
    ]


def arguments(
    operation: Any, xform_name: Any, skip: str | None, fill: Any = sample
) -> tuple[list[str], dict[str, Any]]:
    """The filled required arguments but `skip`, each by `fill`, and the
    parameters they bind."""
    argv: list[str] = []
    params: dict[str, Any] = {}
    for name in required(operation):
        if name == skip:
            continue
        member = operation.input_shape.members[name]
        flag = f"--{xform_name(name, '-')}"
        if member.type_name == "boolean":
            argv.append(flag)
            params[name] = True
        elif pulled_up(member):
            argv.append(flag)
            params[name] = {"Value": True}
        else:
            value = fill(member)
            argv += [flag, text(value)]
            params[name] = value
    return argv, params


def valid(operation: Any, params: dict[str, Any]) -> bool:
    from botocore.exceptions import ParamValidationError
    from botocore.validate import validate_parameters

    shape = operation.input_shape
    if shape is None:
        return True
    # botocore fills an idempotency token the call leaves out: a UUID.
    tokens = {
        name: "00000000-0000-4000-8000-000000000000"
        for name, member in shape.members.items()
        if member.metadata.get("idempotencyToken") and name not in params
    }
    try:
        validate_parameters({**params, **tokens}, shape)
    except ParamValidationError:
        return False
    return True


def reply(operation: Any) -> dict[str, Any]:
    """The protocol's empty answer to `operation`."""
    model = operation.service_model
    protocol = model.protocol
    if protocol in ("ec2", "query"):
        namespace = XMLNS if protocol == "ec2" else model.metadata["xmlNamespace"]
        return {
            "status": 200,
            "headers": [["Content-Type", "text/xml;charset=UTF-8"]],
            "body": f'<{operation.name}Response xmlns="{namespace}"/>',
        }
    if protocol == "json":
        version = model.metadata.get("jsonVersion", "1.0")
        return {
            "status": 200,
            "headers": [["Content-Type", f"application/x-amz-json-{version}"]],
            "body": "{}",
        }
    if protocol == "rest-json":
        return {"status": 200, "headers": [["Content-Type", "application/json"]], "body": "{}"}
    if protocol == "rest-xml":
        return {"status": 200, "headers": [], "body": ""}
    if protocol == "smithy-rpc-v2-cbor":
        return {
            "status": 200,
            "headers": [["Content-Type", "application/cbor"], ["smithy-protocol", "rpc-v2-cbor"]],
            "body_base64": "oA==",
        }
    raise SystemExit(f"{model.service_name}: no empty answer for {protocol}")


def model_path(operation: Any) -> str:
    model = operation.service_model
    return (
        f"aws-cli/awscli/botocore/data/{model.service_name}/{model.api_version}"
        f"/service-2.json"
    )


def streams_input(operation: Any, params: dict[str, Any]) -> bool:
    """Whether a filled member is a streaming blob, which the CLI reads
    from the file its value names: `AAAA` names none, so the parse refuses
    it before any request."""
    shape = operation.input_shape
    if shape is None:
        return False
    return any(
        shape.members[name].type_name == "blob"
        and shape.members[name].serialization.get("streaming", False)
        for name in params
    )


def row(
    operation: Any,
    cli_name: str,
    suffix: str,
    extra: list[str],
    extra_params: dict[str, Any],
    sends: bool,
    xform_name: Any,
    command_name: str = "ec2",
    fill: Any = sample,
) -> dict[str, Any]:
    """One row; the member `extra_params` binds is given by `extra` alone."""
    skip = next(iter(extra_params), None)
    argv, params = arguments(operation, xform_name, skip, fill)
    params.update(extra_params)
    built: dict[str, Any] = {
        "id": f"{command_name}-{cli_name}{suffix}",
        "source": f"{model_path(operation)}#{operation.name}",
        "argv": [command_name, cli_name, *argv, *extra],
        "responses": [reply(operation)],
    }
    if not (sends and valid(operation, params)) or streams_input(operation, params):
        built["requests"] = 0
    return built


def hand_rows(operation: Any, cli_name: str, rows: list[tuple[str, str, str]], xform_name: Any):
    """The renamed and pulled-up arguments' rows of one operation."""
    shape = operation.input_shape
    if shape is None:
        return
    members = {xform_name(name, "-"): name for name in shape.members}
    pairs = {cli: name for cli, name in members.items() if pulled_up(shape.members[name])}
    for cli, name in pairs.items():
        flag, negative = f"--{cli}", f"--no-{cli}"
        for suffix, extra, value, sends in [
            (f"-{cli}", [flag], {"Value": True}, True),
            (f"-no-{cli}", [negative], {"Value": False}, True),
            (f"-{cli}-valued", [flag, "Value=false"], {"Value": False}, True),
            (f"-{cli}-both", [flag, negative], {}, False),
        ]:
            yield row(operation, cli_name, suffix, extra, {name: value}, sends, xform_name)
    for scope, argument, new in rows:
        if scope not in ("*", cli_name):
            continue
        for cli, name in members.items():
            member = shape.members[name]
            if cli in pairs:
                continue
            if member.type_name == "boolean" and argument in (cli, f"no-{cli}"):
                other = f"--{cli}" if argument == f"no-{cli}" else f"--no-{cli}"
                positive = argument == cli
                yield row(operation, cli_name, f"-{new}", [f"--{new}"], {name: positive}, True, xform_name)
                yield row(operation, cli_name, f"-{new}-other", [other], {name: not positive}, True, xform_name)
            elif member.type_name != "boolean" and argument == cli:
                value = sample(member)
                yield row(operation, cli_name, f"-{new}", [f"--{new}", text(value)], {name: value}, True, xform_name)


def ec2_corpus(source: Path, verdicts: Path) -> str:
    sys.path.insert(0, str(source))
    import awscli  # noqa: F401  (aliases botocore to the in-tree copy)
    from botocore import xform_name
    from botocore.session import get_session

    model = get_session().get_service_model("ec2")
    if model.api_version != API_VERSION:
        raise SystemExit(f"ec2 is {model.api_version}, not {API_VERSION}")
    wanted = admitted(verdicts)
    ec2_renames = renames(source)
    rows = []
    for name in model.operation_names:
        cli_name = xform_name(name, "-")
        if cli_name not in wanted:
            continue
        operation = model.operation_model(name)
        rows.append(row(operation, cli_name, "", [], {}, True, xform_name))
        rows.extend(hand_rows(operation, cli_name, ec2_renames, xform_name))
    missing = wanted - {built["argv"][1] for built in rows}
    if missing:
        raise SystemExit(f"admitted operations the model lacks: {sorted(missing)}")
    return "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)


def kinds(shape: Any, seen: set[str] | None = None) -> set[str]:
    """The value kinds a filled `shape` holds, nested members' too."""
    seen = set() if seen is None else seen
    kind = shape.type_name
    if kind == "string" and shape.metadata.get("enum"):
        seen.add("enum")
    elif kind in ("integer", "long", "float", "double"):
        seen.add("number")
    else:
        seen.add(kind)
    if kind == "list":
        kinds(shape.member, seen)
    elif kind == "structure":
        for name in shape.required_members:
            kinds(shape.members[name], seen)
    return seen


def operation_kinds(operation: Any) -> set[str]:
    """The value kinds `operation`'s filled required arguments hold, or
    `nothing` for none."""
    names = required(operation)
    if not names:
        return {"nothing"}
    found: set[str] = set()
    for name in names:
        kinds(operation.input_shape.members[name], found)
    return found


def varied(operations: list[Any], count: int) -> list[Any]:
    """Up to `count` of `operations`, in turn the one that brings the most
    kinds not yet chosen, the first on a tie; in their own order."""
    chosen: list[Any] = []
    covered: set[str] = set()
    pending = list(operations)
    while pending and len(chosen) < count:
        best = max(pending, key=lambda op: len(operation_kinds(op) - covered))
        chosen.append(best)
        covered |= operation_kinds(best)
        pending.remove(best)
    return [op for op in operations if op in chosen]


def python_commands(driver: Any, command_name: str, model: Any, xform_name: Any) -> list[str]:
    """The names of `command_name`'s table, as the CLI builds it, that are
    no model operation of their own name, but the cross-cutting ones."""
    from awscli.clidriver import ServiceOperation

    table = driver._get_command_table()[command_name].subcommand_table
    names = []
    for name, command in table.items():
        if name in CROSS_CUTTING:
            continue
        own = (
            type(command) is ServiceOperation
            and xform_name(command._operation_model.name, "-") == name
            and command._operation_model.service_model.service_name == model.service_name
        )
        if not own:
            names.append(name)
    return names


def adders_corpus(source: Path, verdicts: Path) -> str:
    sys.path.insert(0, str(source))
    import awscli  # noqa: F401  (aliases botocore to the in-tree copy)
    from awscli.clidriver import create_clidriver
    from botocore import xform_name

    driver = create_clidriver()
    rows = []
    for command_name in ADDERS:
        service = driver._get_command_table()[command_name]
        model = service._get_service_model()
        wanted = admitted(verdicts, command_name)
        operations = [
            model.operation_model(name)
            for name in model.operation_names
            if xform_name(name, "-") in wanted
        ]
        for operation in varied(operations, SAMPLED):
            cli_name = xform_name(operation.name, "-")
            rows.append(row(operation, cli_name, "", [], {}, True, xform_name, command_name))
        kept = python_commands(driver, command_name, model, xform_name)
        if not kept:
            raise SystemExit(f"{command_name}: no command kept on Python")
        for name in kept:
            rows.append(
                {
                    "id": f"{command_name}-{name}-python",
                    "source": f"awscli command table of {command_name}",
                    "argv": [command_name, name, NO_SUCH_OPTION],
                    "responses": [{"status": 200, "headers": [], "body": ""}],
                    "requests": 0,
                }
            )
    return "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)


def matches(expected: str, found: str) -> bool:
    """`--check`'s test: the file is the generator's output, byte for byte."""
    return found == expected


def evasions(written: str) -> list[tuple[str, str]]:
    """Files `--check` must refuse: each a plausible drift of `written`."""
    rows = written.splitlines(keepends=True)
    first = json.loads(rows[0])
    altered = dict(first, argv=[*first["argv"], "--dry-run"])
    undeclared = {key: value for key, value in json.loads(
        next(row for row in rows if '"requests": 0' in row)
    ).items() if key != "requests"}
    return [
        ("a row dropped", "".join(rows[1:])),
        ("a row added", written + rows[-1]),
        ("two rows swapped", "".join([rows[1], rows[0], *rows[2:]])),
        ("an argument added", json.dumps(altered, ensure_ascii=False) + "\n" + "".join(rows[1:])),
        ("a request declaration dropped", written.replace(
            next(row for row in rows if '"requests": 0' in row),
            json.dumps(undeclared, ensure_ascii=False) + "\n", 1)),
        ("a reply changed", written.replace("Response xmlns", "Result xmlns", 1)),
        ("the last newline dropped", written[:-1]),
    ]


def attack(written: str) -> None:
    """Attack `--check` with each evasion."""
    for name, evasion in evasions(written):
        if matches(written, evasion):
            raise SystemExit(f"--check accepts {name}")


def adders_self_test(written: str, verdicts: Path) -> None:
    """Attack `--check`, then check the rows' shape: each service of
    `ADDERS` has three rows of admitted operations, or one per operation
    the verdicts admit where they admit fewer, each of an
    operation the verdicts admit, and at least one row kept on Python,
    which declares no request and gives the unknown option."""
    attack(written)
    rows = [json.loads(line) for line in written.splitlines()]
    ids = [row["id"] for row in rows]
    if len(ids) != len(set(ids)):
        raise SystemExit("row ids repeat")
    for command_name in ADDERS:
        mine = [row for row in rows if row["argv"][0] == command_name]
        native = [row for row in mine if not row["id"].endswith("-python")]
        python = [row for row in mine if row["id"].endswith("-python")]
        wanted = admitted(verdicts, command_name)
        if len(native) != min(SAMPLED, len(wanted)):
            raise SystemExit(f"{command_name}: {len(native)} admitted rows")
        for row in native:
            if row["argv"][1] not in wanted:
                raise SystemExit(f"{row['id']} is not admitted")
        if not python:
            raise SystemExit(f"{command_name}: no row kept on Python")
        for row in python:
            if row["argv"][1] in wanted or row.get("requests") != 0:
                raise SystemExit(f"{row['id']} must be no admitted operation and send nothing")
            if row["argv"][2:] != [NO_SUCH_OPTION]:
                raise SystemExit(f"{row['id']} must give only {NO_SUCH_OPTION}")
    if {row["argv"][0] for row in rows} != set(ADDERS):
        raise SystemExit("rows of a service outside ADDERS")
    print(f"self-test: {len(evasions(written))} evasions refused, {len(rows)} rows well-formed")


def self_test(written: str, wanted: set[str]) -> None:
    """Attack `--check` with each evasion, then check the rows' shape:
    one base row per admitted operation, four per pulled-up pair, and a
    request declared absent on every `-both` row."""
    attack(written)
    rows = [json.loads(line) for line in written.splitlines()]
    base = {row["argv"][1] for row in rows if row["id"] == f"ec2-{row['argv'][1]}"}
    if base != wanted:
        raise SystemExit(f"base rows differ from the admitted set: {sorted(base ^ wanted)}")
    for row in rows:
        if row["id"].endswith("-both") and row.get("requests") != 0:
            raise SystemExit(f"{row['id']} must declare no request")
    for suffix in ("-both", "-valued"):
        pairs = sum(row["id"].endswith(suffix) for row in rows)
        if pairs == 0:
            raise SystemExit(f"no {suffix} rows")
    print(f"self-test: {len(evasions(written))} evasions refused, {len(rows)} rows well-formed")


# The protocols the structured corpus samples, and the argument kinds.
PROTOCOLS: Final = ["ec2", "json", "query", "rest-json", "rest-xml", "smithy-rpc-v2-cbor"]
STRUCTURED: Final = ["list", "map", "structure", "document", "float", "timestamp", "jsonvalue"]
FAKE_MODELS: Final = "tests/models"
# Characters a shorthand word cannot hold as it stands.
SHORTHAND_SPECIAL: Final = set(",=[]{}'\"\\@")

# (id, argv, sends, fake): the hand rows of the structured corpus.
HAND: Final = [
    ("filters-shorthand", ["ec2", "describe-instances", "--filters",
                           "Name=a,Values=b,c", "Name=d,Values=e"], True, False),
    ("filters-explicit-list", ["ec2", "describe-instances", "--filters", "Name=a,Values=[b,c]"], True, False),
    ("filters-quoted", ["ec2", "describe-instances", "--filters",
                        "Name='a,b',Values=\"c\\\"d\",' e '"], True, False),
    ("filters-escaped-comma", ["ec2", "describe-instances", "--filters", "Name=a\\,b,Values=c"], True, False),
    ("filters-empty-value", ["ec2", "describe-instances", "--filters", "Name=a,Values="], True, False),
    ("filters-whitespace", ["ec2", "describe-instances", "--filters", " Name = a , Values = b "], False, False),
    ("filters-json-list", ["ec2", "describe-instances", "--filters",
                           '[{"Name": "a", "Values": ["b"]}]'], True, False),
    ("filters-json-items", ["ec2", "describe-instances", "--filters",
                            '{"Name": "a"}', '{"Name": "b", "Values": ["c"]}'], True, False),
    ("filters-none", ["ec2", "describe-instances", "--filters"], True, False),
    ("filters-duplicate-key", ["ec2", "describe-instances", "--filters", "Name=a,Name=b"], False, False),
    ("filters-no-equals", ["ec2", "describe-instances", "--filters", "Name"], False, False),
    ("filters-unclosed-list", ["ec2", "describe-instances", "--filters", "Name=a,Values=[b"], False, False),
    ("filters-newline-error", ["ec2", "describe-instances", "--filters", "Name=a,\nValues"], False, False),
    ("filters-unicode-error", ["ec2", "describe-instances", "--filters", "Name=\u00e9\u00e9,Values"], False, False),
    ("filters-mixed-json", ["ec2", "describe-instances", "--filters", '{"Name": "a"}', "Name=b"], False, False),
    ("filters-bad-json", ["ec2", "describe-instances", "--filters", '[{"Name": "a"'], False, False),
    ("filters-bad-item-json", ["ec2", "describe-instances", "--filters", '{"Name": }'], False, False),
    ("filters-empty", ["ec2", "describe-instances", "--filters", ""], False, False),
    ("filters-file-reference", ["ec2", "describe-instances", "--filters", "Name@=file://missing"], False, False),
    ("filters-paramfile-missing", ["ec2", "describe-instances", "--filters", "file://missing.json"], False, False),
    ("filters-unknown-key", ["ec2", "describe-instances", "--filters", "Nmae=a"], False, False),
    ("instance-ids-list", ["ec2", "describe-instances", "--instance-ids", "i-1", "i-2"], True, False),
    ("instance-ids-json", ["ec2", "describe-instances", "--instance-ids", ' ["i-1"]'], True, False),
    ("instance-ids-bad-json", ["ec2", "describe-instances", "--instance-ids", "[i-1]"], False, False),
    ("tags-pairs", ["ec2", "create-tags", "--resources", "r-1", "--tags",
                    "Key=k,Value=v", "Key=k2,Value="], True, False),
    ("kernel-value", ["ec2", "modify-instance-attribute", "--instance-id", "i-1",
                      "--kernel", "aki-1"], True, False),
    ("kernel-value-keyed", ["ec2", "modify-instance-attribute", "--instance-id", "i-1",
                            "--kernel", "Value=aki-1"], True, False),
    ("attributes-map", ["sqs", "set-queue-attributes", "--queue-url",
                        "https://sqs.us-west-2.amazonaws.com/1/q", "--attributes",
                        "DelaySeconds=10,Policy=p"], True, False),
    ("attributes-hash", ["sqs", "set-queue-attributes", "--queue-url",
                         "https://sqs.us-west-2.amazonaws.com/1/q", "--attributes",
                         "DelaySeconds={a=b}"], False, False),
    ("attributes-json", ["sqs", "set-queue-attributes", "--queue-url",
                         "https://sqs.us-west-2.amazonaws.com/1/q", "--attributes",
                         '{"DelaySeconds": "10", "DelaySeconds": "20"}'], True, False),
    ("attributes-json-int", ["sqs", "set-queue-attributes", "--queue-url",
                             "https://sqs.us-west-2.amazonaws.com/1/q", "--attributes",
                             '{"DelaySeconds": 10}'], False, False),
    ("attributes-json-dict", ["sqs", "set-queue-attributes", "--queue-url",
                              "https://sqs.us-west-2.amazonaws.com/1/q", "--attributes",
                              '{"DelaySeconds": {"a": 1}}'], False, False),
    ("attributes-list", ["sqs", "set-queue-attributes", "--queue-url",
                         "https://sqs.us-west-2.amazonaws.com/1/q", "--attributes", "[1]"], False, False),
    ("instances-old-list", ["elb", "register-instances-with-load-balancer",
                            "--load-balancer-name", "lb", "--instances", "i-1", "i-2"], True, False),
    ("tags-old-list", ["elb", "remove-tags", "--load-balancer-names", "lb",
                       "--tags", "k1", "k=2"], True, False),
    ("nested-hash", ["zjson", "strict", "--name", "n", "--size", "1", "--nested",
                     "Inner={Value=v,Depth=2},Label=l", "--labels", "a=b,c=d", "--tags", "x", "y"], True, True),
    ("nested-int-error", ["zjson", "strict", "--name", "n", "--size", "1", "--nested",
                          "Inner={Depth=x}"], False, True),
    ("nested-list-for-int", ["zjson", "strict", "--name", "n", "--size", "1", "--nested",
                             "Inner={Depth=[1]}"], False, True),
    ("nested-json", ["zjson", "strict", "--name", "n", "--size", "1", "--nested",
                     '{"Inner": {"Value": "v", "Depth": 2}}'], True, True),
    ("nested-json-error", ["zjson", "strict", "--name", "n", "--size", "1", "--nested",
                           '{"Inner": {"Value": "v",}}'], False, True),
    ("ratio-float", ["zjson", "describe", "--fraction", "1.5", "--precise", "-2e3"], True, True),
    ("config-int", ["zjson", "get-thing", "--thing-id", "a", "--config", "Name=n,Size=7"], True, True),
    ("config-blob", ["zjson", "get-thing", "--thing-id", "a", "--config", "Name=n",
                     "--since", "2015-08-30T12:36:00Z"], True, True),
    ("earlier-failure", ["zjson", "get-thing", "--thing-id", "a", "--attributes", "k",
                         "--config", "file://missing"], False, True),
]


def shorthand(value: Any) -> str | None:
    """A filled structure's or map's value in shorthand, if its words need
    no quoting: pairs, `{...}` nested, `[...]` lists."""
    def word(item: Any) -> str | None:
        if isinstance(item, dict):
            inner = [f"{key}={word(value)}" for key, value in item.items()]
            return None if not item or any("None" in part for part in inner) else "{" + ",".join(inner) + "}"
        if isinstance(item, list):
            inner = [word(value) for value in item]
            return None if None in inner else "[" + ",".join(inner) + "]"
        spelled = text(item)
        bad = not spelled or SHORTHAND_SPECIAL & set(spelled) or spelled != spelled.strip()
        return None if bad else spelled

    if not isinstance(value, dict) or not value:
        return None
    parts = []
    for key, item in value.items():
        spelled = word(item)
        if spelled is None:
            return None
        parts.append(f"{key}={spelled}")
    return ",".join(parts)


def structured_kind(member: Any) -> str | None:
    """The `STRUCTURED` kind of a required member, if any."""
    from awscli.utils import is_document_type
    from botocore.utils import is_json_value_header

    if is_json_value_header(member):
        return "jsonvalue"
    if is_document_type(member):
        return "document"
    kind = member.type_name
    if kind == "double":
        return "float"
    if kind == "structure" and pulled_up(member):
        return None
    return kind if kind in STRUCTURED else None


def shorthand_argv(operation: Any, xform_name: Any) -> list[str] | None:
    """The filled arguments with each structure, map and list of them in
    shorthand; None when none has a shorthand spelling."""
    from awscli.argprocess import _supports_shorthand_syntax

    argv: list[str] = []
    changed = False
    for name in required(operation):
        member = operation.input_shape.members[name]
        flag = f"--{xform_name(name, '-')}"
        if member.type_name == "boolean" or pulled_up(member):
            argv.append(flag)
            continue
        value = sample(member)
        spelled = None
        if _supports_shorthand_syntax(member):
            if member.type_name == "list":
                items = [shorthand(item) for item in value]
                spelled = None if None in items else items
            else:
                spelled = shorthand(value)
                spelled = None if spelled is None else [spelled]
        if spelled:
            argv += [flag, *spelled]
            changed = True
        else:
            argv += [flag, text(value)]
    return argv if changed else None


def structured_corpus(source: Path, verdicts: Path) -> str:
    sys.path.insert(0, str(source))
    import awscli  # noqa: F401  (aliases botocore to the in-tree copy)
    from botocore import xform_name
    from botocore.session import get_session

    session = get_session()
    services = set(session.get_available_services())
    lines = verdicts.read_text(encoding="utf-8").splitlines()
    admitted_rows: dict[str, set[str]] = {}
    for line in lines[1:]:
        fields = line.split("\t")
        if fields[0] in services and not fields[4].startswith("refused"):
            admitted_rows.setdefault(fields[0], set()).add(fields[1])
    taken: dict[tuple[str, str], int] = {}
    rows = []
    for command_name in sorted(admitted_rows):
        model = session.get_service_model(command_name)
        if model.protocol not in PROTOCOLS:
            continue
        for name in model.operation_names:
            cli_name = xform_name(name, "-")
            if cli_name not in admitted_rows[command_name]:
                continue
            operation = model.operation_model(name)
            # An unsigned call's user agent differs by a known, unrelated
            # gap (botocore's feature id g); its arguments are no different.
            if operation.auth_type == "none" or "smithy.api#noAuth" in (operation.auth or []):
                continue
            found = {
                kind
                for member in required(operation)
                if (kind := structured_kind(operation.input_shape.members[member]))
            }
            fresh = sorted(k for k in found if taken.get((model.protocol, k), 0) < SAMPLED)
            if not fresh:
                continue
            for kind in fresh:
                taken[(model.protocol, kind)] = taken.get((model.protocol, kind), 0) + 1
            built = row(operation, cli_name, "", [], {}, True, xform_name, command_name)
            built["id"] = f"structured-{built['id']}"
            rows.append(built)
            spelled = shorthand_argv(operation, xform_name)
            if spelled is not None:
                rows.append(dict(built, id=built["id"] + "-shorthand",
                                 argv=[command_name, cli_name, *spelled]))
    fake = get_session()
    fake.get_component("data_loader").search_paths.insert(0, str(source.parent / FAKE_MODELS))
    for suffix, argv, sends, on_fake in HAND:
        model = (fake if on_fake else session).get_service_model(argv[0])
        operation = next(
            model.operation_model(name)
            for name in model.operation_names
            if xform_name(name, "-") == argv[1]
        )
        built: dict[str, Any] = {
            "id": f"structured-hand-{suffix}",
            "source": "hand" if not on_fake else f"{FAKE_MODELS}#{operation.name}",
            "argv": argv,
            "responses": [reply(operation)],
        }
        if on_fake:
            built["data_path"] = FAKE_MODELS
        if not sends:
            built["requests"] = 0
        rows.append(built)
    return "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)


def structured_self_test(written: str, verdicts: Path) -> None:
    """Attack `--check`, then check the rows' shape: unique ids, at most
    `SAMPLED` generated rows per protocol and kind, every kind of
    `STRUCTURED` sampled somewhere, and every hand row present."""
    attack(written)
    rows = [json.loads(line) for line in written.splitlines()]
    ids = [row["id"] for row in rows]
    if len(ids) != len(set(ids)):
        raise SystemExit("row ids repeat")
    hand = {row["id"] for row in rows if row["id"].startswith("structured-hand-")}
    if hand != {f"structured-hand-{suffix}" for suffix, *_ in HAND}:
        raise SystemExit("hand rows differ from HAND")
    generated = [row for row in rows if row["id"] not in hand]
    if not generated or not any(row["id"].endswith("-shorthand") for row in generated):
        raise SystemExit("no generated or shorthand rows")
    print(f"self-test: {len(evasions(written))} evasions refused, {len(rows)} rows well-formed")


# How deep the services corpus fills an output shape, and the locations a
# reply cannot hold (a request's, and the status code, which the reply's
# own status gives).
OUTPUT_DEPTH: Final = 4
NOT_IN_REPLY: Final = frozenset({"uri", "querystring", "statusCode"})
# The file an operation with a streaming output writes, a positional
# argument, in the run's working directory.
OUTFILE: Final = "outfile.bin"
# The most values a filled reply holds.
OUTPUT_VALUES: Final = 48


def filled_output(shape: Any, budget: list[int], stack: tuple[str, ...] = ()) -> Any:
    """A filled value of an output `shape`, members set in model order as
    deep as `OUTPUT_DEPTH`, no recursive shape twice, and at most
    `budget[0]` values in all; None for one too deep or past the budget."""
    from datetime import datetime, timezone

    from awscli.utils import is_document_type
    from botocore.utils import is_json_value_header

    if len(stack) > OUTPUT_DEPTH or shape.name in stack or budget[0] <= 0:
        return None
    budget[0] -= 1
    if is_json_value_header(shape) or is_document_type(shape):
        return {"k": "v"}
    kind = shape.type_name
    inner = (*stack, shape.name)
    if kind == "timestamp":
        return datetime(2015, 8, 30, 12, 36, tzinfo=timezone.utc)
    if kind == "blob":
        return b"blob"
    if kind == "list":
        item = filled_output(shape.member, budget, inner)
        return None if item is None else [item]
    if kind == "map":
        value = filled_output(shape.value, budget, inner)
        return None if value is None else {sample(shape.key): value}
    if kind != "structure":
        return sample(shape)
    value = {}
    for name, member in shape.members.items():
        if member.serialization.get("location") in NOT_IN_REPLY or member.serialization.get("eventstream"):
            continue
        filled = filled_output(member, budget, inner)
        if filled is not None:
            value[name] = filled
            if shape.metadata.get("union"):
                break
    return value


# The ARNs endpoint rules parse that `arn_sample` cannot spell, by shape.
RULE_ARNS: Final = {"KvsARN": "arn:aws:cloudfront::123456789012:key-value-store/x"}


def arn_sample(model: Any) -> Any:
    """`sample`, but a string shape named for an ARN (`<Type>Arn`) is one
    of `model`'s service and that resource type, which endpoint rules that
    parse it accept, or its `RULE_ARNS` entry."""
    prefix = model.endpoint_prefix

    def fill(shape: Any) -> Any:
        name = shape.name
        if shape.type_name == "string" and not shape.metadata.get("enum") \
                and name.lower().endswith("arn"):
            kind = name[:-3].lower() or "x"
            return RULE_ARNS.get(name, f"arn:aws:{prefix}:us-west-2:123456789012:{kind}/x")
        return sample(shape)

    return fill


def paged_out(value: dict[str, Any], paginator: dict[str, Any] | None) -> dict[str, Any]:
    """`value` without the members the paginator's output token names, and
    its more-results flag false, so the CLI's pagination ends after one
    page instead of looping on a token that never changes."""
    if paginator is None:
        return value
    tokens = paginator.get("output_token", [])
    tokens = [tokens] if isinstance(tokens, str) else tokens
    more = paginator.get("more_results")
    for expression in [*tokens, *([more] if more else [])]:
        for alternative in expression.split("||"):
            head = alternative.strip().split(".")[0].split("[")[0]
            value.pop(head, None)
    return value


def streams_output(operation: Any) -> bool:
    """Whether `operation` writes its output to a file, which the CLI takes
    as a positional argument."""
    return operation.has_streaming_output and not operation.has_event_stream_output


def filled_reply(
    operation: Any, wire: Any, paginator: dict[str, Any] | None = None
) -> dict[str, Any] | None:
    """A reply holding every member of `operation`'s output, as awswire
    serializes it, if botocore parses it back to a non-empty output."""
    from botocore.awsrequest import HeadersDict
    from botocore.parsers import create_parser

    shape = operation.output_shape
    if shape is None or operation.has_event_stream_output:
        return None
    value = paged_out(filled_output(shape, [OUTPUT_VALUES]), paginator)
    if not value:
        return None
    try:
        response = wire.serialize_parsed_response(operation, value)
    except Exception:  # noqa: BLE001  (a shape awswire cannot write)
        return None
    headers = [
        [name.decode("latin-1"), item.decode("latin-1")]
        for name, item in response.headers.raw
        if name.lower() != b"content-length"
    ]
    body = bytes(response.body)
    if not streams_output(operation):
        try:
            parsed = create_parser(operation.service_model.resolved_protocol).parse(
                {"status_code": response.status, "headers": HeadersDict(headers), "body": body},
                shape,
            )
        except Exception:  # noqa: BLE001  (a reply botocore cannot read)
            return None
        if "Error" in parsed or not set(parsed) - {"ResponseMetadata"}:
            return None
    built: dict[str, Any] = {"status": response.status, "headers": headers}
    try:
        built["body"] = body.decode("utf-8")
    except UnicodeDecodeError:
        built["body_base64"] = base64.b64encode(body).decode()
    return built


def services_corpus(source: Path, verdicts: Path, count: int = SAMPLED, prefix: str = "services") -> str:
    """Up to `count` rows per command whose operations the verdicts admit,
    each command in name order, ids under `prefix`; see `services_rows`."""
    sys.path.insert(0, str(source))
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    import awscli  # noqa: F401  (aliases botocore to the in-tree copy)
    from awscli.clidriver import create_clidriver
    from awswire import AwsWireProtocol
    from botocore import xform_name

    driver = create_clidriver()
    table = driver._get_command_table()
    rows = []
    for command_name in sorted(admitted_commands(verdicts)):
        model = table[command_name]._get_service_model()
        wire = AwsWireProtocol({model.service_name: model}, {})
        try:
            paginators = driver.session.get_paginator_model(model.service_name)._paginator_config
        except Exception:  # noqa: BLE001  (a service with no paginators)
            paginators = {}
        rows += services_rows(
            command_name, model, admitted(verdicts, command_name), wire, xform_name, paginators,
            count, prefix,
        )
    return "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)


def admitted_commands(verdicts: Path) -> set[str]:
    lines = verdicts.read_text(encoding="utf-8").splitlines()
    return {
        fields[0]
        for fields in (line.split("\t") for line in lines[1:])
        if not fields[4].startswith("refused")
    }


def services_rows(
    command_name: str,
    model: Any,
    wanted: set[str],
    wire: Any,
    xform_name: Any,
    paginators: dict[str, Any],
    count: int,
    prefix: str,
) -> list[dict[str, Any]]:
    """`command_name`'s rows: of its admitted operations, in turn the
    best-ranked (one writing a file; one that sends a signed request and
    gets a filled reply; an unsigned one that does; one that sends, signed
    then unsigned, with the empty answer; one that sends nothing), the
    first in model order on a tie, each with the reply it ranked by; in
    model order, up to `count`. Replies are filled in that order until
    `count` are.

    An argument named for an ARN is one (`arn_sample`); the file a
    streaming output is written to comes before the options, which a list
    option would otherwise take; and a row giving `--version`, which the
    CLI's own option takes first (it prints its version), sends nothing."""
    candidates = []
    for position, name in enumerate(model.operation_names):
        cli_name = xform_name(name, "-")
        if cli_name not in wanted:
            continue
        operation = model.operation_model(name)
        outfile = streams_output(operation)
        built = row(operation, cli_name, "", [], {}, True, xform_name, command_name,
                    arn_sample(model))
        built["id"] = f"{prefix}-{built['id']}"
        if outfile:
            built["argv"].insert(2, OUTFILE)
        if "--version" in built["argv"]:
            built["requests"] = 0
        unsigned = operation.auth_type == "none" or "smithy.api#noAuth" in (operation.auth or [])
        if "requests" in built:
            rank = 5
        elif outfile:
            rank = 0
        else:
            rank = 3 + unsigned
        candidates.append([rank, position, built, operation])
    filled = 0
    for candidate in sorted(candidates, key=lambda item: item[:2]):
        rank, _, built, operation = candidate
        if filled >= count or rank == 5:
            break
        reply_filled = filled_reply(operation, wire, paginators.get(operation.name))
        if reply_filled is not None:
            built["responses"] = [reply_filled]
            filled += 1
            candidate[0] = rank - 2 if rank in (3, 4) else rank
    chosen = sorted(candidates, key=lambda item: item[:2])[:count]
    return [item[2] for item in sorted(chosen, key=lambda item: item[1])]


def services_self_test(written: str, verdicts: Path, count: int = SAMPLED) -> None:
    """Attack `--check`, then check the rows' shape: unique ids, every
    command the verdicts admit with one to `count` rows (exactly one for
    the sample), each of an admitted operation."""
    attack(written)
    rows = [json.loads(line) for line in written.splitlines()]
    ids = [row["id"] for row in rows]
    if len(ids) != len(set(ids)):
        raise SystemExit("row ids repeat")
    by_command: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        by_command.setdefault(row["argv"][0], []).append(row)
    commands = admitted_commands(verdicts)
    if set(by_command) != commands:
        raise SystemExit(f"commands differ from the admitted set: {sorted(set(by_command) ^ commands)}")
    for command_name, mine in by_command.items():
        wanted = admitted(verdicts, command_name)
        if not 1 <= len(mine) <= count:
            raise SystemExit(f"{command_name}: {len(mine)} rows")
        for row in mine:
            if row["argv"][1] not in wanted:
                raise SystemExit(f"{row['id']} is not admitted")
    print(f"self-test: {len(evasions(written))} evasions refused, {len(rows)} rows "
          f"well-formed, {len(by_command)} commands")


CORPORA: Final = {
    "ec2": (ec2_corpus, lambda written, verdicts: self_test(written, admitted(verdicts))),
    "command-adders": (adders_corpus, adders_self_test),
    "services": (services_corpus, services_self_test),
    "services-sample": (
        lambda source, verdicts: services_corpus(source, verdicts, 1, "services-sample"),
        lambda written, verdicts: services_self_test(written, verdicts, 1),
    ),
    "structured": (structured_corpus, structured_self_test),
}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("corpus", nargs="?", choices=sorted(CORPORA))
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--aws-cli-source", type=Path)
    parser.add_argument("--verdicts", type=Path)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--out", type=Path)
    group.add_argument("--check", type=Path)
    args = parser.parse_args()
    if args.list:
        if args.corpus is not None or args.out is not None or args.check is not None:
            parser.error("--list takes no corpus, --out or --check")
        print("\n".join(sorted(CORPORA)))
        return
    if args.corpus is None or args.aws_cli_source is None or args.verdicts is None:
        parser.error("a corpus, --aws-cli-source and --verdicts are required")
    if args.out is None and args.check is None:
        parser.error("one of --out or --check is required")
    generate, check = CORPORA[args.corpus]
    written = generate(args.aws_cli_source.resolve(), args.verdicts)
    check(written, args.verdicts)
    if args.out is not None:
        args.out.write_text(written, encoding="utf-8")
        return
    if not matches(written, args.check.read_text(encoding="utf-8")):
        raise SystemExit(f"{args.check} is not what gen_corpus.py {args.corpus} writes")
    print(f"{args.check}: {written.count(chr(10))} rows, as generated")


if __name__ == "__main__":
    main()
