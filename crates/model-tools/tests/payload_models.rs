//! The payload's botocore models are the in-tree AWS CLI's: every file
//! under `aws-cli/awscli/botocore/data` is the payload entry of the same
//! name, byte for byte, and the payload holds no other. The native tables
//! are derived from the payload and checked against `aws-cli/` (`cargo
//! xtask check-argparse --derived`), so a payload packed from another tree
//! would show as differences in the derivation that are none of its own.
use {awscli_argparse as _, cli_core as _, client as _, command as _, customizations as _};
use {model_tools as _, serde_json as _, service_command as _};

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PREFIX: &str = "awscli/botocore/data/";

/// Each file under `dir`, by its path below `root` with `/` separators.
fn files(root: &Path, dir: &Path, found: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            files(root, &path, found)?;
            continue;
        }
        let relative = path.strip_prefix(root)?;
        let parts: Vec<&str> = relative
            .components()
            .map(|part| part.as_os_str().to_str().ok_or("a path that is not UTF-8"))
            .collect::<std::result::Result<_, _>>()?;
        found.insert(parts.join("/"), std::fs::read(&path)?);
    }
    Ok(())
}

/// Each payload entry under [`PREFIX`], by its name below it, decoded.
fn entries(view: pyload::View<'_>) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut scratch = vec![std::mem::MaybeUninit::uninit(); pyload::ZSTD_BUFFER_LEN];
    for index in view.first_name_at_least(PREFIX.as_bytes())?..view.entry_count() {
        let name = view.entry_name_at(index)?;
        let Some(name) = name.strip_prefix(PREFIX.as_bytes()) else {
            break;
        };
        let entry = view.entry_at(index)?.entry;
        let stored = view.stored_bytes(entry)?;
        let bytes = if entry.is_compressed() {
            let mut bytes = vec![0; usize::try_from(entry.uncompressed_len)?];
            pyload::decode_zstd(stored, &mut bytes, &mut scratch)?;
            bytes
        } else {
            stored.to_vec()
        };
        found.insert(String::from_utf8(name.to_vec())?, bytes);
    }
    Ok(found)
}

/// The names in `left` that `right` lacks or holds other bytes for.
fn differing(left: &BTreeMap<String, Vec<u8>>, right: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    left.iter()
        .filter(|(name, bytes)| right.get(*name) != Some(*bytes))
        .map(|(name, _)| name.clone())
        .collect()
}

#[test]
fn the_payload_s_models_are_the_in_tree_cli_s() -> Result<()> {
    let prefix = std::env::var_os("AWS_NATIVE_FALLBACK_PREFIX")
        .ok_or("AWS_NATIVE_FALLBACK_PREFIX must name the fallback payload prefix")?;
    let bytes = std::fs::read(PathBuf::from(prefix).join("awscli-v2.blob"))?;
    let packed = entries(pyload::View::new(&bytes)?)?;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../aws-cli/awscli/botocore/data");
    let mut tree = BTreeMap::new();
    files(&root, &root, &mut tree)?;
    assert!(tree.contains_key("cloudwatch/2010-08-01/service-2.json"));
    let changed = differing(&tree, &packed);
    let extra: Vec<&String> = packed
        .keys()
        .filter(|name| !tree.contains_key(*name))
        .collect();
    assert!(
        changed.is_empty() && extra.is_empty(),
        "the payload's models are not aws-cli/'s: {} missing or different, first {:?}; {} only in the payload, first {:?}",
        changed.len(),
        changed.first(),
        extra.len(),
        extra.first()
    );
    Ok(())
}

/// The comparison fails on a file the payload lacks, one whose bytes
/// differ, and an entry the tree lacks.
#[test]
fn a_missing_changed_or_extra_model_differs() {
    let file = |name: &str, bytes: &[u8]| (name.to_owned(), bytes.to_vec());
    let tree = BTreeMap::from([
        file("a/1/service-2.json", b"{}"),
        file("b/1/service-2.json", b"{}"),
    ]);
    assert_eq!(differing(&tree, &tree), Vec::<String>::new());
    let missing = BTreeMap::from([file("a/1/service-2.json", b"{}")]);
    assert_eq!(differing(&tree, &missing), ["b/1/service-2.json"]);
    let changed = BTreeMap::from([
        file("a/1/service-2.json", b"{}"),
        file("b/1/service-2.json", b"{ }"),
    ]);
    assert_eq!(differing(&tree, &changed), ["b/1/service-2.json"]);
    let mut extra = tree.clone();
    extra.insert("c/1/service-2.json".to_owned(), b"{}".to_vec());
    assert_eq!(differing(&extra, &tree), ["c/1/service-2.json"]);
}
