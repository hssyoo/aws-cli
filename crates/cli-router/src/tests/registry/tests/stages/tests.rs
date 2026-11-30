//! The two stage lists, the pinned `s3` commands' (`route_parsed`) and the
//! generic route's (`generic::route`), are kept in step only by their
//! docs until the s3 commands move onto `command::Entry`. This holds them
//! equal: each pair of stage refusals, met together, gives `s3 ls` and a
//! derived command the same verdict, so the earlier stage wins on both.
use super::*;

/// One stage's refusal: globals before the command, arguments after it,
/// the environment and a `[default]` line. The output format is not
/// among them: `s3 ls` prints its own text and reads no format.
struct Trip {
    stage: &'static str,
    before: &'static [&'static str],
    after: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
    config: &'static str,
}

const TRIPS: [Trip; 6] = [
    Trip {
        stage: "globals",
        before: &["--no-verify-ssl"],
        after: &[],
        env: &[],
        config: "",
    },
    Trip {
        stage: "parse",
        before: &[],
        after: &["--nosuch"],
        env: &[],
        config: "",
    },
    Trip {
        stage: "settings",
        before: &[],
        after: &[],
        env: &[],
        config: "cli_history = enabled\n",
    },
    Trip {
        stage: "shared file path",
        before: &[],
        after: &[],
        env: &[("AWS_CONFIG_FILE", "$HOME/config")],
        config: "",
    },
    Trip {
        stage: "endpoint",
        before: &["--region", "not a region"],
        after: &[],
        env: &[],
        config: "",
    },
    Trip {
        stage: "session",
        before: &[],
        after: &[],
        env: &[("AWS_METADATA_SERVICE_TIMEOUT", "1.5")],
        config: "",
    },
];

/// A verdict without what only one command can say: a Python reason, a
/// failure's kind, or admitted (`Native` for s3, `Run` for the other).
#[derive(Debug, PartialEq)]
enum Outcome {
    Python(PythonReason),
    Failure(std::mem::Discriminant<awscli_argparse::failure::FailureKind>),
    Admitted,
}

fn outcome(command: &[&str], trips: &[&Trip]) -> Outcome {
    let mut args: Vec<&str> = trips.iter().flat_map(|trip| trip.before).copied().collect();
    args.extend(command);
    args.extend(trips.iter().flat_map(|trip| trip.after));
    let env = trips
        .iter()
        .flat_map(|trip| trip.env)
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    let config: String = trips.iter().map(|trip| trip.config).collect();
    let config = if config.is_empty() {
        config
    } else {
        format!("[default]\n{config}")
    };
    match evaluate_with(&args, &env, &files(&config)) {
        Verdict::Python(reason) => Outcome::Python(reason),
        Verdict::Failure(failure) => Outcome::Failure(std::mem::discriminant(&failure.kind)),
        Verdict::Run(_) | Verdict::Native(_) => Outcome::Admitted,
    }
}

const S3: &[&str] = &["s3", "ls", "s3://bucket"];

#[test]
fn each_stage_refuses_both_commands_alike() {
    assert_eq!(outcome(S3, &[]), Outcome::Admitted);
    assert_eq!(outcome(IDENTITY, &[]), Outcome::Admitted);
    for trip in &TRIPS {
        let s3 = outcome(S3, &[trip]);
        assert_ne!(s3, Outcome::Admitted, "{}", trip.stage);
        assert_eq!(s3, outcome(IDENTITY, &[trip]), "{}", trip.stage);
    }
}

#[test]
fn both_commands_meet_the_stages_in_one_order() {
    for (index, first) in TRIPS.iter().enumerate() {
        for second in &TRIPS[index + 1..] {
            let both = [first, second];
            assert_eq!(
                outcome(S3, &both),
                outcome(IDENTITY, &both),
                "{} with {}",
                first.stage,
                second.stage
            );
        }
    }
}
