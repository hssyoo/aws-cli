use super::*;

type Result<T> = std::result::Result<T, crate::Error>;

fn empty_home() -> Result<std::ffi::OsString> {
    let home = std::env::temp_dir().join(format!("model-tools-dump-{}", std::process::id()));
    std::fs::create_dir_all(&home)?;
    Ok(home.into_os_string())
}

/// Over the shipped models, every choice of ssm's and ecs's tables that is
/// no operation (a command an editor sets, `wait`) is routed to Python as
/// an unsupported command, and no operation is: ssm's replaced
/// start-session and ecs's replaced execute-command are among them.
#[test]
fn a_choice_that_is_no_operation_is_routed_with_the_router_s_reason() -> Result<()> {
    let commands = ["ssm".to_owned(), "ecs".to_owned()];
    let dumped = crate::with_source(empty_home()?, None, |source| tables(source, &commands))?;
    for (command, replaced) in [("ssm", "start-session"), ("ecs", "execute-command")] {
        let service = &dumped["services"][command];
        let routed = service["routed"].as_object().ok_or("routed is an object")?;
        let operations = service["operations"].as_object().ok_or("operations")?;
        assert_eq!(routed[replaced], "unsupported_command");
        assert_eq!(routed["wait"], "unsupported_command");
        assert!(routed.keys().all(|name| !operations.contains_key(name)));
        let others: Vec<&Json> = (service["choices"].as_array().ok_or("choices")?.iter())
            .filter(|name| {
                name.as_str()
                    .is_some_and(|name| !operations.contains_key(name))
            })
            .collect();
        assert_eq!(others.len(), routed.len(), "{command}");
    }
    Ok(())
}

/// A name the table does not hold, and an operation the source derives,
/// are not routed: the parse fails on the first and parses the second.
#[test]
fn an_unknown_name_or_an_operation_is_not_routed() -> Result<()> {
    let (unknown, operation) = crate::with_source(empty_home()?, None, |source| {
        let registry = Registry::new(&[&awscli_argparse::tables::S3], Some(source));
        (
            routed(&registry, "ssm", "no-such-command"),
            routed(&registry, "ssm", "describe-parameters"),
        )
    })?;
    assert_eq!((unknown, operation), (None, None));
    Ok(())
}
