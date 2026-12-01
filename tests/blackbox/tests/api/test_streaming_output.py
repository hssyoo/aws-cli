"""A streamed output written to its `outfile` as the body arrives, over the
fake rest-json model's GetGadgetData (tests/models/zrestjson2), whose
payload is a blob marked `streaming`: `StreamingOutputArgument.save_file`
reads botocore's `StreamingBody` in chunks on `after-call`, after
`needs-retry`.

Every expectation holds on the Python route, which a run forcing it checks;
the default run answers these natively. A body much larger than any
buffer leaves the process's peak memory far below the body's size; an
error response writes nothing; a retried error leaves only the final
body; a body that breaks off is not retried, leaves what arrived, and
reports what `StreamingBody.read` raises; a write that fails reports the
`OSError`.
"""

import asyncio
import os
import sys
from pathlib import Path
from typing import Final

import pytest
from localstub import HTTPResponse
from localstub.server.transmission import (
    DropConnection,
    FaultyTransmission,
    TransmissionStrategy,
)

from apihelpers import fake_models_fixture, general_failure
from credhelpers import run_command

pytestmark = pytest.mark.asyncio

models = fake_models_fixture("zrestjson2")

COMMAND: Final = ["zrestjson2", "get-gadget-data", "--gadget-id", "g1"]
MIB: Final = 1024 * 1024
BODY: Final = bytes(range(256)) * (4 * 1024)  # 1 MiB, every byte value


def printed(size: int) -> str:
    """What the run prints once the payload went to the file: the other
    members, the body's type and length."""
    return (
        '{\n    "Kind": "application/octet-stream",\n'
        f'    "Size": {size}\n}}\n'
    )


def reply(body: bytes, status: int = 200, **headers: str) -> HTTPResponse:
    return HTTPResponse.raw(
        body,
        status=status,
        headers=[("Content-Type", "application/octet-stream"), *headers.items()],
    )


# Runs argv[1:] and writes its peak resident set, in KiB, to argv[1]: the
# child's own, as wait4 reports it, whichever route answered.
PEAK_RSS: Final = """
import os, sys
pid = os.fork()
if pid == 0:
    os.execv(sys.argv[2], sys.argv[2:])
_, status, usage = os.wait4(pid, 0)
open(sys.argv[1], "w").write(str(usage.ru_maxrss))
sys.exit(os.waitstatus_to_exitcode(status))
"""


async def test_a_large_body_streams_with_flat_memory(models, tmp_path: Path):
    body = BODY * 256  # 256 MiB
    models.server.handler = lambda _context: reply(body)
    out = models.cwd / "out.bin"
    peak = tmp_path / "peak"
    stdout, stderr, rc = await run_command(
        [models.aws_cli, *COMMAND, str(out)],
        models.env,
        cwd=models.cwd,
        launcher=[sys.executable, "-c", PEAK_RSS, str(peak)],
        timeout=240,
    )
    assert (rc, stdout.decode(), stderr.decode()) == (0, printed(len(body)), "")
    assert out.stat().st_size == len(body)
    with out.open("rb") as written:
        assert all(written.read(MIB) == BODY for _ in range(256))
    # Far less than the body: neither route holds it whole.
    assert int(peak.read_text()) * 1024 < len(body) // 2, peak.read_text()


async def test_an_error_response_leaves_the_outfile_untouched(models):
    out = models.cwd / "out.bin"
    out.write_bytes(b"before")
    error = HTTPResponse.raw(
        b'{"message": "no such gadget"}',
        status=404,
        headers=[("x-amzn-ErrorType", "GadgetMissing")],
    )
    result = await models.run([*COMMAND, str(out)], replies=error, expected_rc=254)
    assert "GadgetMissing" in result.stderr, result.describe()
    assert out.read_bytes() == b"before"


async def test_a_retried_error_leaves_only_the_final_body(models):
    models.env["AWS_MAX_ATTEMPTS"] = "2"
    out = models.cwd / "out.bin"
    replies = [reply(b'{"message": "busy"}', status=500), reply(BODY)]
    result = await models.run([*COMMAND, str(out)], replies=replies)
    assert (len(result.calls), result.stdout) == (2, printed(len(BODY)))
    assert out.read_bytes() == BODY


async def test_a_body_that_breaks_off_is_not_retried(models):
    models.env["AWS_MAX_ATTEMPTS"] = "3"
    models.server.set_transmission_strategy(
        FaultyTransmission([DropConnection(300_000)])
    )
    out = models.cwd / "out.bin"
    result = await models.run([*COMMAND, str(out)], replies=reply(BODY), expected_rc=255)
    assert len(result.calls) == 1
    assert result.stderr == general_failure(
        f"300000 read, but total bytes expected is {len(BODY)}."
    )
    assert (result.stdout, out.read_bytes()) == ("", BODY[:300_000])


async def test_a_body_shorter_than_its_length_fails_once_read(models):
    models.server.set_transmission_strategy(
        FaultyTransmission([DropConnection(len(BODY))])
    )
    out = models.cwd / "out.bin"
    short = reply(BODY, **{"Content-Length": str(len(BODY) + 10)})
    result = await models.run([*COMMAND, str(out)], replies=short, expected_rc=255)
    assert result.stderr == general_failure(
        f"{len(BODY)} read, but total bytes expected is {len(BODY) + 10}."
    )
    assert out.read_bytes() == BODY


class Stall(TransmissionStrategy):
    """Writes the first `keep` bytes, then nothing for `seconds`."""

    def __init__(self, keep: int, seconds: float) -> None:
        self.keep = keep
        self.seconds = seconds

    async def write_body(self, writer, body: bytes):
        writer.write(body[: self.keep])
        await writer.drain()
        await asyncio.sleep(self.seconds)
        writer.write(body[self.keep :])
        await writer.drain()
        return None


async def test_a_body_that_stalls_past_the_read_timeout_fails(models):
    models.env["AWS_MAX_ATTEMPTS"] = "3"
    models.server.set_transmission_strategy(Stall(100_000, 4))
    out = models.cwd / "out.bin"
    result = await models.run(
        [*COMMAND, str(out), "--cli-read-timeout", "1"],
        replies=reply(BODY),
        expected_rc=255,
    )
    # urllib3's read raises ReadTimeoutError without a URL, and the
    # 32 KiB read it was filling is lost.
    assert result.stderr == general_failure('Read timeout on endpoint URL: "None"')
    assert len(result.calls) == 1
    assert out.read_bytes() == BODY[: 3 * 32768]


@pytest.mark.skipif(not os.path.exists("/dev/full"), reason="needs /dev/full")
async def test_a_write_that_fails_reports_the_os_error(models):
    result = await models.run([*COMMAND, "/dev/full"], replies=reply(BODY), expected_rc=255)
    assert (result.stdout, result.stderr) == (
        "",
        general_failure("[Errno 28] No space left on device"),
    )
