//! Stream the bundled controller fixtures to scripts/test-virtual-machines.mjs.
use beambench_service::ops::test_center::{check_with_trace, release_catalog};
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let catalog = release_catalog();
    let mut output = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut output, &(env!("CARGO_PKG_VERSION"), &catalog))?;
    writeln!(output)?;
    for target in &catalog.targets {
        for job in catalog.fixtures {
            serde_json::to_writer(&mut output, &check_with_trace(target, job))?;
            writeln!(output)?;
        }
    }
    output.flush()
}
