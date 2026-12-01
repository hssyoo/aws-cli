# botocore's `EndpointProvider` on each job on stdin, as JSON on stdout.
#
# Input: {"partitions": path, "jobs": [{"rules": path or rule set, "cases":
# [params]}]}, a case's arrays given as lists and passed as the tuples
# botocore's callers pass. Output: per job, per case, the endpoint's url,
# properties and headers, or the exception's class and text.
#
# It runs under the toolchain's CPython, which has the standard library
# only: the third-party modules botocore imports but this path never calls
# are given empty stand-ins.
import importlib.abc
import importlib.machinery
import json
import sys
import types

STAND_INS = ('jmespath', 'dateutil', 'urllib3', 'awscrt')


class Anything(type):
    def __getattr__(cls, name):
        if name.startswith('__'):
            raise AttributeError(name)
        value = Anything(name, (Warning,), {})
        setattr(cls, name, value)
        return value


class StandIn(types.ModuleType):
    def __getattr__(self, name):
        if name.startswith('__'):
            raise AttributeError(name)
        value = Anything(name, (Warning,), {})
        setattr(self, name, value)
        return value


class Finder(importlib.abc.MetaPathFinder, importlib.abc.Loader):
    def find_spec(self, name, path, target=None):
        if name.split('.')[0] in STAND_INS:
            return importlib.machinery.ModuleSpec(name, self, is_package=True)
        return None

    def create_module(self, spec):
        module = StandIn(spec.name)
        module.__path__ = []
        return module

    def exec_module(self, module):
        pass


sys.meta_path.insert(0, Finder())
sys.path.insert(0, sys.argv[1])

import awscli  # noqa: E402,F401  (installs the botocore alias)
from botocore.endpoint_provider import EndpointProvider  # noqa: E402


def load(document):
    if isinstance(document, str):
        with open(document, encoding='utf-8') as file:
            return json.load(file)
    return document


def result(provider, params):
    params = {k: tuple(v) if isinstance(v, list) else v for k, v in params.items()}
    try:
        endpoint = provider.resolve_endpoint(**params)
    except Exception as error:  # noqa: BLE001  (the error is the result)
        return {'error': type(error).__name__, 'message': str(error)}
    return {
        'url': endpoint.url,
        'properties': endpoint.properties,
        'headers': endpoint.headers,
    }


def main():
    request = json.load(sys.stdin)
    out = []
    for job in request['jobs']:
        # Each job reads the partitions afresh: `aws.partition` writes
        # `name` into the outputs it returns.
        partitions = load(request['partitions'])
        try:
            provider = EndpointProvider(load(job['rules']), partitions)
        except Exception as error:  # noqa: BLE001
            failed = {'error': type(error).__name__, 'message': str(error)}
            out.append([failed for _ in job['cases']])
            continue
        out.append([result(provider, params) for params in job['cases']])
    json.dump(out, sys.stdout)


main()
