//! Condenses enabled sub-flowsheets into nodes of the enclosing recycle graph.

use super::*;

#[derive(Debug, Clone)]
pub struct SolveBlock {
    pub tag: u64,
    pub name: String,
    /// All descendant units, including members of nested blocks.
    pub units: BTreeSet<UnitId>,
    pub options: RecycleOptions,
    pub children: Vec<SolveBlock>,
}

/// Closure evidence from the most recent invocation of a block in this solve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockConvergence {
    pub iterations: usize,
    pub method: RecycleSolver,
    /// Stream identifier and final scaled residual.
    pub tears: Vec<(u64, f64)>,
    /// Maximum scaled residual per attempted pass, when available and finite.
    pub residual_history: Vec<Option<f64>>,
}

impl BlockConvergence {
    pub(super) fn from_recycle(
        convergence: RecycleConvergence,
        residual_history: Vec<Option<f64>>,
    ) -> Self {
        Self {
            iterations: convergence.iterations,
            method: convergence.requested,
            tears: convergence
                .tear_residuals
                .into_iter()
                .map(|(id, r)| (id.0, r))
                .collect(),
            residual_history,
        }
    }

    fn acyclic(options: RecycleOptions) -> Self {
        Self {
            iterations: 0,
            method: options.method.solver(),
            tears: Vec::new(),
            residual_history: Vec::new(),
        }
    }
}

pub struct BlockSolveOptions<'a> {
    pub blocks: &'a [SolveBlock],
    pub recycle: RecycleOptions,
    /// Optional starting states keyed by the original material stream IDs.
    pub seeds: &'a BTreeMap<StreamId, MaterialStream>,
}

pub(super) struct NetworkRun<'a> {
    pub(super) flowsheet: &'a Flowsheet,
    pub(super) saved: &'a Flowsheet,
    pub(super) regions: &'a PackageRegions<'a>,
    pub(super) feeds: &'a FeedCompositions,
    pub(super) seeds: &'a TearStates,
}

pub(super) struct ScopedPass<'a> {
    pub(super) plan: &'a ScopePlan<'a>,
    baseline: &'a Calculation,
    pub(super) inherited: &'a TearStates,
}

pub(super) struct ScopePlan<'a> {
    block: Option<&'a SolveBlock>,
    pub(super) units: BTreeSet<UnitId>,
    pub(super) children: BTreeMap<UnitId, ScopePlan<'a>>,
    nodes: Vec<UnitId>,
    pub(super) unit_order: Vec<UnitId>,
    tears: BTreeSet<StreamId>,
    owners: BTreeMap<UnitId, UnitId>,
    seed_inputs: SeedInputs,
}

#[derive(Clone, Copy)]
struct Edge {
    from: UnitId,
    to: UnitId,
    stream: Option<StreamId>,
}

impl ScopePlan<'_> {
    pub(super) fn tag(&self) -> Option<u64> {
        self.block.map(|block| block.tag)
    }

    fn all_tears(&self) -> impl Iterator<Item = StreamId> {
        let mut plans = vec![self];
        std::iter::from_fn(move || {
            let plan = plans.pop()?;
            plans.extend(plan.children.values());
            Some(plan.tears.iter().copied())
        })
        .flatten()
    }
}

impl<'a> ScopePlan<'a> {
    fn build(
        fs: &Flowsheet,
        units: BTreeSet<UnitId>,
        block: Option<&'a SolveBlock>,
        blocks: &'a [SolveBlock],
        tags: &mut BTreeSet<u64>,
        depth: usize,
    ) -> Result<Self, SolveError> {
        let mut owners = BTreeMap::new();
        let mut children = BTreeMap::new();
        for child in blocks {
            child
                .options
                .validate()
                .map_err(|e| error(format!("{}: {}", child.name, e.message)))?;
            let Some(&node) = child.units.first() else {
                return Err(error(format!("{} has no units to solve.", child.name)));
            };
            if depth >= 8
                || !tags.insert(child.tag)
                || !child.units.is_subset(&units)
                || child
                    .units
                    .iter()
                    .any(|&u| owners.insert(u, node).is_some())
            {
                return Err(error(format!(
                    "{} has invalid solve block membership.",
                    child.name
                )));
            }
            children.insert(
                node,
                Self::build(
                    fs,
                    child.units.clone(),
                    Some(child),
                    &child.children,
                    tags,
                    depth + 1,
                )?,
            );
        }
        let nodes: BTreeSet<_> = units
            .iter()
            .map(|u| owners.get(u).copied().unwrap_or(*u))
            .collect();
        let project_edge = |from: UnitId, to: UnitId, stream| {
            if !units.contains(&from) || !units.contains(&to) {
                return None;
            }
            let source = owners.get(&from).copied();
            let destination = owners.get(&to).copied();
            if source.is_some() && source == destination {
                return None;
            }
            Some(Edge {
                from: source.unwrap_or(from),
                to: destination.unwrap_or(to),
                stream,
            })
        };
        let edges: Vec<_> = fs
            .streams()
            .filter_map(|s| project_edge(s.from.unit, s.to.unit, Some(s.id)))
            .chain(
                fs.link_plan()
                    .edges
                    .into_iter()
                    .filter_map(|(from, to)| project_edge(from, to, None)),
            )
            .collect();
        let (nodes, tears) = Self::schedule(fs, &nodes, &edges).map_err(|mut failure| {
            if let Some(block) = block {
                failure.message = format!("{}: {}", block.name, failure.message);
            }
            failure
        })?;
        let unit_order = nodes
            .iter()
            .flat_map(|id| {
                children
                    .get(id)
                    .map_or(std::slice::from_ref(id), |child| &child.unit_order)
                    .iter()
                    .copied()
            })
            .collect();
        let mut seed_inputs = SeedInputs::new();
        for edge in edges {
            seed_inputs
                .entry(edge.to)
                .or_default()
                .push((edge.from, edge.stream.filter(|id| tears.contains(id))));
        }
        Ok(Self {
            block,
            units,
            children,
            nodes,
            unit_order,
            tears,
            owners,
            seed_inputs,
        })
    }

    fn schedule(
        fs: &Flowsheet,
        nodes: &BTreeSet<UnitId>,
        edges: &[Edge],
    ) -> Result<(Vec<UnitId>, BTreeSet<StreamId>), SolveError> {
        let mut tears = BTreeSet::new();
        let successors = |tears: &BTreeSet<StreamId>, physical_only: bool| {
            let mut successors = BTreeMap::<UnitId, BTreeSet<UnitId>>::new();
            for edge in edges {
                if edge
                    .stream
                    .map_or(!physical_only, |id| !tears.contains(&id))
                {
                    successors.entry(edge.from).or_default().insert(edge.to);
                }
            }
            successors
        };
        let physical = successors(&tears, true);
        // Prefer explicit recycle outlets on physical cycles, as in the flat solve.
        for edge in edges {
            if let Some(id) = edge.stream
                && fs.stream_medium(id) == Some(PortMedium::Material)
                && fs
                    .unit(fs.stream(id).expect("stream").from.unit)
                    .expect("unit")
                    .kind
                    == UnitKind::RecycleBlock
                && Self::reachable(&physical, edge.to, edge.from)
            {
                tears.insert(id);
            }
        }
        loop {
            let graph = successors(&tears, false);
            let Some(cycle) = Flowsheet::cycle_in(nodes.iter().copied(), &graph) else {
                let order = Flowsheet::order_nodes(
                    nodes.iter().copied(),
                    graph
                        .into_iter()
                        .flat_map(|(from, to)| to.into_iter().map(move |to| (from, to))),
                );
                return Ok((order, tears));
            };
            let tear = edges
                .iter()
                .filter(|edge| {
                    cycle.iter().enumerate().any(|(i, from)| {
                        *from == edge.from && cycle[(i + 1) % cycle.len()] == edge.to
                    })
                })
                .filter_map(|edge| edge.stream)
                .filter(|id| !tears.contains(id) && fs.stream_medium(*id) == Some(PortMedium::Material))
                .min_by_key(|&id| {
                    let stream = fs.stream(id).expect("tear stream");
                    (fs.unit(stream.to.unit).expect("tear inlet").kind != UnitKind::Mixer, id)
                })
                .ok_or_else(|| error("A solve block dependency cycle has no material stream to tear. Check energy connections and specification links across block boundaries."))?;
            tears.insert(tear);
        }
    }

    fn reachable(
        successors: &BTreeMap<UnitId, BTreeSet<UnitId>>,
        from: UnitId,
        to: UnitId,
    ) -> bool {
        let mut pending = vec![from];
        let mut seen = BTreeSet::new();
        while let Some(node) = pending.pop() {
            if node == to {
                return true;
            }
            if seen.insert(node) {
                pending.extend(successors.get(&node).into_iter().flatten().copied());
            }
        }
        false
    }
}

impl Flowsheet {
    fn block_plan<'a>(&self, blocks: &'a [SolveBlock]) -> Result<ScopePlan<'a>, SolveError> {
        let diagnostics = self.recycle_diagnostics();
        if !diagnostics.is_empty() {
            return Err(SolveError::preflight(diagnostics));
        }
        ScopePlan::build(
            self,
            self.units().map(|u| u.id).collect(),
            None,
            blocks,
            &mut BTreeSet::new(),
            0,
        )
    }

    pub fn block_tears(&self, blocks: &[SolveBlock]) -> Result<BTreeSet<StreamId>, SolveError> {
        Ok(self.block_plan(blocks)?.all_tears().collect())
    }

    /// Solves enabled blocks using the same streams and specifications as the parent.
    pub fn solve_network_with_blocks(
        &self,
        package: &dyn FlowsheetPackage,
        library: &crate::PackageLibrary<'_>,
        feeds: &FeedCompositions,
        options: BlockSolveOptions<'_>,
        progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        self.solve_blocks_with_package_assignments(
            package,
            library,
            &crate::PackageAssignments::default(),
            feeds,
            options,
            progress,
        )
    }

    /// Solves enabled blocks using the same package regions as the flat sequence.
    pub fn solve_blocks_with_package_assignments(
        &self,
        package: &dyn FlowsheetPackage,
        library: &crate::PackageLibrary<'_>,
        assignments: &crate::PackageAssignments,
        feeds: &FeedCompositions,
        options: BlockSolveOptions<'_>,
        progress: impl FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        let cutters = self.units().any(|u| u.kind == UnitKind::StreamCutter);
        let regions = if cutters || !assignments.scopes.is_empty() {
            PackageRegions::assign(self, package, library, assignments)?
        } else {
            PackageRegions::single(package)
        };
        let plan = self.block_plan(options.blocks)?;
        self.solve_outer(package, library, progress, |trial, progress| {
            trial.validate_inputs(&regions, feeds)?;
            let baseline = Self::new_calculation(self, &regions, feeds, plan.units.len());
            let mut step = |mut step: SolveProgress| {
                step.total = plan.units.len();
                progress(step)
            };
            let mut report = NetworkRun {
                flowsheet: trial,
                saved: self,
                regions: &regions,
                feeds,
                seeds: options.seeds,
            }
            .run_scope(
                ScopedPass {
                    plan: &plan,
                    baseline: &baseline,
                    inherited: &TearStates::new(),
                },
                options.recycle,
                &mut step,
            )?;
            trial.audit_balances(&mut report, &regions, progress)?;
            report.evaluate_spreadsheets();
            Ok(report)
        })
    }
}

impl NetworkRun<'_> {
    fn run_scope(
        &self,
        scope: ScopedPass<'_>,
        options: RecycleOptions,
        progress: &mut dyn FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        let plan = scope.plan;
        let result = if plan.tears.is_empty() {
            self.scoped_pass(&scope, &TearStates::new(), None, progress)
                .map(|mut report| {
                    if let Some(tag) = plan.tag() {
                        report
                            .block_recycles
                            .insert(tag, BlockConvergence::acyclic(options));
                    }
                    report
                })
        } else {
            self.seed_scope(&scope, progress)
                .and_then(|guesses| self.converge(&guesses, options, Some(scope), progress))
        };
        result.map_err(|mut failure| {
            let Some(block) = plan.block else {
                return failure;
            };
            if failure.cancelled
                || failure
                    .recycle
                    .as_ref()
                    .and_then(|r| r.block)
                    .is_some_and(|tag| tag != block.tag)
            {
                return failure;
            }
            let tears = plan
                .tears
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            let context = if tears.is_empty() {
                String::new()
            } else {
                format!(" (tears {tears})")
            };
            failure.message = format!("{}{}: {}", block.name, context, failure.message);
            let requested = options.method.solver();
            failure.recycle.get_or_insert_with(|| {
                Box::new(RecycleFailure {
                    requested,
                    solver: RecycleSolver::DirectSubstitution,
                    fallbacks: Vec::new(),
                    tears: plan.tears.iter().copied().collect(),
                    block: Some(block.tag),
                })
            });
            failure
        })
    }

    pub(super) fn scoped_pass(
        &self,
        scope: &ScopedPass<'_>,
        tears: &TearStates,
        warm_starts: Option<&mut WarmStarts>,
        progress: &mut dyn FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        self.pass_nodes(scope, &scope.plan.nodes, tears, warm_starts, progress)
    }

    fn pass_nodes(
        &self,
        scope: &ScopedPass<'_>,
        mut nodes: &[UnitId],
        tears: &TearStates,
        mut warm_starts: Option<&mut WarmStarts>,
        progress: &mut dyn FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<Calculation, SolveError> {
        let mut report = scope.baseline.clone();
        let mut inputs = scope.inherited.clone();
        inputs.extend(tears.iter().map(|(&id, state)| (id, state.clone())));
        while !nodes.is_empty() {
            let end = nodes
                .iter()
                .position(|id| scope.plan.children.contains_key(id))
                .unwrap_or(nodes.len());
            let (units, rest) = nodes.split_at(end);
            if !units.is_empty() {
                self.flowsheet.execute_units(
                    &mut report,
                    self.regions,
                    self.feeds,
                    units,
                    PassInputs {
                        tears: &inputs,
                        cache: None,
                        warm_starts: warm_starts
                            .take()
                            .filter(|_| scope.plan.children.is_empty()),
                    },
                    &mut *progress,
                )?;
            }
            if let Some((id, rest)) = rest.split_first() {
                let child = &scope.plan.children[id];
                let block = child.block.expect("nested scope has settings");
                report = self.run_scope(
                    ScopedPass {
                        plan: child,
                        baseline: &report,
                        inherited: &inputs,
                    },
                    block.options,
                    progress,
                )?;
                nodes = rest;
            } else {
                break;
            }
        }
        Ok(report)
    }

    fn seed_scope(
        &self,
        scope: &ScopedPass<'_>,
        progress: &mut dyn FnMut(SolveProgress) -> ControlFlow<()>,
    ) -> Result<TearStates, SolveError> {
        let fs = self.flowsheet;
        let mut guesses = TearStates::new();
        let mut linked = BTreeMap::new();
        for &id in &scope.plan.tears {
            if let Some(guess) = self.seeds.get(&id) {
                guesses.insert(id, guess.clone());
                continue;
            }
            let stream = fs.stream(id).expect("tear stream");
            let destination = fs.unit(stream.to.unit).expect("tear inlet");
            if destination.kind == UnitKind::Mixer
                || (destination.kind == UnitKind::Carbonator && stream.to.port == 1)
            {
                guesses.insert(id, empty());
                continue;
            }
            if let Some((source, inlet)) = self.boundary_seed(scope, stream.from) {
                let destination = self.regions.for_stream(stream);
                let guess = if std::sync::Arc::ptr_eq(source.identity(), destination.identity()) {
                    inlet.clone()
                } else {
                    if inlet.has_flowing_particles() {
                        return Err(error(format!(
                            "{id}: recycle initialization cannot reflash a particle seed with another package; supply an explicit tear state"
                        )));
                    }
                    let state = inlet.state.as_ref().expect("flowing carrier seed");
                    let z = super::seed_fractions(
                        id,
                        source
                            .component_ids()
                            .into_iter()
                            .zip(state.mole_fractions.iter().copied()),
                        destination,
                    )?;
                    let state = destination
                        .tp(&z, state.temperature_k, state.pressure_pa)
                        .map_err(|e| error(format!("{id}: recycle initialization: {e}")))?;
                    MaterialStream {
                        molar_flow_mol_s: inlet.molar_flow_mol_s,
                        state: Some(state),
                        particles: Vec::new(),
                    }
                };
                guesses.insert(id, guess);
                continue;
            }
            let feed = fs.upstream_feed(stream.from).ok_or_else(|| error(format!(
                "{id}: recycle initialization requires a flowing block inlet or a materially reachable feed; supply an explicit tear state"
            )))?;
            let spec = scope
                .baseline
                .effective_spec(fs.unit(feed).expect("upstream feed"));
            if scope.plan.units.contains(&feed)
                && !fs.unit(feed).expect("upstream feed").issues().is_empty()
            {
                let node = scope.plan.owners.get(&feed).copied().unwrap_or(feed);
                linked.insert(id, (node, feed));
            } else {
                guesses.insert(
                    id,
                    fs.initial_tear_guess(
                        stream,
                        spec,
                        self.feeds.get(&feed),
                        self.regions.for_stream(stream),
                        progress,
                    )?,
                );
            }
        }
        while !linked.is_empty() {
            let pending = linked.iter().map(|(&id, &(node, _))| (id, node)).collect();
            let (nodes, ready) = linked_feed_seed_pass(
                &scope.plan.nodes,
                &scope.plan.seed_inputs,
                &pending,
                &guesses,
            )?;
            let initial = self.pass_nodes(scope, &nodes, &guesses, None, progress)?;
            for id in ready {
                let (_, feed) = linked.remove(&id).expect("ready linked feed");
                let stream = fs.stream(id).expect("tear stream");
                guesses.insert(
                    id,
                    fs.initial_tear_guess(
                        stream,
                        initial.effective_spec(fs.unit(feed).expect("upstream feed")),
                        self.feeds.get(&feed),
                        self.regions.for_stream(stream),
                        progress,
                    )?,
                );
            }
        }
        Ok(guesses)
    }

    fn boundary_seed<'a>(
        &self,
        scope: &'a ScopedPass<'_>,
        outlet: PortRef,
    ) -> Option<(&dyn FlowsheetPackage, &'a MaterialStream)> {
        let fs = self.flowsheet;
        let mut pending = VecDeque::from([outlet]);
        let mut seen = HashSet::new();
        while let Some(outlet) = pending.pop_front() {
            if !seen.insert(outlet) {
                continue;
            }
            let unit = fs.unit(outlet.unit).expect("material path unit");
            for edge in fs.material_streams().filter(|s| {
                s.to.unit == unit.id
                    && (unit.kind != UnitKind::HeatExchanger || s.to.port + 2 == outlet.port)
            }) {
                if scope.plan.units.contains(&edge.from.unit) {
                    pending.push_back(edge.from);
                } else if let Some(stream) = scope
                    .inherited
                    .get(&edge.id)
                    .or_else(|| scope.baseline.streams.get(&edge.id))
                    && stream.molar_flow_mol_s > 0.0
                {
                    return Some((self.regions.for_stream(edge), stream));
                }
            }
        }
        None
    }
}
