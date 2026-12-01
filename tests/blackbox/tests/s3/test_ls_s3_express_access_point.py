"""`s3 ls` of an S3 Express access point (`--xa-s3`).

The S3 rule set resolves such a bucket to its zonal endpoint with the
`sigv4-s3express` auth scheme (`endpoint-rule-set-1.json`), so botocore
opens a session with CreateSession and signs the listing for `s3express`
with the session's token (`S3ExpressIdentityResolver`). With
`s3_disable_express_session_auth` the scheme is `sigv4` for `s3express`:
no session, and the listing is signed for `s3express` with the client's
own credentials. Native signs neither scheme, and leaves both to Python.
"""

from typing import Final

import pytest
from localstub import HTTPResponse

from apihelpers import ApiSession, CommandRun

pytestmark = pytest.mark.asyncio

BUCKET: Final = "myap--usw2-az1--xa-s3"
HOST: Final = f"{BUCKET}.s3express-usw2-az1.us-east-1.amazonaws.com"


def xml(body: str) -> HTTPResponse:
    return HTTPResponse.raw(
        body.encode(), headers={"Content-Type": "application/xml"}
    )


def create_session() -> HTTPResponse:
    return xml(
        '<?xml version="1.0" encoding="UTF-8"?>'
        '<CreateSessionResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">'
        "<Credentials><SessionToken>TOKEN</SessionToken>"
        "<SecretAccessKey>SECRET</SecretAccessKey>"
        "<AccessKeyId>AKID</AccessKeyId>"
        "<Expiration>2099-01-01T00:00:00Z</Expiration></Credentials>"
        "</CreateSessionResult>"
    )


def list_objects() -> HTTPResponse:
    return xml(
        '<?xml version="1.0" ?>'
        '<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">'
        "<Prefix/><Contents><Key>a.txt</Key>"
        "<LastModified>2015-12-08T18:26:43.000Z</LastModified>"
        '<Size>3</Size><ETag>"foo-1"</ETag></Contents></ListBucketResult>'
    )


def scope(run: CommandRun, index: int) -> str:
    authorization = run.calls[index].request.headers.get("authorization", "")
    credential = authorization.split("Credential=", 1)[-1].split(",", 1)[0]
    return "/".join(credential.split("/")[3:])


async def test_ls_opens_a_session_and_signs_for_s3express(
    s3api: ApiSession,
) -> None:
    run = await s3api.run(
        ["s3", "ls", f"s3://{BUCKET}/"],
        replies=[create_session(), list_objects()],
    )
    paths = [
        (call.request.headers.get("host", ""), call.request.effective_path)
        for call in run.calls
    ]
    assert [path for _, path in paths][0] == "/?session", run.describe()
    assert {host for host, _ in paths} == {HOST}, run.describe()
    assert paths[1][1].startswith("/?list-type=2"), run.describe()
    assert [scope(run, 0), scope(run, 1)] == [
        "s3express/aws4_request",
        "s3express/aws4_request",
    ], run.describe()
    listing = run.calls[1].request.headers
    assert listing.get("x-amz-s3session-token") == "TOKEN", run.describe()
    assert run.stdout.endswith("a.txt\n"), run.describe()


async def test_ls_without_session_auth_still_signs_for_s3express(
    s3api: ApiSession,
) -> None:
    s3api.env["AWS_S3_DISABLE_EXPRESS_SESSION_AUTH"] = "true"
    run = await s3api.run(
        ["s3", "ls", f"s3://{BUCKET}/"],
        replies=[list_objects()],
    )
    assert len(run.calls) == 1, run.describe()
    request = run.calls[0].request
    assert request.headers.get("host") == HOST, run.describe()
    assert request.effective_path.startswith("/?list-type=2"), run.describe()
    assert scope(run, 0) == "s3express/aws4_request", run.describe()
    assert "x-amz-s3session-token" not in request.headers, run.describe()
