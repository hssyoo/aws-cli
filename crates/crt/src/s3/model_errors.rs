//! The S3 model's modeled errors, which the hand-listed ones are pinned to.

/// The error codes the S3 model names for `operation`
/// (`aws-cli/awscli/botocore/data/s3`), sorted: what botocore's retries
/// leave to the model.
pub(crate) fn model_errors(operation: &str) -> Result<Vec<Vec<u8>>, Box<dyn std::error::Error>> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../aws-cli/awscli/botocore/data/s3/2006-03-01/service-2.json"
    );
    let bytes = std::fs::read(path)?;
    let model = model::shapes::Model::from_json(&bytes)?;
    let registry = model.schema().registry();
    let operation = (model.schema().service())
        .operation(operation)
        .ok_or_else(|| format!("the S3 model has no {operation}"))?;
    let mut codes: Vec<Vec<u8>> = operation
        .errors()
        .filter_map(|error| registry.error_code(error))
        .map(|code| code.as_bytes().to_vec())
        .collect();
    codes.sort();
    Ok(codes)
}

pub(crate) fn sorted(codes: &[&[u8]]) -> Vec<Vec<u8>> {
    let mut codes: Vec<Vec<u8>> = codes.iter().map(|code| code.to_vec()).collect();
    codes.sort();
    codes
}
