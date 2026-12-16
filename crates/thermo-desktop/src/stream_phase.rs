//! Session-only analysis of a solved material stream.

#[cfg(test)]
mod tests;
mod view;
pub(crate) use view::show;

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::Context;
use flowsheet_core::StreamId;
use flowsheet_project::{Currency, Fingerprint, Fingerprints, PreparedPackage};
use property_packages::{CubicSaturationKind, PhaseEnvelope, SaturationOptions};
use thermo_types::CalculationError;

use crate::editor::Editor;

const STEP_K: f64 = 5.0;
const MAX_POINTS: usize = 31;
const BRANCHES: [CubicSaturationKind; 2] = [CubicSaturationKind::Bubble, CubicSaturationKind::Dew];
type Traces = [Result<PhaseEnvelope, CalculationError>; BRANCHES.len()];

#[derive(Clone, PartialEq)]
struct SourceKey {
    stream: StreamId,
    result_revision: u64,
    solved_at: u64,
    fingerprint: Fingerprint,
    package: Fingerprint,
    temperature_k: f64,
    pressure_pa: f64,
    fractions: Vec<f64>,
}

struct Source {
    key: SourceKey,
    package: PreparedPackage,
    bounds: SaturationOptions,
}

impl Editor {
    pub(crate) fn phase_plot_reason(&mut self, stream: StreamId) -> Option<String> {
        let fps = self.fingerprints();
        self.stream_phase_source(stream, &fps)
            .err()
            .or_else(|| self.stream_phase.command_reason().map(str::to_owned))
    }

    pub(crate) fn calculate_phase_plot(&mut self, stream: StreamId, ctx: &Context) {
        if self.stream_phase.command_reason().is_none() {
            let fps = self.fingerprints();
            if let Ok(source) = self.stream_phase_source(stream, &fps) {
                self.stream_phase.start(source, ctx);
            }
        }
    }
    pub(crate) fn poll_stream_phase(&mut self) {
        self.stream_phase.poll();
        let Some(key) = self.stream_phase.source_key() else {
            return;
        };
        let (stream, revision, fingerprint) = (key.stream, key.result_revision, key.fingerprint);
        let fps = self.fingerprints();
        if revision != self.result_revision
            || fps.stream(&self.fs, stream) != Some(fingerprint)
            || self
                .failure
                .as_ref()
                .is_some_and(|failure| failure.inputs == fps.combined())
        {
            self.stream_phase.invalidate();
        }
    }

    fn stream_phase_source(&mut self, id: StreamId, fps: &Fingerprints) -> Result<Source, String> {
        let selection = self
            .package
            .as_ref()
            .ok_or("Choose a property package first.")?;
        let default = self
            .package_cache
            .get(selection)
            .built
            .as_ref()
            .cloned()
            .map_err(Clone::clone)?;
        default.package().a13_trace_components().map_err(|error| {
            format!("{} · {error}", selection.variant.descriptor().display_name)
        })?;
        if self
            .failure
            .as_ref()
            .is_some_and(|failure| failure.inputs == fps.combined())
        {
            return Err("The latest solve failed. Review Messages and solve again.".into());
        }
        let results = self
            .results
            .as_ref()
            .ok_or("Solve the flowsheet to get a current stream state.")?;
        match results.stream_currency(&self.fs, id, fps) {
            Currency::Current => (),
            Currency::Stale => {
                return Err("Stream results are stale. Solve again to update this stream.".into());
            }
            Currency::Missing => {
                return Err(
                    "No solved state is available for this stream. Solve the flowsheet.".into(),
                );
            }
        }
        let result = results
            .streams
            .get(&id)
            .ok_or("No current material stream result is available. Solve the flowsheet.")?;
        let state = result
            .state
            .as_ref()
            .ok_or("This stream has no thermodynamic state (absent phase).")?;
        let provenance = result.provenance.as_ref().unwrap_or(&results.provenance);
        let package = if let Some(id) = result.package_id {
            let entry = self
                .package_library
                .get(&id)
                .ok_or("Stream package is missing from the library.")?;
            self.package_cache
                .get(&entry.selection)
                .built
                .as_ref()
                .map_err(Clone::clone)?
        } else if result.provenance.is_some() {
            default
                .cutter_alternate()
                .map_err(|error| error.to_string())?
        } else {
            &default
        };
        let key = SourceKey {
            stream: id,
            result_revision: self.result_revision,
            solved_at: results.solved_at_unix_s,
            fingerprint: result.fingerprint,
            package: package.fingerprint(),
            temperature_k: state.temperature_k,
            pressure_pa: state.pressure_pa,
            fractions: state.mole_fractions.clone(),
        };
        let effective = package.provenance();
        if provenance.model != effective.model
            || provenance.model_version != effective.model_version
            || provenance.data != effective.data
            || provenance.data_version != effective.data_version
            || provenance.engine != effective.engine
        {
            return Err(
                "Stream results were produced with a different property basis. Solve again.".into(),
            );
        }
        package
            .package()
            .validate_a13_trace(&key.fractions)
            .map_err(|error| {
                format!(
                    "{} · {error}",
                    package.selection().variant.descriptor().display_name
                )
            })?;
        if !key.temperature_k.is_finite()
            || key.temperature_k <= 0.0
            || !key.pressure_pa.is_finite()
            || key.pressure_pa <= 0.0
        {
            return Err("The solved stream has an invalid operating point. Solve again.".into());
        }
        let [lo, hi] = package.package().temperature_interval();
        let mut bounds = SaturationOptions::default();
        bounds.minimum_temperature_k = bounds.minimum_temperature_k.max(lo);
        bounds.maximum_temperature_k = bounds.maximum_temperature_k.min(hi);
        if bounds.minimum_temperature_k >= bounds.maximum_temperature_k {
            return Err("The package temperature interval does not overlap the 200–350 K A13 sampling window.".into());
        }
        Ok(Source {
            key,
            package: package.clone(),
            bounds,
        })
    }
}

impl StreamPhase {
    fn command_reason(&self) -> Option<&'static str> {
        self.job
            .is_some()
            .then_some("A phase plot is already calculating.")
    }
}

fn trace(package: &PreparedPackage, fractions: &[f64], bounds: SaturationOptions) -> Traces {
    BRANCHES.map(|kind| {
        package
            .package()
            .a13_trace(fractions, kind, STEP_K, MAX_POINTS, bounds)
    })
}

#[derive(Default)]
pub(crate) struct StreamPhase {
    job: Option<(Option<SourceKey>, Receiver<Traces>)>,
    result: Option<(SourceKey, Result<Traces, String>)>,
    reveal: Option<StreamId>,
}

impl StreamPhase {
    fn source_key(&self) -> Option<&SourceKey> {
        self.job
            .as_ref()
            .and_then(|(key, _)| key.as_ref())
            .or_else(|| self.result.as_ref().map(|(key, _)| key))
    }

    fn invalidate(&mut self) {
        self.result = None;
        if let Some((key, _)) = &mut self.job {
            // Let the bounded worker finish without using its output or
            // starting another worker while it is still running.
            *key = None;
        }
    }

    fn start(&mut self, source: Source, ctx: &Context) {
        let (sender, receiver) = channel();
        let ctx = ctx.clone();
        let Source {
            key,
            package,
            bounds,
        } = source;
        let fractions = key.fractions.clone();
        self.result = None;
        self.reveal = Some(key.stream);
        ctx.request_repaint();
        match std::thread::Builder::new()
            .name("stream-phase".into())
            .spawn(move || {
                let _ = sender.send(trace(&package, &fractions, bounds));
                ctx.request_repaint();
            }) {
            Ok(_) => self.job = Some((Some(key), receiver)),
            Err(error) => {
                self.result = Some((key, Err(format!("Could not start the phase plot: {error}"))))
            }
        }
    }

    fn poll(&mut self) {
        let Some((_, receiver)) = &self.job else {
            return;
        };
        let outcome = match receiver.try_recv() {
            Ok(branches) => Ok(branches),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err("The phase calculation stopped unexpectedly. Run it again.".into())
            }
        };
        let (key, _) = self.job.take().expect("phase job present");
        self.result = key.map(|key| (key, outcome));
    }
}
