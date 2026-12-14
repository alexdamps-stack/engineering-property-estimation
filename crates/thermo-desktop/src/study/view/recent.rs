use std::{cmp::Reverse, fs};

use super::*;

pub(super) const PAGE_SIZE: usize = 12;

pub(super) struct Recent {
    pub entries: Vec<Entry>,
    pub has_older: bool,
}

pub(super) struct Entry {
    pub path: PathBuf,
    input: Option<Binding<Input>>,
    captured: String,
    pub details: String,
    pub state: String,
}

impl Entry {
    pub fn title(&self, units: UnitDisplay) -> String {
        let name = self.input.as_ref().map_or_else(
            || "Study".into(),
            |input| quantity_label(&input.label, input.key.field().quantity(), units),
        );
        format!("{name} · {}", self.captured)
    }
}

pub(super) fn discover(limit: usize) -> Recent {
    root().map_or(
        Recent {
            entries: Vec::new(),
            has_older: false,
        },
        |root| discover_in(&root, limit),
    )
}

fn discover_in(root: &Path, limit: usize) -> Recent {
    let Ok(dirs) = fs::read_dir(root) else {
        return Recent {
            entries: Vec::new(),
            has_older: false,
        };
    };
    let mut paths: Vec<_> = dirs
        .flatten()
        .filter_map(|dir| {
            let name = dir.file_name();
            let (stamp, pid) = name.to_str()?.split_once('-')?;
            let stamp = stamp.parse::<u128>().ok()?;
            let pid = pid.parse::<u32>().ok()?;
            let path = dir.path().join(MANIFEST);
            path.is_file().then_some((stamp, pid, path))
        })
        .collect();
    paths.sort_unstable_by_key(|(stamp, pid, _)| Reverse((*stamp, *pid)));
    let has_older = paths.len() > limit;
    let entries = paths
        .into_iter()
        .take(limit)
        .map(|(stamp, _, path)| match Run::load(&path) {
            Ok(run) => {
                let manifest = run.manifest();
                let source = manifest
                    .source_project
                    .as_deref()
                    .unwrap_or("Source project not recorded");
                let recorded = run.recorded_points();
                let total = manifest.rows.len();
                let status = run.status_label(false);
                let resume = run
                    .resume_reason()
                    .unwrap_or_else(|| "Ready to resume.".into());
                Entry {
                    path,
                    input: manifest.inputs.first().cloned(),
                    captured: capture_time(manifest.captured_at, stamp),
                    details: format!(
                        "{source} · {} · {recorded}/{total} points recorded",
                        manifest.mode.label()
                    ),
                    state: format!("{status} · {resume}"),
                }
            }
            Err(error) => Entry {
                path,
                input: None,
                captured: capture_time(
                    u64::try_from(stamp / 1_000_000_000).unwrap_or(u64::MAX),
                    stamp,
                ),
                details: "Saved study could not be inspected.".into(),
                state: error,
            },
        })
        .collect();
    Recent { entries, has_older }
}

fn capture_time(seconds: u64, stamp: u128) -> String {
    if seconds >= 253_402_300_800 {
        return "Unknown capture time".into();
    }
    let mut days = seconds / 86_400;
    let leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let months = [
        31,
        28 + u64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 1;
    for length in months {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let hour = seconds / 3600 % 24;
    let minute = seconds / 60 % 60;
    let second = seconds % 60;
    let millis = if stamp / 1_000_000_000 == u128::from(seconds) {
        format!(".{:03}", stamp / 1_000_000 % 1000)
    } else {
        String::new()
    };
    let day = days + 1;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}{millis} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_time_formats_utc_dates() {
        assert_eq!(capture_time(0, 0), "1970-01-01 00:00:00.000 UTC");
        assert_eq!(capture_time(1_709_210_096, 0), "2024-02-29 12:34:56 UTC");
    }

    #[test]
    fn discovers_saved_runs_in_capture_order_with_metadata() {
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let root = Scratch(
            std::env::temp_dir().join(format!("desktop-study-recent-{}", std::process::id())),
        );
        let package = PackageSelection::zero_interactions(
            flowsheet_project::PackageChoice::PengRobinson,
            vec!["methane".into()],
            "study test",
        );
        let mut manifest = Manifest {
            version: 1,
            captured_at: 1,
            source_project: None,
            provenance: package.provenance().unwrap(),
            baseline: Baseline::Property {
                package,
                fractions: vec![1.0],
                temperature_k: 300.0,
                pressure_pa: 100_000.0,
            },
            inputs: vec![Binding {
                key: Input::Property(Field::Temperature),
                label: "Temperature (K)".into(),
            }],
            outputs: vec![Binding {
                key: Output::Enthalpy,
                label: "Molar enthalpy (J/mol)".into(),
            }],
            rows: vec![vec![None]],
            grid: None,
            timeout_seconds: 30,
            workers: 1,
            mode: StudyMode::Independent,
        };
        let older = root.0.join("1000000000-1");
        let newer = root.0.join("2000000000-2");
        fs::create_dir_all(&older).unwrap();
        fs::create_dir_all(&newer).unwrap();
        fs::write(older.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();
        manifest.captured_at = 2;
        manifest.source_project = Some("Methane.flowsheet.json".into());
        fs::write(newer.join(MANIFEST), serde_json::to_vec(&manifest).unwrap()).unwrap();

        assert!(discover_in(&root.0, 1).has_older);
        let recent = discover_in(&root.0, 2);
        assert!(!recent.has_older);
        let [first, second] = recent.entries.as_slice() else {
            panic!("Expected two saved runs.")
        };
        assert_eq!(first.path, newer.join(MANIFEST));
        assert!(
            first
                .title(crate::units::DisplayUnits::ProcessMetric.into())
                .contains("Temperature (°C) · 1970-01-01 00:00:02.000 UTC")
        );
        assert_eq!(
            first.details,
            "Methane.flowsheet.json · Independent points · 0/1 points recorded"
        );
        assert_eq!(
            first.state,
            "Interrupted · Only ordered continuation runs can resume."
        );
        assert!(second.details.starts_with("Source project not recorded"));
    }
}
