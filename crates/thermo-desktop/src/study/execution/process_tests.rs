use std::{path::Path, sync::atomic::AtomicBool};

use super::{
    Event, MANIFEST, Manifest, coordinate, pin_independent, read, serialize_record, validate,
};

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
    let bytes = serialize_record(&manifest)?;
    flowsheet_project::write_atomically(&dir.join(MANIFEST), &bytes)
        .map_err(|error| error.to_string())?;
    pin_independent(dir, &bytes, None)?;
    coordinate(executable, dir, &manifest, cancel, &|event| {
        if let Event::Dispatched(index) = event {
            dispatched(index);
        }
    })?;
    Ok(())
}
