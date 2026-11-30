"""The derived-table oracle's own attack tests: inputs it must refuse.

`argtables.py --derived` runs these before it compares anything, and
`argtables.py --self-test` runs them alone. They need only the standard
library: the parsers and tables are built here, not by the AWS CLI.
"""

from __future__ import annotations

import argparse
import types
import unittest
from typing import Any

import argtables


def operation(*arguments: dict[str, Any]) -> list[dict[str, Any]]:
    return list(arguments)


ARGUMENT = {
    "name": "name",
    "positional": False,
    "action": "store",
    "nargs": None,
    "const": None,
    "default": None,
    "choices": [],
    "dest": "name",
    "required": True,
    "type": None,
    "hidden": False,
    "cli_type_name": "string",
}


def tables(
    operations: dict[str, Any], choices: list[str] | None = None
) -> tuple[dict[str, Any], dict[str, Any]]:
    """Python's side and a native side that derives every one of
    `operations` uncustomized, for one root `svc`."""
    names = list(operations) if choices is None else choices
    upstream = {
        "roots": ["svc"],
        "services": {"svc": {"choices": names, "operations": operations}},
    }
    native = {
        "roots": ["svc"],
        "services": {
            "svc": {
                "customized": False,
                "choices": names,
                "operations": {
                    name: {"customized": False, "typed": True, "arguments": rows}
                    for name, rows in operations.items()
                },
            }
        },
    }
    return upstream, native


def custom_class(name: str, module: str, base: type) -> type:
    return types.new_class(name, (base,), {}, lambda ns: ns.update(__module__=module))


class CustomActions(unittest.TestCase):
    def describe(self, cls: type) -> str:
        parser = argparse.ArgumentParser(add_help=False)
        parser.add_argument("--value", action=cls)
        return argtables.describe_table(parser, {})[0]["action"]

    def test_a_custom_action_is_named_by_its_class(self) -> None:
        cls = custom_class("MonitorResourcesAction", "awscli.customizations.ecs.x", argparse.Action)
        self.assertEqual(
            self.describe(cls), "class:awscli.customizations.ecs.x.MonitorResourcesAction"
        )

    def test_a_class_that_shares_a_native_name_is_not_native(self) -> None:
        cls = custom_class("_StoreAction", "elsewhere", argparse.Action)
        self.assertEqual(self.describe(cls), "class:elsewhere._StoreAction")

    def test_a_subclass_of_a_native_action_is_not_native(self) -> None:
        store = type(argparse.ArgumentParser().add_argument("--x"))
        cls = custom_class("Store", "elsewhere", store)
        self.assertEqual(self.describe(cls), "class:elsewhere.Store")

    def test_the_native_actions_keep_their_names(self) -> None:
        parser = argparse.ArgumentParser(add_help=False)
        parser.add_argument("--a")
        parser.add_argument("--b", action="store_true")
        parser.add_argument("--c", action="append")
        self.assertEqual(
            [row["action"] for row in argtables.describe_table(parser, {})],
            ["store", "store_true", "append"],
        )

    def test_a_custom_action_on_an_uncustomized_table_is_a_difference(self) -> None:
        upstream, native = tables({"op": operation(ARGUMENT)})
        upstream["services"]["svc"]["operations"]["op"] = operation(
            dict(ARGUMENT, action="class:elsewhere.Action")
        )
        self.assertEqual(len(argtables.compare_derived(upstream, native)), 1)


if __name__ == "__main__":
    unittest.main()
