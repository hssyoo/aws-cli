use std::{
    env,
    io::{self, Write},
};
fn main() -> io::Result<()> {
    let mut output = io::stdout().lock();
    writeln!(output, "cargo:rustc-check-cfg=cfg(aws_optimized)")?;
    if env::var("OPT_LEVEL").is_ok_and(|level| level != "0") {
        writeln!(output, "cargo:rustc-cfg=aws_optimized")?;
    }
    Ok(())
}
