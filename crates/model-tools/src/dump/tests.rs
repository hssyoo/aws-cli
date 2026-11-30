use super::*;

type Result<T> = std::result::Result<T, crate::Error>;

/// A home directory that does not exist, so no `~/.aws/models` joins the
/// shipped ones. It is never created, so nothing outlives the test.
fn empty_home() -> Result<std::ffi::OsString> {
    let home = std::env::temp_dir().join(format!("model-tools-dump-{}", std::process::id()));
    Ok(home.into_os_string())
}

/// Over the shipped models, every choice of ssm's and ecs's tables that is
/// no operation and no command of the CLI registry's entries is routed to
/// Python as an unsupported command, and no operation is: ssm's replaced
/// start-session and ecs's replaced execute-command are, and `wait`, which
/// the registry's wait entry runs, is not; its waiters' tables are dumped.
#[test]
fn a_choice_that_is_no_operation_is_routed_with_the_router_s_reason() -> Result<()> {
    let commands = ["ssm".to_owned(), "ecs".to_owned()];
    let dumped =
        crate::with_service_source(empty_home()?, None, |source| tables(source, &commands))?;
    for (command, replaced) in [("ssm", "start-session"), ("ecs", "execute-command")] {
        let service = &dumped["services"][command];
        let routed = service["routed"].as_object().ok_or("routed is an object")?;
        let operations = service["operations"].as_object().ok_or("operations")?;
        assert_eq!(routed[replaced], "unsupported_command");
        assert!(!routed.contains_key("wait"));
        assert!(routed.keys().all(|name| !operations.contains_key(name)));
        let waiters = &service["waiters"];
        let choices = waiters["choices"].as_array().ok_or("waiter choices")?;
        assert!(!choices.is_empty());
        for choice in choices {
            let name = choice.as_str().ok_or("a waiter's name")?;
            assert!(
                waiters["operations"][name]["arguments"].is_array(),
                "{name}"
            );
        }
        let others: Vec<&Json> = (service["choices"].as_array().ok_or("choices")?.iter())
            .filter(|name| {
                name.as_str()
                    .is_some_and(|name| !operations.contains_key(name))
            })
            .collect();
        assert_eq!(others.len(), routed.len() + 1, "{command}");
    }
    Ok(())
}

/// A name the table does not hold, and an operation the source derives,
/// are not routed: the parse fails on the first and parses the second.
#[test]
fn an_unknown_name_or_an_operation_is_not_routed() -> Result<()> {
    let (unknown, operation) = crate::with_source(empty_home()?, None, |source| {
        let s3 = command::Grammar(&awscli_argparse::tables::S3);
        let entries: [&dyn command::Entry; 1] = [&s3];
        let registry = Registry::new(Some(source)).with_entries(&entries);
        (
            routed(&registry, "ssm", "no-such-command"),
            routed(&registry, "ssm", "describe-parameters"),
        )
    })?;
    assert_eq!((unknown, operation), (None, None));
    Ok(())
}

/// A service with no waiters dumps none.
#[test]
fn a_service_without_waiters_dumps_none() -> Result<()> {
    let commands = ["sts".to_owned()];
    let dumped =
        crate::with_service_source(empty_home()?, None, |source| tables(source, &commands))?;
    assert_eq!(dumped["services"]["sts"]["waiters"], Json::Null);
    assert_eq!(dumped["services"]["sts"]["routed"], json!({}));
    Ok(())
}
