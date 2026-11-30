//! `wait` on the registry's slot: its tables beside the operation's, and
//! the router's verdicts over the fake `zpages` waiters and the payload's.
use crate::testing::{self, Result};
use cli_core::cli_error::PythonReason;
use cli_router::Verdict;

fn route(argv: &[&str]) -> Result<Verdict> {
    testing::route(argv, &[], &testing::files("", ""))
}

/// `add_waiters`'s `wait` lists `xform_name` of each waiter's name, the
/// names sorted, and each waiter's table is its operation's, built under
/// the waiter's own events.
#[test]
fn a_waiter_s_table_is_its_operation_s_under_wait() -> Result<()> {
    testing::with_models(|models| {
        let source = testing::source(models, &[]);
        let models = &source;
        let waiters = models.waiters("zpages").ok_or("zpages has waiters")?;
        let choices: Vec<&str> = waiters.choices().collect();
        assert_eq!(
            choices,
            ["job-gone", "job-ready", "jobs-counted", "jobs-done"]
        );
        assert_eq!(waiters.name("jobs-counted"), Some("JobsCounted"));
        let names = |table: Option<&command::models::Table>| {
            let table = table.ok_or("a table")?;
            assert!(!table.customized);
            let names = table
                .arguments
                .iter()
                .map(|argument| argument.name.to_string());
            Ok::<_, &str>(names.collect::<Vec<_>>())
        };
        assert_eq!(
            names(models.waiter_table("zpages", "job-ready"))?,
            names(models.models().table("zpages", "get-jobs"))?
        );
        let node = models.wait_node("zpages").ok_or("zpages wait")?;
        assert_eq!(node.kind, awscli_argparse::tables::CommandKind::Basic);
        assert!(models.waiter_node("zpages", "nosuch").is_none());
        assert!(models.wait_node("sts").is_none(), "sts has no waiters");
        Ok::<(), &str>(())
    })??;
    Ok(())
}

#[test]
fn a_parsed_waiter_runs_natively_as_a_model_client_would() -> Result<()> {
    for argv in [
        &["zpages", "wait", "job-ready", "--id", "j"][..],
        &["zpages", "wait", "jobs-done"],
        &[
            "zpages",
            "wait",
            "job-ready",
            "--query",
            "Jobs",
            "--output",
            "text",
        ],
        &["zpages", "wait", "job-ready", "--cli-read-timeout", "5"],
        &["dynamodb", "wait", "table-exists", "--table-name", "t"],
    ] {
        let run = match route(argv)? {
            Verdict::Run(run) => run,
            other => return Err(format!("{argv:?}: {other:?}").into()),
        };
        assert_eq!(run.streams, command::StreamPolicy::Formatted, "{argv:?}");
        assert_eq!(run.settings.command, argv[..3].join("."), "{argv:?}");
    }
    Ok(())
}

/// What the waiter's own parse fails at, help, a bare `wait`, and what
/// the binding cannot honor stay Python's.
#[test]
fn what_the_slot_does_not_reproduce_stays_python_s() -> Result<()> {
    for (argv, reason) in [
        (&["zpages", "wait"][..], PythonReason::UnsupportedSubcommand),
        (
            &["zpages", "wait", "nosuch"],
            PythonReason::UnsupportedSubcommand,
        ),
        (
            &["zpages", "wait", "job-ready", "--bogus"],
            PythonReason::UnsupportedSubcommand,
        ),
        (
            &["zpages", "wait", "job-ready", "help"],
            PythonReason::HelpRequested,
        ),
        (
            &["zpages", "wait", "job-ready", "--query", "["],
            PythonReason::PythonOnlyGlobal,
        ),
    ] {
        let verdict = route(argv)?;
        assert!(
            matches!(&verdict, Verdict::Python(found) if *found == reason),
            "{argv:?}: {verdict:?}"
        );
    }
    // A service without waiters has no `wait`: an invalid choice.
    assert!(matches!(route(&["sts", "wait"])?, Verdict::Failure(_)));
    Ok(())
}

/// A page option of a paginated waiter's operation would put
/// `PaginationConfig` in the call, which botocore refuses.
#[test]
fn a_page_option_of_a_waiter_is_python_s() -> Result<()> {
    let argv = ["dynamodb", "wait", "table-exists", "--table-name", "t"];
    assert!(matches!(route(&argv)?, Verdict::Run(_)));
    let (svc, waiter) = testing::with_models(|models| {
        let source = testing::source(models, &[]);
        let models = &source;
        let paged = ["ec2", "s3api", "iam", "cloudformation"]
            .into_iter()
            .find_map(|svc| {
                let waiters = models.waiters(svc)?;
                waiters.choices().find_map(|waiter| {
                    let table = models.waiter_table(svc, waiter)?;
                    table.paging.as_ref()?;
                    Some((svc, waiter.to_owned()))
                })
            });
        paged.ok_or("a paginated waiter")
    })??;
    let verdict = route(&[svc, "wait", &waiter, "--max-items", "1"])?;
    assert!(
        matches!(verdict, Verdict::Python(PythonReason::Paginator)),
        "{svc} {waiter}: {verdict:?}"
    );
    Ok(())
}
