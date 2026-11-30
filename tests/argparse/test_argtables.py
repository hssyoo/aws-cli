"""The derived-table oracle's own attack tests: inputs it must refuse.

`argtables.py --derived` runs these before it compares anything, and
`argtables.py --self-test` runs them alone. They need only the standard
library: the parsers and tables are built here, not by the AWS CLI.
"""

from __future__ import annotations

import argparse
import sys
import types
import unittest
import unittest.mock
from typing import Any

import argtables


def operation(*arguments: dict[str, Any]) -> list[dict[str, Any]]:
    """A table of copies of `arguments`, so one side's edit is its own."""
    return [dict(argument) for argument in arguments]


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
        "services": {
            "svc": {
                "choices": names,
                "operations": operations,
                "modeled": list(operations),
                "waiters": None,
            }
        },
    }
    native = {
        "roots": ["svc"],
        "services": {
            "svc": {
                "customized": False,
                "choices": names,
                "operations": {
                    name: {"customized": False, "typed": True, "arguments": operation(*rows)}
                    for name, rows in operations.items()
                },
                "routed": {},
                "waiters": None,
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



class RoutedToPython(unittest.TestCase):
    """A Python operation native does not derive passes only when native
    routes it to Python by design, and says so."""

    def setUp(self) -> None:
        # Python's `replaced` is a customization's command (not modeled);
        # native holds the name as a choice with no operation.
        self.upstream, self.native = tables(
            {"op": operation(ARGUMENT), "replaced": operation(ARGUMENT)}
        )
        self.upstream["services"]["svc"]["modeled"] = ["op"]
        mine = self.native["services"]["svc"]
        del mine["operations"]["replaced"]
        mine["routed"] = {"replaced": "unsupported_command"}
        self.listed = {("svc", "replaced"): "unsupported_command"}

    def differences(self) -> list[str]:
        return argtables.compare_derived(self.upstream, self.native, self.listed)

    def test_a_command_routed_by_design_passes(self) -> None:
        self.assertEqual(self.differences(), [])

    def test_a_command_neither_derived_nor_routed_fails(self) -> None:
        del self.native["services"]["svc"]["routed"]
        self.assertEqual(self.differences(), ["svc replaced: not derived"])

    def test_a_routed_entry_for_another_name_does_not_cover_it(self) -> None:
        self.native["services"]["svc"]["routed"] = {"other": "unsupported_command"}
        self.assertEqual(self.differences(), ["svc replaced: not derived"])

    def test_a_reason_that_is_no_design_fails(self) -> None:
        for reason in ("model_source_unavailable", "unsupported_subcommand", "", None):
            self.native["services"]["svc"]["routed"]["replaced"] = reason
            self.assertEqual(self.differences(), ["svc replaced: not derived"], reason)

    def test_a_routed_name_that_is_no_choice_of_native_s_table_fails(self) -> None:
        mine = self.native["services"]["svc"]
        mine["customized"] = True  # the choices themselves are then not compared
        mine["choices"] = ["op"]
        self.assertEqual(self.differences(), ["svc replaced: not derived"])

    def test_a_modeled_operation_cannot_be_routed_away(self) -> None:
        self.upstream["services"]["svc"]["modeled"] = ["op", "replaced"]
        self.assertEqual(self.differences(), ["svc replaced: not derived"])

    def test_a_routed_command_that_is_not_listed_fails(self) -> None:
        self.listed = {}
        self.assertEqual(self.differences(), ["svc replaced: not derived"])

    def test_a_listed_reason_must_be_the_router_s(self) -> None:
        self.listed = {("svc", "replaced"): "model_source_unavailable"}
        self.assertEqual(self.differences(), ["svc replaced: not derived"])

    def test_a_listing_for_another_service_does_not_cover_it(self) -> None:
        self.listed = {("other", "replaced"): "unsupported_command"}
        self.assertEqual(self.differences(), ["svc replaced: not derived"])

    def test_a_listed_command_native_now_derives_must_be_removed(self) -> None:
        self.native["services"]["svc"]["operations"]["replaced"] = dict(
            self.native["services"]["svc"]["operations"]["op"]
        )
        del self.native["services"]["svc"]["routed"]
        self.assertEqual(
            self.differences(),
            [
                "svc replaced: listed in ROUTED_ON_PURPOSE but not routed to Python;"
                " remove it"
            ],
        )

    def test_a_listed_command_python_no_longer_has_must_be_removed(self) -> None:
        self.listed[("svc", "gone")] = "unsupported_command"
        self.assertEqual(
            self.differences(),
            ["svc gone: listed in ROUTED_ON_PURPOSE but not routed to Python; remove it"],
        )

    def test_the_committed_list_names_commands_with_the_router_s_reason(self) -> None:
        for (service, command), reason in argtables.ROUTED_ON_PURPOSE.items():
            self.assertTrue(service and command, (service, command))
            self.assertEqual(reason, "unsupported_command", (service, command))



class Waiters(unittest.TestCase):
    """`wait`'s waiters and their tables are compared as operations are."""

    def setUp(self) -> None:
        self.upstream, self.native = tables({"op": operation(ARGUMENT)}, ["op", "wait"])
        self.upstream["services"]["svc"]["waiters"] = {
            "choices": ["ready", "gone"],
            "operations": {"ready": operation(ARGUMENT), "gone": operation(ARGUMENT)},
        }
        self.native["services"]["svc"]["waiters"] = {
            "customized": False,
            "choices": ["ready", "gone"],
            "operations": {
                name: {"customized": False, "typed": True, "arguments": operation(ARGUMENT)}
                for name in ("ready", "gone")
            },
        }

    def mine(self) -> dict[str, Any]:
        return self.native["services"]["svc"]

    def differences(self) -> list[str]:
        return argtables.compare_derived(self.upstream, self.native)

    def test_matching_waiters_pass(self) -> None:
        self.assertEqual(self.differences(), [])

    def test_a_waiter_s_argument_difference_fails(self) -> None:
        self.mine()["waiters"]["operations"]["gone"]["arguments"][0]["required"] = False
        [line] = self.differences()
        self.assertTrue(line.startswith("svc wait gone: "), line)

    def test_a_waiter_native_lacks_fails(self) -> None:
        del self.mine()["waiters"]["operations"]["gone"]
        self.assertEqual(self.differences(), ["svc wait gone: not derived"])

    def test_waiter_choices_that_differ_fail(self) -> None:
        self.mine()["waiters"]["choices"] = ["gone", "ready"]
        [line] = self.differences()
        self.assertTrue(line.startswith("svc wait: "), line)

    def test_a_native_dump_without_waiters_fails(self) -> None:
        del self.mine()["waiters"]
        self.assertEqual(self.differences(), ["svc wait: native names no waiters"])

    def test_waiters_on_one_side_only_fail(self) -> None:
        native = self.mine()["waiters"]
        self.mine()["waiters"] = None
        self.assertEqual(self.differences(), ["svc wait: waiters on one side only"])
        self.mine()["waiters"] = native
        self.upstream["services"]["svc"]["waiters"] = None
        self.assertEqual(self.differences(), ["svc wait: waiters on one side only"])

    def test_wait_routed_by_design_passes_and_any_other_reason_fails(self) -> None:
        listed = {("svc", "wait"): "unsupported_command"}
        self.mine()["waiters"] = None
        self.mine()["routed"] = {"wait": "unsupported_command"}
        differences = argtables.compare_derived(self.upstream, self.native, listed)
        self.assertEqual(differences, [])
        self.assertEqual(self.differences(), ["svc wait: waiters on one side only"])
        self.mine()["routed"] = {"wait": "model_source_unavailable"}
        differences = argtables.compare_derived(self.upstream, self.native, listed)
        self.assertEqual(differences, ["svc wait: waiters on one side only"])

    def test_a_customized_wait_skips_only_its_choices(self) -> None:
        self.mine()["waiters"]["customized"] = True
        self.mine()["waiters"]["choices"] = []
        self.assertEqual(self.differences(), [])
        del self.mine()["waiters"]["operations"]["gone"]
        self.assertEqual(self.differences(), ["svc wait gone: not derived"])


class OneDriverPerRoot(unittest.TestCase):
    """`derived_tables` over stand-in awscli and botocore modules whose
    drivers share a lazily initialized remover, as the lazy emitter does:
    building one root's table initializes it, and it then removes a command
    from every later root's table in the same driver."""

    def setUp(self) -> None:
        class ServiceOperation:
            def __init__(self, name: str) -> None:
                self.arg_table: dict[str, Any] = {}
                self._operation_model = types.SimpleNamespace(name=name)

        class ServiceCommand:
            def __init__(self, driver: Any) -> None:
                self.driver = driver

            def _get_command_table(self) -> dict[str, Any]:
                table = {"kept": ServiceOperation("kept")}
                if self.driver.initialized:
                    del table["kept"]
                self.driver.initialized = True
                return table

        class Driver:
            def __init__(self) -> None:
                self.initialized = False

            def _get_command_table(self) -> dict[str, Any]:
                return {"a": ServiceCommand(self), "b": ServiceCommand(self)}

        self.shared = Driver()
        stand_ins = {
            "awscli.argparser": {
                "ArgTableArgParser": lambda _arguments: argparse.ArgumentParser(add_help=False)
            },
            "awscli.clidriver": {
                "ServiceCommand": ServiceCommand,
                "ServiceOperation": ServiceOperation,
                "create_clidriver": Driver,
            },
            "awscli.customizations.waiters": {"WaitCommand": type("WaitCommand", (), {})},
            "botocore": {"xform_name": lambda name, _sep: name},
        }
        modules = {}
        for name, attributes in stand_ins.items():
            module = types.ModuleType(name)
            module.__dict__.update(attributes)
            modules[name] = module
        patcher = unittest.mock.patch.dict(sys.modules, modules)
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_each_root_keeps_what_a_run_of_it_alone_keeps(self) -> None:
        services = argtables.derived_tables(["a", "b"])["services"]
        self.assertEqual(services["a"]["choices"], ["kept"])
        self.assertEqual(services["b"]["choices"], ["kept"])

    def test_one_shared_driver_would_leak_the_removal(self) -> None:
        services = argtables.derived_tables(["a", "b"], lambda: self.shared)["services"]
        self.assertEqual(services["b"]["choices"], [])


if __name__ == "__main__":
    unittest.main()
