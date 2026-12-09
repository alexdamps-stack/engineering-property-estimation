use std::{path::Path, sync::atomic::AtomicBool};

use super::{Event, MANIFEST, Manifest, coordinate, read, validate};

/// Drives the normal coordinator against an integration test's captured run and worker launcher.
#[doc(hidden)]
pub fn coordinate_test_run(
    executable: &Path,
    dir: &Path,
    cancel: &AtomicBool,
    dispatched: impl Fn(usize),
) -> Result<(), String> {
    let manifest: Manifest = read(&dir.join(MANIFEST))?;
    validate(&manifest)?;
    coordinate(executable, dir, &manifest, cancel, &|event| {
        if let Event::Dispatched(index) = event {
            dispatched(index);
        }
    })?;
    Ok(())
}
