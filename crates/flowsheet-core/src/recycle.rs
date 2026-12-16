//! Explicit tear streams and convergence updates for cyclic networks.
use crate::engine::{
    BalanceReaction, PassInputs, RecyclePassCache, WarmStarts, empty, molar_thermal_scale,
    validate_empty_thermal_spec,
};
use crate::units::simple_logical::{
    PackageRegions, audit_cutter_closure, check_cutter_mass_closure,
};
use crate::{
    Calculation, Diagnostic, DiagnosticKind, ExchangerSpec, FeedCompositions, Flowsheet,
    MaterialStream, PortMedium, PortRef, SeparatorThermal, SolveError, SolveProgress, Stream,
    StreamId, ThermalSpec, UnitId, UnitKind, UnitSpec,
};
use property_packages::FlowsheetPackage;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::ops::ControlFlow;

mod broyden;
mod reduction;
mod scopes;
use broyden::BroydenUpdate;
pub use scopes::{BlockConvergence, BlockSolveOptions, SolveBlock};
use scopes::{NetworkRun, ScopedPass};

/// Inlets and Set dependencies. An inlet on a cut edge reads a tear guess.
type SeedInputs = BTreeMap<UnitId, Vec<(UnitId, Option<StreamId>)>>;

/// Tear update method. All methods use the same closure and balance checks.
#[derive(Debug, Clone, Copy)]
pub enum RecycleMethod {
    /// Predict eligible material returns and defer downstream work, with
    /// standard bounded Wegstein updates for remaining iterations.
    Automatic,
    DirectSubstitution,
    /// Accelerate each free-carrier component flow, enthalpy flow and pressure.
    /// Bounds must be finite and satisfy `q_min <= q_max <= 0`.
    Wegstein {
        q_min: f64,
        q_max: f64,
    },
    /// Simultaneous quasi-Newton update across all material tears.
    Broyden,
}

/// Standard recycle method used in project settings and convergence reports.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecycleSolver {
    DirectSubstitution,
    #[default]
    Wegstein,
    Broyden,
}

impl RecycleSolver {
    pub const ALL: [Self; 3] = [Self::DirectSubstitution, Self::Wegstein, Self::Broyden];

    pub fn label(self) -> &'static str {
        match self {
            Self::DirectSubstitution => "Direct substitution",
            Self::Wegstein => "Wegstein",
            Self::Broyden => "Broyden",
        }
    }

    pub fn method(self) -> RecycleMethod {
        match self {
            Self::DirectSubstitution => RecycleMethod::DirectSubstitution,
            Self::Wegstein => RecycleMethod::Automatic,
            Self::Broyden => RecycleMethod::Broyden,
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl RecycleMethod {
    fn solver(self) -> RecycleSolver {
        match self {
            Self::DirectSubstitution => RecycleSolver::DirectSubstitution,
            Self::Automatic | Self::Wegstein { .. } => RecycleSolver::Wegstein,
            Self::Broyden => RecycleSolver::Broyden,
        }
    }

    const WEGSTEIN_BOUNDS: (f64, f64) = (-5.0, 0.0);

    /// Bounded Wegstein with the standard interval of −5 to 0.
    pub const BOUNDED_WEGSTEIN: Self = Self::Wegstein {
        q_min: Self::WEGSTEIN_BOUNDS.0,
        q_max: Self::WEGSTEIN_BOUNDS.1,
    };
}

/// Defaults to material prediction with bounded Wegstein fallback.
/// There is no convergence claim for arbitrary loops.
#[derive(Debug, Clone, Copy)]
pub struct RecycleOptions {
    pub method: RecycleMethod,
    pub maximum_iterations: usize,
    /// Maximum scaled mismatch in component flows, particle inventories, energy flow, T, p, h and x.
    /// Denominators are max(|old|, |new|, 1 SI unit); energy flow and h also
    /// use the larger thermal scale n·cp·T (cp·T) as a floor, so the target
    /// does not depend on the caloric reference point. x uses absolute error.
    pub tolerance: f64,
}

impl Default for RecycleOptions {
    fn default() -> Self {
        Self {
            method: RecycleMethod::Automatic,
            maximum_iterations: 500,
            tolerance: 1e-10,
        }
    }
}

impl RecycleOptions {
    pub fn validate(self) -> Result<(), SolveError> {
        if self.maximum_iterations == 0
            || !self.tolerance.is_finite()
            || self.tolerance <= 0.0
            || self.tolerance > 1e-8
        {
            return Err(error(
                "Recycle options require positive iterations and a finite tolerance in (0, 1e-8].",
            ));
        }
        Ok(())
    }
}

/// Closure evidence; final unit balances use the actual connected stream values.
#[derive(Debug, Clone)]
pub struct RecycleConvergence {
    pub iterations: usize,
    pub max_scaled_residual: f64,
    pub tear_residuals: BTreeMap<StreamId, f64>,
    pub requested: RecycleSolver,
    /// Closure occurred during direct substitution before any acceleration attempt.
    pub before_acceleration: bool,
    /// A reduced material prediction passed full verification.
    pub reduced_start: bool,
    /// An attempted coupled separator prediction was discarded before closure.
    pub separator_recovery: bool,
    /// The update that supplied the final accepted tear inputs.
    pub solver: RecycleSolver,
    /// Methods retried after an unsuccessful acceleration, in retry order.
    pub fallbacks: Vec<RecycleSolver>,
}

/// Method history for a recycle solve that failed after initializing its tears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecycleFailure {
    pub requested: RecycleSolver,
    /// Method supplying the tear inputs for the last attempted pass.
    pub solver: RecycleSolver,
    pub fallbacks: Vec<RecycleSolver>,
    pub tears: Vec<StreamId>,
    /// Tag of the block that failed, if the failure occurred inside a block.
    pub block: Option<u64>,
}

type TearStates = BTreeMap<StreamId, MaterialStream>;

struct BroydenRetry {
    input: TearStates,
    output: TearStates,
}

fn error(message: impl Into<String>) -> SolveError {
    SolveError {
        unit: None,
        message: message.into(),
        diagnostics: vec![],
        recycle: None,
        cancelled: false,
    }
}

/// Select the linked feeds whose upstream dependencies can run in this pass.
fn linked_feed_seed_pass(
    order: &[UnitId],
    upstream: &SeedInputs,
    linked: &BTreeMap<StreamId, UnitId>,
    guesses: &BTreeMap<StreamId, MaterialStream>,
) -> Result<(Vec<UnitId>, Vec<StreamId>), SolveError> {
    let mut blocked = BTreeMap::new();
    for &id in order {
        if let Some(tear) = upstream
            .get(&id)
            .into_iter()
            .flatten()
            .find_map(|&(source, tear)| match tear {
                Some(tear) => (!guesses.contains_key(&tear)).then_some(tear),
                None => blocked.get(&source).copied(),
            })
        {
            blocked.insert(id, tear);
        }
    }
    let ready: Vec<_> = linked
        .iter()
        .filter(|(_, feed)| !blocked.contains_key(feed))
        .map(|(&id, _)| id)
        .collect();
    if ready.is_empty() {
        let feed = linked.values().next().expect("pending linked feed");
        let tear = blocked[feed];
        return Err(error(format!(
            "{tear}: automatic initialization of a Set-linked feed depends on this unseeded tear; supply explicit tear states"
        )));
    }
    let mut pending: Vec<_> = ready.iter().map(|id| linked[id]).collect();
    let mut needed = HashSet::new();
    while let Some(id) = pending.pop() {
        if needed.insert(id) {
            pending.extend(
                upstream
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .filter_map(|&(source, tear)| tear.is_none().then_some(source)),
            );
        }
    }
    let pass = order
        .iter()
        .copied()
        .filter(|id| needed.contains(id))
        .collect();
    Ok((pass, ready))
}

impl Flowsheet {
    /// Recycle-capable solve using recycle block outlets and automatic tears
    /// with default starting states and convergence options.
    pub fn solve_network(
        &self,
        package: &dyn FlowsheetPackage,
        feeds: &FeedCompositions,
    ) -> Result<Calculation, SolveError> {
        self.solve_network_with_progress(package, feeds, |_| ControlFlow::Continue(()))
    }
    /// Structural diagnostics for the recycle-capable solver. A loop itself is
    /// valid input; missing ports/specifications remain errors.
    pub fn recycle_diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics()
            .into_iter()
            .filter(|d| !matches!(d.kind, DiagnosticKind::RecycleUnsupported(_)))
            .collect()
    }

    /// Selects recycle block outlets on directed cycles, then deterministically
    /// cuts one stream of each remaining cycle. This is not a minimum-tear algorithm.
    pub fn automatic_tears(&self) -> BTreeSet<StreamId> {
        let mut graph = self.clone();
        let mut tears = self.recycle_block_tears();
        for &id in &tears {
            graph.disconnect(id);
        }
        while let Some(cycle) = graph.find_cycle() {
            // Prefer a material stream (energy streams cannot be torn) and
            // a mixer inlet: a fresh flowing inlet can start a recycle from
            // zero flow without sending an empty stream into a heater.
            let id = graph
                .streams()
                .filter(|s| {
                    cycle.iter().enumerate().any(|(i, from)| {
                        *from == s.from.unit && cycle[(i + 1) % cycle.len()] == s.to.unit
                    })
                })
                .min_by_key(|s| {
                    (
                        graph.stream_medium(s.id) != Some(PortMedium::Material),
                        graph.unit(s.to.unit).expect("unit").kind != UnitKind::Mixer,
                        s.id,
                    )
                })
                .expect("cycle edge")
                .id;
            graph.disconnect(id);
            tears.insert(id);
        }
        tears
    }

    /// An outlet lies on a cycle if its destination can reach the block.
    /// Test each outlet in the original graph before cutting any of them.
    fn recycle_block_tears(&self) -> BTreeSet<StreamId> {
        let candidates: Vec<_> = self
            .material_streams()
            .filter(|s| {
                self.unit(s.from.unit).expect("stream source").kind == UnitKind::RecycleBlock
            })
            .collect();
        if candidates.is_empty() {
            return BTreeSet::new();
        }
        let mut successors: BTreeMap<UnitId, Vec<UnitId>> = BTreeMap::new();
        for stream in self.streams() {
            successors
                .entry(stream.from.unit)
                .or_default()
                .push(stream.to.unit);
        }
        candidates
            .into_iter()
            .filter(|s| {
                let mut pending = vec![s.to.unit];
                let mut visited = HashSet::new();
                while let Some(unit) = pending.pop() {
                    if unit == s.from.unit {
                        return true;
                    }
                    if visited.insert(unit)
                        && let Some(next) = successors.get(&unit)
                    {
                        pending.extend(next);
                    }
                }
                false
            })
            .map(|s| s.id)
            .collect()
    }

    /// Solves acyclic networks normally, or selects loop tears and starts
    /// mixer-inlet tears at zero flow. Other tears start from the nearest feed
    /// along the same material path, resolving Set inputs as their upstream
    /// dependencies and any required tear guesses become available. A specified
    /// source outlet temperature can override the feed temperature. For
    /// disconnected loops or process-specific starts use [`Self::solve_recycles`].
    pub fn solve_network_with_progress(
        &self,
        package: &dyn FlowsheetPackage,
        feeds: &FeedCompositions,
        progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        self.solve_network_with_recycle_options(package, feeds, RecycleOptions::default(), progress)
    }

    /// Uses automatic tears and starting states with caller-selected recycle options.
    pub fn solve_network_with_recycle_options(
        &self,
        package: &dyn FlowsheetPackage,
        feeds: &FeedCompositions,
        options: RecycleOptions,
        progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        self.solve_outer(
            package,
            &crate::PackageLibrary::new(),
            progress,
            |trial, progress| {
                trial.solve_automatic_tears(
                    self,
                    &PackageRegions::single(package),
                    feeds,
                    options,
                    progress,
                )
            },
        )
    }

    pub(crate) fn solve_automatic_tears(
        &self,
        saved: &Flowsheet,
        regions: &PackageRegions<'_>,
        feeds: &FeedCompositions,
        options: RecycleOptions,
        mut progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        let ids = self.automatic_tears();
        if ids.is_empty() {
            return self.solve_acyclic_regions(saved, regions, feeds, progress);
        }
        let order = self.tear_order(&ids)?;
        self.validate_inputs(regions, feeds)?;
        let mut guesses = BTreeMap::new();
        let mut seed_feeds = BTreeMap::new();
        for &id in &ids {
            let stream = self.stream(id).expect("tear stream");
            let destination = self.unit(stream.to.unit).expect("tear inlet unit");
            if destination.kind == UnitKind::Mixer
                || (destination.kind == UnitKind::Carbonator && stream.to.port == 1)
            {
                guesses.insert(id, empty());
                continue;
            }
            if progress(SolveProgress {
                iteration: 0,
                completed: 0,
                total: self.units().count(),
                unit: stream.to.unit,
            })
            .is_break()
            {
                return Err(SolveError::cancelled());
            }
            let feed = self.upstream_feed(stream.from).ok_or_else(|| {
                error(format!("{id}: recycle initialization requires a materially reachable feed; supply explicit tear states"))
            })?;
            seed_feeds.insert(id, feed);
        }
        let mut linked = BTreeMap::new();
        for (id, feed) in seed_feeds {
            let feed_unit = self.unit(feed).expect("feed unit");
            if !feed_unit.issues().is_empty() {
                linked.insert(id, feed);
                continue;
            }
            let stream = self.stream(id).expect("tear stream");
            let guess = self.initial_tear_guess(
                stream,
                &feed_unit.spec,
                feeds.get(&feed),
                regions.for_stream(stream),
                &mut progress,
            )?;
            guesses.insert(id, guess);
        }
        if !linked.is_empty() {
            let upstream = self.tear_seed_inputs(&ids);
            while !linked.is_empty() {
                let (seed_order, ready) =
                    linked_feed_seed_pass(&order, &upstream, &linked, &guesses)?;
                let initial = self.solve_pass(
                    saved,
                    regions,
                    feeds,
                    &seed_order,
                    PassInputs {
                        tears: &guesses,
                        cache: None,
                        warm_starts: None,
                    },
                    &mut progress,
                )?;
                for id in ready {
                    let feed = linked.remove(&id).expect("ready linked feed");
                    let feed_unit = self.unit(feed).expect("feed unit");
                    let stream = self.stream(id).expect("tear stream");
                    let guess = self.initial_tear_guess(
                        stream,
                        initial.effective_spec(feed_unit),
                        feeds.get(&feed),
                        regions.for_stream(stream),
                        &mut progress,
                    )?;
                    guesses.insert(id, guess);
                }
            }
        }
        self.solve_with_tears(saved, regions, feeds, &guesses, options, progress)
    }

    fn initial_tear_guess(
        &self,
        stream: &Stream,
        spec: &UnitSpec,
        composition: Option<&thermo_types::Composition>,
        package: &dyn FlowsheetPackage,
        progress: &mut (impl FnMut(SolveProgress) -> ControlFlow<()> + ?Sized),
    ) -> Result<MaterialStream, SolveError> {
        let id = stream.id;
        if let UnitSpec::ParticleFeed(feed) = spec {
            return feed
                .solve(package, composition)
                .map_err(|e| error(format!("{id}: recycle initialization: {e}")));
        }
        let inputs = match spec {
            UnitSpec::Feed {
                temperature_k,
                pressure_pa,
                molar_flow_mol_s,
            } => temperature_k.zip(*pressure_pa).zip(*molar_flow_mol_s),
            _ => None,
        };
        let Some(((t, p), n)) = inputs else {
            return Err(error(format!(
                "{id}: automatic recycle initialization needs temperature, pressure and flow on the upstream feed; supply explicit tear states"
            )));
        };
        // A specified equipment outlet can be much warmer than the fresh feed.
        let source = self.unit(stream.from.unit).expect("tear outlet unit");
        let t = match source.spec {
            UnitSpec::HeatExchange {
                thermal: ThermalSpec::OutletTemperature(Some(t)),
                ..
            }
            | UnitSpec::Separator {
                thermal: SeparatorThermal::OutletTemperature(Some(t)),
                ..
            }
            | UnitSpec::ConversionReactor {
                thermal: SeparatorThermal::OutletTemperature(Some(t)),
                ..
            }
            | UnitSpec::YieldReactor {
                thermal: SeparatorThermal::OutletTemperature(Some(t)),
                ..
            } => t,
            UnitSpec::HeatExchanger {
                thermal: ExchangerSpec::HotOutletTemperature(Some(t)),
                ..
            } if stream.from.port == 2 => t,
            UnitSpec::HeatExchanger {
                thermal: ExchangerSpec::ColdOutletTemperature(Some(t)),
                ..
            } if stream.from.port == 3 => t,
            _ => t,
        };
        let composition =
            composition.ok_or_else(|| error(format!("{id}: missing upstream feed composition")))?;
        let z = seed_fractions(
            id,
            composition
                .entries()
                .iter()
                .map(|(component, x)| (component.as_str(), *x)),
            package,
        )?;
        if progress(SolveProgress {
            iteration: 0,
            completed: 0,
            total: self.units().count(),
            unit: stream.to.unit,
        })
        .is_break()
        {
            return Err(SolveError::cancelled());
        }
        let state = package
            .tp(&z, t, p)
            .map_err(|e| error(format!("{id}: recycle initialization: {e}")))?;
        Ok(MaterialStream {
            particles: Vec::new(),
            molar_flow_mol_s: n,
            state: Some(state),
        })
    }

    fn tear_seed_inputs(&self, tears: &BTreeSet<StreamId>) -> SeedInputs {
        let mut upstream = SeedInputs::new();
        for stream in self.streams() {
            upstream.entry(stream.to.unit).or_default().push((
                stream.from.unit,
                tears.contains(&stream.id).then_some(stream.id),
            ));
        }
        for (from, to) in self.link_plan().edges {
            upstream.entry(to).or_default().push((from, None));
        }
        upstream
    }

    /// Explicit tear states are generated by the caller's *same* package. They
    /// are re-flashed from composition, pressure and enthalpy before use, so
    /// cached phase properties and provenance cannot leak into the calculation.
    /// All cyclic dependencies must be cut. Each pass reads the previous tear
    /// values even when its source unit happens to run first (Jacobi iteration).
    /// Cancellation is checked before every unit, on every pass. Failure or
    /// iteration exhaustion returns no partially current calculation.
    pub fn solve_recycles(
        &self,
        package: &dyn FlowsheetPackage,
        feeds: &FeedCompositions,
        guesses: &BTreeMap<StreamId, MaterialStream>,
        options: RecycleOptions,
        progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        self.solve_outer(
            package,
            &crate::PackageLibrary::new(),
            progress,
            |trial, progress| {
                trial.solve_with_tears(
                    self,
                    &PackageRegions::single(package),
                    feeds,
                    guesses,
                    options,
                    progress,
                )
            },
        )
    }

    pub(crate) fn solve_with_tears(
        &self,
        saved: &Flowsheet,
        regions: &PackageRegions<'_>,
        feeds: &FeedCompositions,
        guesses: &BTreeMap<StreamId, MaterialStream>,
        options: RecycleOptions,
        mut progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        NetworkRun {
            flowsheet: self,
            saved,
            regions,
            feeds,
            seeds: guesses,
        }
        .converge(guesses, options, None, &mut progress)
    }
}

impl NetworkRun<'_> {
    fn converge(
        &self,
        guesses: &TearStates,
        options: RecycleOptions,
        scope: Option<ScopedPass<'_>>,
        progress: &mut dyn FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        let fs = self.flowsheet;
        let regions = self.regions;
        let feeds = self.feeds;
        options.validate()?;
        let mut broyden =
            matches!(options.method, RecycleMethod::Broyden).then(BroydenUpdate::default);
        let bounds = match options.method {
            RecycleMethod::DirectSubstitution => None,
            RecycleMethod::Automatic | RecycleMethod::Broyden => {
                Some(RecycleMethod::WEGSTEIN_BOUNDS)
            }
            RecycleMethod::Wegstein { q_min, q_max }
                if q_min.is_finite() && q_max.is_finite() && q_min <= q_max && q_max <= 0.0 =>
            {
                Some((q_min, q_max))
            }
            RecycleMethod::Wegstein { .. } => {
                return Err(error("Wegstein bounds require finite q_min <= q_max <= 0."));
            }
        };
        let mut wegstein = bounds.map(|(q_min, q_max)| WegsteinUpdate {
            q_min,
            q_max,
            history: BTreeMap::new(),
            first_accelerated_update: 3,
            restarted: false,
        });
        let ids = guesses.keys().copied().collect();
        let order = match &scope {
            Some(scope) => scope.plan.unit_order.clone(),
            None => fs.tear_order(&ids)?,
        };
        if let Some(id) = guesses
            .keys()
            .find(|id| fs.stream_medium(**id) == Some(PortMedium::Energy))
        {
            return Err(error(format!(
                "{id} is an energy stream; tear a material stream of the loop instead."
            )));
        }
        if guesses.is_empty() {
            return fs.solve_acyclic_regions(self.saved, regions, feeds, progress);
        }
        if scope.is_none() {
            fs.validate_inputs(regions, feeds)?;
        }
        let package_for = |id| regions.for_stream(fs.stream(id).expect("tear stream"));
        let mut tears = BTreeMap::new();
        for (&id, guess) in guesses {
            let package = package_for(id);
            if progress(SolveProgress {
                iteration: 0,
                completed: 0,
                total: order.len(),
                unit: fs.stream(id).expect("tear stream").to.unit,
            })
            .is_break()
            {
                return Err(SolveError::cancelled());
            }
            if !guess.molar_flow_mol_s.is_finite() || guess.molar_flow_mol_s < 0.0 {
                return Err(error(format!(
                    "{id}: tear flow must be finite and nonnegative"
                )));
            }
            let check_reference = guess.has_flowing_particles() && guess.molar_flow_mol_s > 0.0;
            let validate_reference =
                |carrier: &property_packages::EquilibriumState| -> Result<(), SolveError> {
                    if check_reference {
                        crate::particles::require_particle_carrier_reference(carrier).map_err(
                            |e| error(format!("{id}: invalid tear starting state: {e}")),
                        )?;
                    }
                    Ok(())
                };
            let state = match &guess.state {
                Some(s) => {
                    validate_reference(s)?;
                    let state = package
                        .ph_from(
                            &s.mole_fractions,
                            s.pressure_pa,
                            s.enthalpy(),
                            s.temperature_k,
                        )
                        .map_err(|e| error(format!("{id}: invalid tear starting state: {e}")))?;
                    validate_reference(&state)?;
                    Some(state)
                }
                None if guess.molar_flow_mol_s == 0.0 => None,
                None => return Err(error(format!("{id}: positive tear flow requires a state"))),
            };
            let mut names = BTreeSet::new();
            let particles = guess
                .particles
                .iter()
                .map(|population| {
                    let spec = &population.specification;
                    if spec.name.trim().is_empty()
                        || !names.insert(spec.name.trim())
                        || !spec.is_valid()
                    {
                        return Err(error(format!(
                            "{id}: invalid particle inventory in tear starting state"
                        )));
                    }
                    let pressure = population
                        .retained_state
                        .as_ref()
                        .or(state.as_ref())
                        .map(|s| s.pressure_pa);
                    spec.solve(package, pressure).map_err(|e| {
                        error(format!(
                            "{id}: invalid tear starting state: {}: {e}",
                            spec.name
                        ))
                    })
                })
                .collect::<Result<_, _>>()?;
            tears.insert(
                id,
                MaterialStream {
                    particles,
                    molar_flow_mol_s: guess.molar_flow_mol_s,
                    state,
                },
            );
        }
        let invariant = fs.recycle_invariants(&ids);
        let automatic = matches!(options.method, RecycleMethod::Automatic);
        let (active, deferred) = if automatic && scope.is_none() {
            fs.recycle_blocks(&order, &ids)
        } else {
            (Vec::new(), Vec::new())
        };
        let pass_order = if deferred.is_empty() { &order } else { &active };
        let mut cache = (scope.is_none() && !invariant.is_empty())
            .then(|| RecyclePassCache::new(invariant.clone()));
        let mut prediction = None;
        let mut separator_attempt = None;
        let mut warm_starts = WarmStarts::new();
        let mut last = f64::INFINITY;
        let mut balance_failure = None;
        // Keep the direct iterate until the speculative one completes a pass
        // and reduces the measured mismatch. A rejected pass counts as work.
        let mut direct_fallback = None;
        let mut broyden_retry: Option<BroydenRetry> = None;
        let mut solver = RecycleSolver::DirectSubstitution;
        let requested = options.method.solver();
        let mut final_solver = solver;
        let mut acceleration_started = false;
        let mut fallbacks = Vec::new();
        let recycle_failure = |mut error: SolveError, solver, fallbacks| {
            if !error.cancelled && error.recycle.as_ref().is_none_or(|r| r.block.is_none()) {
                error.recycle = Some(Box::new(RecycleFailure {
                    requested,
                    solver,
                    fallbacks,
                    tears: ids.iter().copied().collect(),
                    block: scope.as_ref().and_then(|scope| scope.plan.tag()),
                }));
            }
            error
        };
        let count = regions.project.component_ids().len();
        let block_tag = scope.as_ref().and_then(|scope| scope.plan.tag());
        let mut history = Vec::new();
        let mut last_residuals = BTreeMap::new();
        for iteration in 1..=options.maximum_iterations {
            final_solver = solver;
            if block_tag.is_some() {
                history.push(None);
            }
            let _timer = crate::performance::RecyclePassTimer::start(iteration);
            // Keep the first direct iterate, its cache and warm starts intact
            // until the proposed tear has passed the ordinary acceptance tests.
            let candidate = prediction.take();
            let pass_tears = candidate.as_ref().unwrap_or(&tears);
            let mut fork = candidate.as_ref().and_then(|_| cache.clone());
            let mut trial_starts = WarmStarts::new();
            let mut step = |mut p: SolveProgress| {
                p.iteration = iteration;
                p.total = order.len();
                progress(p)
            };
            let pass = if let Some(scope) = &scope {
                self.scoped_pass(
                    scope,
                    pass_tears,
                    Some(if candidate.is_some() {
                        &mut trial_starts
                    } else {
                        &mut warm_starts
                    }),
                    &mut step,
                )
            } else {
                fs.solve_pass(
                    self.saved,
                    regions,
                    feeds,
                    pass_order,
                    PassInputs {
                        tears: pass_tears,
                        cache: if candidate.is_some() {
                            fork.as_mut()
                        } else {
                            cache.as_mut()
                        },
                        warm_starts: Some(if candidate.is_some() {
                            &mut trial_starts
                        } else {
                            &mut warm_starts
                        }),
                    },
                    &mut step,
                )
            };
            let result = pass.and_then(|mut report| {
                let residuals: BTreeMap<_, _> = pass_tears
                    .iter()
                    .map(|(&id, old)| {
                        let count = package_for(id).component_ids().len();
                        (id, mismatch(old, &report.streams[&id], count))
                    })
                    .collect();
                let closure = residuals.values().copied().fold(0.0_f64, f64::max);
                if !deferred.is_empty() && closure <= options.tolerance {
                    fs.execute_units(
                        &mut report,
                        regions,
                        feeds,
                        &deferred,
                        PassInputs {
                            tears: pass_tears,
                            cache: None,
                            warm_starts: None,
                        },
                        &mut step,
                    )?;
                    report.order = order
                        .iter()
                        .copied()
                        .filter(|id| report.units.contains_key(id))
                        .collect();
                }
                Ok((report, residuals, closure))
            });
            let (mut report, residuals, closure) = match result {
                Ok(report) => report,
                Err(e) if e.recycle.as_ref().is_some_and(|r| r.block.is_some()) => return Err(e),
                Err(e) if !e.cancelled && candidate.is_some() => continue,
                Err(e) if !e.cancelled && broyden_retry.is_some() => {
                    broyden = None;
                    direct_fallback = broyden_retry.take().expect("pending Broyden step").retry(
                        &mut tears,
                        wegstein.as_mut().expect("Broyden uses bounded Wegstein"),
                        package_for,
                        &mut fallbacks,
                    );
                    solver = substitution(direct_fallback.is_some());
                    continue;
                }
                Err(e) if !e.cancelled && direct_fallback.is_some() => {
                    tears.extend(direct_fallback.take().expect("pending direct iterate"));
                    wegstein = None;
                    solver = RecycleSolver::DirectSubstitution;
                    record_fallback(&mut fallbacks, solver);
                    continue;
                }
                Err(e) => {
                    let e = Self::add_last_residuals(e, &scope, &last_residuals);
                    return Err(recycle_failure(e, solver, fallbacks));
                }
            };
            if let Some(residual) = history.last_mut() {
                *residual = closure.is_finite().then_some(closure);
                last_residuals.clone_from(&residuals);
            }
            let previous_residual = last;
            last = closure;
            if last <= options.tolerance {
                match fs.close_balances(&mut report, regions, scope.as_ref(), pass_tears) {
                    Ok(None) => {
                        let convergence = RecycleConvergence {
                            iterations: iteration,
                            max_scaled_residual: last,
                            tear_residuals: residuals,
                            requested,
                            reduced_start: candidate.is_some(),
                            separator_recovery: separator_attempt.is_some_and(
                                |attempt: crate::SeparatorPrediction| {
                                    !attempt.supplied_seed || candidate.is_none()
                                },
                            ),
                            before_acceleration: candidate.is_none()
                                && requested != RecycleSolver::DirectSubstitution
                                && !acceleration_started,
                            solver,
                            fallbacks,
                        };
                        if let Some(tag) = block_tag {
                            report
                                .block_recycles
                                .insert(tag, BlockConvergence::from_recycle(convergence, history));
                        } else {
                            report.recycle = Some(convergence);
                        }
                        if scope.is_none() {
                            fs.audit_balances(&mut report, regions, progress)?;
                            report.evaluate_spreadsheets();
                        }
                        return Ok(report);
                    }
                    Ok(Some(_)) | Err(_)
                        if candidate.is_some()
                            || direct_fallback.is_some()
                            || broyden_retry.is_some() => {}
                    Ok(Some(e)) => balance_failure = Some(e),
                    Err(e) => {
                        let e = Self::add_last_residuals(e, &scope, &last_residuals);
                        return Err(recycle_failure(e, solver, fallbacks));
                    }
                }
            }
            if candidate.is_some() {
                last = previous_residual;
                continue;
            }
            if automatic
                && scope.as_ref().is_none_or(|scope| {
                    scope.plan.children.is_empty() && scope.inherited.is_empty()
                })
                && iteration == 1
                && options.maximum_iterations >= 3
                && last > options.tolerance
                && tears
                    .values()
                    .all(|s| s.molar_flow_mol_s == 0.0 && s.particles.is_empty())
            {
                prediction = reduction::RecycleRun {
                    flowsheet: fs,
                    regions,
                    order: pass_order,
                    components: count,
                    total: order.len(),
                }
                .reduced_seed(
                    &ids,
                    &invariant,
                    &report,
                    options.tolerance,
                    progress,
                    &mut separator_attempt,
                )?;
            }
            if let Some(retry) = broyden_retry.take() {
                let update = wegstein.as_mut().expect("Broyden uses bounded Wegstein");
                if last >= previous_residual || last <= options.tolerance {
                    broyden = None;
                    direct_fallback = retry.retry(&mut tears, update, package_for, &mut fallbacks);
                    solver = substitution(direct_fallback.is_some());
                    last = previous_residual;
                    if let Some(cache) = &mut cache {
                        cache.previous = Some(report);
                    }
                    continue;
                }
                update.record(&retry.input, &retry.output, package_for);
            }
            if let Some(direct) = direct_fallback.take()
                && (last >= previous_residual || last <= options.tolerance)
            {
                tears.extend(direct);
                solver = RecycleSolver::DirectSubstitution;
                record_fallback(&mut fallbacks, solver);
                // A stale secant can stall even when the network is healthy.
                // Reseed once from two direct updates before giving up on acceleration.
                if let Some(update) = &mut wegstein
                    && !update.restarted
                    && last > options.tolerance
                {
                    update.restarted = true;
                    update.history.clear();
                    update.first_accelerated_update = iteration.saturating_add(3);
                } else {
                    wegstein = None;
                }
                last = previous_residual;
            } else if let Some(update) = &mut wegstein {
                // Leave a pass to retry the direct iterate after a rejection.
                let accelerate = iteration >= update.first_accelerated_update
                    && iteration < options.maximum_iterations - 1;
                // Reserve two retry passes after a Broyden trial.
                let try_broyden = accelerate && iteration < options.maximum_iterations - 2;
                let mut rejected_broyden = false;
                if let Some(broyden_update) = &mut broyden
                    && try_broyden
                {
                    acceleration_started = true;
                    if let Some(proposal) =
                        broyden_update.propose(update, &tears, &report.streams, package_for)
                    {
                        broyden_retry = Some(BroydenRetry {
                            input: std::mem::replace(&mut tears, proposal),
                            output: tears
                                .keys()
                                .map(|&id| (id, report.streams[&id].clone()))
                                .collect(),
                        });
                        solver = RecycleSolver::Broyden;
                        if let Some(cache) = &mut cache {
                            cache.previous = Some(report);
                        }
                        continue;
                    }
                    broyden = None;
                    rejected_broyden = true;
                    record_fallback(&mut fallbacks, RecycleSolver::Wegstein);
                }
                let (fallback, invalid) =
                    update.advance(&mut tears, &report.streams, package_for, accelerate);
                acceleration_started |= fallback.is_some() || invalid;
                solver = substitution(fallback.is_some());
                if invalid || (rejected_broyden && fallback.is_none()) {
                    record_fallback(&mut fallbacks, RecycleSolver::DirectSubstitution);
                }
                direct_fallback = fallback;
            } else {
                for (&id, value) in &mut tears {
                    *value = report.streams[&id].clone();
                }
            }
            if let Some(cache) = &mut cache {
                cache.previous = Some(report);
            }
        }
        let failure = error(format!(
            "Recycle did not converge after {} iterations. Maximum scaled tear residual {last:.6e} (target {:.6e}). {}No results were produced.",
            options.maximum_iterations,
            options.tolerance,
            balance_failure.map_or_else(String::new, |e| format!(
                "Final connected-stream balance: {e}. "
            ))
        ));
        Err(recycle_failure(
            Self::add_last_residuals(failure, &scope, &last_residuals),
            final_solver,
            fallbacks,
        ))
    }

    fn add_last_residuals(
        mut failure: SolveError,
        scope: &Option<ScopedPass<'_>>,
        residuals: &BTreeMap<StreamId, f64>,
    ) -> SolveError {
        if !failure.cancelled
            && scope
                .as_ref()
                .is_some_and(|scope| scope.plan.tag().is_some())
        {
            let last = residuals
                .iter()
                .map(|(id, r)| format!("{id} {r:.6e}"))
                .collect::<Vec<_>>()
                .join(", ");
            if !last.is_empty() {
                failure
                    .message
                    .push_str(&format!(" Last scaled tear residuals: {last}."));
            }
        }
        failure
    }
}

impl Flowsheet {
    // Reverse reachability on the cut graph. Every dependency of a tear
    // producer must run before testing closure, including energy sources.
    // Keep the existing scheduler for cross-unit specification writes.
    fn recycle_blocks(
        &self,
        order: &[UnitId],
        tears: &BTreeSet<StreamId>,
    ) -> (Vec<UnitId>, Vec<UnitId>) {
        let links = self.link_plan();
        if !links.edges.is_empty()
            || !links.diagnostics.is_empty()
            || self.outer_units().next().is_some()
        {
            return (Vec::new(), Vec::new());
        }
        let mut predecessors = BTreeMap::<UnitId, Vec<UnitId>>::new();
        let mut needed = BTreeSet::new();
        for edge in self.streams() {
            if tears.contains(&edge.id) {
                needed.insert(edge.from.unit);
            } else {
                predecessors
                    .entry(edge.to.unit)
                    .or_default()
                    .push(edge.from.unit);
            }
        }
        for id in order.iter().rev() {
            if needed.contains(id)
                && let Some(inputs) = predecessors.get(id)
            {
                needed.extend(inputs);
            }
        }
        order.iter().copied().partition(|id| needed.contains(id))
    }

    /// Follow the same physical and logical inputs as a pass. Physical tear
    /// consumers read guesses, but a logical binding of that stream reads
    /// this pass's outlet through the link plan's producer edge.
    fn recycle_invariants(&self, tears: &BTreeSet<StreamId>) -> BTreeSet<UnitId> {
        let links = self.link_plan();
        if !links.diagnostics.is_empty() {
            return BTreeSet::new();
        }
        let mut pending = Vec::new();
        let mut successors = BTreeMap::<UnitId, Vec<UnitId>>::new();
        for stream in self.streams() {
            if tears.contains(&stream.id) {
                pending.push(stream.to.unit);
            } else {
                successors
                    .entry(stream.from.unit)
                    .or_default()
                    .push(stream.to.unit);
            }
        }
        // This includes spreadsheet formula producers (including the end that
        // determines an energy stream) and every supported specification writer.
        for (from, to) in links.edges {
            successors.entry(from).or_default().push(to);
        }
        let mut varying = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if varying.insert(id) {
                pending.extend(successors.get(&id).into_iter().flatten().copied());
            }
        }
        self.units()
            .filter(|u| u.kind != UnitKind::Balance && !varying.contains(&u.id))
            .map(|u| u.id)
            .collect()
    }

    /// Nearest feed upstream of an outlet along material connections.
    fn upstream_feed(&self, outlet: PortRef) -> Option<crate::UnitId> {
        let mut seen = HashSet::from([outlet]);
        let mut queue = VecDeque::from([outlet]);
        while let Some(outlet) = queue.pop_front() {
            let unit = self.unit(outlet.unit).expect("material path unit");
            if unit.kind == UnitKind::Feed {
                return Some(unit.id);
            }
            for s in self.material_streams().filter(|s| {
                s.to.unit == unit.id
                    && (unit.kind != UnitKind::HeatExchanger || s.to.port + 2 == outlet.port)
            }) {
                if seen.insert(s.from) {
                    queue.push_back(s.from);
                }
            }
        }
        None
    }

    fn tear_order(&self, tears: &BTreeSet<StreamId>) -> Result<Vec<crate::UnitId>, SolveError> {
        let diagnostics = self.recycle_diagnostics();
        if !diagnostics.is_empty() {
            return Err(SolveError::preflight(diagnostics));
        }
        if let Some(id) = tears.iter().find(|id| self.stream(**id).is_none()) {
            return Err(error(format!("Unknown tear stream {id}")));
        }
        let order = self.kahn_order(|s| !tears.contains(&s.id));
        if order.len() != self.units().count() {
            return Err(error("Tear streams do not break every recycle loop."));
        }
        Ok(order)
    }

    // A balance mismatch can improve on the next pass. An infeasible duty at
    // the converged inlet state must be reported to the caller immediately.
    fn close_balances(
        &self,
        report: &mut Calculation,
        regions: &PackageRegions<'_>,
        scope: Option<&ScopedPass<'_>>,
        tears: &TearStates,
    ) -> Result<Option<String>, SolveError> {
        for (&id, inlet) in tears {
            if !regions.transitions.contains_key(&id) {
                continue;
            }
            let stream = self.stream(id).expect("tear stream");
            let outlet = &report.streams[&id];
            // Both states are on the receiving side. The producer's
            // transition already checked conservation across the boundary.
            let closure = check_cutter_mass_closure(inlet, outlet).and_then(|()| {
                crate::engine::balance(
                    std::slice::from_ref(inlet),
                    std::slice::from_ref(outlet),
                    0.0,
                    0.0,
                    None,
                    regions.for_stream(stream).component_ids().len(),
                    None,
                )
            });
            if let Err(e) = closure {
                return Ok(Some(format!(
                    "{} package transition tear: {e}",
                    stream.name
                )));
            }
        }
        for u in self.units().filter(|u| {
            scope.is_none_or(|scope| scope.plan.units.contains(&u.id))
                && !u.kind.is_boundary()
                && u.kind != UnitKind::Balance
                && crate::units::simple_logical::SpreadsheetSpec::for_report(&u.spec).is_none()
        }) {
            let ports = self.unit_ports(u);
            let stream = |s: &Option<StreamId>| {
                s.map_or_else(crate::engine::empty, |s| report.streams[&s].clone())
            };
            // An unconnected optional outlet is not part of the network and
            // its value is not kept, so the unit keeps its pass balance.
            if ports.material_outlets.iter().any(Option::is_none) {
                continue;
            }
            let inputs: Vec<_> = ports
                .material_inlets
                .iter()
                .map(|s| {
                    s.and_then(|id| scope.and_then(|scope| scope.inherited.get(&id)))
                        .cloned()
                        .unwrap_or_else(|| stream(s))
                })
                .collect();
            let outputs: Vec<_> = ports
                .material_outlets
                .iter()
                .map(|s| {
                    s.and_then(|id| report.upstream_streams.get(&id))
                        .cloned()
                        .unwrap_or_else(|| stream(s))
                })
                .collect();
            let unit = report.units.get_mut(&u.id).expect("calculated unit");
            let package = regions.for_unit(u.id);
            if u.kind == UnitKind::StreamCutter {
                let inlet = ports.material_inlets[0]
                    .and_then(|id| self.stream(id))
                    .expect("validated stream cutter inlet");
                // Recheck the converged loop on the outlet roster and
                // enthalpy reference without reflashing the inlet.
                match audit_cutter_closure(
                    regions.for_stream(inlet),
                    package,
                    &inputs[0],
                    &outputs[0],
                ) {
                    Ok(balance) => unit.balance = Some(balance),
                    Err(e) => return Ok(Some(format!("{}: {e}", u.name))),
                }
                continue;
            }
            let terms = unit
                .balance
                .as_ref()
                .and_then(|b| b.reaction.as_ref())
                .map(|r| r.terms.clone());
            let chemistry = terms
                .as_ref()
                .map(|_| crate::reaction::Chemistry::of(package))
                .transpose()
                .map_err(|e| error(format!("{}: {e}", u.name)))?;
            let balance = crate::engine::balance_on_basis(
                &inputs,
                &outputs,
                unit.duty_w,
                unit.balance
                    .as_ref()
                    .map_or(0.0, |b| b.potential_energy_change_w),
                unit.material_exchange.as_ref(),
                package.component_ids().len(),
                terms
                    .as_ref()
                    .zip(chemistry.as_ref())
                    .map(|(terms, chemistry)| BalanceReaction::Fluid(terms, chemistry))
                    .or_else(|| {
                        unit.balance
                            .as_ref()
                            .and_then(|b| b.particle_reaction.as_ref())
                            .map(BalanceReaction::Particles)
                    }),
                crate::engine::BalanceBasis::for_unit(u.kind, package),
            );
            match balance {
                Ok(balance) => unit.balance = Some(balance),
                Err(e) => return Ok(Some(format!("{}: {e}", u.name))),
            }
            let spec = report.effective_spec(u);
            let reactions = self
                .reactions()
                .resolve(spec)
                .expect("preflight checked reactor sets");
            validate_empty_thermal_spec(spec, &inputs, &outputs, package, &reactions).map_err(
                |e| SolveError {
                    unit: Some(u.id),
                    ..error(format!("{}: {e}", u.name))
                },
            )?;
        }
        Ok(None)
    }
}

// A seed is an estimate on the receiving package, even when its TP conditions
// and composition come from an upstream unit using a different roster.
fn seed_fractions<'a>(
    id: StreamId,
    source: impl IntoIterator<Item = (&'a str, f64)>,
    package: &dyn FlowsheetPackage,
) -> Result<Vec<f64>, SolveError> {
    let components = package.component_ids();
    let mut fractions = vec![0.0; components.len()];
    for (component, fraction) in source {
        if let Some(index) = components.iter().position(|&id| id == component) {
            fractions[index] = fraction;
        } else if fraction != 0.0 {
            return Err(error(format!(
                "{id}: recycle initialization cannot map flowing component {component} to the receiving package; supply an explicit tear state"
            )));
        }
    }
    Ok(fractions)
}

/// Independent of the update method so the same pass history can support
/// coupled tear updates. Enthalpy flow here is for the free carrier only.
struct TearVariables {
    components: Vec<f64>,
    enthalpy_flow: f64,
    pressure: Option<f64>,
}

impl TearVariables {
    fn from_stream(stream: &MaterialStream, count: usize) -> Self {
        Self {
            components: stream.component_flows_mol_s(count),
            enthalpy_flow: stream
                .state
                .as_ref()
                .map_or(0.0, |s| s.enthalpy() * stream.molar_flow_mol_s),
            pressure: stream
                .state
                .as_ref()
                .filter(|_| stream.molar_flow_mol_s > 0.0)
                .map(|s| s.pressure_pa),
        }
    }
}

struct TearSample {
    input: TearVariables,
    output: TearVariables,
}

fn substitution(accelerated: bool) -> RecycleSolver {
    if accelerated {
        RecycleSolver::Wegstein
    } else {
        RecycleSolver::DirectSubstitution
    }
}

fn record_fallback(fallbacks: &mut Vec<RecycleSolver>, solver: RecycleSolver) {
    if fallbacks.last() != Some(&solver) {
        fallbacks.push(solver);
    }
}

impl BroydenRetry {
    fn retry<'a>(
        mut self,
        tears: &mut TearStates,
        update: &mut WegsteinUpdate,
        package_for: impl Fn(StreamId) -> &'a dyn FlowsheetPackage,
        fallbacks: &mut Vec<RecycleSolver>,
    ) -> Option<TearStates> {
        record_fallback(fallbacks, RecycleSolver::Wegstein);
        let (direct, invalid) = update.advance(&mut self.input, &self.output, package_for, true);
        *tears = self.input;
        if direct.is_none() || invalid {
            record_fallback(fallbacks, RecycleSolver::DirectSubstitution);
        }
        direct
    }
}

struct WegsteinUpdate {
    q_min: f64,
    q_max: f64,
    history: BTreeMap<StreamId, TearSample>,
    first_accelerated_update: usize,
    restarted: bool,
}

impl WegsteinUpdate {
    fn advance<'a>(
        &mut self,
        tears: &mut TearStates,
        outputs: &TearStates,
        package_for: impl Fn(StreamId) -> &'a dyn FlowsheetPackage,
        accelerate: bool,
    ) -> (Option<TearStates>, bool) {
        let mut fallback = BTreeMap::new();
        let mut invalid = false;
        for (&id, input) in tears {
            let package = package_for(id);
            let count = package.component_ids().len();
            let output = &outputs[&id];
            let sample = TearSample {
                input: TearVariables::from_stream(input, count),
                output: TearVariables::from_stream(output, count),
            };
            let proposal = if accelerate && output.molar_flow_mol_s > 0.0 {
                self.history
                    .get(&id)
                    .and_then(|previous| self.propose(previous, &sample))
                    .and_then(|proposal| {
                        let proposal = proposal.flash(output, package);
                        invalid |= proposal.is_none();
                        proposal
                    })
            } else {
                None
            };
            self.history.insert(id, sample);
            *input = if let Some(proposal) = proposal {
                fallback.insert(id, output.clone());
                proposal
            } else {
                output.clone()
            };
        }
        ((!fallback.is_empty()).then_some(fallback), invalid)
    }

    fn record<'a>(
        &mut self,
        inputs: &TearStates,
        outputs: &TearStates,
        package_for: impl Fn(StreamId) -> &'a dyn FlowsheetPackage,
    ) {
        for (&id, input) in inputs {
            let count = package_for(id).component_ids().len();
            self.history.insert(
                id,
                TearSample {
                    input: TearVariables::from_stream(input, count),
                    output: TearVariables::from_stream(&outputs[&id], count),
                },
            );
        }
    }

    fn factor(&self, x0: f64, g0: f64, x1: f64, g1: f64) -> Option<f64> {
        let dx = x1 - x0;
        let dg = g1 - g0;
        if dx == 0.0 || dx == dg || x1 == g1 {
            return None;
        }
        // Algebraically s/(s - 1), without first dividing by dx.
        let q = dg / (dg - dx);
        if !q.is_finite() {
            return None;
        }
        Some(q.clamp(self.q_min, self.q_max))
    }

    fn extrapolate(&self, x0: f64, g0: f64, x1: f64, g1: f64) -> f64 {
        self.factor(x0, g0, x1, g1)
            .map_or(g1, |q| g1 + q * (x1 - g1))
    }

    fn propose(&self, previous: &TearSample, current: &TearSample) -> Option<TearVariables> {
        let x0 = &previous.input;
        let g0 = &previous.output;
        let x1 = &current.input;
        let g1 = &current.output;
        let components: Vec<_> = (0..g1.components.len())
            .map(|i| {
                self.extrapolate(
                    x0.components[i],
                    g0.components[i],
                    x1.components[i],
                    g1.components[i],
                )
            })
            .collect();
        let enthalpy_flow = self.extrapolate(
            x0.enthalpy_flow,
            g0.enthalpy_flow,
            x1.enthalpy_flow,
            g1.enthalpy_flow,
        );
        let direct_pressure = g1.pressure?;
        let pressure = match (x0.pressure, g0.pressure, x1.pressure) {
            (Some(x0), Some(g0), Some(x1)) => self.extrapolate(x0, g0, x1, direct_pressure),
            _ => direct_pressure,
        };
        if components == g1.components
            && enthalpy_flow == g1.enthalpy_flow
            && pressure == direct_pressure
        {
            return None;
        }
        Some(TearVariables {
            components,
            enthalpy_flow,
            pressure: Some(pressure),
        })
    }
}

impl TearVariables {
    fn flash(
        self,
        output: &MaterialStream,
        package: &dyn FlowsheetPackage,
    ) -> Option<MaterialStream> {
        let Self {
            mut components,
            enthalpy_flow,
            pressure,
        } = self;
        let pressure = pressure?;
        let total: f64 = components.iter().sum();
        if !total.is_finite()
            || total <= 0.0
            || components.iter().any(|&n| !n.is_finite() || n < 0.0)
            || !pressure.is_finite()
            || pressure <= 0.0
        {
            return None;
        }
        let h = enthalpy_flow / total;
        if !h.is_finite() {
            return None;
        }
        for n in &mut components {
            let fraction = *n / total;
            if fraction == 0.0 && *n > 0.0 {
                return None;
            }
            *n = fraction;
        }
        let state = package
            .ph_from(
                &components,
                pressure,
                h,
                output.state.as_ref()?.temperature_k,
            )
            .ok()?;
        if output.has_flowing_particles() {
            crate::particles::require_particle_carrier_reference(&state).ok()?;
        }
        Some(MaterialStream {
            state: Some(state),
            molar_flow_mol_s: total,
            particles: output.particles.clone(),
        })
    }
}

fn mismatch(a: &MaterialStream, b: &MaterialStream, count: usize) -> f64 {
    fn scaled(a: f64, b: f64) -> f64 {
        scaled_by(a, b, 0.0)
    }
    /// Like `scaled`, with an additional reference-independent floor.
    fn scaled_by(a: f64, b: f64, floor: f64) -> f64 {
        (a - b).abs() / a.abs().max(b.abs()).max(floor).max(1.0)
    }
    // Enthalpy depends on the caloric reference point, so |h| can be near zero
    // for an ordinary stream. The thermal scale n cp T (cp T per mole) keeps
    // the enthalpy targets physically relative; flows, T, p and x are unchanged.
    let mut r = scaled(a.molar_flow_mol_s, b.molar_flow_mol_s).max(scaled_by(
        a.enthalpy_flow_w(),
        b.enthalpy_flow_w(),
        a.thermal_scale_w().max(b.thermal_scale_w()),
    ));
    for (x, y) in a
        .component_flows_mol_s(count)
        .into_iter()
        .zip(b.component_flows_mol_s(count))
    {
        r = r.max(scaled(x, y));
    }
    if a.has_flowing_particles() || b.has_flowing_particles() {
        let mut particles = crate::particles::ParticleBalance::default();
        let inventory = particles
            .add(a, false)
            .and_then(|_| particles.add(b, true))
            .and_then(|_| particles.finish());
        let Ok((_, mass_residual)) = inventory else {
            return f64::INFINITY;
        };
        r = r.max(mass_residual);
        for old in a.particles.iter().filter(|p| p.has_flow()) {
            let Some(new) = b
                .particles
                .iter()
                .find(|p| p.specification.name == old.specification.name && p.has_flow())
            else {
                continue;
            };
            let thermal_floor = old.thermal_scale_w().max(new.thermal_scale_w());
            r = r
                .max(scaled(
                    old.specification.temperature_k,
                    new.specification.temperature_k,
                ))
                .max(scaled_by(
                    old.dry_enthalpy_flow_w,
                    new.dry_enthalpy_flow_w,
                    thermal_floor,
                ))
                .max(scaled_by(
                    old.retained_enthalpy_flow_w,
                    new.retained_enthalpy_flow_w,
                    thermal_floor,
                ));
            if let (Some(old), Some(new)) = (&old.retained_state, &new.retained_state) {
                r = r.max(scaled(old.pressure_pa, new.pressure_pa));
            }
        }
    }
    if a.molar_flow_mol_s == 0.0 && b.molar_flow_mol_s == 0.0 {
        return r;
    }
    match (&a.state, &b.state) {
        (Some(a), Some(b)) => {
            r = r
                .max(scaled(a.temperature_k, b.temperature_k))
                .max(scaled(a.pressure_pa, b.pressure_pa))
                .max(scaled_by(
                    a.enthalpy(),
                    b.enthalpy(),
                    molar_thermal_scale(a).max(molar_thermal_scale(b)),
                ));
            for (x, y) in a.mole_fractions.iter().zip(&b.mole_fractions) {
                r = r.max((x - y).abs());
            }
            r
        }
        _ => f64::INFINITY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DryConstituentSpec, ParticlePopulation, ParticlePopulationSpec};

    #[test]
    fn equal_bulk_mass_and_energy_do_not_hide_exchanged_classes() {
        let stream = |class_mass_kg_s| MaterialStream {
            particles: vec![ParticlePopulation {
                specification: ParticlePopulationSpec {
                    name: "solids".into(),
                    temperature_k: 298.15,
                    mesh_edges_m: vec![0.0, 0.001, 0.002],
                    dry_constituents: vec![DryConstituentSpec {
                        component: "mineral".into(),
                        class_mass_kg_s,
                        properties: None,
                    }],
                    retained_liquid_kg_s: BTreeMap::new(),
                },
                dry_properties: BTreeMap::new(),
                dry_enthalpy_flow_w: 0.0,
                retained_enthalpy_flow_w: 0.0,
                retained_state: None,
            }],
            ..empty()
        };
        let old = stream(vec![0.75, 0.25]);
        let new = stream(vec![0.25, 0.75]);
        assert_eq!(old.mass_flow_kg_s(), new.mass_flow_kg_s());
        assert_eq!(old.enthalpy_flow_w(), new.enthalpy_flow_w());
        assert!((mismatch(&old, &new, 0) - 2.0 / 3.0).abs() < 1e-14);
        assert_eq!(mismatch(&old, &old, 0), 0.0);
    }
}
