//! The model-derived tables, from the payload under
//! `AWS_NATIVE_FALLBACK_PREFIX` and the search path `AWS_DATA_PATH` and the
//! home directory `<dir>` give:
//!
//! - `derive-tables --home <dir> <command>...`: the root table, and the
//!   command and argument tables of each named root, as JSON on stdout
//!   (`cargo xtask check-argparse --derived`);
//! - `derive-tables --home <dir> parse <jsonl>`: each request's parse over
//!   the registry the binary assembles (the `s3` grammar its entry serves,
//!   and this source), one result per line as `argparse-tool parse` writes them (the
//!   parse oracle's derived cases).
#![forbid(unsafe_code)]
use awscli_argparse::unpack;
use command::models::ModelSource;
use model_tools::Error;
use service_command::ServiceSource;
use std::io::Write;
use std::path::Path;
use {cli_core as _, client as _, customizations as _, pyload as _};

fn main() -> Result<(), Error> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some("--home".as_ref()) {
        return Err("expected --home <dir> (parse <jsonl> | <command>...)".into());
    }
    let home = args.next().ok_or("--home requires a directory")?;
    let rest = args
        .map(|arg| arg.into_string().map_err(|_| "an argument is not Unicode"))
        .collect::<Result<Vec<String>, _>>()?;
    let data_path = std::env::var_os("AWS_DATA_PATH");
    model_tools::with_service_source(home, data_path, |source| run(source, &rest))?
}

/// The mode `rest` names, over `source`, to stdout.
fn run(source: &ServiceSource<'_>, rest: &[String]) -> Result<(), Error> {
    let mut stdout = std::io::BufWriter::new(std::io::stdout().lock());
    match rest {
        [mode, requests] if mode == "parse" => {
            parse(source.models(), Path::new(requests), &mut stdout)?;
        }
        commands => {
            let tables = model_tools::dump::tables(source, commands);
            serde_json::to_writer(&mut stdout, &tables)?;
            writeln!(stdout)?;
        }
    }
    stdout.flush()?;
    Ok(())
}

/// Parse every request of the JSON-lines file: `{"argv": [...], "color":
/// bool}`, with the chain's value processing for a parse that completes.
fn parse(source: &ModelSource<'_>, requests: &Path, output: &mut dyn Write) -> Result<(), Error> {
    let s3 = command::Grammar(&awscli_argparse::tables::S3);
    let entries: [&dyn command::Entry; 1] = [&s3];
    let registry = command::Registry::new(Some(source)).with_entries(&entries);
    let tables = registry.tables();
    let variables = unpack::process_variables();
    let directory = unpack::current_directory()?;
    let environment = unpack::Environment {
        directory: &directory,
        variables: &variables,
        files: &unpack::FsParamfiles,
        preferred_encoding: unpack::host_preferred_encoding(),
    };
    for line in std::fs::read_to_string(requests)?
        .lines()
        .filter(|line| !line.is_empty())
    {
        let request: serde_json::Value = serde_json::from_str(line)?;
        let argv = request["argv"]
            .as_array()
            .ok_or("argv must be a list")?
            .iter()
            .map(|arg| {
                arg.as_str()
                    .map(str::to_owned)
                    .ok_or("arguments must be strings")
            })
            .collect::<Result<Vec<String>, _>>()?;
        let color = request
            .get("color")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let mut parsed =
            awscli_argparse::parse(&argv, &awscli_argparse::Options::default(), &tables);
        let unsupported = parsed.outcome == awscli_argparse::chain::Outcome::Parsed
            && awscli_argparse::complete(&mut parsed, &environment);
        awscli_argparse::tool::write_result(&parsed, unsupported, color, output)?;
    }
    Ok(())
}
